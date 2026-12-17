//! `ARMInterpreter_ALU.cpp`

use super::a_unk;
use crate::arm::{ArmCpu, CPSR_Q};

// `OP` of `a_alu`: the instruction's own opcode field.
pub const AND: u8 = 0x0;
pub const EOR: u8 = 0x1;
pub const SUB: u8 = 0x2;
pub const RSB: u8 = 0x3;
pub const ADD: u8 = 0x4;
pub const ADC: u8 = 0x5;
pub const SBC: u8 = 0x6;
pub const RSC: u8 = 0x7;
pub const TST: u8 = 0x8;
pub const TEQ: u8 = 0x9;
pub const CMP: u8 = 0xA;
pub const CMN: u8 = 0xB;
pub const ORR: u8 = 0xC;
pub const MOV: u8 = 0xD;
pub const BIC: u8 = 0xE;
pub const MVN: u8 = 0xF;

// `SHIFT`: how operand 2 is made. The register forms take the amount from a
// register, the others from the instruction.
pub const IMM: u8 = 0;
pub const LSL_IMM: u8 = 1;
pub const LSR_IMM: u8 = 2;
pub const ASR_IMM: u8 = 3;
pub const ROR_IMM: u8 = 4;
pub const LSL_REG: u8 = 5;
pub const LSR_REG: u8 = 6;
pub const ASR_REG: u8 = 7;
pub const ROR_REG: u8 = 8;

const SIGN: u32 = 1 << 31;

const fn overflow_add(a: u32, b: u32) -> bool {
    let res = a.wrapping_add(b);
    !(a ^ b) & (a ^ res) & SIGN != 0
}

const fn overflow_sub(a: u32, b: u32) -> bool {
    let res = a.wrapping_sub(b);
    (a ^ b) & (a ^ res) & SIGN != 0
}

/// `a + b + carry` with its carry and overflow.
#[inline(always)]
const fn add_with_carry(a: u32, b: u32, carry: u32) -> (u32, bool, bool) {
    let (tmp, c1) = a.overflowing_add(b);
    let (res, c2) = tmp.overflowing_add(carry);
    (res, c1 || c2, !(a ^ b) & (a ^ res) & SIGN != 0)
}

/// `a - b - borrow`; carry is set when nothing was borrowed.
#[inline(always)]
const fn sub_with_borrow(a: u32, b: u32, borrow: u32) -> (u32, bool, bool) {
    let (tmp, b1) = a.overflowing_sub(b);
    let (res, b2) = tmp.overflowing_sub(borrow);
    (res, !(b1 || b2), (a ^ b) & (a ^ res) & SIGN != 0)
}

#[inline(always)]
const fn asr(x: u32, s: u32) -> u32 {
    x.cast_signed().wrapping_shr(s).cast_unsigned()
}

#[inline(always)]
const fn bit(x: u32, n: u32) -> bool {
    x.wrapping_shr(n) & 1 != 0
}

#[inline(always)]
pub const fn rotated_imm(instr: u32) -> u32 {
    (instr & 0xFF).rotate_right((instr >> 7) & 0x1E)
}

/// Shifts `x` by `s` as `SHIFT` says, setting carry if `SET_C`. `s` is 0-31 for
/// the immediate forms, where 0 encodes 32 (RRX for ROR), and 0-255 for the
/// register ones.
#[inline(always)]
pub fn shift<C: ArmCpu, const SHIFT: u8, const SET_C: bool>(cpu: &mut C, x: u32, s: u32) -> u32 {
    let (res, carry) = match SHIFT {
        LSL_IMM if s == 0 => return x,
        LSL_IMM => (x.wrapping_shl(s), bit(x, 32_u32.wrapping_sub(s))),
        LSR_IMM if s == 0 => (0, bit(x, 31)),
        LSR_IMM => (x.wrapping_shr(s), bit(x, s.wrapping_sub(1))),
        ASR_IMM if s == 0 => (asr(x, 31), bit(x, 31)),
        ASR_IMM => (asr(x, s), bit(x, s.wrapping_sub(1))),
        ROR_IMM if s == 0 => ((x >> 1) | (cpu.carry() << 31), bit(x, 0)),
        ROR_IMM => (x.rotate_right(s), bit(x, s.wrapping_sub(1))),

        _ if s == 0 => return x,
        LSL_REG if s > 31 => (0, s == 32 && bit(x, 0)),
        LSL_REG => (x.wrapping_shl(s), bit(x, 32_u32.wrapping_sub(s))),
        LSR_REG if s > 31 => (0, s == 32 && bit(x, 31)),
        LSR_REG => (x.wrapping_shr(s), bit(x, s.wrapping_sub(1))),
        ASR_REG if s > 31 => (asr(x, 31), bit(x, 31)),
        ASR_REG => (asr(x, s), bit(x, s.wrapping_sub(1))),
        ROR_REG => (x.rotate_right(s & 0x1F), bit(x, s.wrapping_sub(1))),
        _ => unreachable!(),
    };
    if SET_C {
        cpu.set_c(carry);
    }
    res
}

#[inline(always)]
fn operand2<C: ArmCpu, const SHIFT: u8, const SET_C: bool>(cpu: &mut C) -> u32 {
    let instr = cpu.cur_instr;
    if SHIFT == IMM {
        let b = rotated_imm(instr);
        if SET_C && (instr >> 7) & 0x1E != 0 {
            cpu.set_c(b & SIGN != 0);
        }
        return b;
    }

    let rm = cpu.reg_id(0);
    let x = cpu.r[rm];
    if SHIFT < LSL_REG {
        return shift::<C, SHIFT, SET_C>(cpu, x, (instr >> 7) & 0x1F);
    }
    let x = if rm == 15 { x.wrapping_add(4) } else { x };
    let s = cpu.r[cpu.reg_id(8)] & 0xFF;
    shift::<C, SHIFT, SET_C>(cpu, x, s)
}

/// The data processing instructions; `S` sets the flags.
pub fn a_alu<C: ArmCpu, const OP: u8, const SHIFT: u8, const S: bool>(cpu: &mut C) {
    let logical = matches!(OP, AND | EOR | TST | TEQ | ORR | MOV | BIC | MVN);
    let b = if S && logical {
        operand2::<C, SHIFT, true>(cpu)
    } else {
        operand2::<C, SHIFT, false>(cpu)
    };
    let a = cpu.r[cpu.reg_id(16)];
    let carry = cpu.carry();

    let (res, c, v) = match OP {
        AND | TST => (a & b, false, false),
        EOR | TEQ => (a ^ b, false, false),
        ORR => (a | b, false, false),
        MOV => (b, false, false),
        BIC => (a & !b, false, false),
        MVN => (!b, false, false),
        SUB | CMP => sub_with_borrow(a, b, 0),
        RSB => sub_with_borrow(b, a, 0),
        ADD | CMN => add_with_carry(a, b, 0),
        ADC => add_with_carry(a, b, carry),
        SBC => sub_with_borrow(a, b, carry ^ 1),
        RSC => sub_with_borrow(b, a, carry ^ 1),
        _ => unreachable!(),
    };
    if S {
        if logical {
            cpu.set_nz(res);
        } else {
            cpu.set_nzcv(res, c, v);
        }
    }

    if SHIFT >= LSL_REG {
        cpu.add_cycles_ci(1);
    } else {
        cpu.add_cycles_c();
    }

    if matches!(OP, TST | TEQ | CMP | CMN) {
        return;
    }
    let rd = cpu.reg_id(12);
    if rd == 15 {
        cpu.jump_to(if S { res } else { res & !1 }, S);
    } else {
        cpu.r[rd] = res;
    }
}

/// MOV, plus the debug hook.
pub fn a_mov_reg_lsl_imm_dbg<C: ArmCpu>(cpu: &mut C) {
    a_alu::<C, MOV, LSL_IMM, false>(cpu);

    // nocash-style debugging hook
    if cpu.cur_instr == 0xE1A0_C00C // mov r12, r12
        && cpu.next_instr[0] & 0xFF00_0000 == 0xEA00_0000 // branch
        && cpu.next_instr[1] & 0xFFFF == 0x6464
    {
        nocash_print(cpu);
    }
}

#[cold]
fn nocash_print<C: ArmCpu>(cpu: &mut C) {
    // GBATek says the two bytes after the 2nd ID are _reserved_ for flags
    // but since they serve no purpose ATTOW, we can skip them
    let addr = cpu.r[15].wrapping_add(4); // Skip 2nd ID and flags
    // TODO: Pass flags to NocashPrint
    cpu.nds.nocash_print(C::NUM, addr, true);
}

/// How many low bytes of `rs` the ARM7 multiplies by, 1-4.
const fn significant_bytes(rs: u32) -> i32 {
    match rs {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        0x1_0000..=0xFF_FFFF => 3,
        _ => 4,
    }
}

/// S bit handling and cycle count common to the multiplies. `sign_extend` is
/// for those that stop early on a run of ones, too, `accumulate` the extra
/// cycles on the ARM7.
fn finish_multiply<C: ArmCpu>(
    cpu: &mut C,
    (n, z): (bool, bool),
    rs: u32,
    sign_extend: bool,
    accumulate: i32,
) {
    let s = cpu.instr_bit(20);
    if s {
        cpu.set_nz(if z { 0 } else { (u32::from(n) << 31) | 1 });
        if C::NUM == 1 {
            cpu.set_c(false);
        }
    }

    let cycles = if C::NUM == 0 {
        if s { 3 } else { 1 }
    } else {
        // rs, or ~rs if negative: the runs melonDS compares start at bit 8,
        // 16 and 24, not below.
        let magnitude = if sign_extend && rs >> 24 == 0xFF { !rs } else { rs };
        significant_bytes(magnitude).wrapping_add(accumulate)
    };
    cpu.add_cycles_ci(cycles);
}

fn multiply<C: ArmCpu>(cpu: &mut C, addend: u32, accumulate: i32) {
    let rm = cpu.r[cpu.reg_id(0)];
    let rs = cpu.r[cpu.reg_id(8)];
    let res = rm.wrapping_mul(rs).wrapping_add(addend);

    let rd = cpu.reg_id(16);
    cpu.r[rd] = res;
    finish_multiply(cpu, (res & SIGN != 0, res == 0), rs, true, accumulate);
}

pub fn a_mul<C: ArmCpu>(cpu: &mut C) {
    multiply(cpu, 0, 0);
}

pub fn a_mla<C: ArmCpu>(cpu: &mut C) {
    multiply(cpu, cpu.r[cpu.reg_id(12)], 1);
}

/// The long multiplies' 64-bit destination.
fn long_operand<C: ArmCpu>(cpu: &C) -> u64 {
    u64::from(cpu.r[cpu.reg_id(12)]) | (u64::from(cpu.r[cpu.reg_id(16)]) << 32)
}

fn set_long_operand<C: ArmCpu>(cpu: &mut C, val: u64) {
    let (lo, hi) = (cpu.reg_id(12), cpu.reg_id(16));
    cpu.r[lo] = val as u32;
    cpu.r[hi] = (val >> 32) as u32;
}

fn long_multiply<C: ArmCpu>(cpu: &mut C, signed: bool, addend: u64) {
    let rm = cpu.r[cpu.reg_id(0)];
    let rs = cpu.r[cpu.reg_id(8)];
    let product = if signed {
        i64::from(rm.cast_signed()).wrapping_mul(rs.cast_signed().into()).cast_unsigned()
    } else {
        u64::from(rm).wrapping_mul(rs.into())
    };
    let res = product.wrapping_add(addend);

    set_long_operand(cpu, res);
    finish_multiply(cpu, (res >> 63 != 0, res == 0), rs, signed, 1);
}

pub fn a_umull<C: ArmCpu>(cpu: &mut C) {
    long_multiply(cpu, false, 0);
}

pub fn a_umlal<C: ArmCpu>(cpu: &mut C) {
    long_multiply(cpu, false, long_operand(cpu));
}

pub fn a_smull<C: ArmCpu>(cpu: &mut C) {
    long_multiply(cpu, true, 0);
}

pub fn a_smlal<C: ArmCpu>(cpu: &mut C) {
    long_multiply(cpu, true, long_operand(cpu));
}

/// The top or bottom half of a register, sign-extended.
const fn half(val: u32, top: bool) -> i32 {
    (if top { (val >> 16) as u16 } else { val as u16 }).cast_signed() as i32
}

/// Product of the halves bits 5 and 6 select.
fn multiply_halves<C: ArmCpu>(cpu: &C) -> i32 {
    let rm = half(cpu.r[cpu.reg_id(0)], cpu.instr_bit(5));
    let rs = half(cpu.r[cpu.reg_id(8)], cpu.instr_bit(6));
    rm.wrapping_mul(rs)
}

/// Upper 32 bits of a word times the half bit 6 selects.
fn multiply_word_half<C: ArmCpu>(cpu: &C) -> u32 {
    let rm = i64::from(cpu.r[cpu.reg_id(0)].cast_signed());
    let rs = half(cpu.r[cpu.reg_id(8)], cpu.instr_bit(6));
    (rm.wrapping_mul(rs.into()) >> 16) as u32
}

/// Adds Rn to `product`, saturation flag included, into Rd.
fn accumulate_half<C: ArmCpu>(cpu: &mut C, product: u32) {
    let rn = cpu.r[cpu.reg_id(12)];
    let rd = cpu.reg_id(16);
    cpu.r[rd] = product.wrapping_add(rn);
    if overflow_add(product, rn) {
        cpu.cpsr |= CPSR_Q;
    }
    cpu.add_cycles_c(); // TODO: interlock??
}

pub fn a_smla_xy<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 0 {
        accumulate_half(cpu, multiply_halves(cpu).cast_unsigned());
    }
}

pub fn a_smlaw_y<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 0 {
        accumulate_half(cpu, multiply_word_half(cpu));
    }
}

pub fn a_smul_xy<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 0 {
        let rd = cpu.reg_id(16);
        cpu.r[rd] = multiply_halves(cpu).cast_unsigned();
        cpu.add_cycles_c(); // TODO: interlock??
    }
}

pub fn a_smulw_y<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 0 {
        let rd = cpu.reg_id(16);
        cpu.r[rd] = multiply_word_half(cpu);
        cpu.add_cycles_c(); // TODO: interlock??
    }
}

pub fn a_smlal_xy<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 0 {
        let product = i64::from(multiply_halves(cpu));
        let res = long_operand(cpu).wrapping_add_signed(product);
        set_long_operand(cpu, res);
        cpu.add_cycles_ci(1); // TODO: interlock??
    }
}

pub fn a_clz<C: ArmCpu>(cpu: &mut C) {
    if C::NUM != 0 {
        return a_unk(cpu);
    }
    let rd = cpu.reg_id(12);
    cpu.r[rd] = cpu.r[cpu.reg_id(0)].leading_zeros();
    cpu.add_cycles_c();
}

/// QADD, QSUB, QDADD and QDSUB: Q is sticky.
pub fn a_qadd<C: ArmCpu, const SUBTRACT: bool, const DOUBLE: bool>(cpu: &mut C) {
    if C::NUM != 0 {
        return a_unk(cpu);
    }
    let rm = cpu.r[cpu.reg_id(0)].cast_signed();
    let mut rn = cpu.r[cpu.reg_id(16)].cast_signed();
    let mut saturated = false;

    if DOUBLE {
        saturated = overflow_add(rn.cast_unsigned(), rn.cast_unsigned());
        rn = rn.saturating_mul(2);
    }
    let res = if SUBTRACT {
        saturated |= overflow_sub(rm.cast_unsigned(), rn.cast_unsigned());
        rm.saturating_sub(rn)
    } else {
        saturated |= overflow_add(rm.cast_unsigned(), rn.cast_unsigned());
        rm.saturating_add(rn)
    };
    if saturated {
        cpu.cpsr |= CPSR_Q;
    }

    let rd = cpu.reg_id(12);
    cpu.r[rd] = res.cast_unsigned();
    cpu.add_cycles_c(); // TODO: interlock??
}

// ---- THUMB ----------------------------------

/// Writes a low register and sets N and Z.
#[inline(always)]
fn set_logical<C: ArmCpu>(cpu: &mut C, rd: usize, res: u32) {
    cpu.r[rd] = res;
    cpu.set_nz(res);
    cpu.add_cycles_c();
}

#[inline(always)]
fn set_arithmetic<C: ArmCpu>(cpu: &mut C, rd: usize, (res, c, v): (u32, bool, bool)) {
    cpu.r[rd] = res;
    compare(cpu, (res, c, v));
}

#[inline(always)]
fn compare<C: ArmCpu>(cpu: &mut C, (res, c, v): (u32, bool, bool)) {
    cpu.set_nzcv(res, c, v);
    cpu.add_cycles_c();
}

/// LSL, LSR and ASR by an immediate.
pub fn t_shift_imm<C: ArmCpu, const SHIFT: u8>(cpu: &mut C) {
    let x = cpu.r[cpu.lo_reg_id(3)];
    let s = (cpu.cur_instr >> 6) & 0x1F;
    let res = shift::<C, SHIFT, true>(cpu, x, s);
    let rd = cpu.lo_reg_id(0);
    set_logical(cpu, rd, res);
}

/// ADD and SUB of a register and a register or 3-bit immediate.
pub fn t_add_sub_3<C: ArmCpu, const SUBTRACT: bool, const REG: bool>(cpu: &mut C) {
    let a = cpu.r[cpu.lo_reg_id(3)];
    let field = cpu.lo_reg_id(6);
    let b = if REG { cpu.r[field] } else { field as u32 };
    let rd = cpu.lo_reg_id(0);
    let res = if SUBTRACT { sub_with_borrow(a, b, 0) } else { add_with_carry(a, b, 0) };
    set_arithmetic(cpu, rd, res);
}

/// MOV, CMP, ADD and SUB of an 8-bit immediate.
pub fn t_imm8<C: ArmCpu, const OP: u8>(cpu: &mut C) {
    let rd = cpu.lo_reg_id(8);
    let a = cpu.r[rd];
    let b = cpu.cur_instr & 0xFF;
    match OP {
        MOV => set_logical(cpu, rd, b),
        CMP => compare(cpu, sub_with_borrow(a, b, 0)),
        ADD => set_arithmetic(cpu, rd, add_with_carry(a, b, 0)),
        SUB => set_arithmetic(cpu, rd, sub_with_borrow(a, b, 0)),
        _ => unreachable!(),
    }
}

/// The two-register forms that work like their ARM counterparts. NEG is RSB
/// from 0.
pub fn t_alu<C: ArmCpu, const OP: u8>(cpu: &mut C) {
    let rd = cpu.lo_reg_id(0);
    let a = cpu.r[rd];
    let b = cpu.r[cpu.lo_reg_id(3)];
    let carry = cpu.carry();
    match OP {
        AND => set_logical(cpu, rd, a & b),
        EOR => set_logical(cpu, rd, a ^ b),
        ORR => set_logical(cpu, rd, a | b),
        BIC => set_logical(cpu, rd, a & !b),
        MVN => set_logical(cpu, rd, !b),
        TST => {
            cpu.set_nz(a & b);
            cpu.add_cycles_c();
        }
        ADC => set_arithmetic(cpu, rd, add_with_carry(a, b, carry)),
        SBC => set_arithmetic(cpu, rd, sub_with_borrow(a, b, carry ^ 1)),
        RSB => set_arithmetic(cpu, rd, sub_with_borrow(0, b, 0)),
        CMP => compare(cpu, sub_with_borrow(a, b, 0)),
        CMN => compare(cpu, add_with_carry(a, b, 0)),
        _ => unreachable!(),
    }
}

pub fn t_shift_reg<C: ArmCpu, const SHIFT: u8>(cpu: &mut C) {
    let rd = cpu.lo_reg_id(0);
    let x = cpu.r[rd];
    let s = cpu.r[cpu.lo_reg_id(3)] & 0xFF;
    let res = shift::<C, SHIFT, true>(cpu, x, s);
    cpu.r[rd] = res;
    cpu.set_nz(res);
    cpu.add_cycles_ci(1);
}

pub fn t_mul_reg<C: ArmCpu>(cpu: &mut C) {
    let rd = cpu.lo_reg_id(0);
    let a = cpu.r[rd];
    let res = a.wrapping_mul(cpu.r[cpu.lo_reg_id(3)]);
    cpu.r[rd] = res;
    cpu.set_nz(res);

    if C::NUM == 0 {
        cpu.add_cycles_ci(3);
    } else {
        cpu.set_c(false); // carry flag destroyed, they say. whatever that means...
        cpu.add_cycles_ci(significant_bytes(a));
    }
}

// TODO: check those when MSBs and MSBd are cleared
// GBAtek says it's not allowed, but it works atleast on the ARM9

fn hi_reg_id<C: ArmCpu>(cpu: &C) -> usize {
    cpu.lo_reg_id(0) | (usize::from(cpu.instr_bit(7)) << 3)
}

fn set_hi_reg<C: ArmCpu>(cpu: &mut C, rd: usize, val: u32) {
    if rd == 15 {
        cpu.jump_to(val | 1, false);
    } else {
        cpu.r[rd] = val;
    }
}

pub fn t_add_hireg<C: ArmCpu>(cpu: &mut C) {
    let rd = hi_reg_id(cpu);
    let res = cpu.r[rd].wrapping_add(cpu.r[cpu.reg_id(3)]);
    cpu.add_cycles_c();
    set_hi_reg(cpu, rd, res);
}

pub fn t_cmp_hireg<C: ArmCpu>(cpu: &mut C) {
    let a = cpu.r[hi_reg_id(cpu)];
    let b = cpu.r[cpu.reg_id(3)];
    compare(cpu, sub_with_borrow(a, b, 0));
}

pub fn t_mov_hireg<C: ArmCpu>(cpu: &mut C) {
    cpu.add_cycles_c();
    set_hi_reg(cpu, hi_reg_id(cpu), cpu.r[cpu.reg_id(3)]);

    // nocash-style debugging hook
    if cpu.cur_instr & 0xFFFF == 0x46E4 // mov r12, r12
        && cpu.next_instr[0] & 0xF800 == 0xE000 // branch
        && cpu.next_instr[1] & 0xFFFF == 0x6464
    {
        nocash_print(cpu);
    }
}

/// ADD of PC or SP and an 8-bit word offset.
pub fn t_add_rel<C: ArmCpu, const SP: bool>(cpu: &mut C) {
    let base = if SP { cpu.r[13] } else { cpu.r[15] & !2 };
    let rd = cpu.lo_reg_id(8);
    cpu.r[rd] = base.wrapping_add((cpu.cur_instr & 0xFF) << 2);
    cpu.add_cycles_c();
}

pub fn t_add_sp<C: ArmCpu>(cpu: &mut C) {
    let offset = (cpu.cur_instr & 0x7F) << 2;
    cpu.r[13] = if cpu.instr_bit(7) {
        cpu.r[13].wrapping_sub(offset)
    } else {
        cpu.r[13].wrapping_add(offset)
    };
    cpu.add_cycles_c();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carry_and_overflow() {
        assert_eq!(add_with_carry(u32::MAX, 0, 1), (0, true, false));
        assert_eq!(add_with_carry(0x7FFF_FFFF, 0, 1), (SIGN, false, true));
        assert_eq!(sub_with_borrow(0, 0, 1), (u32::MAX, false, false));
        assert_eq!(sub_with_borrow(SIGN, 0, 1), (0x7FFF_FFFF, true, true));
    }

    #[test]
    fn multiply_cycles_of_negative_numbers() {
        assert_eq!(significant_bytes(!0xFFFF_FF00), 1);
        assert_eq!(significant_bytes(!0xFFFF_0000), 2);
        assert_eq!(significant_bytes(!0xFF00_0000), 3);
        assert_eq!(significant_bytes(0x0100_0000), 4);
    }
}
