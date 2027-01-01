//! `ARMInterpreter.cpp`: one function per instruction form, called through the
//! tables in `instr_table.rs`.
//!
//! What melonDS stamps out with macros (shift kinds, pre/post indexing, S bit)
//! is const generics here.

pub mod alu;
pub mod branch;
mod instr_table;
pub mod load_store;
#[cfg(test)]
mod reference_tests;

use std::marker::PhantomData;

use crate::{
    arm::ArmCpu,
    logging::{debug, warn},
};

/// The decode tables, filled in by `instr_table.rs`.
///
/// `ARM` is indexed by instruction bits 27-20 and 7-4, `THUMB` by bits 15-6.
pub struct InstrTable<C>(PhantomData<C>);

/// Undefined or supervisor call: switches to `mode` and returns the old CPSR.
fn enter_exception<C: ArmCpu>(cpu: &mut C, mode: u32, instr_size: u32) -> u32 {
    let old = cpu.enter_mode(0xBF, mode);
    cpu.r[14] = cpu.r[15].wrapping_sub(instr_size);
    old
}

pub fn a_unk<C: ArmCpu>(cpu: &mut C) {
    let pc = cpu.r[15].wrapping_sub(8);
    warn!("undefined ARM{} instruction {:08X} @ {pc:08X}", C::NAME, cpu.cur_instr);
    crate::arm::gdb_fault_insn(cpu, pc);
    cpu.r_und[2] = enter_exception(cpu, 0x9B, 4);
    cpu.jump_to_exception(0x04);
}

pub fn t_unk<C: ArmCpu>(cpu: &mut C) {
    let pc = cpu.r[15].wrapping_sub(4);
    warn!("undefined THUMB{} instruction {:04X} @ {pc:08X}", C::NAME, cpu.cur_instr);
    crate::arm::gdb_fault_insn(cpu, pc);
    cpu.r_und[2] = enter_exception(cpu, 0x9B, 2);
    cpu.jump_to_exception(0x04);
}

fn msr<C: ArmCpu>(cpu: &mut C, val: u32) {
    let to_spsr = cpu.instr_bit(22);

    let mut mask = 0;
    for (bit, field) in [(16, 0x0000_00FF), (17, 0x0000_FF00), (18, 0x00FF_0000), (19, 0xFF00_0000)]
    {
        if cpu.instr_bit(bit) {
            mask |= field;
        }
    }
    if !to_spsr {
        mask &= 0xFFFF_FFDF;
    }
    if cpu.cpsr & 0x1F == 0x10 {
        mask &= 0xFFFF_FF00;
    }

    // bit4 is forced to 1
    let val = (val | 0x10) & mask;

    if to_spsr {
        if let Some(spsr) = cpu.spsr_mut() {
            *spsr = (*spsr & !mask) | val;
        }
    } else {
        cpu.enter_mode(mask, val);
    }
    cpu.add_cycles_c();
}

pub fn a_msr_imm<C: ArmCpu>(cpu: &mut C) {
    msr(cpu, alu::rotated_imm(cpu.cur_instr));
}

pub fn a_msr_reg<C: ArmCpu>(cpu: &mut C) {
    msr(cpu, cpu.r[cpu.reg_id(0)]);
}

pub fn a_mrs<C: ArmCpu>(cpu: &mut C) {
    let mut psr = cpu.cpsr;
    if cpu.instr_bit(22)
        && let Some(spsr) = cpu.spsr_mut()
    {
        psr = *spsr;
    }
    let rd = cpu.reg_id(12);
    cpu.r[rd] = psr;
    cpu.add_cycles_c();
}

/// The coprocessor number and register an MCR/MRC names.
fn coprocessor_reg<C: ArmCpu>(cpu: &C) -> (u32, u32) {
    let (cn, cm) = (cpu.reg_id(16) as u32, cpu.reg_id(0) as u32);
    let cp_info = (cpu.cur_instr >> 5) & 0x7;
    (cpu.reg_id(8) as u32, (cn << 8) | (cm << 4) | cp_info)
}

pub fn a_mcr<C: ArmCpu>(cpu: &mut C) {
    if cpu.cpsr & 0x1F == 0x10 {
        return a_unk(cpu);
    }
    let (cp, reg) = coprocessor_reg(cpu);
    match (C::NUM, cp) {
        (0, 15) => cpu.cp15_write(reg, cpu.r[cpu.reg_id(12)]),
        (1, 14) => debug!("MCR p14,{reg:03X} on ARM7"),
        _ => {
            warn!("bad MCR opcode p{cp},{reg:03X} on ARM{}", C::NAME);
            return a_unk(cpu); // TODO: check what kind of exception it really is
        }
    }
    cpu.add_cycles_ci(2); // TODO: checkme
}

pub fn a_mrc<C: ArmCpu>(cpu: &mut C) {
    if cpu.cpsr & 0x1F == 0x10 {
        return a_unk(cpu);
    }
    let (cp, reg) = coprocessor_reg(cpu);
    match (C::NUM, cp) {
        (0, 15) => {
            let rd = cpu.reg_id(12);
            cpu.r[rd] = cpu.cp15_read(reg);
        }
        (1, 14) => debug!("MRC p14,{reg:03X} on ARM7"),
        _ => {
            warn!("bad MRC opcode p{cp},{reg:03X} on ARM{}", C::NAME);
            return a_unk(cpu); // TODO: check what kind of exception it really is
        }
    }
    cpu.add_cycles_ci(3); // TODO: checkme
}

pub fn a_svc<C: ArmCpu>(cpu: &mut C) {
    cpu.r_svc[2] = enter_exception(cpu, 0x93, 4);
    cpu.jump_to_exception(0x08);
}

pub fn t_svc<C: ArmCpu>(cpu: &mut C) {
    cpu.r_svc[2] = enter_exception(cpu, 0x93, 2);
    cpu.jump_to_exception(0x08);
}

#[cfg(test)]
mod tests {
    use crate::{arm::ArmCpu, nds::Nds};

    /// Runs ARM `code` on both CPUs from main RAM, one instruction per
    /// element, and gives the machine after it.
    fn run(code: &[u32]) -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        for (i, instr) in code.iter().enumerate() {
            let offset = (i as u32).wrapping_mul(4);
            nds.arm9_write(0x0200_0000_u32.wrapping_add(offset), *instr);
        }
        nds.arm9.jump_to(0x0200_0000, false);
        nds.arm7.jump_to(0x0200_0000, false);
        for _ in code {
            nds.arm9_target = nds.arm9_timestamp.wrapping_add(1);
            nds.arm9.execute::<false>();
            nds.arm7_target = nds.arm7_timestamp.wrapping_add(1);
            nds.arm7.execute::<false>();
        }
        nds
    }

    #[test]
    fn arithmetic_flags_and_conditions() {
        let nds = run(&[
            0xE3E0_0000, // mvn r0, #0
            0xE290_1001, // adds r1, r0, #1        Z C
            0x02A0_2005, // adceq r2, r0, #5       = 5
            0x13A0_2063, // movne r2, #99
            0xE3A0_3102, // mov r3, #0x80000000
            0xE253_4001, // subs r4, r3, #1        C V
        ]);
        for r in [&nds.arm9.r, &nds.arm7.r] {
            assert_eq!(r[1..5], [0, 5, 0x8000_0000, 0x7FFF_FFFF]);
        }
        assert_eq!(nds.arm9.cpsr >> 28, 0b0011);
        assert_eq!(nds.arm7.cpsr >> 28, 0b0011);
    }

    #[test]
    fn block_transfer_round_trip() {
        let nds = run(&[
            0xE3A0_D402, // mov sp, #0x02000000
            0xE28D_DA01, // add sp, sp, #0x1000
            0xE3A0_1011, // mov r1, #0x11
            0xE3A0_2022, // mov r2, #0x22
            0xE92D_0006, // push {r1, r2}
            0xE1A0_500D, // mov r5, sp
            0xE8BD_0018, // pop {r3, r4}
        ]);
        for r in [&nds.arm9.r, &nds.arm7.r] {
            assert_eq!(r[3..6], [0x11, 0x22, 0x0200_0FF8]);
            assert_eq!(r[13], 0x0200_1000);
        }
    }

    #[test]
    fn supervisor_call_banks_registers() {
        let nds = run(&[
            0xE3A0_D001, // mov sp, #1
            0xE321_F01F, // msr cpsr_c, #0x1F
            0xE3A0_D002, // mov sp, #2
            0xEF00_0000, // svc #0
        ]);
        let cpu = &nds.arm9;
        assert_eq!((cpu.cpsr & 0xFF, cpu.r_svc[2] & 0xFF), (0x93, 0x1F));
        assert_eq!((cpu.r[13], cpu.r_svc[0]), (1, 2));
        assert_eq!((cpu.r[14], cpu.r[15]), (0x0200_0010, 0xFFFF_000C));
        assert_eq!(nds.arm7.r[15], 0x0000_000C);
    }

    #[test]
    fn unaligned_load_rotates() {
        let nds = run(&[
            0xE3A0_0402, // mov r0, #0x02000000
            0xE590_1001, // ldr r1, [r0, #1]
            0xE1D0_20F1, // ldrsh r2, [r0, #1]
        ]);
        for r in [&nds.arm9.r, &nds.arm7.r] {
            assert_eq!(r[1], 0xE3A0_0402_u32.rotate_right(8));
            assert_eq!(r[2], 0x0402);
        }
    }

    #[test]
    fn thumb_long_branch_and_return() {
        let nds = run(&[
            0xE28F_0001, // add r0, pc, #1
            0xE12F_FF10, // bx r0                  to 0x02000008, THUMB
            0xF801_F000, // bl 0x0200000E (two steps)
            0x2101_E7FE, // b . ; mov r1, #1
            0x0000_4770, // bx lr
        ]);
        for cpu in [&nds.arm9.r, &nds.arm7.r] {
            assert_eq!((cpu[1], cpu[14]), (1, 0x0200_000D));
        }
    }
}
