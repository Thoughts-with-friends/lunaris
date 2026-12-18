//! `DMA.cpp`
//!
//! ```text
//! sequential timing:
//! * 1 cycle per read or write
//! * in 32bit mode, accessing a 16bit bus (mainRAM, palette, VRAM) incurs 1 cycle of penalty
//! * in 32bit mode, transferring from mainRAM to another bank is 1 cycle faster
//! * if source and destination are the same memory bank, there is a 1 cycle penalty
//! * transferring from mainRAM to mainRAM is a trainwreck (all accesses are made nonsequential)
//!
//! nonsequential timing:
//! * nonseq penalty is applied to the first read and write
//! * I also figure it gets nonseq penalty again when resuming, after having been interrupted by
//!   another DMA (TODO: check)
//! * applied to all accesses for mainRAM->mainRAM, resulting in timings of 16-18 cycles per unit
//! ```
//!
//! TODO: GBA slot;
//! re-add initial NS delay;
//! timings are nonseq when address is fixed/decrementing.

use std::marker::PhantomPinned;

use crate::{
    dma_timings::{BurstTable, READ16, READ32, WRITE16, WRITE32},
    logging::warn,
    mem::BusWord,
    nds::{
        IRQ_DMA0, MEM7_GBA_ROM, MEM7_MAIN_RAM, MEM7_WIFI0, MEM7_WIFI1, MEM9_GBA_ROM, MEM9_MAIN_RAM,
        NdsPtr,
    },
    savestate::Savestate,
};

/// Start modes, the ARM7's with bit 4 set.
pub const DMA_IMMEDIATE: u32 = 0x00;
pub const DMA_VBLANK: u32 = 0x01;
pub const DMA_HBLANK: u32 = 0x02;
pub const DMA_DISPLAY_START: u32 = 0x03;
pub const DMA_DISPLAY_FIFO: u32 = 0x04;
pub const DMA_CART: u32 = 0x05;
pub const DMA_GBA_SLOT: u32 = 0x06;
pub const DMA_GXFIFO: u32 = 0x07;
pub const DMA7_VBLANK: u32 = 0x11;
pub const DMA7_CART: u32 = 0x12;
pub const DMA7_WIFI: u32 = 0x13;

pub struct Dma {
    pub src_addr: u32,
    pub dst_addr: u32,
    pub cnt: u32,

    nds: NdsPtr,
    cpu: u32,
    num: u32,

    start_mode: u32,
    cur_src_addr: u32,
    cur_dst_addr: u32,
    rem_count: u32,
    iter_count: u32,
    src_addr_inc: i32,
    dst_addr_inc: i32,
    count_mask: u32,

    /// 2 = just started, 1 = running
    running: u32,
    in_progress: bool,
    executing: bool,
    stall: bool,
    is_gxfifo_dma: bool,

    mram_burst_count: u32,
    mram_burst_table: BurstTable,

    /// The bus may call back into a running channel; see [`Self::stall_if_running`].
    _pin: PhantomPinned,
}

impl Dma {
    pub(crate) const fn new(cpu: u32, num: u32, nds: NdsPtr) -> Self {
        Self {
            src_addr: 0,
            dst_addr: 0,
            cnt: 0,
            nds,
            cpu,
            num,
            start_mode: 0,
            cur_src_addr: 0,
            cur_dst_addr: 0,
            rem_count: 0,
            iter_count: 0,
            src_addr_inc: 0,
            dst_addr_inc: 0,
            count_mask: match (cpu, num) {
                (0, _) => 0x001F_FFFF,
                (_, 3) => 0x0000_FFFF,
                _ => 0x0000_3FFF,
            },
            running: 0,
            in_progress: false,
            executing: false,
            stall: false,
            is_gxfifo_dma: false,
            mram_burst_count: 0,
            mram_burst_table: [0; 256],
            _pin: PhantomPinned,
        }
    }

    pub const fn reset(&mut self) {
        *self = Self::new(self.cpu, self.num, self.nds);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        let digit = (b'0').wrapping_add(self.num.wrapping_add(self.cpu << 2) as u8);
        file.section(&[b'D', b'M', b'A', digit]);

        file.var(&mut self.src_addr);
        file.var(&mut self.dst_addr);
        file.var(&mut self.cnt);

        file.var(&mut self.start_mode);
        file.var(&mut self.cur_src_addr);
        file.var(&mut self.cur_dst_addr);
        file.var(&mut self.rem_count);
        file.var(&mut self.iter_count);
        file.var(&mut self.src_addr_inc);
        file.var(&mut self.dst_addr_inc);

        file.var(&mut self.running);
        file.bool32(&mut self.in_progress);
        file.bool32(&mut self.is_gxfifo_dma);
        file.var(&mut self.mram_burst_count);
        file.bool32(&mut self.executing);
        file.bool32(&mut self.stall);

        file.var_array(&mut self.mram_burst_table);
    }

    /// Whether the channel is enabled and waits for `mode`.
    #[must_use]
    pub const fn is_in_mode(&self, mode: u32) -> bool {
        mode == self.start_mode && self.cnt & (1 << 31) != 0
    }

    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running != 0
    }

    pub fn start_if_needed(&mut self, mode: u32) {
        if self.is_in_mode(mode) {
            self.start();
        }
    }

    pub const fn stop_if_needed(&mut self, mode: u32) {
        if mode == self.start_mode {
            self.cnt &= !(1 << 31);
        }
    }

    pub const fn stall_if_running(&mut self) {
        if self.executing {
            self.stall = true;
        }
    }

    pub fn write_cnt(&mut self, val: u32) {
        /// By the two address control bits; 3 also reloads the address.
        const INCREMENTS: [i32; 4] = [1, -1, 0, 1];

        let old = self.cnt;
        self.cnt = val;
        if old & (1 << 31) != 0 || val & (1 << 31) == 0 {
            return;
        }

        self.cur_src_addr = self.src_addr;
        self.cur_dst_addr = self.dst_addr;
        self.dst_addr_inc = INCREMENTS[((val >> 21) & 0x3) as usize];
        self.src_addr_inc = INCREMENTS[((val >> 23) & 0x3) as usize];
        self.start_mode =
            if self.cpu == 0 { (val >> 27) & 0x7 } else { ((val >> 28) & 0x3) | 0x10 };

        if self.start_mode & 0x7 == 0 {
            self.start();
        } else if matches!(self.start_mode, DMA_CART | DMA7_CART) {
            let mut nds = self.nds;
            nds.nds_cart_slot.check_dma(self.cpu as usize);
        } else if self.start_mode == DMA_GXFIFO {
            let mut nds = self.nds;
            nds.gpu.gpu3d.check_fifo_dma();
        }

        if matches!(self.start_mode, DMA_GBA_SLOT | DMA7_WIFI) {
            warn!(
                "UNIMPLEMENTED ARM{} DMA{} START MODE {:02X}, {:08X}->{:08X}",
                if self.cpu != 0 { 7 } else { 9 },
                self.num,
                self.start_mode,
                self.src_addr,
                self.dst_addr
            );
        }
    }

    pub fn start(&mut self) {
        if self.running != 0 {
            return;
        }

        if !self.in_progress {
            self.rem_count = self.cnt & self.count_mask;
            if self.rem_count == 0 {
                self.rem_count = self.count_mask.wrapping_add(1);
            }
        }

        self.iter_count =
            if self.start_mode == DMA_GXFIFO { self.rem_count.min(112) } else { self.rem_count };

        if self.cnt & 0x0180_0000 == 0x0180_0000 {
            self.cur_src_addr = self.src_addr;
        }
        if self.cnt & 0x0060_0000 == 0x0060_0000 {
            self.cur_dst_addr = self.dst_addr;
        }

        self.is_gxfifo_dma = self.cpu == 0
            && self.cur_src_addr >> 24 == 0x02
            && self.cur_dst_addr == 0x0400_0400
            && self.dst_addr_inc == 0;

        // TODO eventually: not stop if we're running code in ITCM

        self.running = 2;

        // safety measure
        self.mram_burst_table = [0; 256];

        self.in_progress = true;
        self.nds.stop_cpu(self.cpu, 1_u32.wrapping_shl(self.num));
    }

    /// The next cycle count of the burst; `select` gives the table of a new one.
    #[inline(always)]
    fn burst_timing(&mut self, start: bool, select: impl FnOnce() -> &'static BurstTable) -> u32 {
        if start || self.mram_burst_table[(self.mram_burst_count & 0xFF) as usize] == 0 {
            self.mram_burst_count = 0;
            self.mram_burst_table = *select();
        }
        let cycles = self.mram_burst_table[(self.mram_burst_count & 0xFF) as usize];
        self.mram_burst_count = self.mram_burst_count.wrapping_add(1);
        cycles.into()
    }

    /// Bus cycles for the next unit.
    // melonDS has one copy per CPU and unit size.
    // TODO: the ARM7 ones don't take into account that the two wifi regions have different timings
    fn unit_timings<const CPU: u32, const WORD: bool>(&mut self, burst_start: bool) -> u32 {
        let nds = self.nds;
        let (src_rgn, dst_rgn, src_timings, dst_timings, main_ram, slow) = if CPU == 0 {
            let src = (self.cur_src_addr >> 14) as usize;
            let dst = (self.cur_dst_addr >> 14) as usize;
            let timings = |id: usize| {
                let [.., n16, s16, n32, s32] = nds.arm9_mem_timings[id];
                [n16, s16, n32, s32]
            };
            (
                nds.arm9_regions[src],
                nds.arm9_regions[dst],
                timings(src),
                timings(dst),
                MEM9_MAIN_RAM,
                MEM9_GBA_ROM,
            )
        } else {
            let src = (self.cur_src_addr >> 15) as usize;
            let dst = (self.cur_dst_addr >> 15) as usize;
            (
                nds.arm7_regions[src],
                nds.arm7_regions[dst],
                nds.arm7_mem_timings[src],
                nds.arm7_mem_timings[dst],
                MEM7_MAIN_RAM,
                MEM7_GBA_ROM | MEM7_WIFI0 | MEM7_WIFI1,
            )
        };
        let pick = |[n16, s16, n32, s32]: [u8; 4]| {
            let (n, s) = if WORD { (n32, s32) } else { (n16, s16) };
            (u32::from(n), u32::from(s))
        };
        let (src_n, src_s) = pick(src_timings);
        let (dst_n, dst_s) = pick(dst_timings);

        if src_rgn == main_ram {
            if dst_rgn == main_ram {
                return if WORD { 18 } else { 16 };
            }
            if self.src_addr_inc > 0 {
                return self.burst_timing(burst_start, || match (WORD, dst_rgn & slow != 0) {
                    (false, false) => &READ16[0],
                    (false, true) => &READ16[if dst_s == 4 { 1 } else { 2 }],
                    (true, false) => &READ32[usize::from(dst_n != 2)],
                    (true, true) => &READ32[if dst_s == 8 { 2 } else { 3 }],
                });
            }
            // TODO: not quite right for GBA slot
            let read = match (WORD, self.cur_src_addr & 0x1F) {
                (false, 0x1E) => 7,
                (false, _) => 8,
                (true, 0x1C) if dst_n == 2 => 7,
                (true, 0x1C) => 8,
                (true, _) => 9,
            };
            return if burst_start { dst_n } else { dst_s }.wrapping_add(read);
        }
        if dst_rgn == main_ram {
            if self.dst_addr_inc > 0 {
                return self.burst_timing(burst_start, || match (WORD, src_rgn & slow != 0) {
                    (false, false) => &WRITE16[0],
                    (false, true) => &WRITE16[if src_s == 4 { 1 } else { 2 }],
                    (true, false) => &WRITE32[usize::from(src_n != 2)],
                    (true, true) => &WRITE32[if src_s == 8 { 2 } else { 3 }],
                });
            }
            let write = if WORD { 8 } else { 7 };
            return if burst_start { src_n } else { src_s }.wrapping_add(write);
        }
        if src_rgn & dst_rgn != 0 {
            return src_n.wrapping_add(dst_n).wrapping_add(1);
        }
        if burst_start { src_n.wrapping_add(dst_n) } else { src_s.wrapping_add(dst_s) }
    }

    /// Transfers units until the CPU's target, the end or a stall.
    fn transfer<const CPU: u32, const WORD: bool, T: BusWord>(&mut self, mut burst_start: bool) {
        let mut nds = self.nds;
        let shift = if WORD { 2 } else { 1 };
        while self.iter_count > 0 && !self.stall {
            let cycles = self.unit_timings::<CPU, WORD>(burst_start);
            burst_start = false;

            if CPU == 0 {
                let cycles = cycles.wrapping_shl(nds.arm9_clock_shift);
                nds.arm9_timestamp = nds.arm9_timestamp.wrapping_add(cycles.into());
                let val = nds.arm9_read::<T>(self.cur_src_addr);
                nds.arm9_write(self.cur_dst_addr, val);
            } else {
                nds.arm7_timestamp = nds.arm7_timestamp.wrapping_add(cycles.into());
                let val = nds.arm7_read::<T>(self.cur_src_addr);
                nds.arm7_write(self.cur_dst_addr, val);
            }

            let (src_inc, dst_inc) = (self.src_addr_inc, self.dst_addr_inc);
            self.cur_src_addr = self.cur_src_addr.wrapping_add_signed(src_inc.wrapping_shl(shift));
            self.cur_dst_addr = self.cur_dst_addr.wrapping_add_signed(dst_inc.wrapping_shl(shift));
            self.iter_count = self.iter_count.wrapping_sub(1);
            self.rem_count = self.rem_count.wrapping_sub(1);

            if self.target_reached() {
                break;
            }
        }
    }

    #[inline(always)]
    fn target_reached(&self) -> bool {
        if self.cpu == 0 {
            self.nds.arm9_timestamp >= self.nds.arm9_target
        } else {
            self.nds.arm7_timestamp >= self.nds.arm7_target
        }
    }

    pub fn run(&mut self) {
        if self.running == 0 || self.target_reached() {
            return;
        }

        self.executing = true;

        // add NS penalty for first accesses in burst
        let burst_start = self.running == 2;
        self.running = 1;

        match (self.cpu, self.cnt & (1 << 26) != 0) {
            (0, false) => self.transfer::<0, false, u16>(burst_start),
            (0, true) => self.transfer::<0, true, u32>(burst_start),
            (_, false) => self.transfer::<1, false, u16>(burst_start),
            (_, true) => self.transfer::<1, true, u32>(burst_start),
        }

        self.executing = false;
        self.stall = false;

        let mut nds = self.nds;
        let stop_mask = 1_u32.wrapping_shl(self.num);

        if self.rem_count != 0 {
            if self.iter_count == 0 {
                self.running = 0;
                nds.resume_cpu(self.cpu, stop_mask);

                if self.start_mode == DMA_GXFIFO {
                    nds.gpu.gpu3d.check_fifo_dma();
                }
            }
            return;
        }

        if self.cnt & (1 << 25) == 0 {
            self.cnt &= !(1 << 31);
        }
        if self.cnt & (1 << 30) != 0 {
            nds.set_irq(self.cpu, IRQ_DMA0.wrapping_add(self.num));
        }

        self.running = 0;
        self.in_progress = false;
        nds.resume_cpu(self.cpu, stop_mask);

        if matches!(self.start_mode, DMA_CART | DMA7_CART) {
            nds.nds_cart_slot.check_dma(self.cpu as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn run_dma9(nds: &mut Nds, src: u32, dst: u32, cnt: u32) -> u64 {
        nds.arm9_timestamp = 0;
        nds.arm9_target = 1 << 20;
        nds.dmas[0].src_addr = src;
        nds.dmas[0].dst_addr = dst;
        nds.dmas[0].write_cnt(cnt);
        assert_eq!(nds.cpu_stop, 1);
        nds.dmas[0].run();
        assert_eq!(nds.cpu_stop, 0);
        nds.arm9_timestamp >> 1
    }

    #[test]
    fn copies_and_interrupts() {
        let mut nds = Nds::new_for_test();
        for i in 0..4_u32 {
            nds.arm9_write(0x0200_0000_u32.wrapping_add(i << 2), i.wrapping_add(0x100));
        }
        // 32-bit, immediate, IRQ, descending destination
        let cycles = run_dma9(&mut nds, 0x0200_0000, 0x0300_000C, 0xC420_0004);
        assert_eq!(cycles, 9 + 3 + 2 + 2);
        let copied = [0_u32, 4, 8, 12].map(|at| nds.arm9_read::<u32>(0x0300_0000 | at));
        assert_eq!(copied, [0x103, 0x102, 0x101, 0x100]);
        assert_eq!(nds.if_[0], 1 << IRQ_DMA0);
        assert_eq!(nds.dmas[0].cnt, 0x4420_0004);
    }

    #[test]
    fn unit_timings_depend_on_the_regions() {
        let mut nds = Nds::new_for_test();
        let half = 0x8000_0003;
        assert_eq!(run_dma9(&mut nds, 0x0200_0000, 0x0210_0000, half), 48);
        assert_eq!(run_dma9(&mut nds, 0x0200_0000, 0x0300_0000, half), 7 + 3 + 2);
        assert_eq!(run_dma9(&mut nds, 0x0300_0000, 0x0200_0000, half), 8 + 2 + 2);
        assert_eq!(run_dma9(&mut nds, 0x0300_0000, 0x0300_0100, half), 9);
        // fixed source
        assert_eq!(run_dma9(&mut nds, 0x0200_0000, 0x0300_0000, half | 2 << 23), 27);
        // to the GBA slot
        assert_eq!(run_dma9(&mut nds, 0x0200_0000, 0x0800_0000, half), 10 + 8 + 7);
    }

    #[test]
    fn stops_at_the_target_and_resumes() {
        let mut nds = Nds::new_for_test();
        nds.arm7_target = 20;
        nds.dmas[7].src_addr = 0x0200_0000;
        nds.dmas[7].dst_addr = 0x0210_0000;
        nds.dmas[7].write_cnt(0x8400_0000); // 0 = 0x10000 units
        nds.dmas[7].run();
        assert_eq!(nds.arm7_timestamp, 36);
        assert_eq!((nds.dmas[7].rem_count, nds.cpu_stop), (0xFFFE, 8 << 16));
        nds.arm7_target = u64::MAX;
        nds.dmas[7].run();
        assert_eq!((nds.arm7_timestamp, nds.cpu_stop), (18 << 16, 0));
    }

    #[test]
    fn burst_tables_match_the_originals_lengths() {
        let len = |table: &BurstTable| table.iter().position(|cycles| *cycles == 0);
        assert_eq!([&READ16[0], &READ16[1], &READ16[2]].map(len), [Some(240), Some(96), Some(240)]);
        assert_eq!(READ16[0][119], 7);
        assert_eq!(READ32[0][79], 9);
        assert_eq!(WRITE32[3][..3], [16, 14, 14]);
    }
}
