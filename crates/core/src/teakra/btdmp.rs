//! `btdmp.h`, `btdmp.cpp`: the DSP's audio ports. On the DSi the first is
//! clocked by the I2S sample clock ([`Btdmp::sample_clock`]), not by
//! [`Btdmp::tick`], which, as in melonDS, does nothing.

use std::collections::VecDeque;

use super::{TeakraPtr, core_timing::INFINITY};
use crate::{logging::warn, mic::MicSource, savestate::Savestate};

const QUEUE_SIZE: usize = 16;

/// `Btdmp`
pub struct Btdmp {
    pub(crate) tk: TeakraPtr,
    num: u32,

    // TODO: figure out the relation between clock_config and period.
    transmit_clock_config: u16,
    transmit_period: u16,
    transmit_timer: u16,
    transmit_enable: u16,
    transmit_empty: bool,
    transmit_full: bool,
    transmit_queue: VecDeque<u16>,

    receive_clock_config: u16,
    receive_period: u16,
    receive_timer: u16,
    receive_enable: u16,
    receive_empty: bool,
    receive_full: bool,
    receive_queue: VecDeque<u16>,
}

impl Btdmp {
    pub(crate) fn new(num: u32) -> Self {
        Self {
            tk: TeakraPtr::unset(),
            num,
            transmit_clock_config: 0,
            transmit_period: 4096,
            transmit_timer: 0,
            transmit_enable: 0,
            transmit_empty: true,
            transmit_full: false,
            transmit_queue: VecDeque::with_capacity(QUEUE_SIZE),
            receive_clock_config: 0,
            receive_period: 4096,
            receive_timer: 0,
            receive_enable: 0,
            receive_empty: true,
            receive_full: false,
            receive_queue: VecDeque::with_capacity(QUEUE_SIZE),
        }
    }

    pub fn reset(&mut self) {
        self.transmit_clock_config = 0;
        self.transmit_period = 4096;
        self.transmit_timer = 0;
        self.transmit_enable = 0;
        self.transmit_empty = true;
        self.transmit_full = false;
        self.transmit_queue.clear();

        self.receive_clock_config = 0;
        self.receive_period = 4096;
        self.receive_timer = 0;
        self.receive_enable = 0;
        self.receive_empty = true;
        self.receive_full = false;
        self.receive_queue.clear();
    }

    /// A queue as its length in a byte, then its entries.
    fn queue_savestate(file: &mut Savestate, queue: &mut VecDeque<u16>) {
        if file.saving() {
            let mut qlen = queue.len() as u8;
            file.var(&mut qlen);
            for val in queue.iter_mut() {
                file.var(val);
            }
        } else {
            queue.clear();
            let mut qlen = 0_u8;
            file.var(&mut qlen);
            for _ in 0..qlen {
                let mut val = 0_u16;
                file.var(&mut val);
                queue.push_back(val);
            }
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num != 0 { b"TKb1" } else { b"TKb0" });

        file.var(&mut self.transmit_clock_config);
        file.var(&mut self.transmit_period);
        file.var(&mut self.transmit_timer);
        file.var(&mut self.transmit_enable);
        Self::queue_savestate(file, &mut self.transmit_queue);
        if !file.saving() {
            self.transmit_empty = self.transmit_queue.is_empty();
            self.transmit_full = self.transmit_queue.len() == QUEUE_SIZE;
        }

        file.var(&mut self.receive_clock_config);
        file.var(&mut self.receive_period);
        file.var(&mut self.receive_timer);
        file.var(&mut self.receive_enable);
        Self::queue_savestate(file, &mut self.receive_queue);
        if !file.saving() {
            self.receive_empty = self.receive_queue.is_empty();
            self.receive_full = self.receive_queue.len() == QUEUE_SIZE;
        }
    }

    /// `interrupt_handler`: port 0 is IRQ 0xB, port 1 IRQ 0xC.
    fn interrupt(&mut self) {
        let irq = if self.num == 0 { 0xB } else { 0xC };
        self.tk.icu.trigger_single(irq);
    }

    pub const fn set_transmit_clock_config(&mut self, value: u16) {
        self.transmit_clock_config = value;
    }

    #[must_use]
    pub const fn get_transmit_clock_config(&self) -> u16 {
        self.transmit_clock_config
    }

    pub const fn set_transmit_period(&mut self, value: u16) {
        self.transmit_period = value;
    }

    #[must_use]
    pub const fn get_transmit_period(&self) -> u16 {
        self.transmit_period
    }

    pub const fn set_transmit_enable(&mut self, value: u16) {
        self.transmit_enable = value;
    }

    #[must_use]
    pub const fn get_transmit_enable(&self) -> u16 {
        self.transmit_enable
    }

    #[must_use]
    pub const fn get_transmit_empty(&self) -> u16 {
        self.transmit_empty as u16
    }

    #[must_use]
    pub const fn get_transmit_full(&self) -> u16 {
        self.transmit_full as u16
    }

    pub fn send(&mut self, value: u16) {
        if self.transmit_queue.len() == QUEUE_SIZE {
            warn!("BTDMP: transmit buffer overrun");
        } else {
            self.transmit_queue.push_back(value);
            self.transmit_empty = false;
            self.transmit_full = self.transmit_queue.len() == QUEUE_SIZE;
        }
    }

    pub fn set_transmit_flush(&mut self, _value: u16) {
        self.transmit_queue.clear();
        self.transmit_empty = true;
        self.transmit_full = false;
    }

    #[must_use]
    pub const fn get_transmit_flush(&self) -> u16 {
        0
    }

    pub const fn set_receive_clock_config(&mut self, value: u16) {
        self.receive_clock_config = value;
    }

    #[must_use]
    pub const fn get_receive_clock_config(&self) -> u16 {
        self.receive_clock_config
    }

    pub const fn set_receive_period(&mut self, value: u16) {
        self.receive_period = value;
    }

    #[must_use]
    pub const fn get_receive_period(&self) -> u16 {
        self.receive_period
    }

    /// `mic_enable_callback` is the first port's: it turns the DSP's mic feed
    /// on or off.
    pub fn set_receive_enable(&mut self, value: u16) {
        self.receive_enable = value;
        if self.num == 0 {
            if self.receive_enable != 0 {
                self.tk.nds.mic.start(MicSource::DsiDsp);
            } else {
                self.tk.nds.mic.stop(MicSource::DsiDsp);
            }
        }
    }

    #[must_use]
    pub const fn get_receive_enable(&self) -> u16 {
        self.receive_enable
    }

    #[must_use]
    pub const fn get_receive_empty(&self) -> u16 {
        // this bit seems to be backwards for the receive FIFO
        // after disabling input, the ucode will wait for it to be cleared
        // TODO verify this on hardware
        !self.receive_empty as u16
    }

    #[must_use]
    pub const fn get_receive_full(&self) -> u16 {
        self.receive_full as u16
    }

    pub fn receive(&mut self) -> u16 {
        if let Some(ret) = self.receive_queue.pop_front() {
            self.receive_empty = self.receive_queue.is_empty();
            self.receive_full = false;
            ret
        } else {
            warn!("BTDMP: receive buffer underrun");
            0
        }
    }

    pub fn set_receive_flush(&mut self, _value: u16) {
        self.receive_queue.clear();
        self.receive_empty = true;
        self.receive_full = false;
    }

    #[must_use]
    pub const fn get_receive_flush(&self) -> u16 {
        0
    }

    /// Nothing: on the DSi the port is synced to the I2S sample clock.
    pub const fn tick(&mut self) {}

    #[must_use]
    pub const fn get_max_skip(&self) -> u64 {
        INFINITY
    }

    pub const fn skip(&mut self, _ticks: u64) {}

    pub fn sample_clock(&mut self, output: &mut [i16; 2], input: i16) {
        if self.transmit_enable != 0 && !self.transmit_queue.is_empty() {
            // An odd sample count reads past the end in the original; the
            // missing half is silence here.
            output[0] = self.transmit_queue.pop_front().unwrap_or(0).cast_signed();
            output[1] = self.transmit_queue.pop_front().unwrap_or(0).cast_signed();

            self.transmit_empty = self.transmit_queue.is_empty();
            self.transmit_full = false;
            if self.transmit_empty {
                self.interrupt();
            }
        } else {
            output[0] = 0;
            output[1] = 0;
        }

        if self.receive_enable != 0 {
            // due to the way the I2S interface works, each mic sample is duplicated
            if self.receive_queue.len() < QUEUE_SIZE {
                self.receive_queue.push_back(input.cast_unsigned());
            }
            if self.receive_queue.len() < QUEUE_SIZE {
                self.receive_queue.push_back(input.cast_unsigned());
            }

            self.receive_empty = false;
            self.receive_full = self.receive_queue.len() == QUEUE_SIZE;
            if self.receive_full {
                self.interrupt();
            }
        }
    }
}
