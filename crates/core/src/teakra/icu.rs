//! `icu.h`: the interrupt control unit, which routes the 16 IRQ lines to the
//! core's three interrupts and its vectored one.

use super::TeakraPtr;
use crate::savestate::Savestate;

/// `ICU`
pub struct Icu {
    pub(crate) tk: TeakraPtr,

    pub vector_low: [u16; 16],
    pub vector_high: [u16; 16],
    pub vector_context_switch: [u16; 16],

    request: u16,
    enabled: [u16; 3],
    vectored_enabled: u16,
}

impl Icu {
    pub(crate) const fn new() -> Self {
        Self {
            tk: TeakraPtr::unset(),
            vector_low: [0; 16],
            vector_high: [0; 16],
            vector_context_switch: [0; 16],
            request: 0,
            enabled: [0; 3],
            vectored_enabled: 0,
        }
    }

    pub const fn reset(&mut self) {
        self.request = 0;
        self.enabled = [0; 3];
        self.vectored_enabled = 0;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"TKiu");

        file.var(&mut self.request);
        file.var(&mut self.enabled[0]);
        file.var(&mut self.enabled[1]);
        file.var(&mut self.enabled[2]);
        file.var(&mut self.vectored_enabled);
    }

    #[must_use]
    pub const fn get_request(&self) -> u16 {
        self.request
    }

    pub const fn acknowledge(&mut self, irq_bits: u16) {
        self.request &= !irq_bits;
    }

    #[must_use]
    pub const fn get_acknowledge(&self) -> u16 {
        0
    }

    pub fn trigger(&mut self, irq_bits: u16) {
        self.request |= irq_bits;
        for irq in 0..16_u32 {
            if irq_bits.wrapping_shr(irq) & 1 == 0 {
                continue;
            }
            for interrupt in 0..3_u32 {
                if self.enabled[interrupt as usize].wrapping_shr(irq) & 1 != 0 {
                    self.tk.processor.signal_interrupt(interrupt);
                }
            }
            if self.vectored_enabled.wrapping_shr(irq) & 1 != 0 {
                let address = self.get_vector(irq);
                let context_switch = self.vector_context_switch[irq as usize] != 0;
                self.tk.processor.signal_vectored_interrupt(address, context_switch);
            }
        }
    }

    #[must_use]
    pub const fn get_trigger(&self) -> u16 {
        0
    }

    pub fn trigger_single(&mut self, irq: u32) {
        self.trigger(1_u16.wrapping_shl(irq));
    }

    pub const fn set_enable(&mut self, interrupt_index: usize, irq_bits: u16) {
        self.enabled[interrupt_index] = irq_bits;
    }

    pub const fn set_enable_vectored(&mut self, irq_bits: u16) {
        self.vectored_enabled = irq_bits;
    }

    #[must_use]
    pub const fn get_enable(&self, interrupt_index: usize) -> u16 {
        self.enabled[interrupt_index]
    }

    #[must_use]
    pub const fn get_enable_vectored(&self) -> u16 {
        self.vectored_enabled
    }

    #[must_use]
    pub const fn get_vector(&self, irq: u32) -> u32 {
        self.vector_low[irq as usize] as u32 | ((self.vector_high[irq as usize] as u32) << 16)
    }
}
