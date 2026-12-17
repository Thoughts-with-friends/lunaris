//! `ARMInterpreter_Branch.cpp`

use super::t_unk;
use crate::arm::ArmCpu;
use crate::logging::warn;

/// The 24-bit word offset, sign-extended, in bytes.
const fn arm_offset(instr: u32) -> u32 {
    ((instr << 8).cast_signed() >> 6).cast_unsigned()
}

pub fn a_b<C: ArmCpu>(cpu: &mut C) {
    cpu.jump_to(cpu.r[15].wrapping_add(arm_offset(cpu.cur_instr)), false);
}

pub fn a_bl<C: ArmCpu>(cpu: &mut C) {
    cpu.r[14] = cpu.r[15].wrapping_sub(4);
    a_b(cpu);
}

pub fn a_blx_imm<C: ArmCpu>(cpu: &mut C) {
    let halfword = if cpu.instr_bit(24) { 2 } else { 0 };
    let offset = arm_offset(cpu.cur_instr).wrapping_add(halfword);
    cpu.r[14] = cpu.r[15].wrapping_sub(4);
    cpu.jump_to(cpu.r[15].wrapping_add(offset).wrapping_add(1), false);
}

pub fn a_bx<C: ArmCpu>(cpu: &mut C) {
    cpu.jump_to(cpu.r[cpu.reg_id(0)], false);
}

pub fn a_blx_reg<C: ArmCpu>(cpu: &mut C) {
    let lr = cpu.r[15].wrapping_sub(4);
    cpu.jump_to(cpu.r[cpu.reg_id(0)], false);
    cpu.r[14] = lr;
}

// ---- THUMB -----------------------

fn thumb_relative<C: ArmCpu>(cpu: &mut C, offset: i32) {
    cpu.jump_to(cpu.r[15].wrapping_add_signed(offset).wrapping_add(1), false);
}

pub fn t_bcond<C: ArmCpu>(cpu: &mut C) {
    if cpu.check_condition((cpu.cur_instr >> 8) & 0xF) {
        thumb_relative(cpu, (cpu.cur_instr << 24).cast_signed() >> 23);
    } else {
        cpu.add_cycles_c();
    }
}

pub fn t_bx<C: ArmCpu>(cpu: &mut C) {
    cpu.jump_to(cpu.r[cpu.reg_id(3)], false);
}

pub fn t_blx_reg<C: ArmCpu>(cpu: &mut C) {
    if C::NUM == 1 {
        warn!("!! THUMB BLX_REG ON ARM7");
        return;
    }
    let lr = cpu.r[15].wrapping_sub(1);
    cpu.jump_to(cpu.r[cpu.reg_id(3)], false);
    cpu.r[14] = lr;
}

pub fn t_b<C: ArmCpu>(cpu: &mut C) {
    thumb_relative(cpu, (cpu.cur_instr << 21).cast_signed() >> 20);
}

pub fn t_bl_long_1<C: ArmCpu>(cpu: &mut C) {
    let offset = (cpu.cur_instr << 21).cast_signed() >> 9;
    cpu.r[14] = cpu.r[15].wrapping_add_signed(offset);
    cpu.add_cycles_c();
}

pub fn t_bl_long_2<C: ArmCpu>(cpu: &mut C) {
    let mut pc = cpu.r[14].wrapping_add((cpu.cur_instr & 0x7FF) << 1);

    if C::NUM == 1 || cpu.instr_bit(12) {
        // BL
        pc |= 1;
    } else {
        // BLX
        if cpu.instr_bit(0) {
            // lsb of immediate is set, implying halfword offset; this raises undefined.
            return t_unk(cpu);
        }
        // instruction always switches to arm mode
        // interworking bit should be cleared.
        pc &= !1;
    }

    cpu.r[14] = cpu.r[15].wrapping_sub(2) | 1;
    cpu.jump_to(pc, false);
}
