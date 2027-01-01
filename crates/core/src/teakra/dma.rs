//! `dma.h`, `dma.cpp`: the DSP's DMA, between its data memory and the ARM9
//! bus ([`super::ahbm`]). A transfer runs whole when it starts.

use super::TeakraPtr;
use crate::{logging::warn, savestate::Savestate};

/// `Dma::Channel`
#[derive(Default, Clone, Copy)]
struct Channel {
    addr_src_low: u16,
    addr_src_high: u16,
    addr_dst_low: u16,
    addr_dst_high: u16,
    size0: u16,
    size1: u16,
    size2: u16,
    src_step0: u16,
    dst_step0: u16,
    src_step1: u16,
    dst_step1: u16,
    src_step2: u16,
    dst_step2: u16,
    src_space: u16,
    dst_space: u16,
    dword_mode: u16,
    y: u16,
    z: u16,

    current_src: u32,
    current_dst: u32,
    counter0: u16,
    counter1: u16,
    counter2: u16,
    running: u16,
    ahbm_channel: u16,
}

impl Channel {
    const fn start(&mut self) {
        self.running = 1;
        self.current_src = self.addr_src_low as u32 | ((self.addr_src_high as u32) << 16);
        self.current_dst = self.addr_dst_low as u32 | ((self.addr_dst_high as u32) << 16);
        self.counter0 = 0;
        self.counter1 = 0;
        self.counter2 = 0;
    }
}

/// `Dma`
pub struct Dma {
    pub(crate) tk: TeakraPtr,
    enable_channel: u16,
    active_channel: u16,
    channels: [Channel; 8],
}

impl Dma {
    pub(crate) fn new() -> Self {
        Self {
            tk: TeakraPtr::unset(),
            enable_channel: 0,
            active_channel: 0,
            channels: [Channel::default(); 8],
        }
    }

    pub fn reset(&mut self) {
        self.enable_channel = 0;
        self.active_channel = 0;
        self.channels = [Channel::default(); 8];
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"TKdm");

        file.var(&mut self.enable_channel);
        file.var(&mut self.active_channel);
        for chan in &mut self.channels {
            file.var(&mut chan.addr_src_low);
            file.var(&mut chan.addr_src_high);
            file.var(&mut chan.addr_dst_low);
            file.var(&mut chan.addr_dst_high);
            file.var(&mut chan.size0);
            file.var(&mut chan.size1);
            file.var(&mut chan.size2);
            file.var(&mut chan.src_step0);
            file.var(&mut chan.dst_step0);
            file.var(&mut chan.src_step1);
            file.var(&mut chan.dst_step1);
            file.var(&mut chan.src_step2);
            file.var(&mut chan.dst_step2);
            file.var(&mut chan.src_space);
            file.var(&mut chan.dst_space);
            file.var(&mut chan.dword_mode);
            file.var(&mut chan.y);
            file.var(&mut chan.z);

            file.var(&mut chan.current_src);
            file.var(&mut chan.current_dst);
            file.var(&mut chan.counter0);
            file.var(&mut chan.counter1);
            file.var(&mut chan.counter2);
            file.var(&mut chan.running);
            file.var(&mut chan.ahbm_channel);
        }
    }

    pub fn enable_channel(&mut self, value: u16) {
        let chk = value & !self.enable_channel;
        for i in 0..8_u16 {
            if chk & (1 << i) != 0 {
                self.do_dma(i);
            }
        }
        self.enable_channel = value;
    }
    #[must_use]
    pub const fn get_channel_enabled(&self) -> u16 {
        self.enable_channel
    }

    /// The original indexes its 8 channels with this unchecked; only the low
    /// 3 bits select one here.
    pub const fn activate_channel(&mut self, value: u16) {
        self.active_channel = value;
    }
    #[must_use]
    pub const fn get_active_channel(&self) -> u16 {
        self.active_channel
    }

    pub const fn set_addr_src_low(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].addr_src_low = value;
    }
    #[must_use]
    pub const fn get_addr_src_low(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].addr_src_low
    }

    pub const fn set_addr_src_high(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].addr_src_high = value;
    }
    #[must_use]
    pub const fn get_addr_src_high(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].addr_src_high
    }

    pub const fn set_addr_dst_low(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].addr_dst_low = value;
    }
    #[must_use]
    pub const fn get_addr_dst_low(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].addr_dst_low
    }

    pub const fn set_addr_dst_high(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].addr_dst_high = value;
    }
    #[must_use]
    pub const fn get_addr_dst_high(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].addr_dst_high
    }

    pub const fn set_size0(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].size0 = value;
    }
    #[must_use]
    pub const fn get_size0(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].size0
    }

    pub const fn set_size1(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].size1 = value;
    }
    #[must_use]
    pub const fn get_size1(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].size1
    }

    pub const fn set_size2(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].size2 = value;
    }
    #[must_use]
    pub const fn get_size2(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].size2
    }

    pub const fn set_src_step0(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].src_step0 = value;
    }
    #[must_use]
    pub const fn get_src_step0(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].src_step0
    }

    pub const fn set_dst_step0(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].dst_step0 = value;
    }
    #[must_use]
    pub const fn get_dst_step0(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].dst_step0
    }

    pub const fn set_src_step1(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].src_step1 = value;
    }
    #[must_use]
    pub const fn get_src_step1(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].src_step1
    }

    pub const fn set_dst_step1(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].dst_step1 = value;
    }
    #[must_use]
    pub const fn get_dst_step1(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].dst_step1
    }

    pub const fn set_src_step2(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].src_step2 = value;
    }
    #[must_use]
    pub const fn get_src_step2(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].src_step2
    }

    pub const fn set_dst_step2(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].dst_step2 = value;
    }
    #[must_use]
    pub const fn get_dst_step2(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].dst_step2
    }

    pub const fn set_src_space(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].src_space = value;
    }
    #[must_use]
    pub const fn get_src_space(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].src_space
    }

    pub const fn set_dst_space(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].dst_space = value;
    }
    #[must_use]
    pub const fn get_dst_space(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].dst_space
    }

    pub const fn set_dword_mode(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].dword_mode = value;
    }
    #[must_use]
    pub const fn get_dword_mode(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].dword_mode
    }

    pub const fn set_y(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].y = value;
    }
    #[must_use]
    pub const fn get_y(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].y
    }

    pub fn set_z(&mut self, value: u16) {
        self.channels[self.active_channel as usize & 7].z = value;

        if value == 0x40C0 {
            self.do_dma(self.active_channel & 7);
        }
    }
    #[must_use]
    pub const fn get_z(&self) -> u16 {
        self.channels[self.active_channel as usize & 7].z
    }

    pub fn do_dma(&mut self, channel: u16) {
        let c = usize::from(channel);
        self.channels[c].start();

        self.channels[c].ahbm_channel = self.tk.ahbm.get_channel_for_dma(channel) as u16;

        // TODO: actually Tick this according to global Tick;
        while self.channels[c].running != 0 {
            self.tick(c);
        }

        // interrupt_handler
        self.tk.icu.trigger_single(0xF);
    }

    /// `Dma::Channel::Tick`
    fn tick(&mut self, c: usize) {
        const DATA_MEMORY_OFFSET: u32 = 0x20000;
        let ch = self.channels[c];
        let ahbm_channel = usize::from(ch.ahbm_channel);
        if ch.dword_mode != 0 {
            let mut value = 0_u32;
            match ch.src_space {
                0 => {
                    let l = ch.current_src & 0xFFFF_FFFE;
                    let h = ch.current_src | 1;
                    value = u32::from(
                        self.tk.shared_memory_read_word(DATA_MEMORY_OFFSET.wrapping_add(l)),
                    ) | (u32::from(
                        self.tk.shared_memory_read_word(DATA_MEMORY_OFFSET.wrapping_add(h)),
                    ) << 16);
                }
                1 => warn!("Unimplemented MMIO space"),
                7 => value = self.tk.ahbm.read32(ahbm_channel, ch.current_src),
                other => warn!("Unknown SrcSpace {other:04X}"),
            }

            match ch.dst_space {
                0 => {
                    let l = ch.current_dst & 0xFFFF_FFFE;
                    let h = ch.current_dst | 1;
                    self.tk
                        .shared_memory_write_word(DATA_MEMORY_OFFSET.wrapping_add(l), value as u16);
                    self.tk.shared_memory_write_word(
                        DATA_MEMORY_OFFSET.wrapping_add(h),
                        (value >> 16) as u16,
                    );
                }
                1 => warn!("Unimplemented MMIO space"),
                7 => self.tk.ahbm.write32(ahbm_channel, ch.current_dst, value),
                other => warn!("Unknown DstSpace {other:04X}"),
            }

            self.channels[c].counter0 = ch.counter0.wrapping_add(2);
        } else {
            let mut value = 0_u16;
            match ch.src_space {
                0 => {
                    value = self
                        .tk
                        .shared_memory_read_word(DATA_MEMORY_OFFSET.wrapping_add(ch.current_src))
                }
                1 => warn!("Unimplemented MMIO space"),
                7 => value = self.tk.ahbm.read16(ahbm_channel, ch.current_src),
                other => warn!("Unknown SrcSpace {other:04X}"),
            }

            match ch.dst_space {
                0 => self.tk.shared_memory_write_word(
                    DATA_MEMORY_OFFSET.wrapping_add(ch.current_dst),
                    value,
                ),
                1 => warn!("Unimplemented MMIO space"),
                7 => self.tk.ahbm.write16(ahbm_channel, ch.current_dst, value),
                other => warn!("Unknown DstSpace {other:04X}"),
            }

            self.channels[c].counter0 = ch.counter0.wrapping_add(1);
        }

        let ch = &mut self.channels[c];
        if ch.counter0 >= ch.size0 {
            ch.counter0 = 0;
            ch.counter1 = ch.counter1.wrapping_add(1);
            if ch.counter1 >= ch.size1 {
                ch.counter1 = 0;
                ch.counter2 = ch.counter2.wrapping_add(1);
                if ch.counter2 >= ch.size2 {
                    ch.running = 0;
                } else {
                    ch.current_src = ch.current_src.wrapping_add(u32::from(ch.src_step2));
                    ch.current_dst = ch.current_dst.wrapping_add(u32::from(ch.dst_step2));
                }
            } else {
                ch.current_src = ch.current_src.wrapping_add(u32::from(ch.src_step1));
                ch.current_dst = ch.current_dst.wrapping_add(u32::from(ch.dst_step1));
            }
        } else {
            ch.current_src = ch.current_src.wrapping_add(u32::from(ch.src_step0));
            ch.current_dst = ch.current_dst.wrapping_add(u32::from(ch.dst_step0));
        }
    }
}
