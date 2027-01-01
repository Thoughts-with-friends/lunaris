//! `timer.h`, `timer.cpp`: the DSP's two timers.

use super::{TeakraPtr, core_timing::INFINITY};
use crate::{logging::error, savestate::Savestate};

/// `Timer::CountMode`, as the MMIO writes it (values above 3 are kept, as the
/// original keeps them, and counted as nothing).
pub mod count_mode {
    pub const SINGLE: u16 = 0;
    pub const AUTO_RESTART: u16 = 1;
    pub const FREE_RUNNING: u16 = 2;
    pub const EVENT_COUNT: u16 = 3;
}

/// `Timer`
pub struct Timer {
    pub(crate) tk: TeakraPtr,
    num: u32,

    pub update_mmio: u16,
    pub pause: u16,
    pub count_mode: u16,
    pub scale: u16,

    pub start_high: u16,
    pub start_low: u16,
    pub counter: u32,
    pub counter_high: u16,
    pub counter_low: u16,
}

impl Timer {
    pub(crate) const fn new(num: u32) -> Self {
        Self {
            tk: TeakraPtr::unset(),
            num,
            update_mmio: 0,
            pause: 0,
            count_mode: count_mode::SINGLE,
            scale: 0,
            start_high: 0,
            start_low: 0,
            counter: 0,
            counter_high: 0,
            counter_low: 0,
        }
    }

    pub const fn reset(&mut self) {
        self.update_mmio = 0;
        self.pause = 0;
        self.count_mode = count_mode::SINGLE;
        self.scale = 0;

        self.start_high = 0;
        self.start_low = 0;
        self.counter = 0;
        self.counter_high = 0;
        self.counter_low = 0;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num != 0 { b"TKt1" } else { b"TKt0" });

        file.var(&mut self.update_mmio);
        file.var(&mut self.pause);
        file.var(&mut self.count_mode);
        file.var(&mut self.scale);

        file.var(&mut self.start_high);
        file.var(&mut self.start_low);
        file.var(&mut self.counter);
        file.var(&mut self.counter_high);
        file.var(&mut self.counter_low);
    }

    /// `interrupt_handler`: timer 0 is IRQ 0xA, timer 1 IRQ 0x9.
    fn interrupt(&mut self) {
        let irq = if self.num == 0 { 0xA } else { 0x9 };
        self.tk.icu.trigger_single(irq);
    }

    const fn start(&self) -> u32 {
        (self.start_high as u32) << 16 | self.start_low as u32
    }

    pub fn restart(&mut self) {
        if self.count_mode >= 4 {
            error!("Teakra: timer count mode {} is unknown", self.count_mode);
        }
        if self.count_mode != count_mode::FREE_RUNNING {
            self.counter = self.start();
            self.update_mmio();
        }
    }

    pub fn tick(&mut self) {
        if self.count_mode >= 4 || self.scale != 0 {
            error!("Teakra: timer mode {} scale {} is unknown", self.count_mode, self.scale);
        }
        if self.pause != 0 {
            return;
        }
        if self.count_mode == count_mode::EVENT_COUNT {
            return;
        }
        if self.counter == 0 {
            if self.count_mode == count_mode::AUTO_RESTART {
                self.restart();
            } else if self.count_mode == count_mode::FREE_RUNNING {
                self.counter = 0xFFFF_FFFF;
                self.update_mmio();
            }
        } else {
            self.counter = self.counter.wrapping_sub(1);
            self.update_mmio();
            if self.counter == 0 {
                self.interrupt();
            }
        }
    }

    pub fn tick_event(&mut self) {
        if self.pause != 0 {
            return;
        }
        if self.count_mode != count_mode::EVENT_COUNT {
            return;
        }
        if self.counter == 0 {
            return;
        }
        self.counter = self.counter.wrapping_sub(1);
        self.update_mmio();
        if self.counter == 0 {
            self.interrupt();
        }
    }

    const fn update_mmio(&mut self) {
        if self.update_mmio == 0 {
            return;
        }
        self.counter_high = (self.counter >> 16) as u16;
        self.counter_low = self.counter as u16;
    }

    #[must_use]
    pub const fn get_max_skip(&self) -> u64 {
        if self.pause != 0 || self.count_mode == count_mode::EVENT_COUNT {
            return INFINITY;
        }

        if self.counter == 0 {
            return if self.count_mode == count_mode::AUTO_RESTART {
                self.start() as u64
            } else if self.count_mode == count_mode::FREE_RUNNING {
                0xFFFF_FFFF
            } else {
                // Single
                INFINITY
            };
        }

        self.counter.wrapping_sub(1) as u64
    }

    pub const fn skip(&mut self, ticks: u64) {
        if self.pause != 0 || self.count_mode == count_mode::EVENT_COUNT {
            return;
        }

        if self.counter == 0 {
            let reset = if self.count_mode == count_mode::AUTO_RESTART {
                self.start()
            } else if self.count_mode == count_mode::FREE_RUNNING {
                0xFFFF_FFFF
            } else {
                return;
            };
            self.counter = reset.wrapping_sub((ticks as u32).wrapping_sub(1));
        } else {
            self.counter = self.counter.wrapping_sub(ticks as u32);
        }

        self.update_mmio();
    }
}
