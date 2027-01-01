// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `debug/GdbArch.h`: the registers as GDB numbers them.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Register {
    R0,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
    R8,
    R9,
    R10,
    R11,
    R12,
    Sp,
    Lr,
    Pc,

    Cpsr,
    SpUsr,
    LrUsr,

    R8Fiq,
    R9Fiq,
    R10Fiq,
    R11Fiq,
    R12Fiq,

    SpFiq,
    LrFiq,
    SpIrq,
    LrIrq,
    SpSvc,
    LrSvc,
    SpAbt,
    LrAbt,
    SpUnd,
    LrUnd,

    SpsrFiq,
    SpsrIrq,
    SpsrSvc,
    SpsrAbt,
    SpsrUnd,
}

pub const GDB_ARCH_N_REG: usize = 39;

impl Register {
    const ALL: [Self; GDB_ARCH_N_REG] = [
        Self::R0,
        Self::R1,
        Self::R2,
        Self::R3,
        Self::R4,
        Self::R5,
        Self::R6,
        Self::R7,
        Self::R8,
        Self::R9,
        Self::R10,
        Self::R11,
        Self::R12,
        Self::Sp,
        Self::Lr,
        Self::Pc,
        Self::Cpsr,
        Self::SpUsr,
        Self::LrUsr,
        Self::R8Fiq,
        Self::R9Fiq,
        Self::R10Fiq,
        Self::R11Fiq,
        Self::R12Fiq,
        Self::SpFiq,
        Self::LrFiq,
        Self::SpIrq,
        Self::LrIrq,
        Self::SpSvc,
        Self::LrSvc,
        Self::SpAbt,
        Self::LrAbt,
        Self::SpUnd,
        Self::LrUnd,
        Self::SpsrFiq,
        Self::SpsrIrq,
        Self::SpsrSvc,
        Self::SpsrAbt,
        Self::SpsrUnd,
    ];

    /// GDB's number `n`, if there is such a register.
    #[must_use]
    pub const fn from_index(n: usize) -> Option<Self> {
        if n < GDB_ARCH_N_REG { Some(Self::ALL[n]) } else { None }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_match_the_enum() {
        for (i, reg) in Register::ALL.iter().enumerate() {
            assert_eq!(reg.index(), i);
            assert_eq!(Register::from_index(i), Some(*reg));
        }
        assert_eq!(Register::from_index(GDB_ARCH_N_REG), None);
    }
}
