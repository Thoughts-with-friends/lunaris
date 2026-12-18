//! `RTC.cpp`: the Seiko clock chip, bit-banged through 0x04000138.

use std::marker::PhantomPinned;

use crate::{
    logging::debug,
    nds::{EVENT_RTC, IRQ_RTC, NdsPtr},
    platform::DateTime,
    savestate::Savestate,
};

/// `RTC::StateData`: the chip's registers, kept by the frontend across runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StateData {
    pub status_reg1: u8,
    pub status_reg2: u8,
    /// Year, month, day, day of week, hour, minute, second, in BCD.
    pub date_time: [u8; 7],
    pub alarm1: [u8; 3],
    pub alarm2: [u8; 3],
    pub clock_adjust: u8,
    pub free_reg: u8,
    pub irq_flag: u8,
    // DSi registers
    pub minute_count: u32,
    pub fout1: u8,
    pub fout2: u8,
    pub alarm_date1: [u8; 3],
    pub alarm_date2: [u8; 3],
}

/// What made the chip look at its interrupt conditions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IrqCause {
    MinuteCarry,
    Periodic,
    StatusWrite,
}

const STATUS1_24H: u8 = 1 << 1;
const PM: u8 = 0x40;

pub struct Rtc {
    nds: NdsPtr,
    io: u16,

    input: u8,
    input_bit: u32,
    input_pos: u32,

    output: [u8; 8],
    output_bit: u32,
    output_pos: u32,

    cur_cmd: u8,

    state: StateData,

    timer_error: i32,
    clock_count: u32,

    _pin: PhantomPinned,
}

const fn bcd(val: u8) -> u8 {
    val.wrapping_rem(10) | (val.wrapping_div(10) << 4)
}

const fn from_bcd(val: u8) -> u8 {
    (val & 0xF).wrapping_add((val >> 4).wrapping_mul(10))
}

const fn bcd_increment(val: u8) -> u8 {
    let mut val = val.wrapping_add(1);
    if (val & 0x0F) >= 0x0A {
        val = val.wrapping_add(0x06);
    }
    if (val & 0xF0) >= 0xA0 {
        val = val.wrapping_add(0x60);
    }
    val
}

const fn bcd_sanitize(val: u8, min: u8, max: u8) -> u8 {
    if val < min || val > max || (val & 0x0F) >= 0x0A || (val & 0xF0) >= 0xA0 { min } else { val }
}

impl Rtc {
    /// Nothing is read through `nds` here; `Nds::new` registers
    /// [`Self::clock_timer`].
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        let mut rtc = Self {
            nds,
            io: 0,
            input: 0,
            input_bit: 0,
            input_pos: 0,
            output: [0; 8],
            output_bit: 0,
            output_pos: 0,
            cur_cmd: 0,
            state: StateData::default(),
            timer_error: 0,
            clock_count: 0,
            _pin: PhantomPinned,
        };
        rtc.reset_state();
        // indicate the power was off
        // this will be changed if a previously saved RTC state is loaded
        rtc.state.status_reg1 = 0x80 | STATUS1_24H;
        rtc
    }

    pub fn reset(&mut self) {
        self.input = 0;
        self.input_bit = 0;
        self.input_pos = 0;
        self.output = [0; 8];
        self.output_pos = 0;
        self.cur_cmd = 0;
        self.clock_count = 0;
        self.schedule_timer(true);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"RTC.");

        file.var(&mut self.io);
        file.var(&mut self.input);
        file.var(&mut self.input_bit);
        file.var(&mut self.input_pos);
        file.var(&mut self.output);
        file.var(&mut self.output_bit);
        file.var(&mut self.output_pos);
        file.var(&mut self.cur_cmd);

        let state = &mut self.state;
        file.var(&mut state.status_reg1);
        file.var(&mut state.status_reg2);
        file.var(&mut state.date_time);
        file.var(&mut state.alarm1);
        file.var(&mut state.alarm2);
        file.var(&mut state.clock_adjust);
        file.var(&mut state.free_reg);
        file.var(&mut state.irq_flag);
        file.var(&mut [0_u8; 2]); // melonDS saves the struct, with its padding
        file.var(&mut state.minute_count);
        file.var(&mut state.fout1);
        file.var(&mut state.fout2);
        file.var(&mut state.alarm_date1);
        file.var(&mut state.alarm_date2);

        file.var(&mut self.timer_error);
        file.var(&mut self.clock_count);
    }

    #[must_use]
    pub const fn state(&self) -> StateData {
        self.state
    }

    pub fn set_state(&mut self, state: &StateData) {
        self.state = *state;
        // sanitize the input state
        for i in 0..7_u32 {
            self.write_date_time(i, self.state.date_time[i as usize]);
        }
    }

    #[must_use]
    pub fn date_time(&self) -> DateTime {
        let dt = &self.state.date_time;
        let field = |i: usize, mask: u8| i32::from(from_bcd(dt[i] & mask));

        let mut hour = field(4, 0x3F);
        if self.state.status_reg1 & STATUS1_24H == 0 && dt[4] & PM != 0 {
            hour = hour.wrapping_add(12); // 12-hour mode
        }
        DateTime {
            year: field(0, 0xFF).wrapping_add(2000),
            month: field(1, 0x3F),
            day: field(2, 0x3F),
            hour,
            minute: field(5, 0x7F),
            second: field(6, 0x7F),
        }
    }

    pub fn set_date_time(&mut self, date_time: DateTime) {
        let mut month_days = [0_i32, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let or = |val: i32, min: i32, max: i32| if (min..=max).contains(&val) { val } else { min };

        // the year range of the DS RTC is limited to 2000-2099
        let year = date_time.year.wrapping_rem(100).max(0);
        if year & 3 == 0 {
            month_days[2] = 29;
        }
        let month = or(date_time.month, 1, 12);
        let day = or(date_time.day, 1, month_days[month as usize]);
        let mut hour = or(date_time.hour, 0, 23);
        let minute = or(date_time.minute, 0, 59);
        let second = or(date_time.second, 0, 59);

        // note on day-of-week value
        // that RTC register is a simple incrementing counter and the assignation is defined by software
        // DS/DSi firmware counts from 0=Sunday
        let leap_days = year.wrapping_add(3).wrapping_div(4);
        let before = month_days[1..month as usize].iter().fold(0_i32, |a, d| a.wrapping_add(*d));
        let num_days = year
            .wrapping_mul(365)
            .wrapping_add(leap_days)
            .wrapping_add(before)
            .wrapping_add(day.wrapping_sub(1));
        // 01/01/2000 is a Saturday, so the starting value is 6
        let day_of_week = num_days.wrapping_add(6).wrapping_rem(7);

        let pm = if hour >= 12 { PM } else { 0 };
        if self.state.status_reg1 & STATUS1_24H == 0 && pm != 0 {
            hour = hour.wrapping_sub(12); // 12-hour mode
        }

        self.state.date_time = [
            bcd(year as u8),
            bcd(month as u8),
            bcd(day as u8),
            day_of_week as u8,
            bcd(hour as u8) | pm,
            bcd(minute as u8),
            bcd(second as u8),
        ];
        self.state.status_reg1 &= !0x80;
    }

    fn reset_state(&mut self) {
        self.state = StateData::default();
        self.state.date_time[1] = 1;
        self.state.date_time[2] = 1;
    }

    fn set_irq(&mut self, irq: u8) {
        let old = self.state.irq_flag;
        self.state.irq_flag |= irq;
        self.state.status_reg1 |= irq;

        if old & 0x30 == 0 && self.state.irq_flag & 0x30 != 0 && self.nds.rcnt & 0xC100 == 0x8100 {
            // CHECKME: is the IRQ status readable in RCNT?
            self.nds.set_irq(1, IRQ_RTC);
        }
    }

    const fn clear_irq(&mut self, irq: u8) {
        self.state.irq_flag &= !irq;
    }

    fn set_irq_if(&mut self, irq: u8, cond: bool) {
        if cond {
            self.set_irq(irq);
        } else {
            self.clear_irq(irq);
        }
    }

    fn alarm_matches(&self, alarm: [u8; 3], date: [u8; 3]) -> bool {
        let now = &self.state.date_time;
        let check = |enabled: bool, val: u8, now: u8| !enabled || val == now;

        check(alarm[0] & 0x80 != 0, alarm[0] & 0x07, now[3])
            && check(alarm[1] & 0x80 != 0, alarm[1] & 0x7F, now[4])
            && check(alarm[2] & 0x80 != 0, alarm[2] & 0x7F, now[5])
            && (self.nds.console_type != 1
                || (check(date[1] & 0x40 != 0, date[0], now[0])
                    && check(date[1] & 0x80 != 0, date[1] & 0x1F, now[1])
                    && check(date[2] & 0x80 != 0, date[2] & 0x3F, now[2])))
    }

    fn process_irq(&mut self, cause: IrqCause) {
        use IrqCause::{MinuteCarry, Periodic, StatusWrite};

        // INT1
        let minute_edge =
            cause == MinuteCarry || (cause == StatusWrite && self.state.irq_flag & 0x01 != 0);
        let second = self.state.date_time[6];
        let sub_second = self.clock_count & 0x7FFF;

        match self.state.status_reg2 & 0x0F {
            // none
            0b0000 => {
                if cause == StatusWrite {
                    self.clear_irq(0x10);
                }
            }
            // selected frequency steady interrupt
            0b0001 | 0b0101 => {
                if (cause == Periodic && self.clock_count & 0x3FF == 0) || cause == StatusWrite {
                    let mask = (0..5_u32)
                        .filter(|bit| self.state.alarm1[2].wrapping_shr(*bit) & 1 != 0)
                        .fold(0, |mask, bit| mask | 0x4000_u32.wrapping_shr(bit));
                    self.set_irq_if(0x10, mask != 0 && self.clock_count & mask != mask);
                }
            }
            // per-minute edge interrupt
            0b0010 | 0b0110 => {
                if minute_edge {
                    self.set_irq(0x10);
                }
            }
            // per-minute steady interrupt 1 (duty 30s)
            0b0011 => {
                if minute_edge {
                    self.set_irq(0x10);
                } else if cause == Periodic && second == 0x30 && sub_second == 0 {
                    self.clear_irq(0x10);
                }
            }
            // per-minute steady interrupt 2 (duty 256 cycles)
            0b0111 => {
                if minute_edge {
                    self.set_irq(0x10);
                } else if cause == Periodic && second == 0x00 && sub_second == 256 {
                    self.clear_irq(0x10);
                }
            }
            // alarm interrupt
            0b0100 => {
                if cause == MinuteCarry {
                    let hit = self.alarm_matches(self.state.alarm1, self.state.alarm_date1);
                    self.set_irq_if(0x10, hit);
                }
            }
            // 32KHz output
            _ => {
                if cause == Periodic {
                    self.set_irq(0x10);
                    self.clear_irq(0x10);
                }
            }
        }

        // INT2
        if self.state.status_reg2 & (1 << 6) != 0 {
            // alarm interrupt
            if cause == MinuteCarry {
                let hit = self.alarm_matches(self.state.alarm2, self.state.alarm_date2);
                self.set_irq_if(0x20, hit);
            }
        } else if cause == StatusWrite {
            self.clear_irq(0x20);
        }
    }

    /// In BCD; 0 for a month that does not exist.
    const fn days_in_month(&self) -> u8 {
        match self.state.date_time[1] {
            0x01 | 0x03 | 0x05 | 0x07 | 0x08 | 0x10 | 0x12 => 0x31,
            0x04 | 0x06 | 0x09 | 0x11 => 0x30,
            // leap year: if year divisible by 4 and not divisible by 100 unless divisible by 400
            // the limited year range (2000-2099) simplifies this
            0x02 if from_bcd(self.state.date_time[0]) & 3 == 0 => 0x29,
            0x02 => 0x28,
            _ => 0,
        }
    }

    const fn count_year(&mut self) {
        self.state.date_time[0] = bcd_increment(self.state.date_time[0]);
    }

    const fn count_month(&mut self) {
        self.state.date_time[1] = bcd_increment(self.state.date_time[1]);
        if self.state.date_time[1] > 0x12 {
            self.state.date_time[1] = 1;
            self.count_year();
        }
    }

    const fn check_end_of_month(&mut self) {
        if self.state.date_time[2] > self.days_in_month() {
            self.state.date_time[2] = 1;
            self.count_month();
        }
    }

    const fn count_day(&mut self) {
        // day-of-week counter
        self.state.date_time[3] = self.state.date_time[3].wrapping_add(1);
        if self.state.date_time[3] >= 7 {
            self.state.date_time[3] = 0;
        }
        // day counter
        self.state.date_time[2] = bcd_increment(self.state.date_time[2]);
        self.check_end_of_month();
    }

    const fn count_hour(&mut self) {
        let mut hour = bcd_increment(self.state.date_time[4] & 0x3F);
        let mut pm = self.state.date_time[4] & PM;

        if self.state.status_reg1 & STATUS1_24H != 0 {
            // 24-hour mode
            if hour >= 0x24 {
                hour = 0;
                self.count_day();
            }
            pm = if hour >= 0x12 { PM } else { 0 };
        } else if hour >= 0x12 {
            // 12-hour mode
            hour = 0;
            if pm != 0 {
                self.count_day();
            }
            pm ^= PM;
        }
        self.state.date_time[4] = hour | pm;
    }

    fn count_minute(&mut self) {
        self.state.minute_count = self.state.minute_count.wrapping_add(1);
        self.state.date_time[5] = bcd_increment(self.state.date_time[5]);
        if self.state.date_time[5] >= 0x60 {
            self.state.date_time[5] = 0;
            self.count_hour();
        }
        self.state.irq_flag |= 0x01; // store minute carry flag
        self.process_irq(IrqCause::MinuteCarry);
    }

    fn count_second(&mut self) {
        self.state.date_time[6] = bcd_increment(self.state.date_time[6]);
        if self.state.date_time[6] >= 0x60 {
            self.state.date_time[6] = 0;
            self.count_minute();
        }
    }

    fn schedule_timer(&mut self, first: bool) {
        if first {
            self.timer_error = 0;
        }
        // the RTC clock runs at 32768Hz
        // cycles = 33513982 / 32768
        let sysclock = self.timer_error.wrapping_add(33_513_982);
        let delay = sysclock >> 15;
        self.timer_error = sysclock & 0x7FFF;

        self.nds.schedule_event(EVENT_RTC, !first, delay, 0, 0);
    }

    pub fn clock_timer(&mut self, _param: u32) {
        self.clock_count = self.clock_count.wrapping_add(1);

        if self.clock_count & 0x7FFF == 0 {
            self.count_second();
        } else if self.clock_count & 0x7FFF == 4 {
            // minute-carry flag lasts 4 cycles
            self.state.irq_flag &= !0x01;
        }
        self.process_irq(IrqCause::Periodic);
        self.schedule_timer(false);
    }

    /// Writes `date_time[index]`, replacing invalid values.
    const fn write_date_time(&mut self, index: u32, val: u8) {
        let dt = &mut self.state.date_time;
        match index {
            0 => dt[0] = bcd_sanitize(val, 0x00, 0x99),
            1 => dt[1] = bcd_sanitize(val & 0x1F, 0x01, 0x12),
            2 => {
                dt[2] = bcd_sanitize(val & 0x3F, 0x01, 0x31);
                self.check_end_of_month();
            }
            3 => dt[3] = bcd_sanitize(val & 0x07, 0x00, 0x06),
            4 => {
                dt[4] = if self.state.status_reg1 & STATUS1_24H != 0 {
                    let hour = bcd_sanitize(val & 0x3F, 0x00, 0x23);
                    hour | if hour >= 0x12 { PM } else { 0 }
                } else {
                    bcd_sanitize(val & 0x3F, 0x00, 0x11) | (val & PM)
                };
            }
            5 => dt[5] = bcd_sanitize(val & 0x7F, 0x00, 0x59),
            6 => dt[6] = bcd_sanitize(val & 0x7F, 0x00, 0x59),
            _ => {}
        }
    }

    fn save_date_time(&mut self) {
        let date_time = self.date_time();
        self.nds.platform.write_date_time(date_time);
    }

    /// Whether the command is for the registers only the DSi has.
    fn is_dsi_command(&self) -> bool {
        self.cur_cmd & 0x0F == 0x0E && self.nds.console_type == 1
    }

    fn cmd_read(&mut self) {
        let is_dsi_command = self.is_dsi_command();
        let state = &mut self.state;
        let out = &mut self.output;

        if self.cur_cmd & 0x0F == 0x06 {
            match self.cur_cmd & 0x70 {
                0x00 => {
                    out[0] = state.status_reg1;
                    state.status_reg1 &= 0x0F; // clear auto-clearing bit4-7
                }
                0x40 => out[0] = state.status_reg2,
                0x20 => out[..7].copy_from_slice(&state.date_time),
                0x60 => out[..3].copy_from_slice(&state.date_time[4..]),
                0x10 if state.status_reg2 & 0x04 != 0 => out[..3].copy_from_slice(&state.alarm1),
                0x10 => out[0] = state.alarm1[2],
                0x50 => out[..3].copy_from_slice(&state.alarm2),
                0x30 => out[0] = state.clock_adjust,
                _ => out[0] = state.free_reg,
            }
        } else if is_dsi_command {
            match self.cur_cmd & 0x70 {
                0x00 => out[..3].copy_from_slice(&state.minute_count.to_be_bytes()[1..]),
                0x40 => out[0] = state.fout1,
                0x20 => out[0] = state.fout2,
                0x10 => out[..3].copy_from_slice(&state.alarm_date1),
                0x50 => out[..3].copy_from_slice(&state.alarm_date2),
                _ => debug!("RTC: unknown read command {:02X}", self.cur_cmd),
            }
        } else {
            debug!("RTC: unknown read command {:02X}", self.cur_cmd);
        }
    }

    fn write_status_reg1(&mut self, val: u8) {
        let old = self.state.status_reg1;
        if val & 1 != 0 {
            self.reset_state();
        }
        self.state.status_reg1 = (self.state.status_reg1 & 0xF0) | (val & 0x0E);

        if (self.state.status_reg1 ^ old) & STATUS1_24H == 0 {
            return;
        }
        // AM/PM changed
        let mut hour = self.state.date_time[4] & 0x3F;
        let mut pm = self.state.date_time[4] & PM;
        if self.state.status_reg1 & STATUS1_24H != 0 {
            // 24-hour mode
            if pm != 0 {
                hour = hour.wrapping_add(0x12);
                if hour & 0x0F >= 0x0A {
                    hour = hour.wrapping_add(0x06);
                }
            }
            hour = bcd_sanitize(hour, 0x00, 0x23);
        } else {
            // 12-hour mode
            if hour >= 0x12 {
                pm = PM;
                hour = hour.wrapping_sub(0x12);
                if hour & 0x0F >= 0x0A {
                    hour = hour.wrapping_sub(0x06);
                }
            } else {
                pm = 0;
            }
            hour = bcd_sanitize(hour, 0x00, 0x11);
        }
        self.state.date_time[4] = hour | pm;
    }

    fn cmd_write(&mut self, val: u8) {
        // Byte 0 is the command, so data bytes count from 1.
        let index = self.input_pos.wrapping_sub(1);
        let first = index == 0;
        let set = |regs: &mut [u8; 3]| {
            if let Some(reg) = regs.get_mut(index as usize) {
                *reg = val;
            }
        };

        if self.cur_cmd & 0x0F == 0x06 {
            match self.cur_cmd & 0x70 {
                0x00 if first => self.write_status_reg1(val),
                0x40 if first => {
                    self.state.status_reg2 = val;
                    self.process_irq(IrqCause::StatusWrite);
                }
                0x20 => {
                    self.write_date_time(index, val);
                    if index == 6 {
                        self.save_date_time();
                    }
                }
                0x60 if index < 3 => {
                    self.write_date_time(index.wrapping_add(4), val);
                    if index == 2 {
                        self.save_date_time();
                    }
                }
                0x10 if self.state.status_reg2 & 0x04 != 0 => set(&mut self.state.alarm1),
                0x10 if first => self.state.alarm1[2] = val,
                0x50 => set(&mut self.state.alarm2),
                0x30 if first => self.state.clock_adjust = val,
                0x70 if first => self.state.free_reg = val,
                _ => {}
            }
        } else if self.is_dsi_command() {
            match self.cur_cmd & 0x70 {
                0x00 => debug!("RTC: trying to write read-only minute counter"),
                0x40 if first => self.state.fout1 = val,
                0x20 if first => self.state.fout2 = val,
                0x40 | 0x20 => {}
                0x10 => set(&mut self.state.alarm_date1),
                0x50 => set(&mut self.state.alarm_date2),
                _ => debug!("RTC: unknown write command {:02X}", self.cur_cmd),
            }
        } else {
            debug!("RTC: unknown write command {:02X}", self.cur_cmd);
        }
    }

    fn byte_in(&mut self, val: u8) {
        if self.input_pos != 0 {
            self.cmd_write(val);
            return;
        }

        // Commands may come either bit order first.
        self.cur_cmd = if val & 0xF0 == 0x60 { val.reverse_bits() } else { val };
        if self.nds.console_type == 1 && self.cur_cmd & 0xF0 == 0x70 && self.cur_cmd & 0xFE != 0x76
        {
            // for DSi: handle extra commands
            self.cur_cmd = self.cur_cmd.reverse_bits();
        }
        if self.cur_cmd & 0x80 != 0 {
            self.cmd_read();
        }
    }

    #[must_use]
    pub const fn read(&self) -> u16 {
        self.io
    }

    /// Bits: 0 = data, 1 = clock, 2 = select, 4 = data direction (1 = write).
    pub fn write(&mut self, val: u16, byte: bool) {
        let val = if byte { val | (self.io & 0xFF00) } else { val };

        if val & 0x0004 != 0 {
            if self.io & 0x0004 == 0 {
                // start transfer
                self.input = 0;
                self.input_bit = 0;
                self.input_pos = 0;
                self.output = [0; 8];
                self.output_bit = 0;
                self.output_pos = 0;
            } else if val & 0x0002 == 0 {
                // clock low
                self.transfer_bit(val);
            }
        }

        if val & 0x0010 != 0 {
            self.io = val;
        } else {
            self.io = (self.io & 0x0001) | (val & 0xFFFE);
        }
    }

    fn transfer_bit(&mut self, val: u16) {
        if val & 0x0010 != 0 {
            // write
            if val & 0x0001 != 0 {
                self.input |= 1_u8.wrapping_shl(self.input_bit);
            }
            self.input_bit = self.input_bit.wrapping_add(1);
            if self.input_bit >= 8 {
                self.input_bit = 0;
                self.byte_in(self.input);
                self.input = 0;
                self.input_pos = self.input_pos.wrapping_add(1);
            }
        } else {
            // read
            let bit = self.output[self.output_pos as usize].wrapping_shr(self.output_bit) & 1;
            self.io = (self.io & 0xFFFE) | u16::from(bit);

            self.output_bit = self.output_bit.wrapping_add(1);
            if self.output_bit >= 8 {
                self.output_bit = 0;
                if self.output_pos < 7 {
                    self.output_pos = self.output_pos.wrapping_add(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    const SECOND: u32 = 32768;

    const fn at(year: i32, month: i32, day: i32, hour: i32, minute: i32, second: i32) -> DateTime {
        DateTime { year, month, day, hour, minute, second }
    }

    fn nds() -> Box<Nds> {
        Nds::new_for_test()
    }

    fn tick(nds: &mut Nds) {
        nds.cancel_event(EVENT_RTC);
        nds.rtc.clock_timer(0);
    }

    /// A transfer as a game does one: select, command, data, deselect.
    fn transfer(rtc: &mut Rtc, cmd: u8, write: &[u8], read: usize) -> Vec<u8> {
        rtc.write(0x0012, false);
        rtc.write(0x0016, false);
        for byte in [&[cmd], write].concat() {
            for bit in 0..8_u32 {
                let data = u16::from(byte.wrapping_shr(bit) & 1);
                rtc.write(0x0014 | data, false);
                rtc.write(0x0016 | data, false);
            }
        }
        let out = (0..read)
            .map(|_| {
                (0..8_u32).fold(0, |byte, bit| {
                    rtc.write(0x0004, false);
                    let data = (rtc.read() & 1) as u8;
                    rtc.write(0x0006, false);
                    byte | data.wrapping_shl(bit)
                })
            })
            .collect();
        rtc.write(0x0012, false);
        out
    }

    #[test]
    fn rolls_over_the_end_of_february() {
        let mut nds = nds();
        nds.rtc.set_date_time(at(2024, 2, 28, 23, 59, 59));
        assert_eq!(nds.rtc.state().date_time[3], 3, "a Wednesday");
        (0..SECOND).for_each(|_| tick(&mut nds));
        assert_eq!(nds.rtc.date_time(), at(2024, 2, 29, 0, 0, 0));

        nds.rtc.set_date_time(at(2023, 2, 28, 23, 59, 59));
        (0..SECOND).for_each(|_| tick(&mut nds));
        assert_eq!(nds.rtc.date_time(), at(2023, 3, 1, 0, 0, 0));
    }

    #[test]
    fn reads_and_writes_over_the_serial_bus() {
        let mut nds = nds();
        let date = [0x25, 0x12, 0x31, 0x03, 0x13, 0x45, 0x09];
        transfer(&mut nds.rtc, 0x26, &date, 0);
        assert_eq!(nds.rtc.date_time(), at(2025, 12, 31, 13, 45, 9));
        let read = transfer(&mut nds.rtc, 0xA6, &[], 7);
        assert_eq!(read, [0x25, 0x12, 0x31, 0x03, 0x53, 0x45, 0x09], "hour carries the PM bit");
        // The same command, most significant bit first.
        assert_eq!(transfer(&mut nds.rtc, 0x65, &[], 7), read);
    }

    #[test]
    fn rejects_invalid_bcd() {
        let mut nds = nds();
        transfer(&mut nds.rtc, 0x26, &[0x1A, 0x13, 0x00, 0x07, 0x24, 0x60, 0x7F], 0);
        assert_eq!(nds.rtc.date_time(), at(2000, 1, 1, 0, 0, 0));
    }

    #[test]
    fn alarm_raises_the_arm7_irq() {
        let mut nds = nds();
        nds.rcnt = 0x8100;
        nds.rtc.set_date_time(at(2025, 1, 1, 7, 29, 59));
        transfer(&mut nds.rtc, 0x46, &[0x04], 0); // INT1 = alarm
        transfer(&mut nds.rtc, 0x16, &[0x00, 0x87, 0xB0], 0); // 07:30, any day
        assert_eq!(nds.if_[1], 0);
        (0..SECOND).for_each(|_| tick(&mut nds));
        assert_eq!(nds.if_[1], 1 << IRQ_RTC);
        assert_eq!(transfer(&mut nds.rtc, 0x86, &[], 1)[0] & 0x10, 0x10);
    }

    #[test]
    fn savestate_round_trip() {
        let mut nds = nds();
        nds.rtc.set_date_time(at(2031, 7, 8, 9, 10, 11));
        let mut file = Savestate::new_saving();
        nds.rtc.do_savestate(&mut file);
        let state = nds.rtc.state();
        nds.rtc.set_date_time(at(2000, 1, 1, 0, 0, 0));
        let mut file = Savestate::new_loading(file.finish().expect("saved"));
        nds.rtc.do_savestate(&mut file);
        assert!(!file.error);
        assert_eq!(nds.rtc.state(), state);
    }

    #[test]
    fn runs_at_32768_hz_on_the_scheduler() {
        let mut nds = nds();
        nds.rtc.set_date_time(at(2025, 1, 1, 0, 0, 0));
        while nds.next_target() <= 33_513_982 {
            let target = nds.next_target();
            nds.run_system(target);
        }
        assert_eq!(nds.rtc.date_time().second, 1);
        assert_eq!(nds.rtc.clock_count, SECOND);
    }
}
