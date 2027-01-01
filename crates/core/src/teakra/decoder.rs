//! `decoder.h`: the decode table, and the opcode-to-line table built from it.
//!
//! A line names the handler and, in order, what it is passed: an operand
//! `At<T, pos>` the opcode's bits hold (at 16, the expansion word),
//! `AtNamed<T, pos>` the name of one, `Const<T, value>` a fixed one, and the
//! flags `SX`, `BAc`, `Add`, ... as the original spells them. `; unused n`
//! lists the bits a line ignores (`Unused<n>`), which it does not pass.

use std::{marker::PhantomData, sync::OnceLock};

use super::{
    interpreter::Interpreter,
    matcher::{Matcher, Rejector},
    operand::*,
};
use crate::logging::error;

/// One argument of a handler and where it comes from: `At`, `AtNamed`,
/// `Const`, or a flag.
pub trait Field {
    const MASK: u16;
    const NEED_EXPANSION: bool;
    type Out;
    fn extract(opcode: u16, expansion: u16) -> Self::Out;
}

/// `At<OperandT, pos>`
pub struct At<T, const POS: u32>(PhantomData<T>);

impl<T: Operand, const POS: u32> Field for At<T, POS> {
    const MASK: u16 = if POS == 16 {
        0
    } else {
        (1_u32.wrapping_shl(T::BITS).wrapping_sub(1)).wrapping_shl(POS) as u16
    };
    const NEED_EXPANSION: bool = POS == 16;
    type Out = T;
    fn extract(opcode: u16, expansion: u16) -> T {
        if Self::NEED_EXPANSION {
            T::from_storage(expansion)
        } else {
            T::from_storage((opcode & Self::MASK).wrapping_shr(POS))
        }
    }
}

/// What `AtNamed` passes: the operand's name.
pub trait Named: Operand {
    type Name;
    fn named(self) -> Self::Name;
}

impl Named for Ax {
    type Name = RegName;
    fn named(self) -> RegName {
        self.name()
    }
}

impl Named for Bx {
    type Name = RegName;
    fn named(self) -> RegName {
        self.name()
    }
}

impl Named for Ab {
    type Name = RegName;
    fn named(self) -> RegName {
        self.name()
    }
}

/// `AtNamed<OperandT, pos>`
pub struct AtNamed<T, const POS: u32>(PhantomData<T>);

impl<T: Named, const POS: u32> Field for AtNamed<T, POS> {
    const MASK: u16 = <At<T, POS> as Field>::MASK;
    const NEED_EXPANSION: bool = <At<T, POS> as Field>::NEED_EXPANSION;
    type Out = T::Name;
    fn extract(opcode: u16, expansion: u16) -> T::Name {
        <At<T, POS> as Field>::extract(opcode, expansion).named()
    }
}

/// `Const<OperandT, value>`
pub struct Const<T, const V: u16>(PhantomData<T>);

impl<T: Operand, const V: u16> Field for Const<T, V> {
    const MASK: u16 = 0;
    const NEED_EXPANSION: bool = false;
    type Out = T;
    fn extract(_: u16, _: u16) -> T {
        T::from_storage(V)
    }
}

/// `Cn<T, value>`: a flag the line fixes.
macro_rules! cn {
    ($name:ident, $t:ty, $value:expr) => {
        pub struct $name;
        impl Field for $name {
            const MASK: u16 = 0;
            const NEED_EXPANSION: bool = false;
            type Out = $t;
            fn extract(_: u16, _: u16) -> $t {
                $value
            }
        }
    };
}

cn!(SX, bool, true);
cn!(UX, bool, false);
cn!(SY, bool, true);
cn!(UY, bool, false);
cn!(BZr, SumBase, SumBase::Zero);
cn!(BAc, SumBase, SumBase::Acc);
cn!(BSv, SumBase, SumBase::Sv);
cn!(BSr, SumBase, SumBase::SvRnd);
cn!(PA, bool, true);
cn!(PP, bool, false);
cn!(Sub, bool, true);
cn!(Add, bool, false);
cn!(EMod, bool, false);
cn!(DMod, bool, true);

/// A handler name's method for the arguments `Args`.
pub trait Call<Args> {
    fn call(v: &mut Interpreter, args: Args);
}

/// `RejectorCreator<AtConst<OperandT, pos, value>>`
#[must_use]
pub const fn at_const<T: Operand, const POS: u32, const V: u16>() -> Rejector {
    Rejector { mask: <At<T, POS> as Field>::MASK, unexpected: V.wrapping_shl(POS) }
}

/// `INST(name, expected, operands...)`
macro_rules! inst {
    ($name:ident, $expected:literal $(, $f:ty)* $(; unused $($u:literal),+)?) => {
        Matcher::new(
            stringify!($name),
            !(0 $(| <$f as Field>::MASK)* $($(| 1_u16.wrapping_shl($u))+)?),
            $expected,
            false $(|| <$f as Field>::NEED_EXPANSION)*,
            |v: &mut Interpreter, opcode: u16, expansion: u16| {
                let _ = (opcode, expansion);
                <insts::$name as Call<_>>::call(v, ($(<$f as Field>::extract(opcode, expansion),)*));
            },
        )
    };
}

// clang-format off

/// `GetDecodeTable`
#[rustfmt::skip]
#[must_use]
pub fn get_decode_table() -> Vec<Matcher> {
    vec![



    // <<< Misc >>>
    inst!(nop, 0x0000),
    inst!(norm, 0x94C0, At<Ax, 8>, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(swap, 0x4980, At<SwapType, 0>),
    inst!(trap, 0x0020),

    // <<< ALM normal >>>
    inst!(alm, 0xA000, At<Alm, 9>, At<MemImm8, 0>, At<Ax, 8>),
    inst!(alm, 0x8080, At<Alm, 9>, At<Rn, 0>, At<StepZIDS, 3>, At<Ax, 8>),
    inst!(alm, 0x80A0, At<Alm, 9>, At<Register, 0>, At<Ax, 8>),

    // <<< ALM r6 >>>
    inst!(alm_r6, 0xD388, Const<Alm, 0>, At<Ax, 4>),
    inst!(alm_r6, 0xD389, Const<Alm, 1>, At<Ax, 4>),
    inst!(alm_r6, 0xD38A, Const<Alm, 2>, At<Ax, 4>),
    inst!(alm_r6, 0xD38B, Const<Alm, 3>, At<Ax, 4>),
    inst!(alm_r6, 0xD38C, Const<Alm, 4>, At<Ax, 4>),
    inst!(alm_r6, 0xD38D, Const<Alm, 5>, At<Ax, 4>),
    inst!(alm_r6, 0xD38E, Const<Alm, 6>, At<Ax, 4>),
    inst!(alm_r6, 0xD38F, Const<Alm, 7>, At<Ax, 4>),
    inst!(alm_r6, 0x9462, Const<Alm, 8>, At<Ax, 0>),
    inst!(alm_r6, 0x9464, Const<Alm, 9>, At<Ax, 0>),
    inst!(alm_r6, 0x9466, Const<Alm, 10>, At<Ax, 0>),
    inst!(alm_r6, 0x5E23, Const<Alm, 11>, At<Ax, 8>),
    inst!(alm_r6, 0x5E22, Const<Alm, 12>, At<Ax, 8>),
    inst!(alm_r6, 0x5F41, Const<Alm, 13>, Const<Ax, 0>),
    inst!(alm_r6, 0x9062, Const<Alm, 14>, At<Ax, 8>; unused 0),
    inst!(alm_r6, 0x8A63, Const<Alm, 15>, At<Ax, 3>),

    // <<< ALU normal >>>
    inst!(alu, 0xD4F8, At<Alu, 0>, At<MemImm16, 16>, At<Ax, 8>)
        .except(at_const::<Alu, 0, 4>()).except(at_const::<Alu, 0, 5>()),
    inst!(alu, 0xD4D8, At<Alu, 0>, At<MemR7Imm16, 16>, At<Ax, 8>)
        .except(at_const::<Alu, 0, 4>()).except(at_const::<Alu, 0, 5>()),
    inst!(alu, 0x80C0, At<Alu, 9>, At<Imm16, 16>, At<Ax, 8>)
        .except(at_const::<Alu, 9, 4>()).except(at_const::<Alu, 9, 5>()),
    inst!(alu, 0xC000, At<Alu, 9>, At<Imm8, 0>, At<Ax, 8>)
        .except(at_const::<Alu, 9, 4>()).except(at_const::<Alu, 9, 5>()),
    inst!(alu, 0x4000, At<Alu, 9>, At<MemR7Imm7s, 0>, At<Ax, 8>)
        .except(at_const::<Alu, 9, 4>()).except(at_const::<Alu, 9, 5>()),

    // <<< OR Extra >>>
    inst!(or_, 0xD291, At<Ab, 10>, At<Ax, 6>, At<Ax, 5>),
    inst!(or_, 0xD4A4, At<Ax, 8>, At<Bx, 1>, At<Ax, 0>),
    inst!(or_, 0xD3C4, At<Bx, 10>, At<Bx, 1>, At<Ax, 0>),

    // <<< ALB normal >>>
    inst!(alb, 0xE100, At<Alb, 9>, At<Imm16, 16>, At<MemImm8, 0>),
    inst!(alb, 0x80E0, At<Alb, 9>, At<Imm16, 16>, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(alb, 0x81E0, At<Alb, 9>, At<Imm16, 16>, At<Register, 0>),
    inst!(alb_r6, 0x47B8, At<Alb, 0>, At<Imm16, 16>),

    // <<< ALB SttMod >>>
    inst!(alb, 0x43C8, Const<Alb, 0>, At<Imm16, 16>, At<SttMod, 0>),
    inst!(alb, 0x4388, Const<Alb, 1>, At<Imm16, 16>, At<SttMod, 0>),
    inst!(alb, 0x0038, Const<Alb, 2>, At<Imm16, 16>, At<SttMod, 0>),
    //INST(alb, 0x????, Const<Alb, 3>, At<Imm,16, 16>, At<SttMod, 0>),
    inst!(alb, 0x9470, Const<Alb, 4>, At<Imm16, 16>, At<SttMod, 0>),
    inst!(alb, 0x9478, Const<Alb, 5>, At<Imm16, 16>, At<SttMod, 0>),
    //INST(alb, 0x????, Const<Alb, 6>, At<Imm,16, 16>, At<SttMod, 0>),
    //INST(alb, 0x????, Const<Alb, 7>, At<Imm,16, 16>, At<SttMod, 0>),

    // <<< Add extra >>>
    inst!(add, 0xD2DA, At<Ab, 10>, At<Bx, 0>),
    inst!(add, 0x5DF0, At<Bx, 1>, At<Ax, 0>),
    inst!(add_p1, 0xD782, At<Ax, 0>),
    inst!(add, 0x5DF8, At<Px, 1>, At<Bx, 0>),

    // <<< Sub extra >>>
    inst!(sub, 0x8A61, At<Ab, 3>, At<Bx, 8>),
    inst!(sub, 0x8861, At<Bx, 4>, At<Ax, 3>),
    inst!(sub_p1, 0xD4B9, At<Ax, 8>),
    inst!(sub, 0x8FD0, At<Px, 1>, At<Bx, 0>),

    // <<< addsub p0 p1 >>>
    inst!(app, 0x5DC0, At<Ab, 2>, BZr, Add, PP, Add, PP),
    inst!(app, 0x5DC1, At<Ab, 2>, BZr, Add, PP, Add, PA),
    inst!(app, 0x4590, At<Ab, 2>, BAc, Add, PP, Add, PP),
    inst!(app, 0x4592, At<Ab, 2>, BAc, Add, PP, Add, PA),
    inst!(app, 0x4593, At<Ab, 2>, BAc, Add, PA, Add, PA),
    inst!(app, 0x5DC2, At<Ab, 2>, BZr, Add, PP, Sub, PP),
    inst!(app, 0x5DC3, At<Ab, 2>, BZr, Add, PP, Sub, PA),
    inst!(app, 0x80C6, At<Ab, 10>, BAc, Sub, PP, Sub, PP),
    inst!(app, 0x82C6, At<Ab, 10>, BAc, Sub, PP, Sub, PA),
    inst!(app, 0x83C6, At<Ab, 10>, BAc, Sub, PA, Sub, PA),
    inst!(app, 0x906C, At<Ab, 0>, BAc, Add, PP, Sub, PP),
    inst!(app, 0x49C2, At<Ab, 4>, BAc, Sub, PP, Add, PP),
    inst!(app, 0x916C, At<Ab, 0>, BAc, Add, PP, Sub, PA),
    inst!(app, 0x49C3, At<Ab, 4>, BAc, Sub, PP, Add, PA),

    // <<< add||sub >>>
    inst!(add_add, 0x6F80, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),
    inst!(add_sub, 0x6FA0, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),
    inst!(sub_add, 0x6FC0, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),
    inst!(sub_sub, 0x6FE0, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),

    // <<< add||sub sv >>>
    inst!(add_sub_sv, 0x5DB0, At<ArRn1, 1>, At<ArStep1, 0>, At<Ab, 2>),
    inst!(sub_add_sv, 0x5DE0, At<ArRn1, 1>, At<ArStep1, 0>, At<Ab, 2>),

    // <<< add||sub||mov sv >>>
    inst!(sub_add_i_mov_j_sv, 0x8064, At<ArpRn1, 8>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),
    inst!(sub_add_j_mov_i_sv, 0x5D80, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 3>),
    inst!(add_sub_i_mov_j, 0x9070, At<ArpRn1, 8>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 2>),
    inst!(add_sub_j_mov_i, 0x5E30, At<ArpRn1, 8>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 2>),

    // <<< Mul >>>
    inst!(mul, 0x8000, At<Mul3, 8>, At<Rn, 0>, At<StepZIDS, 3>, At<Imm16, 16>, At<Ax, 11>),
    inst!(mul_y0, 0x8020, At<Mul3, 8>, At<Rn, 0>, At<StepZIDS, 3>, At<Ax, 11>),
    inst!(mul_y0, 0x8040, At<Mul3, 8>, At<Register, 0>, At<Ax, 11>),
    inst!(mul, 0xD000, At<Mul3, 8>, At<R45, 2>, At<StepZIDS, 5>, At<R0123, 0>, At<StepZIDS, 3>, At<Ax, 11>),
    inst!(mul_y0_r6, 0x5EA0, At<Mul3, 1>, At<Ax, 0>),
    inst!(mul_y0, 0xE000, At<Mul2, 9>, At<MemImm8, 0>, At<Ax, 11>),

    // <<< Mul Extra >>>
    inst!(mpyi, 0x0800, At<Imm8s, 0>),
    inst!(msu, 0xD080, At<R45, 2>, At<StepZIDS, 5>, At<R0123, 0>, At<StepZIDS, 3>, At<Ax, 8>),
    inst!(msu, 0x90C0, At<Rn, 0>, At<StepZIDS, 3>, At<Imm16, 16>, At<Ax, 8>),
    inst!(msusu, 0x8264, At<ArRn2, 3>, At<ArStep2, 0>, At<Ax, 8>),
    inst!(mac_x1to0, 0x4D84, At<Ax, 1>; unused 0),
    inst!(mac1, 0x5E28, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ax, 8>),

    // <<< MODA >>>
    inst!(moda4, 0x6700, At<Moda4, 4>, At<Ax, 12>, At<Cond, 0>)
        .except(at_const::<Moda4, 4, 7>()),
    inst!(moda3, 0x6F00, At<Moda3, 4>, At<Bx, 12>, At<Cond, 0>),
    inst!(pacr1, 0xD7C2, At<Ax, 0>),
    inst!(clr, 0x8ED0, At<Ab, 2>, At<Ab, 0>),
    inst!(clrr, 0x8DD0, At<Ab, 2>, At<Ab, 0>),

    // <<< Block repeat >>>
    inst!(bkrep, 0x5C00, At<Imm8, 0>, At<Address16, 16>),
    inst!(bkrep, 0x5D00, At<Register, 0>, At<Address18_16, 16>, At<Address18_2, 5>),
    inst!(bkrep_r6, 0x8FDC, At<Address18_16, 16>, At<Address18_2, 0>),
    inst!(bkreprst, 0xDA9C, At<ArRn2, 0>),
    inst!(bkreprst_memsp, 0x5F48; unused 0, 1),
    inst!(bkrepsto, 0xDADC, At<ArRn2, 0>; unused 10),
    inst!(bkrepsto_memsp, 0x9468; unused 0, 1, 2),

    // <<< Bank >>>
    inst!(banke, 0x4B80, At<BankFlags, 0>),
    inst!(bankr, 0x8CDF),
    inst!(bankr, 0x8CDC, At<Ar, 0>),
    inst!(bankr, 0x8CD0, At<Ar, 2>, At<Arp, 0>),
    inst!(bankr, 0x8CD8, At<Arp, 0>),

    // <<< Bitrev >>>
    inst!(bitrev, 0x5EB8, At<Rn, 0>),
    inst!(bitrev_dbrv, 0xD7E8, At<Rn, 0>),
    inst!(bitrev_ebrv, 0xD7E0, At<Rn, 0>),

    // <<< Branching >>>
    inst!(br, 0x4180, At<Address18_16, 16>, At<Address18_2, 4>, At<Cond, 0>),
    inst!(brr, 0x5000, At<RelAddr7, 4>, At<Cond, 0>),

    // <<< Break >>>
    inst!(break_, 0xD3C0),

    // <<< Call >>>
    inst!(call, 0x41C0, At<Address18_16, 16>, At<Address18_2, 4>, At<Cond, 0>),
    inst!(calla, 0xD480, At<Axl, 8>),
    inst!(calla, 0xD381, At<Ax, 4>),
    inst!(callr, 0x1000, At<RelAddr7, 4>, At<Cond, 0>),

    // <<< Context >>>
    inst!(cntx_s, 0xD380),
    inst!(cntx_r, 0xD390),

    // <<< Return >>>
    inst!(ret, 0x4580, At<Cond, 0>),
    inst!(retd, 0xD780),
    inst!(reti, 0x45C0, At<Cond, 0>),
    inst!(retic, 0x45D0, At<Cond, 0>),
    inst!(retid, 0xD7C0),
    inst!(retidc, 0xD3C3),
    inst!(rets, 0x0900, At<Imm8, 0>),

    // <<< Load >>>
    inst!(load_ps, 0x4D80, At<Imm2, 0>),
    inst!(load_stepi, 0xDB80, At<Imm7s, 0>),
    inst!(load_stepj, 0xDF80, At<Imm7s, 0>),
    inst!(load_page, 0x0400, At<Imm8, 0>),
    inst!(load_modi, 0x0200, At<Imm9, 0>),
    inst!(load_modj, 0x0A00, At<Imm9, 0>),
    inst!(load_movpd, 0xD7D8, At<Imm2, 1>; unused 0),
    inst!(load_ps01, 0x0010, At<Imm4, 0>),

    // <<< Push >>>
    inst!(push, 0x5F40, At<Imm16, 16>),
    inst!(push, 0x5E40, At<Register, 0>),
    inst!(push, 0xD7C8, At<Abe, 1>; unused 0),
    inst!(push, 0xD3D0, At<ArArpSttMod, 0>),
    inst!(push_prpage, 0xD7FC; unused 0, 1),
    inst!(push, 0xD78C, At<Px, 1>; unused 0),
    inst!(push_r6, 0xD4D7; unused 5),
    inst!(push_repc, 0xD7F8; unused 0, 1),
    inst!(push_x0, 0xD4D4; unused 5),
    inst!(push_x1, 0xD4D5; unused 5),
    inst!(push_y1, 0xD4D6; unused 5),
    inst!(pusha, 0x4384, At<Ax, 6>; unused 0, 1),
    inst!(pusha, 0xD788, At<Bx, 1>; unused 0),

    // <<< Pop >>>
    inst!(pop, 0x5E60, At<Register, 0>),
    inst!(pop, 0x47B4, At<Abe, 0>),
    inst!(pop, 0x80C7, At<ArArpSttMod, 8>),
    inst!(pop, 0x0006, At<Bx, 5>; unused 0),
    inst!(pop_prpage, 0xD7F4; unused 0, 1),
    inst!(pop, 0xD496, At<Px, 0>),
    inst!(pop_r6, 0x0024; unused 0),
    inst!(pop_repc, 0xD7F0; unused 0, 1),
    inst!(pop_x0, 0xD494),
    inst!(pop_x1, 0xD495),
    inst!(pop_y1, 0x0004; unused 0),
    inst!(popa, 0x47B0, At<Ab, 0>),

    // <<< Repeat >>>
    inst!(rep, 0x0C00, At<Imm8, 0>),
    inst!(rep, 0x0D00, At<Register, 0>),
    inst!(rep_r6, 0x0002; unused 0),

    // <<< Shift >>>
    inst!(shfc, 0xD280, At<Ab, 10>, At<Ab, 5>, At<Cond, 0>),
    inst!(shfi, 0x9240, At<Ab, 10>, At<Ab, 7>, At<Imm6s, 0>),

    // <<< TSTB >>>
    inst!(tst4b, 0x80C1, At<ArRn2, 10>, At<ArStep2, 8>),
    inst!(tst4b, 0x4780, At<ArRn2, 2>, At<ArStep2, 0>, At<Ax, 4>),
    inst!(tstb, 0xF000, At<MemImm8, 0>, At<Imm4, 8>),
    inst!(tstb, 0x9020, At<Rn, 0>, At<StepZIDS, 3>, At<Imm4, 8>),
    inst!(tstb, 0x9000, At<Register, 0>, At<Imm4, 8>)
        .except(at_const::<Register, 0, 24>()), // override by tstb_r6
    inst!(tstb_r6, 0x9018, At<Imm4, 8>),
    inst!(tstb, 0x0028, At<SttMod, 0>, At<Imm16, 16>), // unused12@20

    // <<< AND Extra >>>
    inst!(and_, 0x6770, At<Ab, 2>, At<Ab, 0>, At<Ax, 12>),

    // <<< Interrupt >>>
    inst!(dint, 0x43C0),
    inst!(eint, 0x4380),

    // <<< EXP >>>
    inst!(exp, 0x9460, At<Bx, 0>),
    inst!(exp, 0x9060, At<Bx, 0>, At<Ax, 8>),
    inst!(exp, 0x9C40, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(exp, 0x9840, At<Rn, 0>, At<StepZIDS, 3>, At<Ax, 8>),
    inst!(exp, 0x9440, At<Register, 0>),
    inst!(exp, 0x9040, At<Register, 0>, At<Ax, 8>),
    inst!(exp_r6, 0xD7C1),
    inst!(exp_r6, 0xD382, At<Ax, 4>),

    // <<< MODR >>>
    inst!(modr, 0x0080, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(modr_dmod, 0x00A0, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(modr_i2, 0x4990, At<Rn, 0>),
    inst!(modr_i2_dmod, 0x4998, At<Rn, 0>),
    inst!(modr_d2, 0x5DA0, At<Rn, 0>),
    inst!(modr_d2_dmod, 0x5DA8, At<Rn, 0>),
    inst!(modr_eemod, 0xD294, At<ArpRn2, 10>, At<ArpStep2, 0>, At<ArpStep2, 5>),
    inst!(modr_edmod, 0x0D80, At<ArpRn2, 5>, At<ArpStep2, 1>, At<ArpStep2, 3>),
    inst!(modr_demod, 0x8464, At<ArpRn2, 8>, At<ArpStep2, 0>, At<ArpStep2, 3>),
    inst!(modr_ddmod, 0x0D81, At<ArpRn2, 5>, At<ArpStep2, 1>, At<ArpStep2, 3>),

    // <<< MOV >>>
    inst!(mov, 0xD290, At<Ab, 10>, At<Ab, 5>),
    inst!(mov_dvm, 0xD298, At<Abl, 10>),
    inst!(mov_x0, 0xD2D8, At<Abl, 10>),
    inst!(mov_x1, 0xD394, At<Abl, 0>),
    inst!(mov_y1, 0xD384, At<Abl, 0>),

    inst!(mov, 0x3000, At<Ablh, 9>, At<MemImm8, 0>),
    inst!(mov, 0xD4BC, At<Axl, 8>, At<MemImm16, 16>),
    inst!(mov, 0xD49C, At<Axl, 8>, At<MemR7Imm16, 16>),
    inst!(mov, 0xDC80, At<Axl, 8>, At<MemR7Imm7s, 0>),

    inst!(mov, 0xD4B8, At<MemImm16, 16>, At<Ax, 8>),
    inst!(mov, 0x6100, At<MemImm8, 0>, At<Ab, 11>),
    inst!(mov, 0x6200, At<MemImm8, 0>, At<Ablh, 10>),
    inst!(mov_eu, 0x6500, At<MemImm8, 0>, At<Axh, 12>),
    inst!(mov, 0x6000, At<MemImm8, 0>, At<RnOld, 10>),
    inst!(mov_sv, 0x6D00, At<MemImm8, 0>),

    inst!(mov_dvm_to, 0xD491, At<Ab, 5>),
    inst!(mov_icr_to, 0xD492, At<Ab, 5>),

    inst!(mov, 0x5E20, At<Imm16, 16>, At<Bx, 8>),
    inst!(mov, 0x5E00, At<Imm16, 16>, At<Register, 0>),
    inst!(mov_icr, 0x4F80, At<Imm5, 0>),
    inst!(mov, 0x2500, At<Imm8s, 0>, At<Axh, 12>),
    inst!(mov_ext0, 0x2900, At<Imm8s, 0>),
    inst!(mov_ext1, 0x2D00, At<Imm8s, 0>),
    inst!(mov_ext2, 0x3900, At<Imm8s, 0>),
    inst!(mov_ext3, 0x3D00, At<Imm8s, 0>),
    inst!(mov, 0x2300, At<Imm8s, 0>, At<RnOld, 10>),
    inst!(mov_sv, 0x0500, At<Imm8s, 0>),
    inst!(mov, 0x2100, At<Imm8, 0>, At<Axl, 12>),

    inst!(mov, 0xD498, At<MemR7Imm16, 16>, At<Ax, 8>),
    inst!(mov, 0xD880, At<MemR7Imm7s, 0>, At<Ax, 8>),
    inst!(mov, 0x98C0, At<Rn, 0>, At<StepZIDS, 3>, At<Bx, 8>),
    inst!(mov, 0x1C00, At<Rn, 0>, At<StepZIDS, 3>, At<Register, 5>),

    inst!(mov_memsp_to, 0x47E0, At<Register, 0>),
    inst!(mov_mixp_to, 0x47C0, At<Register, 0>),
    inst!(mov, 0x2000, At<RnOld, 9>, At<MemImm8, 0>),
    inst!(mov_icr, 0x4FC0, At<Register, 0>),
    inst!(mov_mixp, 0x5E80, At<Register, 0>),
    inst!(mov, 0x1800, At<Register, 5>, At<Rn, 0>, At<StepZIDS, 3>)
        .except(at_const::<Register, 5, 24>()).except(at_const::<Register, 5, 25>()), // override by mov_r6(_to)
    inst!(mov, 0x5EC0, At<Register, 0>, At<Bx, 5>),
    inst!(mov, 0x5800, At<Register, 0>, At<Register, 5>)
        .except(at_const::<Register, 0, 24>()).except(at_const::<Register, 0, 25>()), // override by mma_mov
    inst!(mov_repc_to, 0xD490, At<Ab, 5>),
    inst!(mov_sv_to, 0x7D00, At<MemImm8, 0>),
    inst!(mov_x0_to, 0xD493, At<Ab, 5>),
    inst!(mov_x1_to, 0x49C1, At<Ab, 4>),
    inst!(mov_y1_to, 0xD299, At<Ab, 10>),

    // <<< MOV load >>>
    inst!(mov, 0x0008, At<Imm16, 16>, At<ArArp, 0>),
    inst!(mov_r6, 0x0023, At<Imm16, 16>),
    inst!(mov_repc, 0x0001, At<Imm16, 16>),
    inst!(mov_stepi0, 0x8971, At<Imm16, 16>),
    inst!(mov_stepj0, 0x8979, At<Imm16, 16>),
    inst!(mov, 0x0030, At<Imm16, 16>, At<SttMod, 0>),
    inst!(mov_prpage, 0x5DD0, At<Imm4, 0>),

    // <<< <<< MOV p/d >>>
    inst!(movd, 0x5F80, At<R0123, 0>, At<StepZIDS, 3>, At<R45, 2>, At<StepZIDS, 5>),
    inst!(movp, 0x0040, At<Axl, 5>, At<Register, 0>),
    inst!(movp, 0x0D40, At<Ax, 5>, At<Register, 0>),
    inst!(movp, 0x0600, At<Rn, 0>, At<StepZIDS, 3>, At<R0123, 5>, At<StepZIDS, 7>),
    inst!(movpdw, 0xD499, At<Ax, 8>),

    // <<< MOV 2 >>>
    inst!(mov_a0h_stepi0, 0xD49B),
    inst!(mov_a0h_stepj0, 0xD59B),
    inst!(mov_stepi0_a0h, 0xD482),
    inst!(mov_stepj0_a0h, 0xD582),

    inst!(mov_prpage, 0x9164, At<Abl, 0>),
    inst!(mov_repc, 0x9064, At<Abl, 0>),
    inst!(mov, 0x9540, At<Abl, 3>, At<ArArp, 0>),
    inst!(mov, 0x9C60, At<Abl, 3>, At<SttMod, 0>),

    inst!(mov_prpage_to, 0x5EB0, At<Abl, 0>),
    inst!(mov_repc_to, 0xD2D9, At<Abl, 10>),
    inst!(mov, 0x9560, At<ArArp, 0>, At<Abl, 3>),
    inst!(mov, 0xD2F8, At<SttMod, 0>, At<Abl, 10>),

    inst!(mov_repc_to, 0xD7D0, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(mov, 0xD488, At<ArArp, 0>, At<ArRn1, 8>, At<ArStep1, 5>),
    inst!(mov, 0x49A0, At<SttMod, 0>, At<ArRn1, 4>, At<ArStep1, 3>),

    inst!(mov_repc, 0xD7D4, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(mov, 0x8062, At<ArRn1, 4>, At<ArStep1, 3>, At<ArArp, 8>),
    inst!(mov, 0x8063, At<ArRn1, 4>, At<ArStep1, 3>, At<SttMod, 8>),

    inst!(mov_repc_to, 0xD3C8, At<MemR7Imm16, 16>; unused 0, 1, 2),
    inst!(mov, 0x5F50, At<ArArpSttMod, 0>, At<MemR7Imm16, 16>),

    inst!(mov_repc, 0xD2DC, At<MemR7Imm16, 16>; unused 0, 1, 10),
    inst!(mov, 0x4D90, At<MemR7Imm16, 16>, At<ArArpSttMod, 0>),

    inst!(mov_pc, 0x886B, At<Ax, 8>),
    inst!(mov_pc, 0x8863, At<Bx, 8>),

    inst!(mov_mixp_to, 0x8A73, At<Bx, 3>),
    inst!(mov_mixp_r6, 0x4381),
    inst!(mov_p0h_to, 0x4382, At<Bx, 0>),
    inst!(mov_p0h_r6, 0xD3C2),
    inst!(mov_p0h_to, 0x4B60, At<Register, 0>),
    inst!(mov_p0, 0x8FD4, At<Ab, 0>),
    inst!(mov_p1_to, 0x8FD8, At<Ab, 0>),

    inst!(mov2, 0x88D0, At<Px, 1>, At<ArRn2, 8>, At<ArStep2, 2>),
    inst!(mov2s, 0x88D1, At<Px, 1>, At<ArRn2, 8>, At<ArStep2, 2>),
    inst!(mov2, 0xD292, At<ArRn2, 10>, At<ArStep2, 5>, At<Px, 0>),
    inst!(mova, 0x4DC0, At<Ab, 4>, At<ArRn2, 2>, At<ArStep2, 0>),
    inst!(mova, 0x4BC0, At<ArRn2, 2>, At<ArStep2, 0>, At<Ab, 4>),

    inst!(mov_r6_to, 0xD481, At<Bx, 8>),
    inst!(mov_r6_mixp, 0x43C1),
    inst!(mov_r6_to, 0x5F00, At<Register, 0>),
    inst!(mov_r6, 0x5F60, At<Register, 0>),
    inst!(mov_memsp_r6, 0xD29C; unused 0, 1, 10),
    inst!(mov_r6_to, 0x1B00, At<Rn, 0>, At<StepZIDS, 3>),
    inst!(mov_r6, 0x1B20, At<Rn, 0>, At<StepZIDS, 3>),

    inst!(movs, 0x6300, At<MemImm8, 0>, At<Ab, 11>),
    inst!(movs, 0x0180, At<Rn, 0>, At<StepZIDS, 3>, At<Ab, 5>),
    inst!(movs, 0x0100, At<Register, 0>, At<Ab, 5>),
    inst!(movs_r6_to, 0x5F42, At<Ax, 0>),
    inst!(movsi, 0x4080, At<RnOld, 9>, At<Ab, 5>, At<Imm5s, 0>),

    // <<< MOV MOV >>>
    inst!(mov2_axh_m_y0_m, 0x4390, At<Axh, 6>, At<ArRn2, 2>, At<ArStep2, 0>),
    inst!(mov2_ax_mij, 0x43A0, At<Ab, 3>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),
    inst!(mov2_ax_mji, 0x43E0, At<Ab, 3>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),
    inst!(mov2_mij_ax, 0x80C4, At<ArpRn1, 9>, At<ArpStep1, 0>, At<ArpStep1, 8>, At<Ab, 10>),
    inst!(mov2_mji_ax, 0xD4C0, At<ArpRn1, 5>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<Ab, 2>),
    inst!(mov2_abh_m, 0x9D40, At<Abh, 4>, At<Abh, 2>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(exchange_iaj, 0x8C60, At<Axh, 4>, At<ArpRn2, 8>, At<ArpStep2, 0>, At<ArpStep2, 2>),
    inst!(exchange_riaj, 0x7F80, At<Axh, 6>, At<ArpRn2, 4>, At<ArpStep2, 0>, At<ArpStep2, 2>),
    inst!(exchange_jai, 0x4900, At<Axh, 6>, At<ArpRn2, 4>, At<ArpStep2, 0>, At<ArpStep2, 2>),
    inst!(exchange_rjai, 0x4800, At<Axh, 6>, At<ArpRn2, 4>, At<ArpStep2, 0>, At<ArpStep2, 2>),

    // <<< MOVR >>>
    inst!(movr, 0x8864, At<ArRn2, 3>, At<ArStep2, 0>, At<Abh, 8>),
    inst!(movr, 0x9CE0, At<Rn, 0>, At<StepZIDS, 3>, At<Ax, 8>),
    inst!(movr, 0x9CC0, At<Register, 0>, At<Ax, 8>),
    inst!(movr, 0x5DF4, At<Bx, 1>, At<Ax, 0>),
    inst!(movr_r6_to, 0x8961, At<Ax, 3>),

    // <<< LIM >>>
    inst!(lim, 0x49C0, At<Ax, 5>, At<Ax, 4>),

    // <<< Viterbi >>>
    inst!(vtrclr0, 0x5F45),
    inst!(vtrclr1, 0x5F46),
    inst!(vtrclr, 0x5F47),
    inst!(vtrmov0, 0xD29A, At<Axl, 0>),
    inst!(vtrmov1, 0xD69A, At<Axl, 0>),
    inst!(vtrmov, 0xD383, At<Axl, 4>),
    inst!(vtrshr, 0xD781),

    // <<< CLRP >>>
    inst!(clrp0, 0x5DFE),
    inst!(clrp1, 0x5DFD),
    inst!(clrp, 0x5DFF),

    // <<< min/max >>>
    inst!(max_ge, 0x8460, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(max_gt, 0x8660, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(min_le, 0x8860, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(min_lt, 0x8A60, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(max_ge_r0, 0x8060, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(max_gt_r0, 0x8260, At<Ax, 8>, At<StepZIDS, 3>),
    inst!(min_le_r0, 0x47A0, At<Ax, 3>, At<StepZIDS, 0>),
    inst!(min_lt_r0, 0x47A4, At<Ax, 3>, At<StepZIDS, 0>),

    // <<< Division Step >>>
    inst!(divs, 0x0E00, At<MemImm8, 0>, At<Ax, 8>),

    // <<< Sqr >>>
    inst!(sqr_sqr_add3, 0xD790, At<Ab, 2>, At<Ab, 0>),
    inst!(sqr_sqr_add3, 0x4B00, At<ArRn2, 4>, At<ArStep2, 2>, At<Ab, 0>),
    inst!(sqr_mpysu_add3a, 0x49C4, At<Ab, 4>, At<Ab, 0>),

    // <<< CMP Extra >>>
    inst!(cmp, 0x4D8C, At<Ax, 1>, At<Bx, 0>),
    inst!(cmp_b0_b1, 0xD483),
    inst!(cmp_b1_b0, 0xD583),
    inst!(cmp, 0xDA9A, At<Bx, 10>, At<Ax, 0>),
    inst!(cmp_p1_to, 0x8B63, At<Ax, 4>),

    // <<< min||max||vtrshr >>>
    inst!(max2_vtr, 0x5E21, At<Ax, 8>),
    inst!(min2_vtr, 0x43C2, At<Ax, 0>),
    inst!(max2_vtr, 0xD784, At<Ax, 1>, At<Bx, 0>),
    inst!(min2_vtr, 0xD4BA, At<Ax, 8>, At<Bx, 0>),
    inst!(max2_vtr_movl, 0x4A40, At<Ax, 3>, At<Bx, 4>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(max2_vtr_movh, 0x4A44, At<Ax, 3>, At<Bx, 4>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(max2_vtr_movl, 0x4A60, At<Bx, 4>, At<Ax, 3>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(max2_vtr_movh, 0x4A64, At<Bx, 4>, At<Ax, 3>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(min2_vtr_movl, 0x4A00, At<Ax, 3>, At<Bx, 4>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(min2_vtr_movh, 0x4A04, At<Ax, 3>, At<Bx, 4>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(min2_vtr_movl, 0x4A20, At<Bx, 4>, At<Ax, 3>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(min2_vtr_movh, 0x4A24, At<Bx, 4>, At<Ax, 3>, At<ArRn1, 1>, At<ArStep1, 0>),
    inst!(max2_vtr_movij, 0xD590, At<Ax, 6>, At<Bx, 5>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),
    inst!(max2_vtr_movji, 0x45A0, At<Ax, 4>, At<Bx, 3>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),
    inst!(min2_vtr_movij, 0xD2B8, At<Ax, 11>, At<Bx, 10>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),
    inst!(min2_vtr_movji, 0x45E0, At<Ax, 4>, At<Bx, 3>, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>),

    // <<< MOV ADDSUB >>>
    inst!(mov_sv_app, 0x4B40, At<ArRn1, 3>, At<ArStep1, 2>, At<Bx, 0>, BSv, Sub, PP, Add, PP),
    inst!(mov_sv_app, 0x9960, At<ArRn1, 4>, At<ArStep1Alt, 3>, At<Bx, 2>, BSv, Sub, PP, Add, PP),
    inst!(mov_sv_app, 0x4B42, At<ArRn1, 3>, At<ArStep1, 2>, At<Bx, 0>, BSr, Sub, PP, Add, PP),
    inst!(mov_sv_app, 0x99E0, At<ArRn1, 4>, At<ArStep1Alt, 3>, At<Bx, 2>, BSr, Sub, PP, Add, PP),
    inst!(mov_sv_app, 0x5F4C, At<ArRn1, 1>, At<ArStep1, 0>, Const<Bx, 0>, BSv, Sub, PP, Sub, PP),
    inst!(mov_sv_app, 0x8873, At<ArRn1, 8>, At<ArStep1, 3>, Const<Bx, 1>, BSv, Sub, PP, Sub, PP),
    inst!(mov_sv_app, 0x9860, At<ArRn1, 4>, At<ArStep1Alt, 3>, At<Bx, 2>, BSv, Sub, PP, Sub, PP),
    inst!(mov_sv_app, 0xDE9C, At<ArRn1, 1>, At<ArStep1, 0>, Const<Bx, 0>, BSr, Sub, PP, Sub, PP),
    inst!(mov_sv_app, 0xD4B4, At<ArRn1, 1>, At<ArStep1, 0>, Const<Bx, 1>, BSr, Sub, PP, Sub, PP),
    inst!(mov_sv_app, 0x98E0, At<ArRn1, 4>, At<ArStep1Alt, 3>, At<Bx, 2>, BSr, Sub, PP, Sub, PP),

    // <<< CBS >>>
    inst!(cbs, 0x9068, At<Axh, 0>, At<CbsCond, 8>),
    inst!(cbs, 0xD49E, At<Axh, 8>, At<Bxh, 5>, At<CbsCond, 0>),
    inst!(cbs, 0xD5C0, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, At<CbsCond, 3>),

    // [[[XXX_xy_XXX_xy_XXX]]]
    inst!(mma, 0x4D88, AtNamed<Ax, 1>, SX, SY, SX, SY, BZr, Add, PP, Sub, PP),
    inst!(mma, 0xD49D, AtNamed<Bx, 5>, SX, SY, SX, SY, BZr, Add, PP, Sub, PP),
    inst!(mma, 0x5E24, AtNamed<Ab, 0>, SX, SY, SX, SY, BZr, Add, PP, Add, PP),
    inst!(mma, 0x8061, AtNamed<Ab, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma, 0x8071, AtNamed<Ab, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x8461, AtNamed<Ab, 8>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma, 0x8471, AtNamed<Ab, 8>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xD484, AtNamed<Ab, 0>, SX, SY, SX, SY, BAc, Add, PA, Add, PA),
    inst!(mma, 0xD4A0, AtNamed<Ab, 0>, SX, SY, SX, SY, BAc, Add, PP, Sub, PP),
    inst!(mma, 0x4D89, AtNamed<Ax, 1>, SX, SY, SX, UY, BZr, Add, PP, Sub, PP),
    inst!(mma, 0xD59D, AtNamed<Bx, 5>, SX, SY, SX, UY, BZr, Add, PP, Sub, PP),
    inst!(mma, 0x5F24, AtNamed<Ab, 0>, SX, SY, SX, UY, BZr, Add, PP, Add, PP),
    inst!(mma, 0x8069, AtNamed<Ab, 8>, SX, SY, SX, UY, BAc, Add, PP, Add, PP),
    inst!(mma, 0x8079, AtNamed<Ab, 8>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x8469, AtNamed<Ab, 8>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PP),
    inst!(mma, 0x8479, AtNamed<Ab, 8>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xD584, AtNamed<Ab, 0>, SX, SY, SX, UY, BAc, Add, PA, Add, PA),
    inst!(mma, 0xD5A0, AtNamed<Ab, 0>, SX, SY, SX, UY, BAc, Add, PP, Sub, PP),

    // [[[XXX_mm_XXX_mm_XXX]]]
    inst!(mma, 0xCA00, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, UX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xCA01, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, SX, UY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xCA02, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, UX, SY, BAc, Sub, PA, Sub, PA),
    inst!(mma, 0xCA03, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, SX, UY, BAc, Sub, PA, Sub, PA),
    inst!(mma, 0xCA04, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, UX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0xCA05, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, SX, UY, BAc, Add, PP, Add, PA),
    inst!(mma, 0xCA06, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, UX, SY, BAc, Add, PA, Add, PA),
    inst!(mma, 0xCA07, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, UX, SY, SX, UY, BAc, Add, PA, Add, PA),
    inst!(mma, 0xCB00, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, UX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma, 0xCB01, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PP),
    inst!(mma, 0xCB02, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, UX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xCB03, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0xCB04, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, UX, SY, BAc, Add, PP, Add, PP),
    inst!(mma, 0xCB05, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, UY, BAc, Add, PP, Add, PP),
    inst!(mma, 0xCB06, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, UX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0xCB07, At<ArpRn1, 5>, At<ArpStep1, 3>, At<ArpStep1, 4>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),

    inst!(mma, 0x0D30, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, EMod, DMod, AtNamed<Ax, 0>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x0D20, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, DMod, EMod, AtNamed<Ax, 0>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x4B50, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, DMod, DMod, AtNamed<Ax, 0>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),

    inst!(mma, 0x9861, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, EMod, DMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma, 0x9862, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, DMod, EMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma, 0x9863, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, DMod, DMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),

    inst!(mma, 0x98E1, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, EMod, DMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x98E2, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, DMod, EMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x98E3, At<ArpRn1, 4>, At<ArpStep1, 2>, At<ArpStep1, 3>, DMod, DMod, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),

    inst!(mma, 0x80C8, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, EMod, EMod, AtNamed<Ab, 10>, SX, SY, SX, SY, BAc, Add, PP, Sub, PP),
    inst!(mma, 0x81C8, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, EMod, EMod, AtNamed<Ab, 10>, SX, SY, SX, SY, BAc, Add, PP, Sub, PA),
    inst!(mma, 0x82C8, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, EMod, EMod, AtNamed<Ab, 10>, SX, SY, SX, SY, BZr, Add, PP, Add, PP),
    inst!(mma, 0x83C8, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, EMod, EMod, AtNamed<Ab, 10>, SX, SY, SX, SY, BZr, Add, PP, Add, PA),

    inst!(mma, 0x80C2, At<ArpRn1, 0>, At<ArpStep1, 8>, At<ArpStep1, 9>, EMod, EMod, AtNamed<Ab, 10>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),
    inst!(mma, 0x49C8, At<ArpRn1, 2>, At<ArpStep1, 0>, At<ArpStep1, 1>, EMod, EMod, AtNamed<Ab, 4>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma, 0x00C0, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, EMod, EMod, AtNamed<Ab, 4>, SX, SY, SX, SY, BZr, Add, PP, Sub, PP),
    inst!(mma, 0x00C1, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, EMod, EMod, AtNamed<Ab, 4>, SX, SY, SX, SY, BZr, Add, PP, Sub, PA),
    inst!(mma, 0xD7A0, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, EMod, EMod, AtNamed<Ax, 4>, SX, SY, SX, SY, BSv, Add, PP, Add, PP),
    inst!(mma, 0xD7A1, At<ArpRn1, 3>, At<ArpStep1, 1>, At<ArpStep1, 2>, EMod, EMod, AtNamed<Ax, 4>, SX, SY, SX, SY, BSr, Add, PP, Add, PP),

    inst!(mma, 0xC800, At<ArpRn2, 4>, At<ArpStep2, 0>, At<ArpStep2, 2>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma, 0xC900, At<ArpRn2, 4>, At<ArpStep2, 0>, At<ArpStep2, 2>, EMod, EMod, AtNamed<Ab, 6>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PP),

    // [[[XXX_mx_XXX_xy_XXX]]]
    inst!(mma_mx_xy, 0xD5E0, At<ArRn1, 1>, At<ArStep1, 0>, AtNamed<Ax, 3>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma_mx_xy, 0xD5E4, At<ArRn1, 1>, At<ArStep1, 0>, AtNamed<Ax, 3>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),

    // [[[XXX_xy_XXX_mx_XXX]]]
    inst!(mma_xy_mx, 0x8862, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma_xy_mx, 0x8A62, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),

    // [[[XXX_my_XXX_my_XXX]]]
    inst!(mma_my_my, 0x4DA0, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 4>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PP),
    inst!(mma_my_my, 0x4DA1, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 4>, SX, SY, SX, UY, BAc, Sub, PP, Sub, PA),
    inst!(mma_my_my, 0x4DA2, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 4>, SX, SY, SX, UY, BAc, Add, PP, Add, PP),
    inst!(mma_my_my, 0x4DA3, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 4>, SX, SY, SX, UY, BAc, Add, PP, Add, PA),

    inst!(mma_my_my, 0x94E0, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma_my_my, 0x94E1, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, UX, SY, BAc, Sub, PP, Sub, PP),
    inst!(mma_my_my, 0x94E2, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma_my_my, 0x94E3, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, UX, SY, BAc, Sub, PP, Sub, PA),
    inst!(mma_my_my, 0x94E4, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma_my_my, 0x94E5, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, UX, SY, BAc, Add, PP, Add, PP),
    inst!(mma_my_my, 0x94E6, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, SX, SY, BAc, Add, PP, Add, PA),
    inst!(mma_my_my, 0x94E7, At<ArRn1, 4>, At<ArStep1, 3>, AtNamed<Ax, 8>, SX, SY, UX, SY, BAc, Add, PP, Add, PA),

    // [[[XXX_xy_XXX_xy_XXX_mov]]]
    inst!(mma_mov, 0x4FA0, At<Axh, 6>, At<Bxh, 2>, At<ArRn1, 1>, At<ArStep1, 0>, AtNamed<Ab, 3>, SX, SY, SX, SY, BAc, Add, PP, Add, PP),
    inst!(mma_mov, 0xD3A0, At<Axh, 6>, At<Bxh, 2>, At<ArRn1, 1>, At<ArStep1, 0>, AtNamed<Ab, 3>, SX, SY, SX, SY, BAc, Add, PP, Sub, PP),
    inst!(mma_mov, 0x80D0, At<Axh, 9>, At<Bxh, 8>, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 10>, SX, SY, SX, SY, BSv, Add, PP, Sub, PP),
    inst!(mma_mov, 0x80D1, At<Axh, 9>, At<Bxh, 8>, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 10>, SX, SY, SX, SY, BSr, Add, PP, Sub, PP),
    inst!(mma_mov, 0x80D2, At<Axh, 9>, At<Bxh, 8>, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 10>, SX, SY, SX, SY, BSv, Add, PP, Add, PP),
    inst!(mma_mov, 0x80D3, At<Axh, 9>, At<Bxh, 8>, At<ArRn1, 3>, At<ArStep1, 2>, AtNamed<Ax, 10>, SX, SY, SX, SY, BSr, Add, PP, Add, PP),
    inst!(mma_mov, 0x5818, At<ArRn2, 7>, At<ArStep1, 6>, AtNamed<Ax, 0>, SX, SY, SX, SY, BSv, Add, PP, Sub, PP),
    inst!(mma_mov, 0x5838, At<ArRn2, 7>, At<ArStep1, 6>, AtNamed<Ax, 0>, SX, SY, SX, SY, BSr, Add, PP, Sub, PP),

    inst!(addhp, 0x90E0, At<ArRn2, 2>, At<ArStep2, 0>, At<Px, 4>, At<Ax, 8>),
    ]
}

// clang-format on

/// The decode table and, for every opcode, the line that decodes it (the
/// last entry, past the table, being `undefined`).
pub struct Decoders {
    table: Vec<Matcher>,
    index: Box<[u16]>,
}

impl Decoders {
    /// `Decode` for every opcode, as `GetDecoderTable` builds it.
    fn build() -> Self {
        let mut table = get_decode_table();
        let undefined = table.len() as u16;
        let index = (0..=u16::MAX)
            .map(|instruction| {
                let mut matching = table.iter().enumerate().filter(|(_, m)| m.matches(instruction));
                match matching.next() {
                    None => undefined,
                    Some((at, _)) => {
                        if let Some((other, _)) = matching.next() {
                            error!(
                                "Teakra: opcode {instruction:04X} matches {} and {}",
                                table[at].get_name(),
                                table[other].get_name()
                            );
                        }
                        at as u16
                    }
                }
            })
            .collect();
        table.push(Matcher::all_matcher(|v, opcode, _| v.undefined(opcode)));
        Self { table, index }
    }

    /// Built once and shared: the table is the same for every DSP.
    pub fn get() -> &'static Self {
        static DECODERS: OnceLock<Decoders> = OnceLock::new();
        DECODERS.get_or_init(Self::build)
    }

    /// The line that decodes `opcode`.
    #[must_use]
    pub fn decode(&self, opcode: u16) -> &Matcher {
        &self.table[usize::from(self.index[usize::from(opcode)])]
    }
}

/// The handlers by name: each takes what its lines pass, and picks the
/// interpreter's method for that combination, as C++ overloading picks one.
#[allow(non_camel_case_types, reason = "the names are the instructions'")]
pub mod insts {
    use super::{Call, Interpreter};
    use crate::teakra::operand::*;

    pub struct nop;
    impl Call<()> for nop {
        fn call(v: &mut Interpreter, _a: ()) {
            v.nop();
        }
    }

    pub struct norm;
    impl Call<(Ax, Rn, StepZIDS)> for norm {
        fn call(v: &mut Interpreter, a: (Ax, Rn, StepZIDS)) {
            v.norm(a.0, a.1, a.2);
        }
    }

    pub struct swap;
    impl Call<(SwapType,)> for swap {
        fn call(v: &mut Interpreter, a: (SwapType,)) {
            v.swap(a.0);
        }
    }

    pub struct trap;
    impl Call<()> for trap {
        fn call(v: &mut Interpreter, _a: ()) {
            v.trap();
        }
    }

    pub struct alm;
    impl Call<(Alm, MemImm8, Ax)> for alm {
        fn call(v: &mut Interpreter, a: (Alm, MemImm8, Ax)) {
            v.alm_alm_mem_imm8_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Alm, Rn, StepZIDS, Ax)> for alm {
        fn call(v: &mut Interpreter, a: (Alm, Rn, StepZIDS, Ax)) {
            v.alm_alm_rn_step_zids_ax(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Alm, Register, Ax)> for alm {
        fn call(v: &mut Interpreter, a: (Alm, Register, Ax)) {
            v.alm_alm_register_ax(a.0, a.1, a.2);
        }
    }

    pub struct alm_r6;
    impl Call<(Alm, Ax)> for alm_r6 {
        fn call(v: &mut Interpreter, a: (Alm, Ax)) {
            v.alm_r6(a.0, a.1);
        }
    }

    pub struct alu;
    impl Call<(Alu, MemImm16, Ax)> for alu {
        fn call(v: &mut Interpreter, a: (Alu, MemImm16, Ax)) {
            v.alu_alu_mem_imm16_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Alu, MemR7Imm16, Ax)> for alu {
        fn call(v: &mut Interpreter, a: (Alu, MemR7Imm16, Ax)) {
            v.alu_alu_mem_r7_imm16_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Alu, Imm16, Ax)> for alu {
        fn call(v: &mut Interpreter, a: (Alu, Imm16, Ax)) {
            v.alu_alu_imm16_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Alu, Imm8, Ax)> for alu {
        fn call(v: &mut Interpreter, a: (Alu, Imm8, Ax)) {
            v.alu_alu_imm8_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Alu, MemR7Imm7s, Ax)> for alu {
        fn call(v: &mut Interpreter, a: (Alu, MemR7Imm7s, Ax)) {
            v.alu_alu_mem_r7_imm7s_ax(a.0, a.1, a.2);
        }
    }

    pub struct or_;
    impl Call<(Ab, Ax, Ax)> for or_ {
        fn call(v: &mut Interpreter, a: (Ab, Ax, Ax)) {
            v.or_ab_ax_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Ax, Bx, Ax)> for or_ {
        fn call(v: &mut Interpreter, a: (Ax, Bx, Ax)) {
            v.or_ax_bx_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Bx, Bx, Ax)> for or_ {
        fn call(v: &mut Interpreter, a: (Bx, Bx, Ax)) {
            v.or_bx_bx_ax(a.0, a.1, a.2);
        }
    }

    pub struct alb;
    impl Call<(Alb, Imm16, MemImm8)> for alb {
        fn call(v: &mut Interpreter, a: (Alb, Imm16, MemImm8)) {
            v.alb_alb_imm16_mem_imm8(a.0, a.1, a.2);
        }
    }
    impl Call<(Alb, Imm16, Rn, StepZIDS)> for alb {
        fn call(v: &mut Interpreter, a: (Alb, Imm16, Rn, StepZIDS)) {
            v.alb_alb_imm16_rn_step_zids(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Alb, Imm16, Register)> for alb {
        fn call(v: &mut Interpreter, a: (Alb, Imm16, Register)) {
            v.alb_alb_imm16_register(a.0, a.1, a.2);
        }
    }
    impl Call<(Alb, Imm16, SttMod)> for alb {
        fn call(v: &mut Interpreter, a: (Alb, Imm16, SttMod)) {
            v.alb_alb_imm16_stt_mod(a.0, a.1, a.2);
        }
    }

    pub struct alb_r6;
    impl Call<(Alb, Imm16)> for alb_r6 {
        fn call(v: &mut Interpreter, a: (Alb, Imm16)) {
            v.alb_r6(a.0, a.1);
        }
    }

    pub struct add;
    impl Call<(Ab, Bx)> for add {
        fn call(v: &mut Interpreter, a: (Ab, Bx)) {
            v.add_ab_bx(a.0, a.1);
        }
    }
    impl Call<(Bx, Ax)> for add {
        fn call(v: &mut Interpreter, a: (Bx, Ax)) {
            v.add_bx_ax(a.0, a.1);
        }
    }
    impl Call<(Px, Bx)> for add {
        fn call(v: &mut Interpreter, a: (Px, Bx)) {
            v.add_px_bx(a.0, a.1);
        }
    }

    pub struct add_p1;
    impl Call<(Ax,)> for add_p1 {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.add_p1(a.0);
        }
    }

    pub struct sub;
    impl Call<(Ab, Bx)> for sub {
        fn call(v: &mut Interpreter, a: (Ab, Bx)) {
            v.sub_ab_bx(a.0, a.1);
        }
    }
    impl Call<(Bx, Ax)> for sub {
        fn call(v: &mut Interpreter, a: (Bx, Ax)) {
            v.sub_bx_ax(a.0, a.1);
        }
    }
    impl Call<(Px, Bx)> for sub {
        fn call(v: &mut Interpreter, a: (Px, Bx)) {
            v.sub_px_bx(a.0, a.1);
        }
    }

    pub struct sub_p1;
    impl Call<(Ax,)> for sub_p1 {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.sub_p1(a.0);
        }
    }

    pub struct app;
    impl Call<(Ab, SumBase, bool, bool, bool, bool)> for app {
        fn call(v: &mut Interpreter, a: (Ab, SumBase, bool, bool, bool, bool)) {
            v.app(a.0, a.1, a.2, a.3, a.4, a.5);
        }
    }

    pub struct add_add;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for add_add {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.add_add(a.0, a.1, a.2, a.3);
        }
    }

    pub struct add_sub;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for add_sub {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.add_sub(a.0, a.1, a.2, a.3);
        }
    }

    pub struct sub_add;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for sub_add {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.sub_add(a.0, a.1, a.2, a.3);
        }
    }

    pub struct sub_sub;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for sub_sub {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.sub_sub(a.0, a.1, a.2, a.3);
        }
    }

    pub struct add_sub_sv;
    impl Call<(ArRn1, ArStep1, Ab)> for add_sub_sv {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1, Ab)) {
            v.add_sub_sv(a.0, a.1, a.2);
        }
    }

    pub struct sub_add_sv;
    impl Call<(ArRn1, ArStep1, Ab)> for sub_add_sv {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1, Ab)) {
            v.sub_add_sv(a.0, a.1, a.2);
        }
    }

    pub struct sub_add_i_mov_j_sv;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for sub_add_i_mov_j_sv {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.sub_add_i_mov_j_sv(a.0, a.1, a.2, a.3);
        }
    }

    pub struct sub_add_j_mov_i_sv;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for sub_add_j_mov_i_sv {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.sub_add_j_mov_i_sv(a.0, a.1, a.2, a.3);
        }
    }

    pub struct add_sub_i_mov_j;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for add_sub_i_mov_j {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.add_sub_i_mov_j(a.0, a.1, a.2, a.3);
        }
    }

    pub struct add_sub_j_mov_i;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for add_sub_j_mov_i {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.add_sub_j_mov_i(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mul;
    impl Call<(Mul3, Rn, StepZIDS, Imm16, Ax)> for mul {
        fn call(v: &mut Interpreter, a: (Mul3, Rn, StepZIDS, Imm16, Ax)) {
            v.mul_mul3_rn_step_zids_imm16_ax(a.0, a.1, a.2, a.3, a.4);
        }
    }
    impl Call<(Mul3, R45, StepZIDS, R0123, StepZIDS, Ax)> for mul {
        fn call(v: &mut Interpreter, a: (Mul3, R45, StepZIDS, R0123, StepZIDS, Ax)) {
            v.mul_mul3_r45_step_zids_r0123_step_zids_ax(a.0, a.1, a.2, a.3, a.4, a.5);
        }
    }

    pub struct mul_y0;
    impl Call<(Mul3, Rn, StepZIDS, Ax)> for mul_y0 {
        fn call(v: &mut Interpreter, a: (Mul3, Rn, StepZIDS, Ax)) {
            v.mul_y0_mul3_rn_step_zids_ax(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Mul3, Register, Ax)> for mul_y0 {
        fn call(v: &mut Interpreter, a: (Mul3, Register, Ax)) {
            v.mul_y0_mul3_register_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Mul2, MemImm8, Ax)> for mul_y0 {
        fn call(v: &mut Interpreter, a: (Mul2, MemImm8, Ax)) {
            v.mul_y0_mul2_mem_imm8_ax(a.0, a.1, a.2);
        }
    }

    pub struct mul_y0_r6;
    impl Call<(Mul3, Ax)> for mul_y0_r6 {
        fn call(v: &mut Interpreter, a: (Mul3, Ax)) {
            v.mul_y0_r6(a.0, a.1);
        }
    }

    pub struct mpyi;
    impl Call<(Imm8s,)> for mpyi {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mpyi(a.0);
        }
    }

    pub struct msu;
    impl Call<(R45, StepZIDS, R0123, StepZIDS, Ax)> for msu {
        fn call(v: &mut Interpreter, a: (R45, StepZIDS, R0123, StepZIDS, Ax)) {
            v.msu_r45_step_zids_r0123_step_zids_ax(a.0, a.1, a.2, a.3, a.4);
        }
    }
    impl Call<(Rn, StepZIDS, Imm16, Ax)> for msu {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Imm16, Ax)) {
            v.msu_rn_step_zids_imm16_ax(a.0, a.1, a.2, a.3);
        }
    }

    pub struct msusu;
    impl Call<(ArRn2, ArStep2, Ax)> for msusu {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Ax)) {
            v.msusu(a.0, a.1, a.2);
        }
    }

    pub struct mac_x1to0;
    impl Call<(Ax,)> for mac_x1to0 {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.mac_x1to0(a.0);
        }
    }

    pub struct mac1;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ax)> for mac1 {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ax)) {
            v.mac1(a.0, a.1, a.2, a.3);
        }
    }

    pub struct moda4;
    impl Call<(Moda4, Ax, Cond)> for moda4 {
        fn call(v: &mut Interpreter, a: (Moda4, Ax, Cond)) {
            v.moda4(a.0, a.1, a.2);
        }
    }

    pub struct moda3;
    impl Call<(Moda3, Bx, Cond)> for moda3 {
        fn call(v: &mut Interpreter, a: (Moda3, Bx, Cond)) {
            v.moda3(a.0, a.1, a.2);
        }
    }

    pub struct pacr1;
    impl Call<(Ax,)> for pacr1 {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.pacr1(a.0);
        }
    }

    pub struct clr;
    impl Call<(Ab, Ab)> for clr {
        fn call(v: &mut Interpreter, a: (Ab, Ab)) {
            v.clr(a.0, a.1);
        }
    }

    pub struct clrr;
    impl Call<(Ab, Ab)> for clrr {
        fn call(v: &mut Interpreter, a: (Ab, Ab)) {
            v.clrr(a.0, a.1);
        }
    }

    pub struct bkrep;
    impl Call<(Imm8, Address16)> for bkrep {
        fn call(v: &mut Interpreter, a: (Imm8, Address16)) {
            v.bkrep_imm8_address16(a.0, a.1);
        }
    }
    impl Call<(Register, Address18_16, Address18_2)> for bkrep {
        fn call(v: &mut Interpreter, a: (Register, Address18_16, Address18_2)) {
            v.bkrep_register_address18_16_address18_2(a.0, a.1, a.2);
        }
    }

    pub struct bkrep_r6;
    impl Call<(Address18_16, Address18_2)> for bkrep_r6 {
        fn call(v: &mut Interpreter, a: (Address18_16, Address18_2)) {
            v.bkrep_r6(a.0, a.1);
        }
    }

    pub struct bkreprst;
    impl Call<(ArRn2,)> for bkreprst {
        fn call(v: &mut Interpreter, a: (ArRn2,)) {
            v.bkreprst(a.0);
        }
    }

    pub struct bkreprst_memsp;
    impl Call<()> for bkreprst_memsp {
        fn call(v: &mut Interpreter, _a: ()) {
            v.bkreprst_memsp();
        }
    }

    pub struct bkrepsto;
    impl Call<(ArRn2,)> for bkrepsto {
        fn call(v: &mut Interpreter, a: (ArRn2,)) {
            v.bkrepsto(a.0);
        }
    }

    pub struct bkrepsto_memsp;
    impl Call<()> for bkrepsto_memsp {
        fn call(v: &mut Interpreter, _a: ()) {
            v.bkrepsto_memsp();
        }
    }

    pub struct banke;
    impl Call<(BankFlags,)> for banke {
        fn call(v: &mut Interpreter, a: (BankFlags,)) {
            v.banke(a.0);
        }
    }

    pub struct bankr;
    impl Call<()> for bankr {
        fn call(v: &mut Interpreter, _a: ()) {
            v.bankr();
        }
    }
    impl Call<(Ar,)> for bankr {
        fn call(v: &mut Interpreter, a: (Ar,)) {
            v.bankr_ar(a.0);
        }
    }
    impl Call<(Ar, Arp)> for bankr {
        fn call(v: &mut Interpreter, a: (Ar, Arp)) {
            v.bankr_ar_arp(a.0, a.1);
        }
    }
    impl Call<(Arp,)> for bankr {
        fn call(v: &mut Interpreter, a: (Arp,)) {
            v.bankr_arp(a.0);
        }
    }

    pub struct bitrev;
    impl Call<(Rn,)> for bitrev {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.bitrev(a.0);
        }
    }

    pub struct bitrev_dbrv;
    impl Call<(Rn,)> for bitrev_dbrv {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.bitrev_dbrv(a.0);
        }
    }

    pub struct bitrev_ebrv;
    impl Call<(Rn,)> for bitrev_ebrv {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.bitrev_ebrv(a.0);
        }
    }

    pub struct br;
    impl Call<(Address18_16, Address18_2, Cond)> for br {
        fn call(v: &mut Interpreter, a: (Address18_16, Address18_2, Cond)) {
            v.br(a.0, a.1, a.2);
        }
    }

    pub struct brr;
    impl Call<(RelAddr7, Cond)> for brr {
        fn call(v: &mut Interpreter, a: (RelAddr7, Cond)) {
            v.brr(a.0, a.1);
        }
    }

    pub struct break_;
    impl Call<()> for break_ {
        fn call(v: &mut Interpreter, _a: ()) {
            v.break_();
        }
    }

    pub struct call;
    impl Call<(Address18_16, Address18_2, Cond)> for call {
        fn call(v: &mut Interpreter, a: (Address18_16, Address18_2, Cond)) {
            v.call(a.0, a.1, a.2);
        }
    }

    pub struct calla;
    impl Call<(Axl,)> for calla {
        fn call(v: &mut Interpreter, a: (Axl,)) {
            v.calla_axl(a.0);
        }
    }
    impl Call<(Ax,)> for calla {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.calla_ax(a.0);
        }
    }

    pub struct callr;
    impl Call<(RelAddr7, Cond)> for callr {
        fn call(v: &mut Interpreter, a: (RelAddr7, Cond)) {
            v.callr(a.0, a.1);
        }
    }

    pub struct cntx_s;
    impl Call<()> for cntx_s {
        fn call(v: &mut Interpreter, _a: ()) {
            v.cntx_s();
        }
    }

    pub struct cntx_r;
    impl Call<()> for cntx_r {
        fn call(v: &mut Interpreter, _a: ()) {
            v.cntx_r();
        }
    }

    pub struct ret;
    impl Call<(Cond,)> for ret {
        fn call(v: &mut Interpreter, a: (Cond,)) {
            v.ret(a.0);
        }
    }

    pub struct retd;
    impl Call<()> for retd {
        fn call(v: &mut Interpreter, _a: ()) {
            v.retd();
        }
    }

    pub struct reti;
    impl Call<(Cond,)> for reti {
        fn call(v: &mut Interpreter, a: (Cond,)) {
            v.reti(a.0);
        }
    }

    pub struct retic;
    impl Call<(Cond,)> for retic {
        fn call(v: &mut Interpreter, a: (Cond,)) {
            v.retic(a.0);
        }
    }

    pub struct retid;
    impl Call<()> for retid {
        fn call(v: &mut Interpreter, _a: ()) {
            v.retid();
        }
    }

    pub struct retidc;
    impl Call<()> for retidc {
        fn call(v: &mut Interpreter, _a: ()) {
            v.retidc();
        }
    }

    pub struct rets;
    impl Call<(Imm8,)> for rets {
        fn call(v: &mut Interpreter, a: (Imm8,)) {
            v.rets(a.0);
        }
    }

    pub struct load_ps;
    impl Call<(Imm2,)> for load_ps {
        fn call(v: &mut Interpreter, a: (Imm2,)) {
            v.load_ps(a.0);
        }
    }

    pub struct load_stepi;
    impl Call<(Imm7s,)> for load_stepi {
        fn call(v: &mut Interpreter, a: (Imm7s,)) {
            v.load_stepi(a.0);
        }
    }

    pub struct load_stepj;
    impl Call<(Imm7s,)> for load_stepj {
        fn call(v: &mut Interpreter, a: (Imm7s,)) {
            v.load_stepj(a.0);
        }
    }

    pub struct load_page;
    impl Call<(Imm8,)> for load_page {
        fn call(v: &mut Interpreter, a: (Imm8,)) {
            v.load_page(a.0);
        }
    }

    pub struct load_modi;
    impl Call<(Imm9,)> for load_modi {
        fn call(v: &mut Interpreter, a: (Imm9,)) {
            v.load_modi(a.0);
        }
    }

    pub struct load_modj;
    impl Call<(Imm9,)> for load_modj {
        fn call(v: &mut Interpreter, a: (Imm9,)) {
            v.load_modj(a.0);
        }
    }

    pub struct load_movpd;
    impl Call<(Imm2,)> for load_movpd {
        fn call(v: &mut Interpreter, a: (Imm2,)) {
            v.load_movpd(a.0);
        }
    }

    pub struct load_ps01;
    impl Call<(Imm4,)> for load_ps01 {
        fn call(v: &mut Interpreter, a: (Imm4,)) {
            v.load_ps01(a.0);
        }
    }

    pub struct push;
    impl Call<(Imm16,)> for push {
        fn call(v: &mut Interpreter, a: (Imm16,)) {
            v.push_imm16(a.0);
        }
    }
    impl Call<(Register,)> for push {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.push_register(a.0);
        }
    }
    impl Call<(Abe,)> for push {
        fn call(v: &mut Interpreter, a: (Abe,)) {
            v.push_abe(a.0);
        }
    }
    impl Call<(ArArpSttMod,)> for push {
        fn call(v: &mut Interpreter, a: (ArArpSttMod,)) {
            v.push_ar_arp_stt_mod(a.0);
        }
    }
    impl Call<(Px,)> for push {
        fn call(v: &mut Interpreter, a: (Px,)) {
            v.push_px(a.0);
        }
    }

    pub struct push_prpage;
    impl Call<()> for push_prpage {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_prpage();
        }
    }

    pub struct push_r6;
    impl Call<()> for push_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_r6();
        }
    }

    pub struct push_repc;
    impl Call<()> for push_repc {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_repc();
        }
    }

    pub struct push_x0;
    impl Call<()> for push_x0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_x0();
        }
    }

    pub struct push_x1;
    impl Call<()> for push_x1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_x1();
        }
    }

    pub struct push_y1;
    impl Call<()> for push_y1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.push_y1();
        }
    }

    pub struct pusha;
    impl Call<(Ax,)> for pusha {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.pusha_ax(a.0);
        }
    }
    impl Call<(Bx,)> for pusha {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.pusha_bx(a.0);
        }
    }

    pub struct pop;
    impl Call<(Register,)> for pop {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.pop_register(a.0);
        }
    }
    impl Call<(Abe,)> for pop {
        fn call(v: &mut Interpreter, a: (Abe,)) {
            v.pop_abe(a.0);
        }
    }
    impl Call<(ArArpSttMod,)> for pop {
        fn call(v: &mut Interpreter, a: (ArArpSttMod,)) {
            v.pop_ar_arp_stt_mod(a.0);
        }
    }
    impl Call<(Bx,)> for pop {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.pop_bx(a.0);
        }
    }
    impl Call<(Px,)> for pop {
        fn call(v: &mut Interpreter, a: (Px,)) {
            v.pop_px(a.0);
        }
    }

    pub struct pop_prpage;
    impl Call<()> for pop_prpage {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_prpage();
        }
    }

    pub struct pop_r6;
    impl Call<()> for pop_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_r6();
        }
    }

    pub struct pop_repc;
    impl Call<()> for pop_repc {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_repc();
        }
    }

    pub struct pop_x0;
    impl Call<()> for pop_x0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_x0();
        }
    }

    pub struct pop_x1;
    impl Call<()> for pop_x1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_x1();
        }
    }

    pub struct pop_y1;
    impl Call<()> for pop_y1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.pop_y1();
        }
    }

    pub struct popa;
    impl Call<(Ab,)> for popa {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.popa(a.0);
        }
    }

    pub struct rep;
    impl Call<(Imm8,)> for rep {
        fn call(v: &mut Interpreter, a: (Imm8,)) {
            v.rep_imm8(a.0);
        }
    }
    impl Call<(Register,)> for rep {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.rep_register(a.0);
        }
    }

    pub struct rep_r6;
    impl Call<()> for rep_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.rep_r6();
        }
    }

    pub struct shfc;
    impl Call<(Ab, Ab, Cond)> for shfc {
        fn call(v: &mut Interpreter, a: (Ab, Ab, Cond)) {
            v.shfc(a.0, a.1, a.2);
        }
    }

    pub struct shfi;
    impl Call<(Ab, Ab, Imm6s)> for shfi {
        fn call(v: &mut Interpreter, a: (Ab, Ab, Imm6s)) {
            v.shfi(a.0, a.1, a.2);
        }
    }

    pub struct tst4b;
    impl Call<(ArRn2, ArStep2)> for tst4b {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2)) {
            v.tst4b_ar_rn2_ar_step2(a.0, a.1);
        }
    }
    impl Call<(ArRn2, ArStep2, Ax)> for tst4b {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Ax)) {
            v.tst4b_ar_rn2_ar_step2_ax(a.0, a.1, a.2);
        }
    }

    pub struct tstb;
    impl Call<(MemImm8, Imm4)> for tstb {
        fn call(v: &mut Interpreter, a: (MemImm8, Imm4)) {
            v.tstb_mem_imm8_imm4(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS, Imm4)> for tstb {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Imm4)) {
            v.tstb_rn_step_zids_imm4(a.0, a.1, a.2);
        }
    }
    impl Call<(Register, Imm4)> for tstb {
        fn call(v: &mut Interpreter, a: (Register, Imm4)) {
            v.tstb_register_imm4(a.0, a.1);
        }
    }
    impl Call<(SttMod, Imm16)> for tstb {
        fn call(v: &mut Interpreter, a: (SttMod, Imm16)) {
            v.tstb_stt_mod_imm16(a.0, a.1);
        }
    }

    pub struct tstb_r6;
    impl Call<(Imm4,)> for tstb_r6 {
        fn call(v: &mut Interpreter, a: (Imm4,)) {
            v.tstb_r6(a.0);
        }
    }

    pub struct and_;
    impl Call<(Ab, Ab, Ax)> for and_ {
        fn call(v: &mut Interpreter, a: (Ab, Ab, Ax)) {
            v.and_(a.0, a.1, a.2);
        }
    }

    pub struct dint;
    impl Call<()> for dint {
        fn call(v: &mut Interpreter, _a: ()) {
            v.dint();
        }
    }

    pub struct eint;
    impl Call<()> for eint {
        fn call(v: &mut Interpreter, _a: ()) {
            v.eint();
        }
    }

    pub struct exp;
    impl Call<(Bx,)> for exp {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.exp_bx(a.0);
        }
    }
    impl Call<(Bx, Ax)> for exp {
        fn call(v: &mut Interpreter, a: (Bx, Ax)) {
            v.exp_bx_ax(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS)> for exp {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS)) {
            v.exp_rn_step_zids(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS, Ax)> for exp {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Ax)) {
            v.exp_rn_step_zids_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Register,)> for exp {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.exp_register(a.0);
        }
    }
    impl Call<(Register, Ax)> for exp {
        fn call(v: &mut Interpreter, a: (Register, Ax)) {
            v.exp_register_ax(a.0, a.1);
        }
    }

    pub struct exp_r6;
    impl Call<()> for exp_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.exp_r6();
        }
    }
    impl Call<(Ax,)> for exp_r6 {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.exp_r6_ax(a.0);
        }
    }

    pub struct modr;
    impl Call<(Rn, StepZIDS)> for modr {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS)) {
            v.modr(a.0, a.1);
        }
    }

    pub struct modr_dmod;
    impl Call<(Rn, StepZIDS)> for modr_dmod {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS)) {
            v.modr_dmod(a.0, a.1);
        }
    }

    pub struct modr_i2;
    impl Call<(Rn,)> for modr_i2 {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.modr_i2(a.0);
        }
    }

    pub struct modr_i2_dmod;
    impl Call<(Rn,)> for modr_i2_dmod {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.modr_i2_dmod(a.0);
        }
    }

    pub struct modr_d2;
    impl Call<(Rn,)> for modr_d2 {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.modr_d2(a.0);
        }
    }

    pub struct modr_d2_dmod;
    impl Call<(Rn,)> for modr_d2_dmod {
        fn call(v: &mut Interpreter, a: (Rn,)) {
            v.modr_d2_dmod(a.0);
        }
    }

    pub struct modr_eemod;
    impl Call<(ArpRn2, ArpStep2, ArpStep2)> for modr_eemod {
        fn call(v: &mut Interpreter, a: (ArpRn2, ArpStep2, ArpStep2)) {
            v.modr_eemod(a.0, a.1, a.2);
        }
    }

    pub struct modr_edmod;
    impl Call<(ArpRn2, ArpStep2, ArpStep2)> for modr_edmod {
        fn call(v: &mut Interpreter, a: (ArpRn2, ArpStep2, ArpStep2)) {
            v.modr_edmod(a.0, a.1, a.2);
        }
    }

    pub struct modr_demod;
    impl Call<(ArpRn2, ArpStep2, ArpStep2)> for modr_demod {
        fn call(v: &mut Interpreter, a: (ArpRn2, ArpStep2, ArpStep2)) {
            v.modr_demod(a.0, a.1, a.2);
        }
    }

    pub struct modr_ddmod;
    impl Call<(ArpRn2, ArpStep2, ArpStep2)> for modr_ddmod {
        fn call(v: &mut Interpreter, a: (ArpRn2, ArpStep2, ArpStep2)) {
            v.modr_ddmod(a.0, a.1, a.2);
        }
    }

    pub struct mov;
    impl Call<(Ab, Ab)> for mov {
        fn call(v: &mut Interpreter, a: (Ab, Ab)) {
            v.mov_ab_ab(a.0, a.1);
        }
    }
    impl Call<(Ablh, MemImm8)> for mov {
        fn call(v: &mut Interpreter, a: (Ablh, MemImm8)) {
            v.mov_ablh_mem_imm8(a.0, a.1);
        }
    }
    impl Call<(Axl, MemImm16)> for mov {
        fn call(v: &mut Interpreter, a: (Axl, MemImm16)) {
            v.mov_axl_mem_imm16(a.0, a.1);
        }
    }
    impl Call<(Axl, MemR7Imm16)> for mov {
        fn call(v: &mut Interpreter, a: (Axl, MemR7Imm16)) {
            v.mov_axl_mem_r7_imm16(a.0, a.1);
        }
    }
    impl Call<(Axl, MemR7Imm7s)> for mov {
        fn call(v: &mut Interpreter, a: (Axl, MemR7Imm7s)) {
            v.mov_axl_mem_r7_imm7s(a.0, a.1);
        }
    }
    impl Call<(MemImm16, Ax)> for mov {
        fn call(v: &mut Interpreter, a: (MemImm16, Ax)) {
            v.mov_mem_imm16_ax(a.0, a.1);
        }
    }
    impl Call<(MemImm8, Ab)> for mov {
        fn call(v: &mut Interpreter, a: (MemImm8, Ab)) {
            v.mov_mem_imm8_ab(a.0, a.1);
        }
    }
    impl Call<(MemImm8, Ablh)> for mov {
        fn call(v: &mut Interpreter, a: (MemImm8, Ablh)) {
            v.mov_mem_imm8_ablh(a.0, a.1);
        }
    }
    impl Call<(MemImm8, RnOld)> for mov {
        fn call(v: &mut Interpreter, a: (MemImm8, RnOld)) {
            v.mov_mem_imm8_rn_old(a.0, a.1);
        }
    }
    impl Call<(Imm16, Bx)> for mov {
        fn call(v: &mut Interpreter, a: (Imm16, Bx)) {
            v.mov_imm16_bx(a.0, a.1);
        }
    }
    impl Call<(Imm16, Register)> for mov {
        fn call(v: &mut Interpreter, a: (Imm16, Register)) {
            v.mov_imm16_register(a.0, a.1);
        }
    }
    impl Call<(Imm8s, Axh)> for mov {
        fn call(v: &mut Interpreter, a: (Imm8s, Axh)) {
            v.mov_imm8s_axh(a.0, a.1);
        }
    }
    impl Call<(Imm8s, RnOld)> for mov {
        fn call(v: &mut Interpreter, a: (Imm8s, RnOld)) {
            v.mov_imm8s_rn_old(a.0, a.1);
        }
    }
    impl Call<(Imm8, Axl)> for mov {
        fn call(v: &mut Interpreter, a: (Imm8, Axl)) {
            v.mov_imm8_axl(a.0, a.1);
        }
    }
    impl Call<(MemR7Imm16, Ax)> for mov {
        fn call(v: &mut Interpreter, a: (MemR7Imm16, Ax)) {
            v.mov_mem_r7_imm16_ax(a.0, a.1);
        }
    }
    impl Call<(MemR7Imm7s, Ax)> for mov {
        fn call(v: &mut Interpreter, a: (MemR7Imm7s, Ax)) {
            v.mov_mem_r7_imm7s_ax(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS, Bx)> for mov {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Bx)) {
            v.mov_rn_step_zids_bx(a.0, a.1, a.2);
        }
    }
    impl Call<(Rn, StepZIDS, Register)> for mov {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Register)) {
            v.mov_rn_step_zids_register(a.0, a.1, a.2);
        }
    }
    impl Call<(RnOld, MemImm8)> for mov {
        fn call(v: &mut Interpreter, a: (RnOld, MemImm8)) {
            v.mov_rn_old_mem_imm8(a.0, a.1);
        }
    }
    impl Call<(Register, Rn, StepZIDS)> for mov {
        fn call(v: &mut Interpreter, a: (Register, Rn, StepZIDS)) {
            v.mov_register_rn_step_zids(a.0, a.1, a.2);
        }
    }
    impl Call<(Register, Bx)> for mov {
        fn call(v: &mut Interpreter, a: (Register, Bx)) {
            v.mov_register_bx(a.0, a.1);
        }
    }
    impl Call<(Register, Register)> for mov {
        fn call(v: &mut Interpreter, a: (Register, Register)) {
            v.mov_register_register(a.0, a.1);
        }
    }
    impl Call<(Imm16, ArArp)> for mov {
        fn call(v: &mut Interpreter, a: (Imm16, ArArp)) {
            v.mov_imm16_ar_arp(a.0, a.1);
        }
    }
    impl Call<(Imm16, SttMod)> for mov {
        fn call(v: &mut Interpreter, a: (Imm16, SttMod)) {
            v.mov_imm16_stt_mod(a.0, a.1);
        }
    }
    impl Call<(Abl, ArArp)> for mov {
        fn call(v: &mut Interpreter, a: (Abl, ArArp)) {
            v.mov_abl_ar_arp(a.0, a.1);
        }
    }
    impl Call<(Abl, SttMod)> for mov {
        fn call(v: &mut Interpreter, a: (Abl, SttMod)) {
            v.mov_abl_stt_mod(a.0, a.1);
        }
    }
    impl Call<(ArArp, Abl)> for mov {
        fn call(v: &mut Interpreter, a: (ArArp, Abl)) {
            v.mov_ar_arp_abl(a.0, a.1);
        }
    }
    impl Call<(SttMod, Abl)> for mov {
        fn call(v: &mut Interpreter, a: (SttMod, Abl)) {
            v.mov_stt_mod_abl(a.0, a.1);
        }
    }
    impl Call<(ArArp, ArRn1, ArStep1)> for mov {
        fn call(v: &mut Interpreter, a: (ArArp, ArRn1, ArStep1)) {
            v.mov_ar_arp_ar_rn1_ar_step1(a.0, a.1, a.2);
        }
    }
    impl Call<(SttMod, ArRn1, ArStep1)> for mov {
        fn call(v: &mut Interpreter, a: (SttMod, ArRn1, ArStep1)) {
            v.mov_stt_mod_ar_rn1_ar_step1(a.0, a.1, a.2);
        }
    }
    impl Call<(ArRn1, ArStep1, ArArp)> for mov {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1, ArArp)) {
            v.mov_ar_rn1_ar_step1_ar_arp(a.0, a.1, a.2);
        }
    }
    impl Call<(ArRn1, ArStep1, SttMod)> for mov {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1, SttMod)) {
            v.mov_ar_rn1_ar_step1_stt_mod(a.0, a.1, a.2);
        }
    }
    impl Call<(ArArpSttMod, MemR7Imm16)> for mov {
        fn call(v: &mut Interpreter, a: (ArArpSttMod, MemR7Imm16)) {
            v.mov_ar_arp_stt_mod_mem_r7_imm16(a.0, a.1);
        }
    }
    impl Call<(MemR7Imm16, ArArpSttMod)> for mov {
        fn call(v: &mut Interpreter, a: (MemR7Imm16, ArArpSttMod)) {
            v.mov_mem_r7_imm16_ar_arp_stt_mod(a.0, a.1);
        }
    }

    pub struct mov_dvm;
    impl Call<(Abl,)> for mov_dvm {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_dvm(a.0);
        }
    }

    pub struct mov_x0;
    impl Call<(Abl,)> for mov_x0 {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_x0(a.0);
        }
    }

    pub struct mov_x1;
    impl Call<(Abl,)> for mov_x1 {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_x1(a.0);
        }
    }

    pub struct mov_y1;
    impl Call<(Abl,)> for mov_y1 {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_y1(a.0);
        }
    }

    pub struct mov_eu;
    impl Call<(MemImm8, Axh)> for mov_eu {
        fn call(v: &mut Interpreter, a: (MemImm8, Axh)) {
            v.mov_eu(a.0, a.1);
        }
    }

    pub struct mov_sv;
    impl Call<(MemImm8,)> for mov_sv {
        fn call(v: &mut Interpreter, a: (MemImm8,)) {
            v.mov_sv_mem_imm8(a.0);
        }
    }
    impl Call<(Imm8s,)> for mov_sv {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mov_sv_imm8s(a.0);
        }
    }

    pub struct mov_dvm_to;
    impl Call<(Ab,)> for mov_dvm_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_dvm_to(a.0);
        }
    }

    pub struct mov_icr_to;
    impl Call<(Ab,)> for mov_icr_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_icr_to(a.0);
        }
    }

    pub struct mov_icr;
    impl Call<(Imm5,)> for mov_icr {
        fn call(v: &mut Interpreter, a: (Imm5,)) {
            v.mov_icr_imm5(a.0);
        }
    }
    impl Call<(Register,)> for mov_icr {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_icr_register(a.0);
        }
    }

    pub struct mov_ext0;
    impl Call<(Imm8s,)> for mov_ext0 {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mov_ext0(a.0);
        }
    }

    pub struct mov_ext1;
    impl Call<(Imm8s,)> for mov_ext1 {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mov_ext1(a.0);
        }
    }

    pub struct mov_ext2;
    impl Call<(Imm8s,)> for mov_ext2 {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mov_ext2(a.0);
        }
    }

    pub struct mov_ext3;
    impl Call<(Imm8s,)> for mov_ext3 {
        fn call(v: &mut Interpreter, a: (Imm8s,)) {
            v.mov_ext3(a.0);
        }
    }

    pub struct mov_memsp_to;
    impl Call<(Register,)> for mov_memsp_to {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_memsp_to(a.0);
        }
    }

    pub struct mov_mixp_to;
    impl Call<(Register,)> for mov_mixp_to {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_mixp_to_register(a.0);
        }
    }
    impl Call<(Bx,)> for mov_mixp_to {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.mov_mixp_to_bx(a.0);
        }
    }

    pub struct mov_mixp;
    impl Call<(Register,)> for mov_mixp {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_mixp(a.0);
        }
    }

    pub struct mov_repc_to;
    impl Call<(Ab,)> for mov_repc_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_repc_to_ab(a.0);
        }
    }
    impl Call<(Abl,)> for mov_repc_to {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_repc_to_abl(a.0);
        }
    }
    impl Call<(ArRn1, ArStep1)> for mov_repc_to {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1)) {
            v.mov_repc_to_ar_rn1_ar_step1(a.0, a.1);
        }
    }
    impl Call<(MemR7Imm16,)> for mov_repc_to {
        fn call(v: &mut Interpreter, a: (MemR7Imm16,)) {
            v.mov_repc_to_mem_r7_imm16(a.0);
        }
    }

    pub struct mov_sv_to;
    impl Call<(MemImm8,)> for mov_sv_to {
        fn call(v: &mut Interpreter, a: (MemImm8,)) {
            v.mov_sv_to(a.0);
        }
    }

    pub struct mov_x0_to;
    impl Call<(Ab,)> for mov_x0_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_x0_to(a.0);
        }
    }

    pub struct mov_x1_to;
    impl Call<(Ab,)> for mov_x1_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_x1_to(a.0);
        }
    }

    pub struct mov_y1_to;
    impl Call<(Ab,)> for mov_y1_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_y1_to(a.0);
        }
    }

    pub struct mov_r6;
    impl Call<(Imm16,)> for mov_r6 {
        fn call(v: &mut Interpreter, a: (Imm16,)) {
            v.mov_r6_imm16(a.0);
        }
    }
    impl Call<(Register,)> for mov_r6 {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_r6_register(a.0);
        }
    }
    impl Call<(Rn, StepZIDS)> for mov_r6 {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS)) {
            v.mov_r6_rn_step_zids(a.0, a.1);
        }
    }

    pub struct mov_repc;
    impl Call<(Imm16,)> for mov_repc {
        fn call(v: &mut Interpreter, a: (Imm16,)) {
            v.mov_repc_imm16(a.0);
        }
    }
    impl Call<(Abl,)> for mov_repc {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_repc_abl(a.0);
        }
    }
    impl Call<(ArRn1, ArStep1)> for mov_repc {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1)) {
            v.mov_repc_ar_rn1_ar_step1(a.0, a.1);
        }
    }
    impl Call<(MemR7Imm16,)> for mov_repc {
        fn call(v: &mut Interpreter, a: (MemR7Imm16,)) {
            v.mov_repc_mem_r7_imm16(a.0);
        }
    }

    pub struct mov_stepi0;
    impl Call<(Imm16,)> for mov_stepi0 {
        fn call(v: &mut Interpreter, a: (Imm16,)) {
            v.mov_stepi0(a.0);
        }
    }

    pub struct mov_stepj0;
    impl Call<(Imm16,)> for mov_stepj0 {
        fn call(v: &mut Interpreter, a: (Imm16,)) {
            v.mov_stepj0(a.0);
        }
    }

    pub struct mov_prpage;
    impl Call<(Imm4,)> for mov_prpage {
        fn call(v: &mut Interpreter, a: (Imm4,)) {
            v.mov_prpage_imm4(a.0);
        }
    }
    impl Call<(Abl,)> for mov_prpage {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_prpage_abl(a.0);
        }
    }

    pub struct movd;
    impl Call<(R0123, StepZIDS, R45, StepZIDS)> for movd {
        fn call(v: &mut Interpreter, a: (R0123, StepZIDS, R45, StepZIDS)) {
            v.movd(a.0, a.1, a.2, a.3);
        }
    }

    pub struct movp;
    impl Call<(Axl, Register)> for movp {
        fn call(v: &mut Interpreter, a: (Axl, Register)) {
            v.movp_axl_register(a.0, a.1);
        }
    }
    impl Call<(Ax, Register)> for movp {
        fn call(v: &mut Interpreter, a: (Ax, Register)) {
            v.movp_ax_register(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS, R0123, StepZIDS)> for movp {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, R0123, StepZIDS)) {
            v.movp_rn_step_zids_r0123_step_zids(a.0, a.1, a.2, a.3);
        }
    }

    pub struct movpdw;
    impl Call<(Ax,)> for movpdw {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.movpdw(a.0);
        }
    }

    pub struct mov_a0h_stepi0;
    impl Call<()> for mov_a0h_stepi0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_a0h_stepi0();
        }
    }

    pub struct mov_a0h_stepj0;
    impl Call<()> for mov_a0h_stepj0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_a0h_stepj0();
        }
    }

    pub struct mov_stepi0_a0h;
    impl Call<()> for mov_stepi0_a0h {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_stepi0_a0h();
        }
    }

    pub struct mov_stepj0_a0h;
    impl Call<()> for mov_stepj0_a0h {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_stepj0_a0h();
        }
    }

    pub struct mov_prpage_to;
    impl Call<(Abl,)> for mov_prpage_to {
        fn call(v: &mut Interpreter, a: (Abl,)) {
            v.mov_prpage_to(a.0);
        }
    }

    pub struct mov_pc;
    impl Call<(Ax,)> for mov_pc {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.mov_pc_ax(a.0);
        }
    }
    impl Call<(Bx,)> for mov_pc {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.mov_pc_bx(a.0);
        }
    }

    pub struct mov_mixp_r6;
    impl Call<()> for mov_mixp_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_mixp_r6();
        }
    }

    pub struct mov_p0h_to;
    impl Call<(Bx,)> for mov_p0h_to {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.mov_p0h_to_bx(a.0);
        }
    }
    impl Call<(Register,)> for mov_p0h_to {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_p0h_to_register(a.0);
        }
    }

    pub struct mov_p0h_r6;
    impl Call<()> for mov_p0h_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_p0h_r6();
        }
    }

    pub struct mov_p0;
    impl Call<(Ab,)> for mov_p0 {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_p0(a.0);
        }
    }

    pub struct mov_p1_to;
    impl Call<(Ab,)> for mov_p1_to {
        fn call(v: &mut Interpreter, a: (Ab,)) {
            v.mov_p1_to(a.0);
        }
    }

    pub struct mov2;
    impl Call<(Px, ArRn2, ArStep2)> for mov2 {
        fn call(v: &mut Interpreter, a: (Px, ArRn2, ArStep2)) {
            v.mov2_px_ar_rn2_ar_step2(a.0, a.1, a.2);
        }
    }
    impl Call<(ArRn2, ArStep2, Px)> for mov2 {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Px)) {
            v.mov2_ar_rn2_ar_step2_px(a.0, a.1, a.2);
        }
    }

    pub struct mov2s;
    impl Call<(Px, ArRn2, ArStep2)> for mov2s {
        fn call(v: &mut Interpreter, a: (Px, ArRn2, ArStep2)) {
            v.mov2s(a.0, a.1, a.2);
        }
    }

    pub struct mova;
    impl Call<(Ab, ArRn2, ArStep2)> for mova {
        fn call(v: &mut Interpreter, a: (Ab, ArRn2, ArStep2)) {
            v.mova_ab_ar_rn2_ar_step2(a.0, a.1, a.2);
        }
    }
    impl Call<(ArRn2, ArStep2, Ab)> for mova {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Ab)) {
            v.mova_ar_rn2_ar_step2_ab(a.0, a.1, a.2);
        }
    }

    pub struct mov_r6_to;
    impl Call<(Bx,)> for mov_r6_to {
        fn call(v: &mut Interpreter, a: (Bx,)) {
            v.mov_r6_to_bx(a.0);
        }
    }
    impl Call<(Register,)> for mov_r6_to {
        fn call(v: &mut Interpreter, a: (Register,)) {
            v.mov_r6_to_register(a.0);
        }
    }
    impl Call<(Rn, StepZIDS)> for mov_r6_to {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS)) {
            v.mov_r6_to_rn_step_zids(a.0, a.1);
        }
    }

    pub struct mov_r6_mixp;
    impl Call<()> for mov_r6_mixp {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_r6_mixp();
        }
    }

    pub struct mov_memsp_r6;
    impl Call<()> for mov_memsp_r6 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.mov_memsp_r6();
        }
    }

    pub struct movs;
    impl Call<(MemImm8, Ab)> for movs {
        fn call(v: &mut Interpreter, a: (MemImm8, Ab)) {
            v.movs_mem_imm8_ab(a.0, a.1);
        }
    }
    impl Call<(Rn, StepZIDS, Ab)> for movs {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Ab)) {
            v.movs_rn_step_zids_ab(a.0, a.1, a.2);
        }
    }
    impl Call<(Register, Ab)> for movs {
        fn call(v: &mut Interpreter, a: (Register, Ab)) {
            v.movs_register_ab(a.0, a.1);
        }
    }

    pub struct movs_r6_to;
    impl Call<(Ax,)> for movs_r6_to {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.movs_r6_to(a.0);
        }
    }

    pub struct movsi;
    impl Call<(RnOld, Ab, Imm5s)> for movsi {
        fn call(v: &mut Interpreter, a: (RnOld, Ab, Imm5s)) {
            v.movsi(a.0, a.1, a.2);
        }
    }

    pub struct mov2_axh_m_y0_m;
    impl Call<(Axh, ArRn2, ArStep2)> for mov2_axh_m_y0_m {
        fn call(v: &mut Interpreter, a: (Axh, ArRn2, ArStep2)) {
            v.mov2_axh_m_y0_m(a.0, a.1, a.2);
        }
    }

    pub struct mov2_ax_mij;
    impl Call<(Ab, ArpRn1, ArpStep1, ArpStep1)> for mov2_ax_mij {
        fn call(v: &mut Interpreter, a: (Ab, ArpRn1, ArpStep1, ArpStep1)) {
            v.mov2_ax_mij(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mov2_ax_mji;
    impl Call<(Ab, ArpRn1, ArpStep1, ArpStep1)> for mov2_ax_mji {
        fn call(v: &mut Interpreter, a: (Ab, ArpRn1, ArpStep1, ArpStep1)) {
            v.mov2_ax_mji(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mov2_mij_ax;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for mov2_mij_ax {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.mov2_mij_ax(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mov2_mji_ax;
    impl Call<(ArpRn1, ArpStep1, ArpStep1, Ab)> for mov2_mji_ax {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, Ab)) {
            v.mov2_mji_ax(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mov2_abh_m;
    impl Call<(Abh, Abh, ArRn1, ArStep1)> for mov2_abh_m {
        fn call(v: &mut Interpreter, a: (Abh, Abh, ArRn1, ArStep1)) {
            v.mov2_abh_m(a.0, a.1, a.2, a.3);
        }
    }

    pub struct exchange_iaj;
    impl Call<(Axh, ArpRn2, ArpStep2, ArpStep2)> for exchange_iaj {
        fn call(v: &mut Interpreter, a: (Axh, ArpRn2, ArpStep2, ArpStep2)) {
            v.exchange_iaj(a.0, a.1, a.2, a.3);
        }
    }

    pub struct exchange_riaj;
    impl Call<(Axh, ArpRn2, ArpStep2, ArpStep2)> for exchange_riaj {
        fn call(v: &mut Interpreter, a: (Axh, ArpRn2, ArpStep2, ArpStep2)) {
            v.exchange_riaj(a.0, a.1, a.2, a.3);
        }
    }

    pub struct exchange_jai;
    impl Call<(Axh, ArpRn2, ArpStep2, ArpStep2)> for exchange_jai {
        fn call(v: &mut Interpreter, a: (Axh, ArpRn2, ArpStep2, ArpStep2)) {
            v.exchange_jai(a.0, a.1, a.2, a.3);
        }
    }

    pub struct exchange_rjai;
    impl Call<(Axh, ArpRn2, ArpStep2, ArpStep2)> for exchange_rjai {
        fn call(v: &mut Interpreter, a: (Axh, ArpRn2, ArpStep2, ArpStep2)) {
            v.exchange_rjai(a.0, a.1, a.2, a.3);
        }
    }

    pub struct movr;
    impl Call<(ArRn2, ArStep2, Abh)> for movr {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Abh)) {
            v.movr_ar_rn2_ar_step2_abh(a.0, a.1, a.2);
        }
    }
    impl Call<(Rn, StepZIDS, Ax)> for movr {
        fn call(v: &mut Interpreter, a: (Rn, StepZIDS, Ax)) {
            v.movr_rn_step_zids_ax(a.0, a.1, a.2);
        }
    }
    impl Call<(Register, Ax)> for movr {
        fn call(v: &mut Interpreter, a: (Register, Ax)) {
            v.movr_register_ax(a.0, a.1);
        }
    }
    impl Call<(Bx, Ax)> for movr {
        fn call(v: &mut Interpreter, a: (Bx, Ax)) {
            v.movr_bx_ax(a.0, a.1);
        }
    }

    pub struct movr_r6_to;
    impl Call<(Ax,)> for movr_r6_to {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.movr_r6_to(a.0);
        }
    }

    pub struct lim;
    impl Call<(Ax, Ax)> for lim {
        fn call(v: &mut Interpreter, a: (Ax, Ax)) {
            v.lim(a.0, a.1);
        }
    }

    pub struct vtrclr0;
    impl Call<()> for vtrclr0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.vtrclr0();
        }
    }

    pub struct vtrclr1;
    impl Call<()> for vtrclr1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.vtrclr1();
        }
    }

    pub struct vtrclr;
    impl Call<()> for vtrclr {
        fn call(v: &mut Interpreter, _a: ()) {
            v.vtrclr();
        }
    }

    pub struct vtrmov0;
    impl Call<(Axl,)> for vtrmov0 {
        fn call(v: &mut Interpreter, a: (Axl,)) {
            v.vtrmov0(a.0);
        }
    }

    pub struct vtrmov1;
    impl Call<(Axl,)> for vtrmov1 {
        fn call(v: &mut Interpreter, a: (Axl,)) {
            v.vtrmov1(a.0);
        }
    }

    pub struct vtrmov;
    impl Call<(Axl,)> for vtrmov {
        fn call(v: &mut Interpreter, a: (Axl,)) {
            v.vtrmov(a.0);
        }
    }

    pub struct vtrshr;
    impl Call<()> for vtrshr {
        fn call(v: &mut Interpreter, _a: ()) {
            v.vtrshr();
        }
    }

    pub struct clrp0;
    impl Call<()> for clrp0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.clrp0();
        }
    }

    pub struct clrp1;
    impl Call<()> for clrp1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.clrp1();
        }
    }

    pub struct clrp;
    impl Call<()> for clrp {
        fn call(v: &mut Interpreter, _a: ()) {
            v.clrp();
        }
    }

    pub struct max_ge;
    impl Call<(Ax, StepZIDS)> for max_ge {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.max_ge(a.0, a.1);
        }
    }

    pub struct max_gt;
    impl Call<(Ax, StepZIDS)> for max_gt {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.max_gt(a.0, a.1);
        }
    }

    pub struct min_le;
    impl Call<(Ax, StepZIDS)> for min_le {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.min_le(a.0, a.1);
        }
    }

    pub struct min_lt;
    impl Call<(Ax, StepZIDS)> for min_lt {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.min_lt(a.0, a.1);
        }
    }

    pub struct max_ge_r0;
    impl Call<(Ax, StepZIDS)> for max_ge_r0 {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.max_ge_r0(a.0, a.1);
        }
    }

    pub struct max_gt_r0;
    impl Call<(Ax, StepZIDS)> for max_gt_r0 {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.max_gt_r0(a.0, a.1);
        }
    }

    pub struct min_le_r0;
    impl Call<(Ax, StepZIDS)> for min_le_r0 {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.min_le_r0(a.0, a.1);
        }
    }

    pub struct min_lt_r0;
    impl Call<(Ax, StepZIDS)> for min_lt_r0 {
        fn call(v: &mut Interpreter, a: (Ax, StepZIDS)) {
            v.min_lt_r0(a.0, a.1);
        }
    }

    pub struct divs;
    impl Call<(MemImm8, Ax)> for divs {
        fn call(v: &mut Interpreter, a: (MemImm8, Ax)) {
            v.divs(a.0, a.1);
        }
    }

    pub struct sqr_sqr_add3;
    impl Call<(Ab, Ab)> for sqr_sqr_add3 {
        fn call(v: &mut Interpreter, a: (Ab, Ab)) {
            v.sqr_sqr_add3_ab_ab(a.0, a.1);
        }
    }
    impl Call<(ArRn2, ArStep2, Ab)> for sqr_sqr_add3 {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Ab)) {
            v.sqr_sqr_add3_ar_rn2_ar_step2_ab(a.0, a.1, a.2);
        }
    }

    pub struct sqr_mpysu_add3a;
    impl Call<(Ab, Ab)> for sqr_mpysu_add3a {
        fn call(v: &mut Interpreter, a: (Ab, Ab)) {
            v.sqr_mpysu_add3a(a.0, a.1);
        }
    }

    pub struct cmp;
    impl Call<(Ax, Bx)> for cmp {
        fn call(v: &mut Interpreter, a: (Ax, Bx)) {
            v.cmp_ax_bx(a.0, a.1);
        }
    }
    impl Call<(Bx, Ax)> for cmp {
        fn call(v: &mut Interpreter, a: (Bx, Ax)) {
            v.cmp_bx_ax(a.0, a.1);
        }
    }

    pub struct cmp_b0_b1;
    impl Call<()> for cmp_b0_b1 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.cmp_b0_b1();
        }
    }

    pub struct cmp_b1_b0;
    impl Call<()> for cmp_b1_b0 {
        fn call(v: &mut Interpreter, _a: ()) {
            v.cmp_b1_b0();
        }
    }

    pub struct cmp_p1_to;
    impl Call<(Ax,)> for cmp_p1_to {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.cmp_p1_to(a.0);
        }
    }

    pub struct max2_vtr;
    impl Call<(Ax,)> for max2_vtr {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.max2_vtr_ax(a.0);
        }
    }
    impl Call<(Ax, Bx)> for max2_vtr {
        fn call(v: &mut Interpreter, a: (Ax, Bx)) {
            v.max2_vtr_ax_bx(a.0, a.1);
        }
    }

    pub struct min2_vtr;
    impl Call<(Ax,)> for min2_vtr {
        fn call(v: &mut Interpreter, a: (Ax,)) {
            v.min2_vtr_ax(a.0);
        }
    }
    impl Call<(Ax, Bx)> for min2_vtr {
        fn call(v: &mut Interpreter, a: (Ax, Bx)) {
            v.min2_vtr_ax_bx(a.0, a.1);
        }
    }

    pub struct max2_vtr_movl;
    impl Call<(Ax, Bx, ArRn1, ArStep1)> for max2_vtr_movl {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArRn1, ArStep1)) {
            v.max2_vtr_movl_ax_bx_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Bx, Ax, ArRn1, ArStep1)> for max2_vtr_movl {
        fn call(v: &mut Interpreter, a: (Bx, Ax, ArRn1, ArStep1)) {
            v.max2_vtr_movl_bx_ax_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }

    pub struct max2_vtr_movh;
    impl Call<(Ax, Bx, ArRn1, ArStep1)> for max2_vtr_movh {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArRn1, ArStep1)) {
            v.max2_vtr_movh_ax_bx_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Bx, Ax, ArRn1, ArStep1)> for max2_vtr_movh {
        fn call(v: &mut Interpreter, a: (Bx, Ax, ArRn1, ArStep1)) {
            v.max2_vtr_movh_bx_ax_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }

    pub struct min2_vtr_movl;
    impl Call<(Ax, Bx, ArRn1, ArStep1)> for min2_vtr_movl {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArRn1, ArStep1)) {
            v.min2_vtr_movl_ax_bx_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Bx, Ax, ArRn1, ArStep1)> for min2_vtr_movl {
        fn call(v: &mut Interpreter, a: (Bx, Ax, ArRn1, ArStep1)) {
            v.min2_vtr_movl_bx_ax_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }

    pub struct min2_vtr_movh;
    impl Call<(Ax, Bx, ArRn1, ArStep1)> for min2_vtr_movh {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArRn1, ArStep1)) {
            v.min2_vtr_movh_ax_bx_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }
    impl Call<(Bx, Ax, ArRn1, ArStep1)> for min2_vtr_movh {
        fn call(v: &mut Interpreter, a: (Bx, Ax, ArRn1, ArStep1)) {
            v.min2_vtr_movh_bx_ax_ar_rn1_ar_step1(a.0, a.1, a.2, a.3);
        }
    }

    pub struct max2_vtr_movij;
    impl Call<(Ax, Bx, ArpRn1, ArpStep1, ArpStep1)> for max2_vtr_movij {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArpRn1, ArpStep1, ArpStep1)) {
            v.max2_vtr_movij(a.0, a.1, a.2, a.3, a.4);
        }
    }

    pub struct max2_vtr_movji;
    impl Call<(Ax, Bx, ArpRn1, ArpStep1, ArpStep1)> for max2_vtr_movji {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArpRn1, ArpStep1, ArpStep1)) {
            v.max2_vtr_movji(a.0, a.1, a.2, a.3, a.4);
        }
    }

    pub struct min2_vtr_movij;
    impl Call<(Ax, Bx, ArpRn1, ArpStep1, ArpStep1)> for min2_vtr_movij {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArpRn1, ArpStep1, ArpStep1)) {
            v.min2_vtr_movij(a.0, a.1, a.2, a.3, a.4);
        }
    }

    pub struct min2_vtr_movji;
    impl Call<(Ax, Bx, ArpRn1, ArpStep1, ArpStep1)> for min2_vtr_movji {
        fn call(v: &mut Interpreter, a: (Ax, Bx, ArpRn1, ArpStep1, ArpStep1)) {
            v.min2_vtr_movji(a.0, a.1, a.2, a.3, a.4);
        }
    }

    pub struct mov_sv_app;
    impl Call<(ArRn1, ArStep1, Bx, SumBase, bool, bool, bool, bool)> for mov_sv_app {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1, Bx, SumBase, bool, bool, bool, bool)) {
            v.mov_sv_app_ar_rn1_ar_step1_bx(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7);
        }
    }
    impl Call<(ArRn1, ArStep1Alt, Bx, SumBase, bool, bool, bool, bool)> for mov_sv_app {
        fn call(v: &mut Interpreter, a: (ArRn1, ArStep1Alt, Bx, SumBase, bool, bool, bool, bool)) {
            v.mov_sv_app_ar_rn1_ar_step1_alt_bx(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7);
        }
    }

    pub struct cbs;
    impl Call<(Axh, CbsCond)> for cbs {
        fn call(v: &mut Interpreter, a: (Axh, CbsCond)) {
            v.cbs_axh_cbs_cond(a.0, a.1);
        }
    }
    impl Call<(Axh, Bxh, CbsCond)> for cbs {
        fn call(v: &mut Interpreter, a: (Axh, Bxh, CbsCond)) {
            v.cbs_axh_bxh_cbs_cond(a.0, a.1, a.2);
        }
    }
    impl Call<(ArpRn1, ArpStep1, ArpStep1, CbsCond)> for cbs {
        fn call(v: &mut Interpreter, a: (ArpRn1, ArpStep1, ArpStep1, CbsCond)) {
            v.cbs_arp_rn1_arp_step1_arp_step1_cbs_cond(a.0, a.1, a.2, a.3);
        }
    }

    pub struct mma;
    impl Call<(RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool)> for mma {
        fn call(
            v: &mut Interpreter,
            a: (RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool),
        ) {
            v.mma(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9);
        }
    }
    impl
        Call<(
            ArpRn1,
            ArpStep1,
            ArpStep1,
            bool,
            bool,
            RegName,
            bool,
            bool,
            bool,
            bool,
            SumBase,
            bool,
            bool,
            bool,
            bool,
        )> for mma
    {
        fn call(
            v: &mut Interpreter,
            a: (
                ArpRn1,
                ArpStep1,
                ArpStep1,
                bool,
                bool,
                RegName,
                bool,
                bool,
                bool,
                bool,
                SumBase,
                bool,
                bool,
                bool,
                bool,
            ),
        ) {
            v.mma_arp_rn1_arp_step1_arp_step1(
                a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11, a.12, a.13, a.14,
            );
        }
    }
    impl
        Call<(
            ArpRn2,
            ArpStep2,
            ArpStep2,
            bool,
            bool,
            RegName,
            bool,
            bool,
            bool,
            bool,
            SumBase,
            bool,
            bool,
            bool,
            bool,
        )> for mma
    {
        fn call(
            v: &mut Interpreter,
            a: (
                ArpRn2,
                ArpStep2,
                ArpStep2,
                bool,
                bool,
                RegName,
                bool,
                bool,
                bool,
                bool,
                SumBase,
                bool,
                bool,
                bool,
                bool,
            ),
        ) {
            v.mma_arp_rn2_arp_step2_arp_step2(
                a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11, a.12, a.13, a.14,
            );
        }
    }

    pub struct mma_mx_xy;
    impl Call<(ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool)>
        for mma_mx_xy
    {
        fn call(
            v: &mut Interpreter,
            a: (ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool),
        ) {
            v.mma_mx_xy(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11);
        }
    }

    pub struct mma_xy_mx;
    impl Call<(ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool)>
        for mma_xy_mx
    {
        fn call(
            v: &mut Interpreter,
            a: (ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool),
        ) {
            v.mma_xy_mx(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11);
        }
    }

    pub struct mma_my_my;
    impl Call<(ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool)>
        for mma_my_my
    {
        fn call(
            v: &mut Interpreter,
            a: (ArRn1, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool),
        ) {
            v.mma_my_my(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11);
        }
    }

    pub struct mma_mov;
    impl
        Call<(
            Axh,
            Bxh,
            ArRn1,
            ArStep1,
            RegName,
            bool,
            bool,
            bool,
            bool,
            SumBase,
            bool,
            bool,
            bool,
            bool,
        )> for mma_mov
    {
        fn call(
            v: &mut Interpreter,
            a: (
                Axh,
                Bxh,
                ArRn1,
                ArStep1,
                RegName,
                bool,
                bool,
                bool,
                bool,
                SumBase,
                bool,
                bool,
                bool,
                bool,
            ),
        ) {
            v.mma_mov_axh_bxh_ar_rn1_ar_step1(
                a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11, a.12, a.13,
            );
        }
    }
    impl Call<(ArRn2, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool)>
        for mma_mov
    {
        fn call(
            v: &mut Interpreter,
            a: (ArRn2, ArStep1, RegName, bool, bool, bool, bool, SumBase, bool, bool, bool, bool),
        ) {
            v.mma_mov_ar_rn2_ar_step1(a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11);
        }
    }

    pub struct addhp;
    impl Call<(ArRn2, ArStep2, Px, Ax)> for addhp {
        fn call(v: &mut Interpreter, a: (ArRn2, ArStep2, Px, Ax)) {
            v.addhp(a.0, a.1, a.2, a.3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_opcode_matches_at_most_one_line() {
        let table = get_decode_table();
        for opcode in 0..=u16::MAX {
            let count = table.iter().filter(|m| m.matches(opcode)).count();
            assert!(count <= 1, "{opcode:04X} matches {count} lines");
        }
    }

    #[test]
    fn decodes_to_the_matching_line() {
        let decoders = Decoders::get();
        assert_eq!(decoders.decode(0x0000).get_name(), "nop");
        assert_eq!(decoders.decode(0x0020).get_name(), "trap");
        assert_eq!(decoders.decode(0x5E00).get_name(), "mov");
        assert!(decoders.decode(0x5E00).need_expansion(), "mov #imm16 takes a second word");
        assert_eq!(decoders.decode(0x0C05).get_name(), "rep");
        assert_eq!(decoders.decode(0x0412).get_name(), "load_page");
    }
}
