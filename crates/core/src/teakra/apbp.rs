//! `apbp.h`, `apbp.cpp`: the ARM-DSP mailboxes (the three data channels and
//! the semaphore), one set in each direction.

use super::TeakraPtr;
use crate::savestate::Savestate;

/// `DataChannel`
#[derive(Default)]
struct DataChannel {
    ready: bool,
    data: u16,
    disable_interrupt: u16,
}

impl DataChannel {
    const fn reset(&mut self) {
        self.ready = false;
        self.data = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.bool32(&mut self.ready);
        file.var(&mut self.data);
        file.var(&mut self.disable_interrupt);
    }

    /// Whether the handler is to run.
    const fn send(&mut self, data: u16) -> bool {
        self.ready = true;
        self.data = data;
        self.disable_interrupt == 0
    }

    const fn recv(&mut self) -> u16 {
        self.ready = false;
        self.data
    }
}

/// `Apbp`: 0 from the CPU, 1 from the DSP.
pub struct Apbp {
    pub(crate) tk: TeakraPtr,
    num: u32,
    data_channels: [DataChannel; 3],
    semaphore: u16,
    semaphore_mask: u16,
    semaphore_master_signal: bool,
}

impl Apbp {
    pub(crate) fn new(num: u32) -> Self {
        Self {
            tk: TeakraPtr::unset(),
            num,
            data_channels: Default::default(),
            semaphore: 0,
            semaphore_mask: 0,
            semaphore_master_signal: false,
        }
    }

    pub fn reset(&mut self) {
        self.data_channels.iter_mut().for_each(DataChannel::reset);
        self.semaphore = 0;
        self.semaphore_mask = 0;
        self.semaphore_master_signal = false;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num != 0 { b"TKa1" } else { b"TKa0" });

        for channel in &mut self.data_channels {
            channel.do_savestate(file);
        }
        file.var(&mut self.semaphore);
        file.var(&mut self.semaphore_mask);
        file.bool32(&mut self.semaphore_master_signal);
    }

    pub fn send_data(&mut self, channel: usize, data: u16) {
        if self.data_channels[channel].send(data) {
            let num = self.num;
            self.tk.apbp_data_handler(num, channel);
        }
    }

    pub const fn recv_data(&mut self, channel: usize) -> u16 {
        self.data_channels[channel].recv()
    }

    #[must_use]
    pub const fn peek_data(&self, channel: usize) -> u16 {
        self.data_channels[channel].data
    }

    #[must_use]
    pub const fn is_data_ready(&self, channel: usize) -> bool {
        self.data_channels[channel].ready
    }

    #[must_use]
    pub const fn get_disable_interrupt(&self, channel: usize) -> u16 {
        self.data_channels[channel].disable_interrupt
    }

    pub const fn set_disable_interrupt(&mut self, channel: usize, v: u16) {
        self.data_channels[channel].disable_interrupt = v;
    }

    pub fn set_semaphore(&mut self, bits: u16) {
        self.semaphore |= bits;
        let new_signal = (self.semaphore & !self.semaphore_mask) != 0;
        if new_signal {
            let num = self.num;
            self.tk.apbp_semaphore_handler(num);
        }
        self.semaphore_master_signal = self.semaphore_master_signal || new_signal;
    }

    pub const fn clear_semaphore(&mut self, bits: u16) {
        self.semaphore &= !bits;
        self.semaphore_master_signal = (self.semaphore & !self.semaphore_mask) != 0;
    }

    #[must_use]
    pub const fn get_semaphore(&self) -> u16 {
        self.semaphore
    }

    pub const fn mask_semaphore(&mut self, bits: u16) {
        self.semaphore_mask = bits;
    }

    #[must_use]
    pub const fn get_semaphore_mask(&self) -> u16 {
        self.semaphore_mask
    }

    #[must_use]
    pub const fn is_semaphore_signaled(&self) -> bool {
        self.semaphore_master_signal
    }
}
