//! `SPI.cpp`: the ARM7's SPI bus with the power management chip, the firmware
//! flash and the touchscreen controller.

use crate::{
    dsi_spi_tsc::DsiTsc,
    logging::{info, warn},
    mic::MicSource,
    nds::{EVENT_SPI_TRANSFER, IRQ_SPI, Nds, NdsPtr},
    platform::StopReason,
    savestate::Savestate,
    spi_firmware::{Firmware, header, read16, user_data},
};

/// `FirmwareMem`
pub struct FirmwareMem {
    nds: NdsPtr,
    hold: bool,
    data_pos: u32,
    data: u8,

    pub firmware: Firmware,

    cur_cmd: u8,
    status_reg: u8,
    addr: u32,
}

impl FirmwareMem {
    const fn new(nds: NdsPtr, firmware: Firmware) -> Self {
        Self {
            nds,
            hold: false,
            data_pos: 0,
            data: 0,
            firmware,
            cur_cmd: 0,
            status_reg: 0,
            addr: 0,
        }
    }

    fn reset(&mut self) {
        // fix touchscreen coords
        for i in 0..2 {
            let calibration: [u8; 12] = [
                0, 0, 0, 0, // ADC1
                0, 0, // pixel1
                0xF0, 0x0F, 0xF0, 0x0B, // ADC2: 255 << 4, 191 << 4
                255, 191, // pixel2
            ];
            let block = self.firmware.user_data_mut(i);
            block[user_data::TOUCH_CALIBRATION..][..12].copy_from_slice(&calibration);
        }
        self.firmware.update_checksums();

        info!("MAC: {:02X?}", self.firmware.mac_address());

        self.hold = false;
        self.cur_cmd = 0;
        self.data = 0;
        self.status_reg = 0x00;
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"SPFW");

        // CHECKME/TODO: trust the firmware to stay the same?????
        // embedding the whole firmware in the savestate would be derpo tho??

        file.bool32(&mut self.hold);
        file.var(&mut self.cur_cmd);
        file.var(&mut self.data_pos);
        file.var(&mut self.data);

        file.var(&mut self.status_reg);
        file.var(&mut self.addr);
    }

    /// Leaves the settings in main RAM, where the firmware would.
    pub fn setup_direct_boot(&self) {
        let mut nds = self.nds;
        let head = self.firmware.header();
        let user_data = self.firmware.effective_user_data();

        let settings = if nds.console_type == 1 {
            // Upstream writes all three halfwords of the MAC address to the same place.
            for i in [0, 2, 4] {
                let half = read16(head, header::MAC_ADDRESS.wrapping_add(i));
                nds.arm9_write(0x02FF_FCF4, half);
            }
            // checkme
            nds.arm9_write(0x02FF_FCFA, read16(head, header::ENABLED_CHANNELS));
            0x02FF_FC80_u32
        } else {
            let offset = u32::from(read16(head, header::USER_SETTINGS_OFFSET));
            nds.arm9_write(0x027F_F864, 0_u32);
            nds.arm9_write(0x027F_F868, offset << 3); // user settings offset

            nds.arm9_write(0x027F_F874, read16(head, header::DATA_GFX_CHECKSUM));
            nds.arm9_write(0x027F_F876, read16(head, header::GUI_WIFI_CODE_CHECKSUM));
            0x027F_FC80
        };
        let words = user_data[..0x70].as_chunks().0;
        for (addr, word) in (settings..).step_by(4).zip(words) {
            nds.arm9_write(addr, u32::from_le_bytes(*word));
        }
    }

    fn write(&mut self, val: u8) {
        if !self.hold {
            self.cur_cmd = val;
            self.hold = true;
            self.data = 0;
            self.data_pos = 1;
            self.addr = 0;

            // handle commands with no parameters
            match self.cur_cmd {
                0x04 => self.status_reg &= !(1 << 1), // write disable
                0x06 => self.status_reg |= 1 << 1,    // write enable
                _ => {}
            }
            return;
        }

        match self.cur_cmd {
            // read, write
            0x03 | 0x0A => {
                // TODO: what happens if you write too many bytes? (max 256, they say)
                if self.data_pos < 4 {
                    // If we're in the middle of writing the address...
                    self.addr = (self.addr << 8) | u32::from(val);
                    self.data = 0;
                } else {
                    let at = self.addr as usize & self.firmware.mask();
                    let byte = &mut self.firmware.bytes_mut()[at];
                    if self.cur_cmd == 0x0A {
                        *byte = val;
                    }
                    self.data = *byte;
                    self.addr = self.addr.wrapping_add(1);
                }
                self.data_pos = self.data_pos.wrapping_add(1);
            }

            0x05 => self.data = self.status_reg, // read status reg

            // read JEDEC ID
            0x9F => {
                self.data = match self.data_pos {
                    1 => 0x20,
                    2 => 0x40,
                    3 => 0x12,
                    _ => 0,
                };
                self.data_pos = self.data_pos.wrapping_add(1);
            }

            _ => {
                warn!("unknown firmware SPI command {:02X}", self.cur_cmd);
                self.data = 0xFF;
            }
        }
    }

    fn release(&mut self) {
        if matches!(self.cur_cmd, 0x02 | 0x0A) {
            // If the SPI firmware chip just finished a write...
            // We only notify the frontend of changes to the Wi-fi/userdata settings region
            // (although it might still decide to flush the whole thing)
            let wifi_offset = self.firmware.access_point_offset();

            // Request that the start of the Wi-fi/userdata settings region
            // through the end of the firmware blob be flushed to disk
            self.nds.platform.write_firmware(&self.firmware, wifi_offset);
        }

        self.hold = false;
        self.data_pos = 0;
        self.cur_cmd = 0;
    }
}

/// `PowerMan`
pub struct PowerMan {
    nds: NdsPtr,
    hold: bool,
    data_pos: u32,
    data: u8,

    index: u8,
    registers: [u8; 8],
    reg_masks: [u8; 8],
}

impl PowerMan {
    const fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            hold: false,
            data_pos: 0,
            data: 0,
            index: 0,
            registers: [0; 8],
            reg_masks: [0; 8],
        }
    }

    const fn reset(&mut self) {
        self.hold = false;
        self.index = 0;
        self.data = 0;

        self.registers = [0, 0, 0, 0, 0x40, 0, 0, 0];
        self.reg_masks = [0x7F, 0x00, 0x01, 0x03, 0x0F, 0, 0, 0];
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"SPPW");

        file.bool32(&mut self.hold);
        file.var(&mut self.data_pos);
        file.var(&mut self.index);
        file.var(&mut self.data);

        file.var(&mut self.registers);
        file.var(&mut self.reg_masks); // is that needed??
    }

    #[must_use]
    pub const fn battery_level_okay(&self) -> bool {
        self.registers[1] == 0
    }

    pub const fn set_battery_level_okay(&mut self, okay: bool) {
        self.registers[1] = !okay as u8;
    }

    fn write(&mut self, val: u8) {
        if !self.hold {
            self.index = val;
            self.hold = true;
            self.data = 0;
            self.data_pos = 1;
            return;
        }

        // `data_pos` stays 1: every further byte goes to the register as well.
        if self.data_pos != 1 {
            self.data = 0;
            return;
        }

        // TODO upstream: DSi-specific registers in DSi mode
        let reg_id = usize::from(self.index & 0x07);
        if self.index & 0x80 != 0 {
            self.data = self.registers[reg_id];
        } else {
            let mask = self.reg_masks[reg_id];
            self.registers[reg_id] = (self.registers[reg_id] & !mask) | (val & mask);

            if reg_id == 0 && val & 0x40 != 0 {
                self.nds.stop(StopReason::PowerOff); // shutdown
            }
        }
    }

    const fn release(&mut self) {
        self.hold = false;
        self.data_pos = 0;
    }
}

/// `TSC`
pub struct Tsc {
    pub(crate) nds: NdsPtr,
    pub(crate) data_pos: u32,
    pub(crate) data: u8,

    control_byte: u8,
    conv_result: u16,
    /// `TouchX`, `TouchY`.
    pub(crate) touch: [u16; 2],

    /// On a DSi, what `DSi_TSC` adds (see `dsi_spi_tsc.rs`).
    pub(crate) dsi: Option<DsiTsc>,
}

impl Tsc {
    /// `TSC`, or on a DSi (`console_type` 1) `DSi_TSC`.
    const fn new(nds: NdsPtr, console_type: u32) -> Self {
        Self {
            nds,
            data_pos: 0,
            data: 0,
            control_byte: 0,
            conv_result: 0,
            touch: [0; 2],
            dsi: if console_type == 1 { Some(DsiTsc::new()) } else { None },
        }
    }

    fn reset(&mut self) {
        self.control_byte = 0;
        self.data = 0;
        self.conv_result = 0;
        self.dsi_reset();
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"SPTS");

        file.var(&mut self.data_pos);
        file.var(&mut self.control_byte);
        file.var(&mut self.data);

        file.var(&mut self.conv_result);

        self.dsi_do_savestate(file);
    }

    /// In pixels; a `y` of 0xFFF means released.
    pub fn set_touch_coords(&mut self, x: u16, y: u16) {
        if self.dsi_mode() {
            return self.dsi_set_touch_coords(x, y);
        }
        // scr.x = (adc.x-adc.x1) * (scr.x2-scr.x1) / (adc.x2-adc.x1) + (scr.x1-1)
        // scr.y = (adc.y-adc.y1) * (scr.y2-scr.y1) / (adc.y2-adc.y1) + (scr.y1-1)
        // adc.x = ((scr.x * ((adc.x2-adc.x1) + (scr.x1-1))) / (scr.x2-scr.x1)) + adc.x1
        // adc.y = ((scr.y * ((adc.y2-adc.y1) + (scr.y1-1))) / (scr.y2-scr.y1)) + adc.y1
        if y == 0xFFF {
            // released
            self.touch = [x, y];
            self.nds.key_input |= 1 << (16 + 6);
            return;
        }
        self.touch = [x << 4, y << 4];
        self.nds.key_input &= !(1 << (16 + 6));
    }

    pub(crate) fn write(&mut self, val: u8) {
        if self.dsi_mode() {
            return self.dsi_write(val);
        }
        self.data = match self.data_pos {
            1 => ((self.conv_result >> 5) & 0x7F) as u8,
            2 => (self.conv_result << 3) as u8,
            _ => 0,
        };

        if val & 0x80 == 0 {
            self.data_pos = self.data_pos.wrapping_add(1);
            return;
        }

        self.control_byte = val;
        self.data_pos = 1;

        self.conv_result = match self.control_byte & 0x70 {
            0x10 => self.touch[1],
            0x50 => self.touch[0],
            0x60 => {
                // if mic input was already started, this will keep it alive
                // after a certain time of no mic sampling, it will be stopped
                self.nds.mic.start(MicSource::Nds);

                // make it unsigned 12-bit
                (self.nds.mic.read_sample().cast_unsigned() ^ 0x8000) >> 4
            }
            _ => 0xFFF,
        };

        if self.control_byte & 0x08 != 0 {
            self.conv_result &= 0x0FF0; // checkme
        }
    }

    pub(crate) fn release(&mut self) {
        if self.dsi_mode() {
            return self.dsi_release();
        }
        self.data_pos = 0;
    }
}

const CNT_BUSY: u16 = 1 << 7;
const CNT_HOLD: u16 = 1 << 11;
const CNT_IRQ: u16 = 1 << 14;
const CNT_ENABLE: u16 = 1 << 15;

/// `SPIHost`
pub struct SpiHost {
    nds: NdsPtr,
    cnt: u16,

    pub power_man: PowerMan,
    pub firmware_mem: FirmwareMem,
    pub tsc: Tsc,
}

impl SpiHost {
    /// Nothing is read through `nds` here; see [`Self::register_events`].
    #[must_use]
    pub const fn new(nds: NdsPtr, firmware: Firmware, console_type: u32) -> Self {
        Self {
            nds,
            cnt: 0,
            power_man: PowerMan::new(nds),
            firmware_mem: FirmwareMem::new(nds, firmware),
            tsc: Tsc::new(nds, console_type),
        }
    }

    pub(crate) fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(EVENT_SPI_TRANSFER, &[|nds, _| nds.spi.transfer_done()]);
    }

    pub fn reset(&mut self) {
        self.cnt = 0;

        self.power_man.reset();
        self.firmware_mem.reset();
        self.tsc.reset();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"SPIG");

        file.var(&mut self.cnt);

        self.power_man.do_savestate(file);
        self.firmware_mem.do_savestate(file);
        self.tsc.do_savestate(file);
    }

    const fn device(&self) -> u16 {
        (self.cnt >> 8) & 0x3
    }

    fn release(&mut self) {
        match self.device() {
            0 => self.power_man.release(),
            1 => self.firmware_mem.release(),
            2 => self.tsc.release(),
            _ => {}
        }
    }

    #[must_use]
    pub const fn read_cnt(&self) -> u16 {
        self.cnt
    }

    pub fn write_cnt(&mut self, val: u16) {
        // turning it off should clear chipselect
        // TODO: confirm on hardware. libnds expects this, though.
        if self.cnt & !val & CNT_ENABLE != 0 {
            self.release();
        }

        // TODO: presumably the transfer speed can be changed during a transfer
        // like with the NDSCart SPI interface
        self.cnt = (self.cnt & CNT_BUSY) | (val & 0xCF03);
        if val & 0x0400 != 0 {
            warn!("!! CRAPOED 16BIT SPI MODE");
        }
        if self.cnt & CNT_BUSY != 0 {
            warn!("!! CHANGING SPICNT DURING TRANSFER: {val:04X}");
        }
    }

    fn transfer_done(&mut self) {
        self.cnt &= !CNT_BUSY;

        if self.cnt & CNT_IRQ != 0 {
            self.nds.set_irq(1, IRQ_SPI);
        }
    }

    #[must_use]
    pub const fn read_data(&self) -> u8 {
        if self.cnt & CNT_ENABLE == 0 || self.cnt & CNT_BUSY != 0 {
            return 0; // checkme
        }
        match self.device() {
            0 => self.power_man.data,
            1 => self.firmware_mem.data,
            2 => self.tsc.data,
            _ => 0,
        }
    }

    pub fn write_data(&mut self, val: u8) {
        if self.cnt & CNT_ENABLE == 0 || self.cnt & CNT_BUSY != 0 {
            return;
        }
        self.cnt |= CNT_BUSY;

        match self.device() {
            0 => self.power_man.write(val),
            1 => self.firmware_mem.write(val),
            2 => self.tsc.write(val),
            _ => warn!("SPI to unknown device {:04X} {val:02X}", self.cnt),
        }
        if self.cnt & CNT_HOLD == 0 {
            self.release(); // release chipselect
        }

        // SPI transfers one bit per cycle -> 8 cycles per byte
        let delay = 64_i32.wrapping_shl(u32::from(self.cnt & 0x3));
        self.nds.schedule_event(EVENT_SPI_TRANSFER, false, delay, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One byte to the selected device, and what it answered.
    fn transfer(nds: &mut Nds, cnt: u16, val: u8) -> u8 {
        nds.arm7_write(0x0400_01C0, cnt);
        nds.arm7_write(0x0400_01C2, val);
        assert_ne!(nds.arm7_read::<u16>(0x0400_01C0) & CNT_BUSY, 0);
        assert_eq!(nds.arm7_read::<u8>(0x0400_01C2), 0);
        nds.spi.transfer_done();
        nds.arm7_read::<u8>(0x0400_01C2)
    }

    #[test]
    fn firmware_reads_and_writes() {
        let mut nds = Nds::new_for_test();
        let (more, last) = (0x8900, 0x8100);
        for byte in [0x03, 0x00, 0x00, 0x08] {
            transfer(&mut nds, more, byte);
        }
        let id = [more, more, more, last].map(|cnt| transfer(&mut nds, cnt, 0));
        assert_eq!(id, *b"MELN");

        for byte in [0x0A, 0x01, 0x00, 0x00] {
            transfer(&mut nds, more, byte);
        }
        assert_eq!(transfer(&mut nds, last, 0x55), 0x55);
        assert_eq!(nds.spi.firmware_mem.firmware.bytes()[0x1_0000], 0x55);

        transfer(&mut nds, last, 0x06);
        transfer(&mut nds, more, 0x05);
        assert_eq!(transfer(&mut nds, last, 0), 0x02);
    }

    #[test]
    fn power_registers_have_masks() {
        let mut nds = Nds::new_for_test();
        transfer(&mut nds, 0x8800, 0x00);
        transfer(&mut nds, 0x8000, 0x8D);
        transfer(&mut nds, 0x8800, 0x80);
        assert_eq!(transfer(&mut nds, 0x8000, 0), 0x0D);

        nds.spi.power_man.set_battery_level_okay(false);
        transfer(&mut nds, 0x8800, 0x81);
        assert_eq!(transfer(&mut nds, 0x8000, 0), 1);

        nds.start();
        transfer(&mut nds, 0x8800, 0x00);
        transfer(&mut nds, 0x8000, 0x40);
        assert!(!nds.is_running());
    }

    #[test]
    fn touchscreen_position() {
        let mut nds = Nds::new_for_test();
        nds.touch_screen(0x8F, 0x35);
        assert_eq!(nds.key_input & (1 << 22), 0);
        let mut channel = |control| {
            transfer(&mut nds, 0x8A00, control);
            let high = u16::from(transfer(&mut nds, 0x8A00, 0));
            let low = u16::from(transfer(&mut nds, 0x8200, 0));
            ((high << 8) | low) >> 3
        };
        assert_eq!([channel(0xD4), channel(0x94)], [0x8F0, 0x350]);
        assert_eq!(channel(0xE4), 0x800); // a silent microphone
        nds.release_screen();
        assert_ne!(nds.key_input & (1 << 22), 0);
    }

    #[test]
    fn direct_boot_settings() {
        let mut nds = Nds::new_for_test();
        nds.spi.firmware_mem.setup_direct_boot();
        assert_eq!(nds.arm9_read::<u32>(0x027F_F868), 0x1_FE00);
        assert_eq!(nds.arm9_read::<u8>(0x027F_FC86), b'm');
        assert_eq!(nds.arm9_read::<u16>(0x027F_FCDE), 0xFF0);
    }
}
