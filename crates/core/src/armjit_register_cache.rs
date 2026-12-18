//! `ARMJIT_RegisterCache.h`: which ARM registers live in which host registers
//! over a block.
//!
//! melonDS's template calls back into the compiler to load and save; here the
//! emitter and the block's `R15` are passed in instead, and the block's
//! instructions are borrowed for the one call that looks ahead.

use crate::{
    armjit::FetchedInstr,
    armjit_x64::{
        emitter::{Emitter, X64Reg},
        load_reg, save_reg,
    },
    logging::error,
};

/// Iterate the set bits of a register mask, lowest first.
pub fn bits(mut set: u32) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let bit = set.trailing_zeros();
        set &= set.wrapping_sub(1);
        Some(bit)
    })
}

pub struct RegisterCache {
    pub mapping: [Option<X64Reg>; 16],
    pub literal_values: [u32; 16],

    pub literals_loaded: u16,
    pub native_regs_used: u32,
    pub loaded_regs: u16,
    pub dirty_regs: u16,

    pub pc_allocatable_as_src: u16,

    pub instrs_count: usize,
}

impl Default for RegisterCache {
    fn default() -> Self {
        Self::new(0, false)
    }
}

impl RegisterCache {
    #[must_use]
    pub const fn new(instrs_count: usize, pc_allocatable_as_src: bool) -> Self {
        Self {
            mapping: [None; 16],
            literal_values: [0; 16],
            literals_loaded: 0,
            native_regs_used: 0,
            loaded_regs: 0,
            dirty_regs: 0,
            pc_allocatable_as_src: !(if pc_allocatable_as_src { 0 } else { 1 << 15 }),
            instrs_count,
        }
    }

    fn mapped(&self, reg: u32) -> X64Reg {
        self.mapping[reg as usize].unwrap_or_else(|| panic!("JIT bug: r{reg} is not loaded"))
    }

    pub fn unload_register(&mut self, emit: &mut Emitter, reg: u32) {
        let native = self.mapped(reg);

        if self.dirty_regs & (1 << reg) != 0 {
            save_reg(emit, reg, native);
        }

        self.dirty_regs &= !(1 << reg);
        self.loaded_regs &= !(1 << reg);
        self.native_regs_used &= !(1 << native);
        self.mapping[reg as usize] = None;
    }

    pub fn load_register(&mut self, emit: &mut Emitter, r15: u32, reg: u32, load_value: bool) {
        assert!(self.mapping[reg as usize].is_none(), "JIT bug: r{reg} is already loaded");
        for &native in NATIVE_REG_ALLOC_ORDER {
            if self.native_regs_used & (1 << native) == 0 {
                self.mapping[reg as usize] = Some(native);
                self.native_regs_used |= 1 << native;
                self.loaded_regs |= 1 << reg;

                if load_value {
                    load_reg(emit, r15, reg, native);
                }

                return;
            }
        }

        error!("this is a JIT bug! LoadRegister failed");
        std::process::abort();
    }

    pub const fn put_literal(&mut self, reg: u32, val: u32) {
        self.literals_loaded |= 1 << reg;
        self.literal_values[reg as usize] = val;
    }

    pub const fn unload_literal(&mut self, reg: u32) {
        self.literals_loaded &= !(1 << reg);
    }

    #[must_use]
    pub const fn is_literal(&self, reg: u32) -> bool {
        self.literals_loaded & (1 << reg) != 0
    }

    pub fn prepare_exit(&self, emit: &mut Emitter) {
        for reg in bits(self.dirty_regs.into()) {
            save_reg(emit, reg, self.mapped(reg));
        }
    }

    pub fn flush(&mut self, emit: &mut Emitter) {
        for reg in bits(self.loaded_regs.into()) {
            self.unload_register(emit, reg);
        }
        self.literals_loaded = 0;
    }

    pub fn prepare(
        &mut self,
        emit: &mut Emitter,
        r15: u32,
        instrs: &[FetchedInstr],
        thumb: bool,
        i: usize,
    ) {
        let instr = &instrs[i];

        if self.loaded_regs & (1 << 15) != 0 {
            self.unload_register(emit, 15);
        }

        for reg in bits((self.literals_loaded & instr.info.dst_regs).into()) {
            self.unload_literal(reg);
        }

        let mut future_needed: u16 = 0;
        let mut ranking = [0i32; 16];
        for later in &instrs[i..self.instrs_count] {
            let regs_needed = (later.info.src_regs & !(1 << 15)) | later.info.dst_regs;
            future_needed |= regs_needed;
            for reg in bits((regs_needed & !later.info.not_strictly_needed).into()) {
                ranking[reg as usize] = ranking[reg as usize].wrapping_add(1);
            }
        }

        // we'll unload all registers which are never used again
        for reg in bits((self.loaded_regs & !future_needed).into()) {
            self.unload_register(emit, reg);
        }

        let necessary_regs = ((instr.info.src_regs & self.pc_allocatable_as_src)
            | instr.info.dst_regs)
            & !instr.info.not_strictly_needed;
        let need_to_be_loaded = necessary_regs & !self.loaded_regs;
        if need_to_be_loaded != 0 {
            let needed_count = need_to_be_loaded.count_ones();
            while self.loaded_regs.count_ones().wrapping_add(needed_count) > NATIVE_REGS_AVAILABLE {
                let mut least_reg = None;
                let mut rank = 1000;
                for reg in bits(self.loaded_regs.into()) {
                    if (1 << reg) & necessary_regs == 0 && ranking[reg as usize] < rank {
                        least_reg = Some(reg);
                        rank = ranking[reg as usize];
                    }
                }

                let least_reg = least_reg.expect("JIT bug: no register to unload");
                self.unload_register(emit, least_reg);
            }

            // we don't need to load a value which is always going to be overwritten
            let need_value_loaded =
                if thumb || instr.cond() >= 0xE { instr.info.src_regs } else { need_to_be_loaded };
            for reg in bits(need_to_be_loaded.into()) {
                self.load_register(emit, r15, reg, need_value_loaded & (1 << reg) != 0);
            }
        }
        {
            let load_regs = instr.info.not_strictly_needed & future_needed & !self.loaded_regs;
            let loaded = self.loaded_regs.count_ones();
            if load_regs != 0 && loaded < NATIVE_REGS_AVAILABLE {
                let mut left = NATIVE_REGS_AVAILABLE.wrapping_sub(loaded);
                for reg in bits(load_regs.into()) {
                    if left == 0 {
                        break;
                    }
                    left = left.wrapping_sub(1);

                    let load_value =
                        !(thumb || instr.cond() >= 0xE) || (1 << reg) & instr.info.src_regs != 0;
                    self.load_register(emit, r15, reg, load_value);
                }
            }
        }

        self.dirty_regs |= (self.loaded_regs & instr.info.dst_regs) & !(1 << 15);
    }
}

#[cfg(windows)]
pub const NATIVE_REG_ALLOC_ORDER: &[X64Reg] = {
    use crate::armjit_x64::emitter::{R10, R11, R12, R13, R14, RBX, RDI, RSI};
    &[
        RBX, RSI, RDI, R12, R13, R14, // callee saved
        R10, R11, // caller saved
    ]
};
#[cfg(not(windows))]
pub const NATIVE_REG_ALLOC_ORDER: &[X64Reg] = {
    use crate::armjit_x64::emitter::{R9, R10, R11, R12, R13, R14, RBX};
    &[
        RBX, R12, R13, R14, // callee saved, this is sad
        R9, R10, R11, // caller saved
    ]
};

#[cfg(windows)]
pub const NATIVE_REGS_AVAILABLE: u32 = 8;
#[cfg(not(windows))]
pub const NATIVE_REGS_AVAILABLE: u32 = 7;
