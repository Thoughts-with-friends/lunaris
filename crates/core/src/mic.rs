//! `Mic.cpp`: microphone control hub.
//!
//! There are three different ways to access the microphone:
//! * DS: through the TSC (reading the AUX input returns the current mic level)
//! * DSi: through the mic interface at 0x04004600
//! * DSi: through the DSP (via BTDMP 0)
//!
//! This module serves to centralize microphone control functions and keep the
//! sound buffer.

use crate::{nds::NdsPtr, savestate::Savestate};

const INPUT_BUFFER_SIZE: usize = 2 * 1024;

/// Cycles per sample: the mic feed is 47.6 KHz, which matches the highest
/// sample rate on DSi.
const SAMPLE_CYCLES: u32 = 704;

/// Two video frames.
const STOP_CYCLES: u32 = 560_190 * 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicSource {
    /// NDS mic (TSC AUX channel)
    Nds = 0,
    /// `DSi` mic (0x04004600)
    Dsi = 1,
    /// `DSi` mic (DSP BTDMP)
    DsiDsp = 2,
}

pub struct Mic {
    nds: NdsPtr,

    input_buffer: Box<[i16; INPUT_BUFFER_SIZE]>,
    input_buffer_write_pos: usize,
    input_buffer_read_pos: usize,
    input_buffer_level: usize,

    /// One bit per source.
    open_mask: u8,
    cycle_count: u32,
    cur_sample: i16,
    /// The sources to close when their count runs out.
    stop_mask: u8,
    stop_count: [u32; 3],
}

impl Mic {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            input_buffer: Box::new([0; INPUT_BUFFER_SIZE]),
            input_buffer_write_pos: 0,
            input_buffer_read_pos: 0,
            input_buffer_level: 0,
            open_mask: 0,
            cycle_count: 0,
            cur_sample: 0,
            stop_mask: 0,
            stop_count: [0; 3],
        }
    }

    pub fn reset(&mut self) {
        self.stop_all();
        self.clear_buffer();
        self.cycle_count = 0;
        self.cur_sample = 0;
        self.stop_mask = 0;
        self.stop_count = [0; 3];
    }

    fn clear_buffer(&mut self) {
        self.input_buffer.fill(0);
        self.input_buffer_write_pos = 0;
        self.input_buffer_read_pos = 0;
        self.input_buffer_level = 0;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"MIC.");

        file.var(&mut self.open_mask);
        file.var(&mut self.cycle_count);
        file.var(&mut self.cur_sample);
        file.var(&mut self.stop_mask);
        file.var(&mut self.stop_count);

        if !file.saving() {
            if self.open_mask != 0 {
                self.clear_buffer();
                self.nds.platform.mic_start();
            } else {
                self.nds.platform.mic_stop();
            }
        }
    }

    pub fn start(&mut self, source: MicSource) {
        let bit = 1_u8.wrapping_shl(source as u32);
        if source == MicSource::Nds {
            self.stop_mask |= bit;
        } else {
            self.stop_mask &= !bit;
        }
        self.stop_count[source as usize] = 0;

        if self.open_mask & bit != 0 {
            return;
        }
        if self.open_mask == 0 {
            self.clear_buffer();
            self.nds.platform.mic_start();
        }
        self.open_mask |= bit;
    }

    pub const fn stop(&mut self, source: MicSource) {
        let bit = 1_u8.wrapping_shl(source as u32);
        if self.open_mask & bit != 0 {
            self.stop_mask |= bit;
            self.stop_count[source as usize] = 0;
        }
    }

    fn do_stop(&mut self, source: usize) {
        let bit = 1_u8.wrapping_shl(source as u32);
        if self.open_mask & self.stop_mask & bit == 0 {
            return;
        }
        self.open_mask &= !bit;
        self.stop_mask &= !bit;
        self.stop_count[source] = 0;
        if self.open_mask == 0 {
            self.nds.platform.mic_stop();
        }
    }

    pub fn stop_all(&mut self) {
        if self.open_mask == 0 {
            return;
        }
        self.open_mask = 0;
        self.stop_mask = 0;
        self.stop_count = [0; 3];
        self.nds.platform.mic_stop();
    }

    fn feed_buffer(&mut self) {
        // try to fill 3/4 of the mic buffer, but only take as much as the platform can provide
        let mut write_len = 3 * (INPUT_BUFFER_SIZE >> 2);
        while write_len > 0 {
            let pos = self.input_buffer_write_pos;
            let space = INPUT_BUFFER_SIZE.wrapping_sub(pos).min(write_len);
            let dst = &mut self.input_buffer[pos..][..space];
            let len = self.nds.platform.mic_read_input(dst).min(space);

            self.input_buffer_level = self.input_buffer_level.wrapping_add(len);
            self.input_buffer_write_pos = pos.wrapping_add(len) & INPUT_BUFFER_SIZE.wrapping_sub(1);

            if len < space {
                break;
            }
            write_len = write_len.wrapping_sub(len);
        }
    }

    pub fn advance(&mut self, cycles: u32) {
        // TODO upstream, eventually: interpolation?
        if self.open_mask == 0 {
            self.cycle_count = 0;
            return;
        }

        self.cycle_count = self.cycle_count.wrapping_add(cycles);
        while self.cycle_count >= SAMPLE_CYCLES {
            self.cycle_count = self.cycle_count.wrapping_sub(SAMPLE_CYCLES);

            if self.input_buffer_level < INPUT_BUFFER_SIZE >> 2 {
                self.feed_buffer();
            }
            if self.input_buffer_level == 0 {
                continue;
            }

            self.input_buffer_level = self.input_buffer_level.wrapping_sub(1);
            self.cur_sample = self.input_buffer[self.input_buffer_read_pos];
            self.input_buffer_read_pos =
                self.input_buffer_read_pos.wrapping_add(1) & INPUT_BUFFER_SIZE.wrapping_sub(1);
        }

        // NDS mic input has no explicit start/stop control
        // so this counter will turn it off if the TSC AUX input doesn't get sampled for two video
        // frames. other sources also get similar counters, in case we are dealing with stupid code
        // that keeps turning the mic on and off (hi DSi-mode libnds)
        for source in 0..3 {
            self.stop_count[source] = self.stop_count[source].wrapping_add(cycles);
            if self.stop_count[source] >= STOP_CYCLES {
                self.do_stop(source);
            }
        }
    }

    #[must_use]
    pub const fn read_sample(&self) -> i16 {
        if self.open_mask == 0 { 0 } else { self.cur_sample }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;
    use crate::{nds::Nds, platform::Platform};

    /// Counts up, at most 100 samples at a time.
    struct Counter {
        next: i16,
        open: Rc<Cell<bool>>,
    }

    impl Platform for Counter {
        fn mic_start(&mut self) {
            self.open.set(true);
        }

        fn mic_stop(&mut self) {
            self.open.set(false);
        }

        fn mic_read_input(&mut self, data: &mut [i16]) -> usize {
            let len = data.len().min(100);
            for sample in &mut data[..len] {
                self.next = self.next.wrapping_add(1);
                *sample = self.next;
            }
            len
        }
    }

    #[test]
    fn samples_arrive_until_nobody_reads_them() {
        let open = Rc::new(Cell::new(false));
        let mut nds = Nds::new(0, Box::new(Counter { next: 0, open: Rc::clone(&open) }));
        nds.mic.advance(SAMPLE_CYCLES);
        assert_eq!(nds.mic.read_sample(), 0);

        nds.mic.start(MicSource::Nds);
        assert!(open.get());
        for i in 1..=1500 {
            nds.mic.advance(SAMPLE_CYCLES);
            assert_eq!(nds.mic.read_sample(), i);
        }
        nds.mic.advance(STOP_CYCLES);
        assert!(!open.get());
        assert_eq!(nds.mic.read_sample(), 0);
    }
}
