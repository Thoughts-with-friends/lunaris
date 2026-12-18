//! `ARMInterpreter_LoadStore.cpp`

use super::alu::{IMM, shift};
use crate::{arm::ArmCpu, logging::warn};

/// The register a load writes.
enum Dest {
    /// Keep the low bit only where it selects THUMB.
    Jump,
    Reg(usize),
}

#[inline(always)]
fn word_dest<C: ArmCpu>(cpu: &C) -> Dest {
    match cpu.reg_id(12) {
        15 => Dest::Jump,
        rd => Dest::Reg(rd),
    }
}

/// Adds or subtracts, as bit 23 says.
#[inline(always)]
fn signed_offset<C: ArmCpu>(cpu: &C, offset: u32) -> u32 {
    if cpu.instr_bit(23) { offset } else { offset.wrapping_neg() }
}

#[inline(always)]
fn word_offset<C: ArmCpu, const SHIFT: u8>(cpu: &mut C) -> u32 {
    let offset = if SHIFT == IMM {
        cpu.cur_instr & 0xFFF
    } else {
        let rm = cpu.r[cpu.reg_id(0)];
        shift::<C, SHIFT, false>(cpu, rm, (cpu.cur_instr >> 7) & 0x1F)
    };
    signed_offset(cpu, offset)
}

#[inline(always)]
fn half_offset<C: ArmCpu, const REG: bool>(cpu: &C) -> u32 {
    let offset = if REG {
        cpu.r[cpu.reg_id(0)]
    } else {
        (cpu.cur_instr & 0xF) | ((cpu.cur_instr >> 4) & 0xF0)
    };
    signed_offset(cpu, offset)
}

/// The access address: the base for post-indexing, else base and offset.
#[inline(always)]
fn access_addr<C: ArmCpu, const POST: bool>(cpu: &C, offset: u32) -> u32 {
    let base = cpu.r[cpu.reg_id(16)];
    if POST { base } else { base.wrapping_add(offset) }
}

/// Post-indexing adds to whatever the base register holds by now.
#[inline(always)]
fn write_back<C: ArmCpu, const POST: bool>(cpu: &mut C, addr: u32, offset: u32) {
    let rn = cpu.reg_id(16);
    if POST {
        cpu.r[rn] = cpu.r[rn].wrapping_add(offset);
    } else if cpu.instr_bit(21) {
        cpu.r[rn] = addr;
    }
}

// TODO: user mode (bit21) for the post-indexed forms

pub fn a_str<C: ArmCpu, const SHIFT: u8, const POST: bool>(cpu: &mut C) {
    let offset = word_offset::<C, SHIFT>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    let rd = cpu.reg_id(12);
    let val = cpu.r[rd].wrapping_add(if rd == 15 { 4 } else { 0 });
    cpu.data_write32(addr, val);
    write_back::<C, POST>(cpu, addr, offset);
    cpu.add_cycles_cd();
}

pub fn a_strb<C: ArmCpu, const SHIFT: u8, const POST: bool>(cpu: &mut C) {
    let offset = word_offset::<C, SHIFT>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    cpu.data_write8(addr, cpu.r[cpu.reg_id(12)] as u8);
    write_back::<C, POST>(cpu, addr, offset);
    cpu.add_cycles_cd();
}

pub fn a_ldr<C: ArmCpu, const SHIFT: u8, const POST: bool>(cpu: &mut C) {
    let offset = word_offset::<C, SHIFT>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    let val = cpu.data_read32(addr).map(|val| rotate_unaligned(val, addr));
    write_back::<C, POST>(cpu, addr, offset);
    cpu.add_cycles_cdi();

    let Some(val) = val else { return };
    match word_dest(cpu) {
        Dest::Jump => cpu.jump_to(if C::NUM == 1 { val & !1 } else { val }, false),
        Dest::Reg(rd) => cpu.r[rd] = val,
    }
}

pub fn a_ldrb<C: ArmCpu, const SHIFT: u8, const POST: bool>(cpu: &mut C) {
    let offset = word_offset::<C, SHIFT>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    let val = cpu.data_read8(addr);
    write_back::<C, POST>(cpu, addr, offset);
    cpu.add_cycles_cdi();
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);
}

#[inline(always)]
const fn rotate_unaligned(val: u32, addr: u32) -> u32 {
    val.rotate_right((addr & 0x3) << 3)
}

#[inline(always)]
fn load<C: ArmCpu>(cpu: &mut C, rd: usize, val: Option<u32>) {
    if let Some(val) = val {
        cpu.r[rd] = val;
    }
}

pub fn a_strh<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    let offset = half_offset::<C, REG>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    cpu.data_write16(addr, cpu.r[cpu.reg_id(12)] as u16);
    write_back::<C, POST>(cpu, addr, offset);
    cpu.add_cycles_cd();
}

// TODO: CHECK LDRD/STRD TIMINGS!!

/// Address and first register of a doubleword access, after writeback.
#[inline(always)]
fn double_access<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) -> (u32, usize) {
    let offset = half_offset::<C, REG>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    write_back::<C, POST>(cpu, addr, offset);
    let r = cpu.reg_id(12);
    if r & 1 != 0 {
        warn!("!! MISALIGNED LDRD/STRD {r}");
    }
    (addr, r & !1)
}

pub fn a_ldrd<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    if C::NUM != 0 {
        return;
    }
    let (addr, r) = double_access::<C, REG, POST>(cpu);
    let val = cpu.data_read32(addr);
    load(cpu, r, val);
    let val = cpu.data_read32s(addr.wrapping_add(4));
    load(cpu, r | 1, val);
    cpu.add_cycles_cdi();
}

pub fn a_strd<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    if C::NUM != 0 {
        return;
    }
    let (addr, r) = double_access::<C, REG, POST>(cpu);
    cpu.data_write32(addr, cpu.r[r]);
    cpu.data_write32s(addr.wrapping_add(4), cpu.r[r | 1]);
    cpu.add_cycles_cd();
}

pub fn a_ldrh<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    let offset = half_offset::<C, REG>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    write_back::<C, POST>(cpu, addr, offset);
    let val = cpu.data_read16(addr);
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);
    cpu.add_cycles_cdi();
}

#[inline(always)]
const fn sign_extend8(val: u32) -> u32 {
    (val as i8 as i32).cast_unsigned()
}

#[inline(always)]
const fn sign_extend16(val: u32) -> u32 {
    (val as i16 as i32).cast_unsigned()
}

pub fn a_ldrsb<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    let offset = half_offset::<C, REG>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    write_back::<C, POST>(cpu, addr, offset);
    let val = cpu.data_read8(addr);
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);
    // Happens after a data abort, too.
    cpu.r[rd] = sign_extend8(cpu.r[rd]);
    cpu.add_cycles_cdi();
}

pub fn a_ldrsh<C: ArmCpu, const REG: bool, const POST: bool>(cpu: &mut C) {
    let offset = half_offset::<C, REG>(cpu);
    let addr = access_addr::<C, POST>(cpu, offset);
    write_back::<C, POST>(cpu, addr, offset);
    let val = cpu.data_read16(addr);
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);
    cpu.r[rd] = sign_extend16(cpu.r[rd]);
    cpu.add_cycles_cdi();
}

pub fn a_swp<C: ArmCpu>(cpu: &mut C) {
    let base = cpu.r[cpu.reg_id(16)];
    let rm = cpu.r[cpu.reg_id(0)];

    let val = cpu.data_read32(base).map(|val| rotate_unaligned(val, base));
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);

    let num_d = cpu.data_cycles;
    cpu.data_write32(base, rm);
    cpu.data_cycles = cpu.data_cycles.wrapping_add(num_d);

    cpu.add_cycles_cdi();
}

pub fn a_swpb<C: ArmCpu>(cpu: &mut C) {
    let base = cpu.r[cpu.reg_id(16)];
    let rm = cpu.r[cpu.reg_id(0)] as u8;

    let val = cpu.data_read8(base);
    let rd = cpu.reg_id(12);
    load(cpu, rd, val);

    let num_d = cpu.data_cycles;
    cpu.data_write8(base, rm);
    cpu.data_cycles = cpu.data_cycles.wrapping_add(num_d);

    cpu.add_cycles_cdi();
}

/// Nonsequential for a block's first word, sequential after it.
#[inline(always)]
fn block_read<C: ArmCpu>(cpu: &mut C, first: &mut bool, addr: u32) -> Option<u32> {
    if std::mem::take(first) { cpu.data_read32(addr) } else { cpu.data_read32s(addr) }
}

#[inline(always)]
fn block_write<C: ArmCpu>(cpu: &mut C, first: &mut bool, addr: u32, val: u32) {
    if std::mem::take(first) {
        cpu.data_write32(addr, val);
    } else {
        cpu.data_write32s(addr, val);
    }
}

/// Bytes the registers in `list` take.
const fn block_size(list: u32) -> u32 {
    list.count_ones().wrapping_mul(4)
}

/// Swaps in the user bank, or back.
fn swap_user_bank<C: ArmCpu>(cpu: &mut C, enter: bool) {
    let mode = cpu.cpsr;
    let user = (mode & !0x1F) | 0x10;
    if enter {
        cpu.update_mode(mode, user, true);
    } else {
        cpu.update_mode(user, mode, true);
    }
}

pub fn a_ldm<C: ArmCpu>(cpu: &mut C) {
    let instr = cpu.cur_instr;
    let rlist = instr & 0xFFFF;
    let (up, psr, write, has_pc) =
        (cpu.instr_bit(23), cpu.instr_bit(22), cpu.instr_bit(21), cpu.instr_bit(15));
    let base_id = cpu.reg_id(16);
    let mut base = cpu.r[base_id];
    let mut preinc = cpu.instr_bit(24);
    let mut first = true;

    if !up {
        base = base.wrapping_sub(block_size(rlist));
        preinc = !preinc;
    }
    let lowest = base;

    if psr && !has_pc {
        swap_user_bank(cpu, true);
    }

    let mut next_addr = || {
        let addr = if preinc { base.wrapping_add(4) } else { base };
        base = base.wrapping_add(4);
        addr
    };

    for i in 0..15_usize {
        if instr.wrapping_shr(i as u32) & 1 != 0 {
            let val = block_read(cpu, &mut first, next_addr());
            load(cpu, i, val);
        }
    }

    let mut pc = 0;
    if has_pc {
        pc = block_read(cpu, &mut first, next_addr()).unwrap_or(0);
        if C::NUM == 1 {
            pc &= !0x1;
        }
    }

    if write {
        let wb_base = if up { base } else { lowest };
        let base_bit = 1_u32.wrapping_shl(base_id as u32);
        // The loaded value wins, except on the ARM9 when the base is the only
        // register or not the last one.
        let above = !(base_bit << 1).wrapping_sub(1);
        if rlist & base_bit == 0 || (C::NUM == 0 && (rlist & !base_bit == 0 || rlist & above != 0))
        {
            cpu.r[base_id] = wb_base;
        }
    }

    if psr && !has_pc {
        swap_user_bank(cpu, false);
    }
    if has_pc {
        cpu.jump_to(pc, psr);
    }
    cpu.add_cycles_cdi();
}

pub fn a_stm<C: ArmCpu>(cpu: &mut C) {
    let instr = cpu.cur_instr;
    let (up, psr, write) = (cpu.instr_bit(23), cpu.instr_bit(22), cpu.instr_bit(21));
    let base_id = cpu.reg_id(16);
    let mut base = cpu.r[base_id];
    let old_base = base;
    let mut preinc = cpu.instr_bit(24);
    let mut first = true;

    if !up {
        base = base.wrapping_sub(block_size(instr & 0xFFFF));
        if write {
            cpu.r[base_id] = base;
        }
        preinc = !preinc;
    }

    let mut is_banked = false;
    if psr {
        is_banked = match cpu.cpsr & 0x1F {
            0x11 => (8..15).contains(&base_id),
            0x10 | 0x1F => false,
            _ => (13..15).contains(&base_id),
        };
        swap_user_bank(cpu, true);
    }

    for i in 0..16_usize {
        let bit = 1_u32.wrapping_shl(i as u32);
        if instr & bit == 0 {
            continue;
        }
        let addr = if preinc { base.wrapping_add(4) } else { base };
        let val = if i != base_id || is_banked {
            cpu.r[i]
        } else if C::NUM == 0 || instr & bit.wrapping_sub(1) == 0 {
            old_base
        } else {
            addr // checkme
        };
        block_write(cpu, &mut first, addr, val);
        base = base.wrapping_add(4);
    }

    if psr {
        swap_user_bank(cpu, false);
    }
    if up && write {
        cpu.r[base_id] = base;
    }
    cpu.add_cycles_cd();
}

// ---- THUMB -----------------------

// `OP` of `t_load` and `t_store`.
pub const WORD: u8 = 0;
pub const BYTE: u8 = 1;
pub const HALF: u8 = 2;
pub const SIGNED_BYTE: u8 = 3;
pub const SIGNED_HALF: u8 = 4;

// `ADDR`: base and offset.
/// Two low registers.
pub const REG_REG: u8 = 0;
/// A low register and a 5-bit offset in units of the access size.
pub const REG_IMM: u8 = 1;
/// SP and an 8-bit word offset.
pub const SP_IMM: u8 = 2;
/// The same from PC.
pub const PC_IMM: u8 = 3;

/// The access address and the data register.
#[inline(always)]
fn t_operands<C: ArmCpu, const OP: u8, const ADDR: u8>(cpu: &C) -> (u32, usize) {
    let instr = cpu.cur_instr;
    let rb = cpu.r[cpu.lo_reg_id(3)];
    match ADDR {
        REG_REG => (rb.wrapping_add(cpu.r[cpu.lo_reg_id(6)]), cpu.lo_reg_id(0)),
        REG_IMM => {
            let offset = match OP {
                WORD => (instr >> 4) & 0x7C,
                HALF => (instr >> 5) & 0x3E,
                _ => (instr >> 6) & 0x1F,
            };
            (rb.wrapping_add(offset), cpu.lo_reg_id(0))
        }
        SP_IMM => (cpu.r[13].wrapping_add((instr & 0xFF) << 2), cpu.lo_reg_id(8)),
        _ => ((cpu.r[15] & !0x2).wrapping_add((instr & 0xFF) << 2), cpu.lo_reg_id(8)),
    }
}

pub fn t_store<C: ArmCpu, const OP: u8, const ADDR: u8>(cpu: &mut C) {
    let (addr, rd) = t_operands::<C, OP, ADDR>(cpu);
    let val = cpu.r[rd];
    match OP {
        WORD => cpu.data_write32(addr, val),
        BYTE => cpu.data_write8(addr, val as u8),
        _ => cpu.data_write16(addr, val as u16),
    }
    cpu.add_cycles_cd();
}

pub fn t_load<C: ArmCpu, const OP: u8, const ADDR: u8>(cpu: &mut C) {
    let (addr, rd) = t_operands::<C, OP, ADDR>(cpu);
    let val = match OP {
        // Only these two rotate; from SP or PC, melonDS keeps the word as is.
        WORD if ADDR == REG_REG || ADDR == REG_IMM => {
            cpu.data_read32(addr).map(|val| rotate_unaligned(val, addr))
        }
        WORD => cpu.data_read32(addr),
        BYTE | SIGNED_BYTE => cpu.data_read8(addr),
        _ => cpu.data_read16(addr),
    };
    load(cpu, rd, val);
    match OP {
        SIGNED_BYTE => cpu.r[rd] = sign_extend8(cpu.r[rd]),
        SIGNED_HALF => cpu.r[rd] = sign_extend16(cpu.r[rd]),
        _ => {}
    }
    cpu.add_cycles_cdi();
}

/// Stores the low registers in the instruction upwards from `base`, returning
/// the address after them.
fn store_list<C: ArmCpu>(cpu: &mut C, first: &mut bool, mut base: u32) -> u32 {
    for i in 0..8_usize {
        if cpu.instr_bit(i as u32) {
            block_write(cpu, first, base, cpu.r[i]);
            base = base.wrapping_add(4);
        }
    }
    base
}

fn load_list<C: ArmCpu>(cpu: &mut C, first: &mut bool, mut base: u32) -> u32 {
    // An abort does not change the instruction, so the list stays the same.
    for i in 0..8_usize {
        if cpu.instr_bit(i as u32) {
            let val = block_read(cpu, first, base);
            load(cpu, i, val);
            base = base.wrapping_add(4);
        }
    }
    base
}

pub fn t_push<C: ArmCpu>(cpu: &mut C) {
    let mut first = true;
    let base = cpu.r[13].wrapping_sub(block_size(cpu.cur_instr & 0x1FF));
    cpu.r[13] = base;

    let base = store_list(cpu, &mut first, base);
    if cpu.instr_bit(8) {
        block_write(cpu, &mut first, base, cpu.r[14]);
    }
    cpu.add_cycles_cd();
}

pub fn t_pop<C: ArmCpu>(cpu: &mut C) {
    let mut first = true;
    let mut base = load_list(cpu, &mut first, cpu.r[13]);

    if cpu.instr_bit(8) {
        if let Some(pc) = block_read(cpu, &mut first, base) {
            cpu.jump_to(if C::NUM == 1 { pc | 0x1 } else { pc }, false);
        }
        base = base.wrapping_add(4);
    }

    cpu.r[13] = base;
    cpu.add_cycles_cdi();
}

pub fn t_stmia<C: ArmCpu>(cpu: &mut C) {
    let rb = cpu.lo_reg_id(8);
    // TODO: check "Rb included in Rlist" case
    cpu.r[rb] = store_list(cpu, &mut true, cpu.r[rb]);
    cpu.add_cycles_cd();
}

pub fn t_ldmia<C: ArmCpu>(cpu: &mut C) {
    let rb = cpu.lo_reg_id(8);
    let base = load_list(cpu, &mut true, cpu.r[rb]);
    if !cpu.instr_bit(rb as u32) {
        cpu.r[rb] = base;
    }
    cpu.add_cycles_cdi();
}
