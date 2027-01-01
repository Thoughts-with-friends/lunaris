//! `ahbm.h`, `ahbm.cpp`: the DSP's window on the ARM9 bus, in bursts.

use std::collections::VecDeque;

use super::TeakraPtr;
use crate::{logging::warn, savestate::Savestate};

/// `Ahbm::UnitSize`
pub mod unit_size {
    pub const U8: u16 = 0;
    pub const U16: u16 = 1;
    pub const U32: u16 = 2;
}

/// `Ahbm::BurstSize`
pub mod burst_size {
    pub const X1: u16 = 0;
    pub const X4: u16 = 1;
    pub const X8: u16 = 2;
}

/// `Ahbm::Direction`
pub mod direction {
    pub const READ: u16 = 0;
    pub const WRITE: u16 = 1;
}

/// `Ahbm::Channel`
#[derive(Default)]
struct Channel {
    unit_size: u16,
    burst_size: u16,
    direction: u16,
    dma_channel: u16,

    burst_queue: VecDeque<u32>,
    write_burst_start: u32,
}

impl Channel {
    fn get_burst_size(&self) -> usize {
        match self.burst_size {
            burst_size::X1 => 1,
            burst_size::X4 => 4,
            burst_size::X8 => 8,
            other => {
                warn!("Unknown burst size {other:04X}");
                1
            }
        }
    }
}

/// `Ahbm`
pub struct Ahbm {
    pub(crate) tk: TeakraPtr,
    busy_flag: u16,
    channels: [Channel; 3],
}

impl Ahbm {
    pub(crate) fn new() -> Self {
        Self { tk: TeakraPtr::unset(), busy_flag: 0, channels: Default::default() }
    }

    pub fn reset(&mut self) {
        self.busy_flag = 0;
        self.channels = Default::default();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"TKah");

        file.var(&mut self.busy_flag);
        for chan in &mut self.channels {
            file.var(&mut chan.unit_size);
            file.var(&mut chan.burst_size);
            file.var(&mut chan.direction);
            file.var(&mut chan.dma_channel);

            if file.saving() {
                let mut qlen = chan.burst_queue.len() as u8;
                file.var(&mut qlen);
                for val in &mut chan.burst_queue {
                    file.var(val);
                }
            } else {
                chan.burst_queue.clear();
                let mut qlen = 0_u8;
                file.var(&mut qlen);
                for _ in 0..qlen {
                    let mut val = 0_u32;
                    file.var(&mut val);
                    chan.burst_queue.push_back(val);
                }
            }

            file.var(&mut chan.write_burst_start);
        }
    }

    #[must_use]
    pub const fn get_busy_flag(&self) -> u16 {
        self.busy_flag
    }
    pub const fn set_unit_size(&mut self, i: usize, value: u16) {
        self.channels[i].unit_size = value;
    }
    #[must_use]
    pub const fn get_unit_size(&self, i: usize) -> u16 {
        self.channels[i].unit_size
    }
    pub const fn set_burst_size(&mut self, i: usize, value: u16) {
        self.channels[i].burst_size = value;
    }
    #[must_use]
    pub const fn get_burst_size(&self, i: usize) -> u16 {
        self.channels[i].burst_size
    }
    pub const fn set_direction(&mut self, i: usize, value: u16) {
        self.channels[i].direction = value;
    }
    #[must_use]
    pub const fn get_direction(&self, i: usize) -> u16 {
        self.channels[i].direction
    }
    pub const fn set_dma_channel(&mut self, i: usize, value: u16) {
        self.channels[i].dma_channel = value;
    }
    #[must_use]
    pub const fn get_dma_channel(&self, i: usize) -> u16 {
        self.channels[i].dma_channel
    }

    pub fn read16(&mut self, channel: usize, address: u32) -> u16 {
        let value32 = self.read32(channel, address);
        if (address & 1) == 0 { value32 as u16 } else { (value32 >> 16) as u16 }
    }

    pub fn read32(&mut self, channel: usize, address: u32) -> u32 {
        if self.channels[channel].direction != direction::READ {
            warn!("Wrong direction!");
        }

        if self.channels[channel].burst_queue.is_empty() {
            let mut current = address;
            let size = self.channels[channel].get_burst_size();
            for _ in 0..size {
                let mut value = 0_u32;
                match self.channels[channel].unit_size {
                    unit_size::U8 => {
                        value = u32::from(self.tk.nds.arm9_read::<u8>(current));
                        if (current & 1) == 1 {
                            value <<= 8; // this weird bahiviour is hwtested
                        }
                        current = current.wrapping_add(1);
                    }
                    unit_size::U16 => {
                        let current_masked = current & 0xFFFF_FFFE;
                        value = u32::from(self.tk.nds.arm9_read::<u16>(current_masked));
                        current = current.wrapping_add(2);
                    }
                    unit_size::U32 => {
                        let current_masked = current & 0xFFFF_FFFC;
                        value = self.tk.nds.arm9_read::<u32>(current_masked);
                        current = current.wrapping_add(4);
                    }
                    other => warn!("Unknown unit size {other:04X}"),
                }
                self.channels[channel].burst_queue.push_back(value);
            }
        }

        self.channels[channel].burst_queue.pop_front().unwrap_or(0)
    }

    pub fn write16(&mut self, channel: usize, address: u32, value: u16) {
        self.write_internal(channel, address, u32::from(value));
    }

    pub fn write32(&mut self, channel: usize, address: u32, mut value: u32) {
        if (address & 1) == 1 {
            value >>= 16; // this weird behaviour is hwtested
        }
        self.write_internal(channel, address, value);
    }

    fn write_internal(&mut self, channel: usize, address: u32, value: u32) {
        if self.channels[channel].direction != direction::WRITE {
            warn!("Wrong direction!");
        }

        if self.channels[channel].burst_queue.is_empty() {
            self.channels[channel].write_burst_start = address;
        }

        self.channels[channel].burst_queue.push_back(value);
        if self.channels[channel].burst_queue.len() < self.channels[channel].get_burst_size() {
            return;
        }
        let mut current = self.channels[channel].write_burst_start;
        while let Some(value32) = self.channels[channel].burst_queue.pop_front() {
            match self.channels[channel].unit_size {
                unit_size::U8 => {
                    // this weird behaviour is hwtested
                    let value8 =
                        if (current & 1) == 1 { (value32 >> 8) as u8 } else { value32 as u8 };
                    self.tk.nds.arm9_write::<u8>(current, value8);
                    current = current.wrapping_add(1);
                }
                unit_size::U16 => {
                    let c0 = current & 0xFFFF_FFFE;
                    let c1 = c0.wrapping_add(1);
                    if c0 >= current {
                        self.tk.nds.arm9_write::<u16>(c0, value32 as u16);
                    } else {
                        self.tk.nds.arm9_write::<u8>(c1, (value32 >> 8) as u8);
                    }
                    current = current.wrapping_add(2);
                }
                unit_size::U32 => {
                    let c0 = current & 0xFFFF_FFFC;
                    let c1 = c0.wrapping_add(1);
                    let c2 = c0.wrapping_add(2);
                    let c3 = c0.wrapping_add(3);

                    if c0 >= current && c1 >= current && c2 >= current {
                        self.tk.nds.arm9_write::<u32>(c0, value32);
                    } else if c2 >= current {
                        if c1 >= current {
                            self.tk.nds.arm9_write::<u8>(c1, (value32 >> 8) as u8);
                        }
                        self.tk.nds.arm9_write::<u16>(c2, (value32 >> 16) as u16);
                    } else {
                        self.tk.nds.arm9_write::<u8>(c3, (value32 >> 24) as u8);
                    }

                    current = current.wrapping_add(4);
                }
                other => warn!("Unknown unit size {other:04X}"),
            }
        }
    }

    #[must_use]
    pub fn get_channel_for_dma(&self, dma_channel: u16) -> usize {
        for (channel, chan) in self.channels.iter().enumerate() {
            if chan.dma_channel.wrapping_shr(u32::from(dma_channel)) & 1 != 0 {
                return channel;
            }
        }
        warn!("Could not find AHBM channel for DMA channel {dma_channel:04X}");
        0
    }
}
