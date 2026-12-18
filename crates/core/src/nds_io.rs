//! The IO registers, the `ARM9IORead8`... family of `NDS.cpp`.
//!
//! ```text
//!   arm9_io_read::<T> ─► io_read8/16/32::<0>   registers both CPUs have
//!   arm7_io_read::<T> ─► io_read8/16/32::<1>     │ otherwise
//!                                                ├─► arm9_io_read8/16/32
//!                                                └─► arm7_io_read8/16/32
//! ```
//!
//! What a register does can depend on the access size, so each one only has
//! the sizes melonDS gives it.

use crate::{
    logging::debug,
    mem::BusWord,
    nds::{IRQ_IPC_RECV, IRQ_IPC_SEND_DONE, IRQ_IPC_SYNC, Nds},
    platform::StopReason,
};

/// no$gba debug register "Emulation ID"
const EMULATION_ID: [u8; 16] = *b"melonDS 1.1\0\0\0\0\0";

pub(crate) const fn low(val: u32) -> u16 {
    val as u16
}

pub(crate) const fn high(val: u32) -> u16 {
    (val >> 16) as u16
}

const fn set_low(reg: u32, val: u16) -> u32 {
    (reg & 0xFFFF_0000) | val as u32
}

const fn set_high(reg: u32, val: u16) -> u32 {
    (reg & 0x0000_FFFF) | ((val as u32) << 16)
}

/// The byte of `val` that is at `addr`.
pub(crate) const fn byte_at(val: u32, addr: u32) -> u8 {
    val.to_le_bytes()[(addr & 0x3) as usize]
}

/// Replaces the byte of `reg` that is at `addr`.
const fn set_byte16(reg: &mut u16, addr: u32, val: u8) {
    let mut bytes = reg.to_le_bytes();
    bytes[(addr & 0x1) as usize] = val;
    *reg = u16::from_le_bytes(bytes);
}

/// Replaces the half of `reg` that is at `addr`.
const fn set_half(reg: u32, addr: u32, val: u16) -> u32 {
    if addr & 0x2 != 0 { set_high(reg, val) } else { set_low(reg, val) }
}

enum DmaReg {
    Source,
    Destination,
    Control,
}

/// The channel within its CPU and the register, for 040000B0 to 040000DF.
const fn dma_reg(addr: u32) -> (usize, DmaReg) {
    let word = (addr & 0xFF).wrapping_sub(0xB0) >> 2;
    let reg = match word.wrapping_rem(3) {
        0 => DmaReg::Source,
        1 => DmaReg::Destination,
        _ => DmaReg::Control,
    };
    (word.wrapping_div(3) as usize, reg)
}

impl Nds {
    // ---- Access sizes ------------------------

    fn io_read<const CPU: usize, T: BusWord>(&mut self, addr: u32) -> T {
        if self.console_type == 1
            && let Some(val) = self.dsi_io_read::<CPU, T>(addr)
        {
            return val;
        }
        T::from_u32(match size_of::<T>() {
            1 => self.io_read8::<CPU>(addr).into(),
            2 => self.io_read16::<CPU>(addr).into(),
            _ => self.io_read32::<CPU>(addr),
        })
    }

    fn io_write<const CPU: usize, T: BusWord>(&mut self, addr: u32, val: T) {
        if self.console_type == 1 && self.dsi_io_write::<CPU, T>(addr, val) {
            return;
        }
        let val = val.into();
        match size_of::<T>() {
            1 => self.io_write8::<CPU>(addr, val as u8),
            2 => self.io_write16::<CPU>(addr, val as u16),
            _ => self.io_write32::<CPU>(addr, val),
        }
    }

    pub(crate) fn arm9_io_read<T: BusWord>(&mut self, addr: u32) -> T {
        self.io_read::<0, T>(addr)
    }

    pub(crate) fn arm9_io_write<T: BusWord>(&mut self, addr: u32, val: T) {
        self.io_write::<0, T>(addr, val);
    }

    pub(crate) fn arm7_io_read<T: BusWord>(&mut self, addr: u32) -> T {
        self.io_read::<1, T>(addr)
    }

    pub(crate) fn arm7_io_write<T: BusWord>(&mut self, addr: u32, val: T) {
        self.io_write::<1, T>(addr, val);
    }

    // ---- Registers both CPUs have ------------

    /// The channel and timer `i` of a CPU, among those of both.
    const fn of_cpu<const CPU: usize>(i: usize) -> usize {
        (CPU << 2) | i
    }

    const fn timer_index<const CPU: usize>(addr: u32) -> usize {
        Self::of_cpu::<CPU>(((addr >> 2) & 0x3) as usize)
    }

    /// The keypad registers count as polling the input, for the ARM9.
    const fn read_key_input<const CPU: usize>(&mut self) -> u32 {
        if CPU == 0 {
            self.lag_frame_flag = false;
        }
        self.key_input
    }

    const fn ipc_fifo_status<const CPU: usize>(&self) -> u16 {
        let mut val = self.ipc_fifo_cnt[CPU];
        let (send, recv) = (&self.ipc_fifo[CPU], &self.ipc_fifo[CPU ^ 1]);
        if send.is_empty() {
            val |= 0x0001;
        } else if send.is_full() {
            val |= 0x0002;
        }
        if recv.is_empty() {
            val |= 0x0100;
        } else if recv.is_full() {
            val |= 0x0200;
        }
        val
    }

    fn write_ipc_fifo_cnt<const CPU: usize>(&mut self, val: u16) {
        let old = self.ipc_fifo_cnt[CPU];
        if val & 0x0008 != 0 {
            self.ipc_fifo[CPU].clear();
        }
        if val & 0x0004 != 0 && old & 0x0004 == 0 && self.ipc_fifo[CPU].is_empty() {
            self.set_irq(CPU as u32, IRQ_IPC_SEND_DONE);
        }
        if val & 0x0400 != 0 && old & 0x0400 == 0 && !self.ipc_fifo[CPU ^ 1].is_empty() {
            self.set_irq(CPU as u32, IRQ_IPC_RECV);
        }
        let error = if val & 0x4000 != 0 { 0 } else { old & 0x4000 };
        self.ipc_fifo_cnt[CPU] = (val & 0x8404) | error;
    }

    fn write_ipc_sync<const CPU: usize>(&mut self, val: u16) {
        let other = CPU ^ 1;
        self.ipc_sync[other] = (self.ipc_sync[other] & 0xFFF0) | ((val & 0x0F00) >> 8);
        self.ipc_sync[CPU] = (self.ipc_sync[CPU] & 0xB0FF) | (val & 0x4F00);
        if val & 0x2000 != 0 && self.ipc_sync[other] & 0x4000 != 0 {
            self.set_irq(other as u32, IRQ_IPC_SYNC);
        }
    }

    fn ipc_fifo_send<const CPU: usize>(&mut self, val: u32) {
        if self.ipc_fifo_cnt[CPU] & 0x8000 == 0 {
            return;
        }
        let fifo = &mut self.ipc_fifo[CPU];
        if fifo.is_full() {
            self.ipc_fifo_cnt[CPU] |= 0x4000;
            return;
        }
        let was_empty = fifo.is_empty();
        fifo.write(val);
        if self.ipc_fifo_cnt[CPU ^ 1] & 0x0400 != 0 && was_empty {
            self.set_irq((CPU ^ 1) as u32, IRQ_IPC_RECV);
        }
    }

    fn ipc_fifo_receive<const CPU: usize>(&mut self) -> u32 {
        let fifo = &mut self.ipc_fifo[CPU ^ 1];
        if self.ipc_fifo_cnt[CPU] & 0x8000 == 0 {
            return fifo.peek(0);
        }
        if fifo.is_empty() {
            self.ipc_fifo_cnt[CPU] |= 0x4000;
            return fifo.peek(0);
        }

        let ret = fifo.read();
        if fifo.is_empty() && self.ipc_fifo_cnt[CPU ^ 1] & 0x0004 != 0 {
            self.set_irq((CPU ^ 1) as u32, IRQ_IPC_SEND_DONE);
        }
        ret
    }

    fn write_ime<const CPU: usize>(&mut self, val: u32) {
        self.ime[CPU] = val & 0x1;
        self.update_irq(CPU as u32);
    }

    fn write_ie<const CPU: usize>(&mut self, val: u32) {
        self.ie[CPU] = val;
        self.update_irq(CPU as u32);
    }

    /// Acknowledges interrupts.
    fn write_if<const CPU: usize>(&mut self, val: u32) {
        self.if_[CPU] &= !val;
        if CPU == 0 {
            self.gpu.gpu3d.check_fifo_irq();
        }
        self.update_irq(CPU as u32);
    }

    /// Sets bytes of the cartridge command, from 040001A8 to 040001AF.
    fn write_rom_command<const CPU: usize>(&mut self, addr: u32, bytes: &[u8]) {
        for (index, byte) in ((addr & 0x7) as usize..).zip(bytes) {
            self.cart_slot(0).write_rom_command(CPU, index, *byte);
        }
    }

    fn io_read8<const CPU: usize>(&mut self, addr: u32) -> u8 {
        match addr {
            0x0400_0004 | 0x0400_0005 => byte_at(self.gpu.disp_stat[CPU].into(), addr),
            0x0400_0006 | 0x0400_0007 => byte_at(u32::from(self.gpu.vcount) << 16, addr),

            0x0400_0130 | 0x0400_0131 => byte_at(self.read_key_input::<CPU>(), addr),
            0x0400_0132 | 0x0400_0133 => byte_at(u32::from(self.key_cnt[CPU]) << 16, addr),

            0x0400_0180 | 0x0400_0181 => byte_at(self.ipc_sync[CPU].into(), addr),

            0x0400_01A0 | 0x0400_01A1 => byte_at(self.cart_slot(0).read_spi_cnt(CPU).into(), addr),
            0x0400_01A2 => self.cart_slot(0).read_spi_data(CPU),
            0x0400_01A4..=0x0400_01A7 => byte_at(self.cart_slot(0).read_rom_cnt(CPU), addr),

            0x0400_0208 => self.ime[CPU] as u8,

            _ if CPU == 0 => self.arm9_io_read8(addr),
            _ => self.arm7_io_read8(addr),
        }
    }

    fn io_read16<const CPU: usize>(&mut self, addr: u32) -> u16 {
        match addr {
            0x0400_0004 => self.gpu.disp_stat[CPU],
            0x0400_0006 => self.gpu.vcount,

            0x0400_00B8 | 0x0400_00C4 | 0x0400_00D0 | 0x0400_00DC => {
                low(self.dmas[Self::of_cpu::<CPU>(dma_reg(addr).0)].cnt)
            }
            0x0400_00BA | 0x0400_00C6 | 0x0400_00D2 | 0x0400_00DE => {
                high(self.dmas[Self::of_cpu::<CPU>(dma_reg(addr).0)].cnt)
            }

            0x0400_0100 | 0x0400_0104 | 0x0400_0108 | 0x0400_010C => {
                self.timer_get_counter(Self::timer_index::<CPU>(addr))
            }
            0x0400_0102 | 0x0400_0106 | 0x0400_010A | 0x0400_010E => {
                self.timers[Self::timer_index::<CPU>(addr)].cnt
            }

            0x0400_0130 => low(self.read_key_input::<CPU>()),
            0x0400_0132 => self.key_cnt[CPU],

            0x0400_0180 => self.ipc_sync[CPU],
            0x0400_0184 => self.ipc_fifo_status::<CPU>(),

            0x0400_01A0 => self.cart_slot(0).read_spi_cnt(CPU),
            0x0400_01A2 => self.cart_slot(0).read_spi_data(CPU).into(),
            0x0400_01A4 => low(self.cart_slot(0).read_rom_cnt(CPU)),
            0x0400_01A6 => high(self.cart_slot(0).read_rom_cnt(CPU)),

            0x0400_0204 => self.ex_mem_cnt[CPU],
            0x0400_0208 => low(self.ime[CPU]),
            0x0400_0210 => low(self.ie[CPU]),
            0x0400_0212 => high(self.ie[CPU]),

            _ if CPU == 0 => self.arm9_io_read16(addr),
            _ => self.arm7_io_read16(addr),
        }
    }

    fn io_read32<const CPU: usize>(&mut self, addr: u32) -> u32 {
        match addr {
            0x0400_0004 => set_high(self.gpu.disp_stat[CPU].into(), self.gpu.vcount),

            0x0400_00B0..=0x0400_00DC => {
                let (channel, reg) = dma_reg(addr);
                let dma = &self.dmas[Self::of_cpu::<CPU>(channel)];
                match reg {
                    DmaReg::Source => dma.src_addr,
                    DmaReg::Destination => dma.dst_addr,
                    DmaReg::Control => dma.cnt,
                }
            }

            0x0400_0100..=0x0400_010C => {
                let timer = Self::timer_index::<CPU>(addr);
                set_high(self.timer_get_counter(timer).into(), self.timers[timer].cnt)
            }

            0x0400_0130 => set_high(self.read_key_input::<CPU>(), self.key_cnt[CPU]),

            0x0400_0180 => self.ipc_sync[CPU].into(),
            0x0400_0184 => self.ipc_fifo_status::<CPU>().into(),

            0x0400_01A0 => set_high(
                self.cart_slot(0).read_spi_cnt(CPU).into(),
                self.cart_slot(0).read_spi_data(CPU).into(),
            ),
            0x0400_01A4 => self.cart_slot(0).read_rom_cnt(CPU),

            0x0400_0208 => self.ime[CPU],
            0x0400_0210 => self.ie[CPU],
            0x0400_0214 => self.if_[CPU],

            0x0410_0000 => self.ipc_fifo_receive::<CPU>(),
            0x0410_0010 => self.cart_slot(0).read_rom_data(CPU),

            _ if CPU == 0 => self.arm9_io_read32(addr),
            _ => self.arm7_io_read32(addr),
        }
    }

    fn io_write8<const CPU: usize>(&mut self, addr: u32, val: u8) {
        let wide = u16::from(val);
        match addr {
            0x0400_0004 => self.gpu.set_disp_stat(CPU as u32, wide, 0x00FF),
            0x0400_0005 => self.gpu.set_disp_stat(CPU as u32, wide << 8, 0xFF00),
            0x0400_0006 => self.gpu.set_vcount(wide, 0x00FF),
            0x0400_0007 => self.gpu.set_vcount(wide << 8, 0xFF00),

            0x0400_0132 | 0x0400_0133 => set_byte16(&mut self.key_cnt[CPU], addr, val),

            0x0400_0181 => self.write_ipc_sync::<CPU>(wide << 8),
            0x0400_0188 => self.ipc_fifo_send::<CPU>(u32::from_le_bytes([val; 4])),

            0x0400_01A0 => self.cart_slot(0).write_spi_cnt(CPU, wide, 0x00FF),
            0x0400_01A1 => self.cart_slot(0).write_spi_cnt(CPU, wide << 8, 0xFF00),
            0x0400_01A2 => self.cart_slot(0).write_spi_data(CPU, val),
            0x0400_01A4..=0x0400_01A7 => {
                let shift = (addr & 0x3) << 3;
                let mask = 0xFF_u32.wrapping_shl(shift);
                self.cart_slot(0).write_rom_cnt(CPU, u32::from(val).wrapping_shl(shift), mask);
            }
            0x0400_01A8..=0x0400_01AF => self.write_rom_command::<CPU>(addr, &[val]),

            0x0400_0208 => self.write_ime::<CPU>(val.into()),

            _ if CPU == 0 => self.arm9_io_write8(addr, val),
            _ => self.arm7_io_write8(addr, val),
        }
    }

    fn io_write16<const CPU: usize>(&mut self, addr: u32, val: u16) {
        match addr {
            0x0400_0004 => self.gpu.set_disp_stat(CPU as u32, val, 0xFFFF),
            0x0400_0006 => self.gpu.set_vcount(val, 0xFFFF),

            0x0400_00B8 | 0x0400_00C4 | 0x0400_00D0 | 0x0400_00DC => {
                let dma = &mut self.dmas[Self::of_cpu::<CPU>(dma_reg(addr).0)];
                dma.write_cnt(set_low(dma.cnt, val));
            }
            0x0400_00BA | 0x0400_00C6 | 0x0400_00D2 | 0x0400_00DE => {
                let dma = &mut self.dmas[Self::of_cpu::<CPU>(dma_reg(addr).0)];
                dma.write_cnt(set_high(dma.cnt, val));
            }

            0x0400_0100 | 0x0400_0104 | 0x0400_0108 | 0x0400_010C => {
                self.timers[Self::timer_index::<CPU>(addr)].reload = val;
            }
            0x0400_0102 | 0x0400_0106 | 0x0400_010A | 0x0400_010E => {
                self.timer_start(Self::timer_index::<CPU>(addr), val);
            }

            0x0400_0132 => self.key_cnt[CPU] = val,

            0x0400_0180 => self.write_ipc_sync::<CPU>(val),
            0x0400_0184 => self.write_ipc_fifo_cnt::<CPU>(val),
            0x0400_0188 => self.ipc_fifo_send::<CPU>(set_high(val.into(), val)),

            0x0400_01A0 => self.cart_slot(0).write_spi_cnt(CPU, val, 0xFFFF),
            0x0400_01A2 => self.cart_slot(0).write_spi_data(CPU, val as u8),
            0x0400_01A4 => self.cart_slot(0).write_rom_cnt(CPU, val.into(), 0x0000_FFFF),
            0x0400_01A6 => {
                self.cart_slot(0).write_rom_cnt(CPU, u32::from(val) << 16, 0xFFFF_0000);
            }
            0x0400_01A8..=0x0400_01AE => {
                self.write_rom_command::<CPU>(addr, &val.to_le_bytes());
            }
            0x0400_01B8 => {
                self.cart_slot(0).write_key2_seed0(CPU, u64::from(val) << 32, 0x7F << 32);
            }
            0x0400_01BA => {
                self.cart_slot(0).write_key2_seed1(CPU, u64::from(val) << 32, 0x7F << 32);
            }

            0x0400_0204 => self.set_ex_mem_cnt(CPU as u32, val, 0xFFFF),

            0x0400_0208 => self.write_ime::<CPU>(val.into()),
            0x0400_0210 | 0x0400_0212 => self.write_ie::<CPU>(set_half(self.ie[CPU], addr, val)),

            _ if CPU == 0 => self.arm9_io_write16(addr, val),
            _ => self.arm7_io_write16(addr, val),
        }
    }

    fn io_write32<const CPU: usize>(&mut self, addr: u32, val: u32) {
        match addr {
            0x0400_0004 => {
                self.gpu.set_disp_stat(CPU as u32, low(val), 0xFFFF);
                self.gpu.set_vcount(high(val), 0xFFFF);
            }

            0x0400_00B0..=0x0400_00DC => {
                let (channel, reg) = dma_reg(addr);
                let dma = &mut self.dmas[Self::of_cpu::<CPU>(channel)];
                match reg {
                    DmaReg::Source => dma.src_addr = val,
                    DmaReg::Destination => dma.dst_addr = val,
                    DmaReg::Control => dma.write_cnt(val),
                }
            }

            0x0400_0100..=0x0400_010C => {
                let timer = Self::timer_index::<CPU>(addr);
                self.timers[timer].reload = low(val);
                self.timer_start(timer, high(val));
            }

            0x0400_0130 => self.key_cnt[CPU] = high(val),

            0x0400_0180 => self.write_ipc_sync::<CPU>(low(val)),
            0x0400_0184 => self.write_ipc_fifo_cnt::<CPU>(low(val)),
            0x0400_0188 => self.ipc_fifo_send::<CPU>(val),

            0x0400_01A0 => {
                self.cart_slot(0).write_spi_cnt(CPU, low(val), 0xFFFF);
                self.cart_slot(0).write_spi_data(CPU, high(val) as u8);
            }
            0x0400_01A4 => self.cart_slot(0).write_rom_cnt(CPU, val, 0xFFFF_FFFF),
            0x0400_01A8 | 0x0400_01AC => {
                self.write_rom_command::<CPU>(addr, &val.to_le_bytes());
            }
            0x0400_01B0 => self.cart_slot(0).write_key2_seed0(CPU, val.into(), 0xFFFF_FFFF),
            0x0400_01B4 => self.cart_slot(0).write_key2_seed1(CPU, val.into(), 0xFFFF_FFFF),

            0x0400_0208 => self.write_ime::<CPU>(val),
            0x0400_0210 => self.write_ie::<CPU>(val),
            0x0400_0214 => self.write_if::<CPU>(val),

            0x0410_0010 => self.cart_slot(0).write_rom_data(CPU, val, 0xFFFF_FFFF),

            _ if CPU == 0 => self.arm9_io_write32(addr, val),
            _ => self.arm7_io_write32(addr, val),
        }
    }

    // ---- ARM9 --------------------------------

    /// The word at `addr`, from 04000280 to 040002BF.
    fn maths_register(&self, addr: u32) -> u32 {
        let half = |val: u64| if addr & 0x4 != 0 { val >> 32 } else { val } as u32;
        match addr & 0xFC {
            0x80 => self.div_cnt as u32,
            0x90 | 0x94 => half(self.div_numerator),
            0x98 | 0x9C => half(self.div_denominator),
            0xA0 | 0xA4 => half(self.div_quotient),
            0xA8 | 0xAC => half(self.div_remainder),
            0xB0 => self.sqrt_cnt as u32,
            0xB4 => self.sqrt_res,
            0xB8 | 0xBC => half(self.sqrt_val),
            _ => 0,
        }
    }

    /// The operands; they start the unit they are for.
    fn write_maths_operand(&mut self, addr: u32, val: u32) {
        let operand = match addr & 0x38 {
            0x10 => &mut self.div_numerator,
            0x18 => &mut self.div_denominator,
            _ => &mut self.sqrt_val,
        };
        *operand = if addr & 0x4 != 0 {
            (*operand & 0xFFFF_FFFF) | (u64::from(val) << 32)
        } else {
            (*operand & 0xFFFF_FFFF_0000_0000) | u64::from(val)
        };
        if addr & 0x20 != 0 {
            self.start_sqrt();
        } else {
            self.start_div();
        }
    }

    /// VRAMCNT and WRAMCNT, from 04000240 to 04000249.
    const fn read_mem_cnt(&self, addr: u32) -> u8 {
        match addr & 0xF {
            bank @ 0..=6 => self.gpu.vram_cnt[bank as usize],
            7 => self.wram_cnt,
            8 => self.gpu.vram_cnt[7],
            9 => self.gpu.vram_cnt[8],
            _ => 0,
        }
    }

    fn write_mem_cnt(&mut self, addr: u32, val: u8) {
        match addr & 0xF {
            bank @ 0..=6 => self.gpu.map_vram(bank as usize, val),
            7 => self.map_shared_wram(val),
            8 => self.gpu.map_vram(7, val),
            9 => self.gpu.map_vram(8, val),
            _ => {}
        }
    }

    const fn write_post_flag9(&mut self, val: u8) {
        self.post_flag9 = (val & 0x03) | (self.post_flag9 & 0x01);
    }

    fn write_power_control9(&mut self, val: u16) {
        self.power_control9 = val & 0x820F;
        self.gpu.set_power_cnt(self.power_control9);
    }

    fn arm9_io_read8(&mut self, addr: u32) -> u8 {
        match addr {
            0x0400_0064..=0x0400_0067 | 0x0400_006C | 0x0400_006D | 0x0400_106C | 0x0400_106D => {
                self.gpu.read8(addr)
            }

            0x0400_0240..=0x0400_0249 => self.read_mem_cnt(addr),

            0x0400_0280..=0x0400_02BF => byte_at(self.maths_register(addr), addr),

            0x0400_0300 => self.post_flag9,

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].read8(addr),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].read8(addr),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.read8(addr),

            // FIX: GBATek says this should be padded with spaces
            0x04FF_FA00..0x04FF_FA10 => EMULATION_ID[(addr & 0xF) as usize],

            _ => {
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM9 IO read8 {addr:08X} {:08X}", self.arm9.r[15]);
                }
                0
            }
        }
    }

    fn arm9_io_read16(&mut self, addr: u32) -> u16 {
        match addr {
            0x0400_0060 => self.gpu.gpu3d.read16(addr),
            0x0400_0064 | 0x0400_0066 | 0x0400_006C | 0x0400_106C => self.gpu.read16(addr),

            0x0400_00E0..=0x0400_00EE => {
                let fill = self.dma9_fill[((addr & 0xC) >> 2) as usize];
                if addr & 0x2 != 0 { high(fill) } else { low(fill) }
            }

            0x0400_0214 => low(self.if_[0]),
            0x0400_0216 => high(self.if_[0]),

            0x0400_0240..=0x0400_0248 => {
                u16::from_le_bytes([self.read_mem_cnt(addr), self.read_mem_cnt(addr | 1)])
            }

            0x0400_0280..=0x0400_02BE => {
                let val = self.maths_register(addr);
                if addr & 0x2 != 0 { high(val) } else { low(val) }
            }

            0x0400_0300 => self.post_flag9.into(),
            0x0400_0304 => self.power_control9,

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].read16(addr),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].read16(addr),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.read16(addr),

            _ => {
                // shut up logging for DSi registers
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM9 IO read16 {addr:08X} {:08X}", self.arm9.r[15]);
                }
                0
            }
        }
    }

    fn arm9_io_read32(&mut self, addr: u32) -> u32 {
        match addr {
            0x0400_0060 => self.gpu.gpu3d.read32(addr),
            0x0400_0064 | 0x0400_006C | 0x0400_106C => self.gpu.read32(addr),

            0x0400_00E0..=0x0400_00EC => self.dma9_fill[((addr & 0xC) >> 2) as usize],

            0x0400_00F4 => 0, // ???? Golden Sun Dark Dawn keeps reading this

            0x0400_0240..=0x0400_0248 => {
                let byte = |i: u32| self.read_mem_cnt(addr | i);
                u32::from_le_bytes([byte(0), byte(1), byte(2), byte(3)])
            }

            0x0400_0280..=0x0400_02BC => self.maths_register(addr),

            0x0400_0300 => self.post_flag9.into(),
            0x0400_0304 => self.power_control9.into(),

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].read32(addr),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].read32(addr),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.read32(addr),

            // no$gba debug register "Clock Cycles"
            // Since it's a 64 bit reg. the CPU will access it in two parts:
            0x04FF_FA20 => self.sys_clock_cycles(0) as u32,
            0x04FF_FA24 => (self.sys_clock_cycles(0) >> 32) as u32,

            _ => {
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM9 IO read32 {addr:08X} {:08X}", self.arm9.r[15]);
                }
                0
            }
        }
    }

    fn arm9_io_write8(&mut self, addr: u32, val: u8) {
        match addr {
            0x0400_0060 | 0x0400_0061 => self.gpu.gpu3d.write8(addr, val),
            0x0400_0064..=0x0400_006D | 0x0400_106C | 0x0400_106D => self.gpu.write8(addr, val),

            0x0400_0240..=0x0400_0249 => self.write_mem_cnt(addr, val),

            0x0400_0300 => self.write_post_flag9(val),

            // no$gba debug register "Char Out"
            0x04FF_FA1C => debug!("{}", char::from(val)),

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].write8(addr, val),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].write8(addr, val),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.write8(addr, val),

            _ => debug!("unknown ARM9 IO write8 {addr:08X} {val:02X} {:08X}", self.arm9.r[15]),
        }
    }

    fn arm9_io_write16(&mut self, addr: u32, val: u16) {
        match addr {
            0x0400_0060 => self.gpu.gpu3d.write16(addr, val),
            0x0400_0064..=0x0400_006C | 0x0400_106C => self.gpu.write16(addr, val),

            0x0400_00E0..=0x0400_00EE => {
                let fill = &mut self.dma9_fill[((addr & 0xC) >> 2) as usize];
                *fill = set_half(*fill, addr, val);
            }

            // TODO: what happens when writing to IF this way??
            0x0400_0214 | 0x0400_0216 => self.write_if::<0>(set_half(0, addr, val)),

            0x0400_0240..=0x0400_0248 => {
                for (addr, val) in (addr..).zip(val.to_le_bytes()) {
                    self.write_mem_cnt(addr, val);
                }
            }

            0x0400_0280 => {
                self.div_cnt = val;
                self.start_div();
            }
            0x0400_02B0 => {
                self.sqrt_cnt = val;
                self.start_sqrt();
            }

            0x0400_0300 => self.write_post_flag9(val as u8),
            0x0400_0304 => self.write_power_control9(val),

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].write16(addr, val),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].write16(addr, val),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.write16(addr, val),

            _ => debug!("unknown ARM9 IO write16 {addr:08X} {val:04X} {:08X}", self.arm9.r[15]),
        }
    }

    fn arm9_io_write32(&mut self, addr: u32, val: u32) {
        match addr {
            0x0400_0060 => self.gpu.gpu3d.write32(addr, val),
            0x0400_0064 | 0x0400_0068 | 0x0400_006C | 0x0400_106C => self.gpu.write32(addr, val),

            0x0400_00E0..=0x0400_00EC => self.dma9_fill[((addr & 0xC) >> 2) as usize] = val,

            0x0400_0240..=0x0400_0248 => {
                for (addr, val) in (addr..).zip(val.to_le_bytes()) {
                    self.write_mem_cnt(addr, val);
                }
            }

            0x0400_0280 | 0x0400_02B0 => self.arm9_io_write16(addr, low(val)),
            0x0400_0290..=0x0400_029C | 0x0400_02B8 | 0x0400_02BC => {
                self.write_maths_operand(addr, val);
            }

            0x0400_0304 => self.write_power_control9(low(val)),

            // no$gba debug register "String Out (raw)"
            0x04FF_FA10 => {
                let mut output = Vec::new();
                for addr in (val..=u32::MAX).take(1023) {
                    match self.arm9_read::<u8>(addr) {
                        0 => break,
                        ch => output.push(ch),
                    }
                }
                debug!("{}", String::from_utf8_lossy(&output));
            }

            // no$gba debug registers "String Out (with parameters)" and
            // "String Out (with parameters, plus linefeed)"
            0x04FF_FA14 | 0x04FF_FA18 => self.nocash_print(0, val, addr == 0x04FF_FA18),

            // no$gba debug register "Char Out"
            0x04FF_FA1C => debug!("{}", char::from(val as u8)),

            0x0400_0000..0x0400_0060 => self.gpu.gpu2d[0].write32(addr, val),
            0x0400_1000..0x0400_1060 => self.gpu.gpu2d[1].write32(addr, val),
            0x0400_0320..0x0400_06A4 => self.gpu.gpu3d.write32(addr, val),

            _ => debug!("unknown ARM9 IO write32 {addr:08X} {val:08X} {:08X}", self.arm9.r[15]),
        }
    }

    // ---- ARM7 --------------------------------

    const fn write_post_flag7(&mut self, val: u8) {
        if self.arm7.arm.r[15] < 0x4000 && self.post_flag7 & 0x01 == 0 {
            self.post_flag7 = val & 0x01;
        }
    }

    fn write_power_control7(&mut self, val: u16) {
        let change = self.power_control7 ^ val;
        self.power_control7 = val & 0x0003;
        self.spu.set_power_cnt(val & 0x0001 != 0);
        self.wifi.set_power_cnt(val & 0x0002 != 0);
        if change & 0x0002 != 0 {
            self.update_wifi_timings();
        }
    }

    /// Only the first write counts.
    const fn write_arm7_bios_prot(&mut self, val: u16) {
        if self.arm7_bios_prot == 0 {
            self.arm7_bios_prot = val & 0xFFFE;
        }
    }

    fn arm7_io_read8(&mut self, addr: u32) -> u8 {
        match addr {
            0x0400_0134 | 0x0400_0135 => byte_at(self.rcnt.into(), addr),
            0x0400_0136 | 0x0400_0137 => byte_at(self.key_input, addr),

            0x0400_0138 => self.rtc.read() as u8,

            0x0400_01C2 => self.spi.read_data(),

            0x0400_0240 => self.gpu.vram_stat,
            0x0400_0241 => self.wram_cnt,

            0x0400_0300 => self.post_flag7,
            0x0400_0304 => self.power_control7 as u8,

            0x0400_0400..0x0400_0520 => self.spu.read8(addr),

            _ => {
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM7 IO read8 {addr:08X} {:08X}", self.arm7.r[15]);
                }
                0
            }
        }
    }

    fn arm7_io_read16(&mut self, addr: u32) -> u16 {
        match addr {
            0x0400_0134 => self.rcnt,
            0x0400_0136 => high(self.key_input),

            0x0400_0138 => self.rtc.read(),

            0x0400_01C0 => self.spi.read_cnt(),
            0x0400_01C2 => self.spi.read_data().into(),

            0x0400_0206 => {
                if self.power_control7 & (1 << 1) == 0 {
                    0
                } else {
                    self.wifi_wait_cnt
                }
            }

            0x0400_0300 => self.post_flag7.into(),
            0x0400_0304 => self.power_control7,
            0x0400_0308 => self.arm7_bios_prot,

            0x0400_0400..0x0400_0520 => self.spu.read16(addr),

            _ => {
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM7 IO read16 {addr:08X} {:08X}", self.arm7.r[15]);
                }
                0
            }
        }
    }

    fn arm7_io_read32(&mut self, addr: u32) -> u32 {
        match addr {
            0x0400_0134 => set_low(self.key_input, self.rcnt),
            0x0400_0138 => self.rtc.read().into(),

            0x0400_01C0 => u32::from(self.spi.read_cnt()) | (u32::from(self.spi.read_data()) << 16),

            0x0400_0304 => self.power_control7.into(),
            0x0400_0308 => self.arm7_bios_prot.into(),

            0x0400_0400..0x0400_0520 => self.spu.read32(addr),

            _ => {
                if addr & 0xFFFF_F000 != 0x0400_4000 {
                    debug!("unknown ARM7 IO read32 {addr:08X} {:08X}", self.arm7.r[15]);
                }
                0
            }
        }
    }

    fn arm7_io_write8(&mut self, addr: u32, val: u8) {
        match addr {
            0x0400_0134 | 0x0400_0135 => set_byte16(&mut self.rcnt, addr, val),

            0x0400_0138 => self.rtc.write(val.into(), true),

            0x0400_01C2 => self.spi.write_data(val),

            0x0400_0300 => self.write_post_flag7(val),

            0x0400_0301 => match val & 0xC0 {
                0x40 => self.stop(StopReason::GbaModeNotSupported),
                0x80 => self.arm7.halt(1),
                0xC0 => self.enter_sleep_mode(),
                _ => {}
            },

            0x0400_0400..0x0400_0520 => self.spu.write8(addr, val),

            _ => debug!("unknown ARM7 IO write8 {addr:08X} {val:02X} {:08X}", self.arm7.r[15]),
        }
    }

    fn arm7_io_write16(&mut self, addr: u32, val: u16) {
        match addr {
            0x0400_0134 => self.rcnt = val,

            0x0400_0138 => self.rtc.write(val, false),

            0x0400_01C0 => self.spi.write_cnt(val),
            0x0400_01C2 => self.spi.write_data(val as u8),

            0x0400_0206 => {
                if self.power_control7 & (1 << 1) != 0 {
                    self.set_wifi_wait_cnt(val);
                }
            }

            0x0400_0300 => self.write_post_flag7(val as u8),
            0x0400_0304 => self.write_power_control7(val),
            0x0400_0308 => self.write_arm7_bios_prot(val),

            0x0400_0400..0x0400_0520 => self.spu.write16(addr, val),

            _ => debug!("unknown ARM7 IO write16 {addr:08X} {val:04X} {:08X}", self.arm7.r[15]),
        }
    }

    fn arm7_io_write32(&mut self, addr: u32, val: u32) {
        match addr {
            0x0400_0134 => self.rcnt = low(val),
            0x0400_0138 => self.rtc.write(low(val), false),

            0x0400_01C0 => {
                self.spi.write_cnt(low(val));
                self.spi.write_data((val >> 16) as u8);
            }

            0x0400_0304 => self.write_power_control7(low(val)),
            0x0400_0308 => self.write_arm7_bios_prot(low(val)),

            0x0400_0400..0x0400_0520 => self.spu.write32(addr, val),

            _ => debug!("unknown ARM7 IO write32 {addr:08X} {val:08X} {:08X}", self.arm7.r[15]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dma_registers_are_per_cpu() {
        let mut nds = Nds::new_for_test();
        for (cpu, base) in [(0, 0), (1, 4)] {
            let write = if cpu == 0 { Nds::arm9_write::<u32> } else { Nds::arm7_write::<u32> };
            for channel in 0..4 {
                let addr = 0x0400_00B0 + channel * 12;
                write(&mut nds, addr, 0x0200_0000 | channel);
                write(&mut nds, addr + 4, 0x0201_0000 | channel);
                let dma = &nds.dmas[base + channel as usize];
                assert_eq!(dma.src_addr, 0x0200_0000 | channel);
                assert_eq!(dma.dst_addr, 0x0201_0000 | channel);
            }
        }
        nds.arm9_write::<u16>(0x0400_00D2, 0x0123);
        nds.arm9_write::<u16>(0x0400_00D0, 0x4567);
        assert_eq!(nds.arm9_read::<u32>(0x0400_00D0), 0x0123_4567);
        assert_eq!(nds.dmas[2].cnt, 0x0123_4567);
    }

    #[test]
    fn ipc_fifo_carries_words_and_interrupts() {
        let mut nds = Nds::new_for_test();
        nds.arm9_write::<u16>(0x0400_0184, 0x8004); // enable, interrupt when empty
        nds.arm7_write::<u16>(0x0400_0184, 0x8400); // enable, interrupt on arrival
        nds.if_ = [0; 2];
        for i in 0..17_u32 {
            nds.arm9_write(0x0400_0188, i);
        }
        assert_eq!(nds.if_[1], 1 << IRQ_IPC_RECV);
        // full, with an error
        assert_eq!(nds.arm9_read::<u16>(0x0400_0184), 0xC106);
        for i in 0..16 {
            assert_eq!(nds.if_[0], 0);
            assert_eq!(nds.arm7_read::<u32>(0x0410_0000), i);
        }
        assert_eq!(nds.if_[0], 1 << IRQ_IPC_SEND_DONE);

        nds.arm7_write::<u16>(0x0400_0180, 0x4000); // allow interrupts
        nds.arm9_write::<u8>(0x0400_0181, 0x25);
        assert_eq!(nds.arm7_read::<u16>(0x0400_0180), 0x4005);
        assert_ne!(nds.if_[1] & 1 << IRQ_IPC_SYNC, 0);
    }

    #[test]
    fn maths_registers() {
        let mut nds = Nds::new_for_test();
        nds.arm9_write::<u32>(0x0400_0280, 2); // 64 / 64 bit
        nds.arm9_write::<u32>(0x0400_0290, 5);
        nds.arm9_write::<u32>(0x0400_0294, 1);
        nds.arm9_write::<u32>(0x0400_0298, 16);
        nds.arm9_write::<u32>(0x0400_029C, 0);
        nds.arm9_write::<u32>(0x0400_02B8, 144);
        assert_eq!(nds.arm9_read::<u16>(0x0400_0280), 0x8002);
        nds.run_system(100);
        assert_eq!(nds.arm9_read::<u32>(0x0400_02A0), 0x1000_0000);
        assert_eq!(nds.arm9_read::<u8>(0x0400_02A3), 0x10);
        assert_eq!(nds.arm9_read::<u16>(0x0400_02A8), 5);
        assert_eq!(nds.arm9_read::<u32>(0x0400_02B4), 12);
    }

    #[test]
    fn memory_control_bytes() {
        let mut nds = Nds::new_for_test();
        nds.arm9_write::<u32>(0x0400_0240, 0x8483_8281);
        nds.arm9_write::<u32>(0x0400_0244, 0x0387_8685);
        nds.arm9_write::<u16>(0x0400_0248, 0x8180);
        // without the bits a bank does not have
        assert_eq!(nds.gpu.vram_cnt[0], 0x81);
        assert_eq!(nds.gpu.vram_cnt[7..], [0x80, 0x81]);
        assert_eq!(nds.arm9_read::<u8>(0x0400_0247), 3);
        assert_eq!(nds.arm7_read::<u8>(0x0400_0241), 3);
        assert_eq!(nds.arm9_read::<u16>(0x0400_0248), 0x8180);
    }

    #[test]
    fn video_memory_needs_power() {
        let mut nds = Nds::new_for_test();
        nds.arm9_write::<u16>(0x0500_0000, 0x1234);
        assert_eq!(nds.arm9_read::<u16>(0x0500_0000), 0);
        nds.arm9_write::<u16>(0x0400_0304, 1 << 1);
        nds.arm9_write::<u16>(0x0500_0000, 0x1234);
        nds.arm9_write::<u8>(0x0500_0000, 0xFF); // ignored
        nds.arm9_write::<u16>(0x0500_0400, 0x1234); // engine B is off
        assert_eq!(nds.arm9_read::<u32>(0x0500_0000), 0x1234);
        assert_eq!(nds.arm9_read::<u32>(0x0500_0400), 0);
        nds.arm9_write::<u8>(0x0400_0242, 0x82); // bank C to the ARM7
        nds.arm7_write::<u8>(0x0600_0001, 0x56);
        assert_eq!(nds.arm7_read::<u16>(0x0600_0000), 0x5600);
        assert_eq!(nds.arm7_read::<u8>(0x0400_0240), 1);
    }
}
