//! `DSi_NDMA.cpp`: the DSi's new DMA, four channels per CPU beside the
//! DS's own.
//!
//! What is marked TODO(port) below waits for the DSi component it names.

use crate::{
    logging::warn,
    nds::{IRQ_DSI_NDMA0, NdsPtr},
    savestate::Savestate,
};

pub struct DsiNdma {
    pub src_addr: u32,
    pub dst_addr: u32,
    /// total length, when transferring multiple blocks
    pub total_length: u32,
    /// length of one transfer
    pub block_length: u32,
    /// optional delay between subblocks (only in round-robin mode)
    pub subblock_timer: u32,
    pub fill_data: u32,
    pub cnt: u32,

    nds: NdsPtr,
    cpu: u32,
    num: u32,

    start_mode: u32,
    cur_src_addr: u32,
    cur_dst_addr: u32,
    /// length transferred per run when delay is used
    subblock_length: u32,
    rem_count: u32,
    iter_count: u32,
    total_rem_count: u32,
    src_addr_inc: i32,
    dst_addr_inc: i32,

    running: u32,
    in_progress: bool,

    executing: bool,
    stall: bool,

    is_gxfifo_dma: bool,
}

impl DsiNdma {
    pub(crate) const fn new(cpu: u32, num: u32, nds: NdsPtr) -> Self {
        Self {
            src_addr: 0,
            dst_addr: 0,
            total_length: 0,
            block_length: 0,
            subblock_timer: 0,
            fill_data: 0,
            cnt: 0,
            nds,
            cpu,
            num,
            start_mode: 0,
            cur_src_addr: 0,
            cur_dst_addr: 0,
            subblock_length: 0,
            rem_count: 0,
            iter_count: 0,
            total_rem_count: 0,
            src_addr_inc: 0,
            dst_addr_inc: 0,
            running: 0,
            in_progress: false,
            executing: false,
            stall: false,
            is_gxfifo_dma: false,
        }
    }

    pub const fn reset(&mut self) {
        self.src_addr = 0;
        self.dst_addr = 0;
        self.total_length = 0;
        self.block_length = 0;
        self.subblock_timer = 0;
        self.fill_data = 0;
        self.cnt = 0;

        self.start_mode = 0;
        self.cur_src_addr = 0;
        self.cur_dst_addr = 0;
        self.subblock_length = 0;
        self.rem_count = 0;
        self.iter_count = 0;
        self.total_rem_count = 0;
        self.src_addr_inc = 0;
        self.dst_addr_inc = 0;

        self.running = 0;
        self.in_progress = false;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        let digit = (b'0').wrapping_add(self.num.wrapping_add(self.cpu.wrapping_mul(4)) as u8);
        file.section(&[b'N', b'D', b'M', digit]);

        file.var(&mut self.src_addr);
        file.var(&mut self.dst_addr);
        file.var(&mut self.total_length);
        file.var(&mut self.block_length);
        file.var(&mut self.subblock_timer);
        file.var(&mut self.fill_data);
        file.var(&mut self.cnt);

        file.var(&mut self.start_mode);
        file.var(&mut self.cur_src_addr);
        file.var(&mut self.cur_dst_addr);
        file.var(&mut self.subblock_length);
        file.var(&mut self.rem_count);
        file.var(&mut self.iter_count);
        file.var(&mut self.total_rem_count);
        file.var(&mut self.src_addr_inc);
        file.var(&mut self.dst_addr_inc);

        file.var(&mut self.running);
        file.bool32(&mut self.in_progress);
        file.bool32(&mut self.is_gxfifo_dma);
    }

    pub const fn is_in_mode(&self, mode: u32) -> bool {
        mode == self.start_mode && self.cnt & 0x8000_0000 != 0
    }

    pub const fn is_running(&self) -> bool {
        self.running != 0
    }

    pub fn start_if_needed(&mut self, mode: u32) {
        if mode == self.start_mode && self.cnt & 0x8000_0000 != 0 {
            self.start();
        }
    }

    pub const fn stop_if_needed(&mut self, mode: u32) {
        if mode == self.start_mode {
            self.cnt &= !0x8000_0000;
        }
    }

    pub const fn stall_if_running(&mut self) {
        if self.executing {
            self.stall = true;
        }
    }

    pub fn write_cnt(&mut self, val: u32) {
        let old = self.cnt;
        self.cnt = val;

        // checkme
        if old & 0x8000_0000 != 0 || val & 0x8000_0000 == 0 {
            return;
        }

        self.cur_src_addr = self.src_addr;
        self.cur_dst_addr = self.dst_addr;
        self.total_rem_count = self.total_length;

        self.dst_addr_inc = match (self.cnt >> 10) & 0x3 {
            0 => 1,
            1 => -1,
            2 => 0,
            _ => {
                warn!("BAD NDMA DST INC MODE 3");
                1
            }
        };

        self.src_addr_inc = match (self.cnt >> 13) & 0x3 {
            0 => 1,
            1 => -1,
            // 3 is fill mode
            _ => 0,
        };

        self.start_mode = ((self.cnt >> 24) & 0x1F).min(0x10);
        if self.cpu == 1 {
            self.start_mode |= 0x20;
        }

        let mut nds = self.nds;
        if self.start_mode & 0x1F == 0x10 {
            self.start();
        } else if self.start_mode == 0x04 || self.start_mode == 0x24 {
            nds.nds_cart_slot.check_dma(self.cpu as usize);
        } else if self.start_mode == 0x05 || self.start_mode == 0x25 {
            // TODO(port): DSi.NDSCartSlots[1]->CheckDMA(CPU), the second slot
        } else if self.start_mode == 0x0A {
            nds.gpu.gpu3d.check_fifo_dma();
        }

        // TODO: unsupported start modes:
        // * timers (00-03)
        // * NDS-wifi?? (ARM7 07, likely not working)

        let mode = self.start_mode;
        if mode <= 0x03
            || (0x0C..=0x0F).contains(&mode)
            || (0x20..=0x23).contains(&mode)
            || mode == 0x27
            || (0x2D..=0x2F).contains(&mode)
        {
            warn!(
                "UNIMPLEMENTED ARM{} NDMA{} START MODE {:02X}, {:08X}->{:08X} LEN={} BLK={} CNT={:08X}",
                if self.cpu != 0 { 7 } else { 9 },
                self.num,
                self.start_mode,
                self.src_addr,
                self.dst_addr,
                self.total_length,
                self.block_length,
                self.cnt
            );
        }
    }

    pub fn start(&mut self) {
        if self.running != 0 {
            return;
        }

        if !self.in_progress {
            self.rem_count = self.block_length;
            if self.rem_count == 0 {
                self.rem_count = 0x0100_0000;
            }
        }

        // CHECKME: this is assumed to work the same as the old DMA version
        // also not really certain how this interacts with the block subdivision system here
        self.iter_count =
            if self.start_mode == 0x0A && self.rem_count > 112 { 112 } else { self.rem_count };

        if self.start_mode & 0x1F != 0x10
            && self.cnt & (1 << 29) == 0
            && self.iter_count > self.total_rem_count
        {
            self.iter_count = self.total_rem_count;
            self.rem_count = self.iter_count;
        }

        if self.cnt & (1 << 12) != 0 {
            self.cur_dst_addr = self.dst_addr;
        }
        if self.cnt & (1 << 15) != 0 {
            self.cur_src_addr = self.src_addr;
        }

        // TODO eventually: not stop if we're running code in ITCM

        let mut nds = self.nds;
        self.running = if nds.dmas_running(self.cpu) { 1 } else { 2 };

        self.in_progress = true;
        nds.stop_cpu(self.cpu, 1_u32.wrapping_shl(self.num.wrapping_add(4)));
    }

    pub fn run(&mut self) {
        if self.running == 0 {
            return;
        }
        if self.cpu == 0 { self.run9() } else { self.run7() }
    }

    pub fn run9(&mut self) {
        let mut nds = self.nds;
        if nds.arm9_timestamp >= nds.arm9_target {
            return;
        }

        self.executing = true;

        // add NS penalty for first accesses in burst
        let _burst_start = self.running == 2;
        self.running = 1;

        let do_fill = (self.cnt >> 13) & 0x3 == 3;

        let src = (self.cur_src_addr >> 14) as usize;
        let dst = (self.cur_dst_addr >> 14) as usize;
        let unit_cycles: u32 = if self.cur_src_addr >> 24 == 0x02 && self.cur_dst_addr >> 24 == 0x02
        {
            u32::from(nds.arm9_mem_timings[src][2])
                .wrapping_add(u32::from(nds.arm9_mem_timings[dst][2]))
        } else {
            let cycles = u32::from(nds.arm9_mem_timings[src][3])
                .wrapping_add(u32::from(nds.arm9_mem_timings[dst][3]));
            if self.cur_src_addr >> 24 == self.cur_dst_addr >> 24 {
                cycles.wrapping_add(1)
            } else if self.cur_src_addr >> 24 == 0x02 {
                cycles.wrapping_sub(1)
            } else {
                cycles
            }
        };

        while self.iter_count > 0 && !self.stall {
            let cycles = unit_cycles.wrapping_shl(nds.arm9_clock_shift);
            nds.arm9_timestamp = nds.arm9_timestamp.wrapping_add(cycles.into());

            let val =
                if do_fill { self.fill_data } else { nds.arm9_read::<u32>(self.cur_src_addr) };
            nds.arm9_write::<u32>(self.cur_dst_addr, val);

            self.advance();

            if nds.arm9_timestamp >= nds.arm9_target {
                break;
            }
        }

        self.executing = false;
        self.stall = false;

        let stop_mask = 1_u32.wrapping_shl(self.num.wrapping_add(4));
        if self.rem_count != 0 {
            if self.iter_count == 0 {
                self.running = 0;
                nds.resume_cpu(0, stop_mask);

                if self.start_mode == 0x0A {
                    nds.gpu.gpu3d.check_fifo_dma();
                }
            }
            return;
        }

        self.finish_block(0);

        self.running = 0;
        self.in_progress = false;
        nds.resume_cpu(0, stop_mask);

        if self.start_mode == 0x04 {
            nds.nds_cart_slot.check_dma(0);
        } else if self.start_mode == 0x05 {
            // TODO(port): DSi.NDSCartSlots[1]->CheckDMA(0), the second slot
        }
    }

    pub fn run7(&mut self) {
        let mut nds = self.nds;
        if nds.arm7_timestamp >= nds.arm7_target {
            return;
        }

        self.executing = true;

        // add NS penalty for first accesses in burst
        let _burst_start = self.running == 2;
        self.running = 1;

        let do_fill = (self.cnt >> 13) & 0x3 == 3;

        let src = (self.cur_src_addr >> 15) as usize;
        let dst = (self.cur_dst_addr >> 15) as usize;
        let unit_cycles: u32 = if self.cur_src_addr >> 24 == 0x02 && self.cur_dst_addr >> 24 == 0x02
        {
            u32::from(nds.arm7_mem_timings[src][2])
                .wrapping_add(u32::from(nds.arm7_mem_timings[dst][2]))
        } else {
            let cycles = u32::from(nds.arm7_mem_timings[src][3])
                .wrapping_add(u32::from(nds.arm7_mem_timings[dst][3]));
            if self.cur_src_addr >> 23 == self.cur_dst_addr >> 23 {
                cycles.wrapping_add(1)
            } else if self.cur_src_addr >> 24 == 0x02 {
                cycles.wrapping_sub(1)
            } else {
                cycles
            }
        };

        while self.iter_count > 0 && !self.stall {
            nds.arm7_timestamp = nds.arm7_timestamp.wrapping_add(unit_cycles.into());

            let val =
                if do_fill { self.fill_data } else { nds.arm7_read::<u32>(self.cur_src_addr) };
            nds.arm7_write::<u32>(self.cur_dst_addr, val);

            self.advance();

            if nds.arm7_timestamp >= nds.arm7_target {
                break;
            }
        }

        self.executing = false;
        self.stall = false;

        let stop_mask = 1_u32.wrapping_shl(self.num.wrapping_add(4));
        if self.rem_count != 0 {
            if self.iter_count == 0 {
                self.running = 0;
                nds.resume_cpu(1, stop_mask);

                nds.aes.check_input_dma();
                nds.aes.check_output_dma();
            }
            return;
        }

        self.finish_block(1);

        self.running = 0;
        self.in_progress = false;
        nds.resume_cpu(1, stop_mask);

        nds.aes.check_input_dma();
        nds.aes.check_output_dma();

        if self.start_mode == 0x24 {
            nds.nds_cart_slot.check_dma(1);
        } else if self.start_mode == 0x25 {
            // TODO(port): DSi.NDSCartSlots[1]->CheckDMA(1), the second slot
        }
    }

    /// One word moved: step both addresses and the three counts.
    const fn advance(&mut self) {
        self.cur_src_addr =
            self.cur_src_addr.wrapping_add_signed(self.src_addr_inc.wrapping_shl(2));
        self.cur_dst_addr =
            self.cur_dst_addr.wrapping_add_signed(self.dst_addr_inc.wrapping_shl(2));
        self.iter_count = self.iter_count.wrapping_sub(1);
        self.rem_count = self.rem_count.wrapping_sub(1);
        self.total_rem_count = self.total_rem_count.wrapping_sub(1);
    }

    /// The end of a block: stop or repeat, and raise the IRQ if asked.
    fn finish_block(&mut self, cpu: u32) {
        let irq = self.cnt & (1 << 30) != 0;
        let mut nds = self.nds;
        let raise = if self.start_mode & 0x1F == 0x10 {
            // CHECKME
            // no repeat
            self.cnt &= !(1 << 31);
            irq
        } else if self.cnt & (1 << 29) != 0 {
            // repeat infinitely
            irq
        } else if self.total_rem_count == 0 {
            // repeat until total count is reached
            self.cnt &= !(1 << 31);
            irq
        } else {
            false
        };
        if raise {
            nds.set_irq(cpu, IRQ_DSI_NDMA0.wrapping_add(self.num));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn ndma(nds: &mut Nds, cpu: u32) -> DsiNdma {
        DsiNdma::new(cpu, 0, nds.test_ptr())
    }

    #[test]
    fn write_cnt_decodes_increments_and_start_mode() {
        let mut nds = Nds::new_for_test();
        let mut ch = ndma(&mut nds, 1);
        ch.src_addr = 0x0200_0000;
        ch.dst_addr = 0x0200_1000;
        // dst decrement, src fixed, start mode 0x04 (cart) on the ARM7
        ch.write_cnt(0x8000_0000 | (0x04 << 24) | (1 << 10) | (2 << 13));
        assert_eq!(ch.dst_addr_inc, -1);
        assert_eq!(ch.src_addr_inc, 0);
        assert_eq!(ch.start_mode, 0x24);
        assert!(ch.is_in_mode(0x24));
        assert!(!ch.is_running());
        ch.stop_if_needed(0x24);
        assert!(!ch.is_in_mode(0x24));
    }

    #[test]
    fn an_immediate_fill_writes_its_value_and_raises_the_irq() {
        let mut nds = Nds::new_for_test();
        let mut ch = ndma(&mut nds, 0);
        ch.dst_addr = 0x0200_0100;
        ch.total_length = 4;
        ch.block_length = 4;
        ch.fill_data = 0xDEAD_BEEF;
        nds.arm9_timestamp = 0;
        nds.arm9_target = 1 << 20;
        // immediate (0x10), fill (3 << 13), IRQ (bit 30)
        ch.write_cnt(0x8000_0000 | (1 << 30) | (0x10 << 24) | (3 << 13));
        assert!(ch.is_running());
        ch.run();
        assert!(!ch.is_running());
        for i in 0..4 {
            assert_eq!(nds.arm9_read::<u32>(0x0200_0100 + i * 4), 0xDEAD_BEEF);
        }
        assert_eq!(nds.arm9_read::<u32>(0x0200_0110), 0);
        assert_eq!(ch.cnt & 0x8000_0000, 0, "no repeat");
        assert_ne!(nds.if_[0] & (1 << IRQ_DSI_NDMA0), 0);
    }
}
