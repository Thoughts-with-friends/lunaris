//! `operand.h`: the operands the decoder pulls out of an opcode, and the
//! names they stand for.
//!
//! An operand keeps its raw bits (`storage`); an enumerated one names them
//! through its table, as `EnumOperand` does.

#![allow(non_camel_case_types, reason = "the names are the original's")]

use super::common_types::sign_extend16;
use super::common_types::sign_extend32;

/// `Operand<bits>`: what the decoder builds from an opcode's bits.
pub trait Operand: Copy {
    const BITS: u32;
    fn from_storage(storage: u16) -> Self;
}

/// Declare an operand of `bits` bits.
macro_rules! operand {
    ($name:ident, $bits:expr) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name(pub u16);
        impl Operand for $name {
            const BITS: u32 = $bits;
            fn from_storage(storage: u16) -> Self {
                Self(storage)
            }
        }
    };
}

/// Declare an enumerated operand: its bits index `names`.
macro_rules! enum_operand {
    ($name:ident, $t:ident, $bits:expr, [$($v:ident),* $(,)?]) => {
        operand!($name, $bits);
        impl $name {
            const VALUES: &'static [$t] = &[$($t::$v),*];
            #[must_use]
            pub const fn name(self) -> $t {
                Self::VALUES[self.0 as usize]
            }
        }
    };
}

/// Declare an operand whose bits are the enum's value, as `EnumAllOperand`.
macro_rules! enum_all_operand {
    ($name:ident, $t:ident, $bits:expr) => {
        operand!($name, $bits);
        impl $name {
            #[must_use]
            pub const fn name(self) -> $t {
                $t::from_u16(self.0)
            }
        }
    };
}

/// `RegName`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegName {
    a0,
    a0l,
    a0h,
    a0e,
    a1,
    a1l,
    a1h,
    a1e,
    b0,
    b0l,
    b0h,
    b0e,
    b1,
    b1l,
    b1h,
    b1e,
    r0,
    r1,
    r2,
    r3,
    r4,
    r5,
    r6,
    r7,
    y0,
    p,
    pc,
    sp,
    sv,
    lc,
    ar0,
    ar1,
    arp0,
    arp1,
    arp2,
    arp3,
    ext0,
    ext1,
    ext2,
    ext3,
    stt0,
    stt1,
    stt2,
    st0,
    st1,
    st2,
    cfgi,
    cfgj,
    mod0,
    mod1,
    mod2,
    mod3,
    undefine,
}

enum_operand!(
    Register,
    RegName,
    5,
    [
        r0, r1, r2, r3, r4, r5, r7, y0, st0, st1, st2, p, pc, sp, cfgi, cfgj, b0h, b1h, b0l, b1l,
        ext0, ext1, ext2, ext3, a0, a1, a0l, a1l, a0h, a1h, lc, sv
    ]
);
enum_operand!(Ax, RegName, 1, [a0, a1]);
enum_operand!(Axl, RegName, 1, [a0l, a1l]);
enum_operand!(Axh, RegName, 1, [a0h, a1h]);
enum_operand!(Bx, RegName, 1, [b0, b1]);
enum_operand!(Bxl, RegName, 1, [b0l, b1l]);
enum_operand!(Bxh, RegName, 1, [b0h, b1h]);
enum_operand!(Ab, RegName, 2, [b0, b1, a0, a1]);
enum_operand!(Abl, RegName, 2, [b0l, b1l, a0l, a1l]);
enum_operand!(Abh, RegName, 2, [b0h, b1h, a0h, a1h]);
enum_operand!(Abe, RegName, 2, [b0e, b1e, a0e, a1e]);
enum_operand!(Ablh, RegName, 3, [b0l, b0h, b1l, b1h, a0l, a0h, a1l, a1h]);
enum_operand!(RnOld, RegName, 3, [r0, r1, r2, r3, r4, r5, r7, y0]);
enum_operand!(Rn, RegName, 3, [r0, r1, r2, r3, r4, r5, r6, r7]);
enum_operand!(R45, RegName, 1, [r4, r5]);
enum_operand!(R0123, RegName, 2, [r0, r1, r2, r3]);
enum_operand!(
    ArArpSttMod,
    RegName,
    4,
    [
        ar0, ar1, arp0, arp1, arp2, arp3, undefine, undefine, stt0, stt1, stt2, undefine, mod0,
        mod1, mod2, mod3
    ]
);
enum_operand!(ArArp, RegName, 3, [ar0, ar1, arp0, arp1, arp2, arp3, undefine, undefine]);
enum_operand!(SttMod, RegName, 3, [stt0, stt1, stt2, undefine, mod0, mod1, mod2, mod3]);
enum_operand!(Ar, RegName, 1, [ar0, ar1]);
enum_operand!(Arp, RegName, 2, [arp0, arp1, arp2, arp3]);

impl Register {
    /// only used in mov(Register, Register)
    #[must_use]
    pub const fn get_name_for_mov_from_p(self) -> RegName {
        if self.0 & 1 != 0 { RegName::a1 } else { RegName::a0 }
    }
}

operand!(Px, 1);
impl Px {
    #[must_use]
    pub const fn new(index: u16) -> Self {
        Self(index)
    }
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }
}

impl Rn {
    #[must_use]
    pub const fn new(index: u16) -> Self {
        Self(index)
    }
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }
}

impl R45 {
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0.wrapping_add(4)
    }
}

impl R0123 {
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }
}

impl Ar {
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }
}

impl Arp {
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }
}

/// `SwapTypeValue`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwapTypeValue {
    a0b0,
    a0b1,
    a1b0,
    a1b1,
    a0b0a1b1,
    a0b1a1b0,
    a0b0a1,
    a0b1a1,
    a1b0a0,
    a1b1a0,
    b0a0b1,
    b0a1b1,
    b1a0b0,
    b1a1b0,
    reserved0,
    reserved1,
}

impl SwapTypeValue {
    const ALL: [Self; 16] = [
        Self::a0b0,
        Self::a0b1,
        Self::a1b0,
        Self::a1b1,
        Self::a0b0a1b1,
        Self::a0b1a1b0,
        Self::a0b0a1,
        Self::a0b1a1,
        Self::a1b0a0,
        Self::a1b1a0,
        Self::b0a0b1,
        Self::b0a1b1,
        Self::b1a0b0,
        Self::b1a1b0,
        Self::reserved0,
        Self::reserved1,
    ];
    const fn from_u16(v: u16) -> Self {
        Self::ALL[v as usize & 15]
    }
}

enum_all_operand!(SwapType, SwapTypeValue, 4);

/// `StepValue`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepValue {
    Zero,
    Increase,
    Decrease,
    PlusStep,
    Increase2Mode1,
    Decrease2Mode1,
    Increase2Mode2,
    Decrease2Mode2,
}

enum_operand!(StepZIDS, StepValue, 2, [Zero, Increase, Decrease, PlusStep]);

/// What the templated helpers (`GetArRnUnit`, `GetArStep`, ...) take: an
/// `ArIndex` operand.
pub trait ArIdx: Copy {
    fn index(self) -> u16;
}

/// `ArIndex<bits, offset>`
macro_rules! ar_index {
    ($name:ident, $bits:expr, $offset:expr) => {
        operand!($name, $bits);
        impl ArIdx for $name {
            fn index(self) -> u16 {
                self.0.wrapping_add($offset)
            }
        }
    };
}

ar_index!(ArRn1, 1, 0);
ar_index!(ArRn2, 2, 0);
ar_index!(ArStep1, 1, 0);
ar_index!(ArStep1Alt, 1, 2);
ar_index!(ArStep2, 2, 0);
ar_index!(ArpRn1, 1, 0);
ar_index!(ArpRn2, 2, 0);
ar_index!(ArpStep1, 1, 0);
ar_index!(ArpStep2, 2, 0);

operand!(Address18_2, 2);
impl Address18_2 {
    #[must_use]
    pub const fn address32(self) -> u32 {
        (self.0 as u32) << 16
    }
}
operand!(Address18_16, 16);
impl Address18_16 {
    #[must_use]
    pub const fn address32(self) -> u32 {
        self.0 as u32
    }
}

/// `Address32(low, high)`
#[must_use]
pub const fn address32(low: Address18_16, high: Address18_2) -> u32 {
    low.address32() | high.address32()
}

operand!(Address16, 16);
impl Address16 {
    #[must_use]
    pub const fn address32(self) -> u32 {
        self.0 as u32
    }
}

operand!(RelAddr7, 7);
impl RelAddr7 {
    #[must_use]
    pub const fn relative32(self) -> u32 {
        sign_extend32(self.0 as u32, 7)
    }
}

/// `Imm<bits>`
macro_rules! imm {
    ($name:ident, $bits:expr) => {
        operand!($name, $bits);
        impl $name {
            #[must_use]
            pub const fn unsigned16(self) -> u16 {
                self.0
            }
        }
    };
}

/// `Imms<bits>`
macro_rules! imms {
    ($name:ident, $bits:expr) => {
        operand!($name, $bits);
        impl $name {
            #[must_use]
            pub const fn signed16(self) -> u16 {
                sign_extend16(self.0, $bits)
            }
        }
    };
}

imm!(Imm2, 2);
imm!(Imm4, 4);
imm!(Imm5, 5);
imms!(Imm5s, 5);
imms!(Imm6s, 6);
imms!(Imm7s, 7);
imm!(Imm8, 8);
imms!(Imm8s, 8);
imm!(Imm9, 9);
imm!(Imm16, 16);

imm!(MemImm8, 8);
imm!(MemImm16, 16);
imms!(MemR7Imm7s, 7);
imm!(MemR7Imm16, 16);

/// `AlmOp`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlmOp {
    Or,
    And,
    Xor,
    Add,
    Tst0,
    Tst1,
    Cmp,
    Sub,
    Msu,
    Addh,
    Addl,
    Subh,
    Subl,
    Sqr,
    Sqra,
    Cmpu,

    Reserved,
}

enum_operand!(
    Alm,
    AlmOp,
    4,
    [Or, And, Xor, Add, Tst0, Tst1, Cmp, Sub, Msu, Addh, Addl, Subh, Subl, Sqr, Sqra, Cmpu]
);
enum_operand!(Alu, AlmOp, 3, [Or, And, Xor, Add, Reserved, Reserved, Cmp, Sub]);

/// `AlbOp`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlbOp {
    Set,
    Rst,
    Chng,
    Addv,
    Tst0,
    Tst1,
    Cmpv,
    Subv,
}

impl AlbOp {
    const ALL: [Self; 8] = [
        Self::Set,
        Self::Rst,
        Self::Chng,
        Self::Addv,
        Self::Tst0,
        Self::Tst1,
        Self::Cmpv,
        Self::Subv,
    ];
    const fn from_u16(v: u16) -> Self {
        Self::ALL[v as usize & 7]
    }
}

enum_all_operand!(Alb, AlbOp, 3);

/// `MulOp`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MulOp {
    Mpy,
    Mpysu,
    Mac,
    Macus,
    Maa,
    Macuu,
    Macsu,
    Maasu,
}

enum_operand!(Mul3, MulOp, 3, [Mpy, Mpysu, Mac, Macus, Maa, Macuu, Macsu, Maasu]);
enum_operand!(Mul2, MulOp, 2, [Mpy, Mac, Maa, Macsu]);

/// `ModaOp`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModaOp {
    Shr,
    Shr4,
    Shl,
    Shl4,
    Ror,
    Rol,
    Clr,
    Reserved,
    Not,
    Neg,
    Rnd,
    Pacr,
    Clrr,
    Inc,
    Dec,
    Copy,
}

enum_operand!(
    Moda4,
    ModaOp,
    4,
    [Shr, Shr4, Shl, Shl4, Ror, Rol, Clr, Reserved, Not, Neg, Rnd, Pacr, Clrr, Inc, Dec, Copy]
);
enum_operand!(Moda3, ModaOp, 3, [Shr, Shr4, Shl, Shl4, Ror, Rol, Clr, Clrr]);

/// `CondValue`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CondValue {
    True,
    Eq,
    Neq,
    Gt,
    Ge,
    Lt,
    Le,
    Nn,
    C,
    V,
    E,
    L,
    Nr,
    Niu0,
    Iu0,
    Iu1,
}

impl CondValue {
    const ALL: [Self; 16] = [
        Self::True,
        Self::Eq,
        Self::Neq,
        Self::Gt,
        Self::Ge,
        Self::Lt,
        Self::Le,
        Self::Nn,
        Self::C,
        Self::V,
        Self::E,
        Self::L,
        Self::Nr,
        Self::Niu0,
        Self::Iu0,
        Self::Iu1,
    ];
    const fn from_u16(v: u16) -> Self {
        Self::ALL[v as usize & 15]
    }
}

enum_all_operand!(Cond, CondValue, 4);

operand!(BankFlags, 6);
impl BankFlags {
    #[must_use]
    pub const fn cfgi(self) -> bool {
        (self.0 & 1) != 0
    }
    #[must_use]
    pub const fn r4(self) -> bool {
        (self.0 & 2) != 0
    }
    #[must_use]
    pub const fn r1(self) -> bool {
        (self.0 & 4) != 0
    }
    #[must_use]
    pub const fn r0(self) -> bool {
        (self.0 & 8) != 0
    }
    #[must_use]
    pub const fn r7(self) -> bool {
        (self.0 & 16) != 0
    }
    #[must_use]
    pub const fn cfgj(self) -> bool {
        (self.0 & 32) != 0
    }
}

/// `CbsCondValue`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CbsCondValue {
    Ge,
    Gt,
}

impl CbsCondValue {
    const fn from_u16(v: u16) -> Self {
        if v & 1 == 0 { Self::Ge } else { Self::Gt }
    }
}

enum_all_operand!(CbsCond, CbsCondValue, 1);

/// `SumBase`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SumBase {
    Zero,
    Acc,
    Sv,
    SvRnd,
}
