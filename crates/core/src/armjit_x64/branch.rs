//! `ARMJIT_x64/ARMJIT_Branch.cpp`.

use super::{
    Compiler, RCPSR, RCPU, RSCRATCH, arm_offset,
    emitter::{ABI_PARAM1, ABI_PARAM2, ABI_PARAM3, Imm8, Imm32, MDisp, R, X64Reg},
    func, reg_offset,
};
use crate::{
    arm::{ArmCpu, Armv4, Armv5},
    logging::warn,
};

extern "C" fn jump_to_trampoline<C: ArmCpu>(arm: *mut C, addr: u32, restore_cpsr: u32) {
    unsafe { &mut *arm }.jump_to(addr, restore_cpsr != 0);
}

impl Compiler {
    /// `Comp_JumpTo(u32 addr, ...)`: we can simplify constant branches by a
    /// lot.
    pub(super) fn comp_jump_to_imm(&mut self, mut addr: u32, force_non_constant_cycles: bool) {
        self.irregular_cycles = true;

        let new_pc;
        let mut cycles: u32 = 0;

        if addr & 0x1 != 0 && !self.thumb {
            self.cpsr_dirty = true;
            self.emit.or(32, R(RCPSR), Imm8(0x20));
        } else if addr & 0x1 == 0 && self.thumb {
            self.cpsr_dirty = true;
            self.emit.and(32, R(RCPSR), Imm32(!0x20));
        }

        if self.num == 0 {
            let cpu9 = self.cpu9();

            let region_code_cycles = i32::from(cpu9.mem_timings[(addr >> 12) as usize][0]);
            let compile_time_code_cycles = cpu9.region_code_cycles;
            cpu9.region_code_cycles = region_code_cycles;

            if self.exit {
                self.emit.mov(
                    32,
                    MDisp(RCPU, std::mem::offset_of!(Armv5, region_code_cycles) as i32),
                    Imm32(region_code_cycles as u32),
                );
            }

            if addr & 0x1 != 0 {
                addr &= !0x1;
                new_pc = addr.wrapping_add(2);

                // two-opcodes-at-once fetch
                // doesn't matter if we put garbage in the MSbs there
                if addr & 0x2 != 0 {
                    cpu9.code_read32(addr.wrapping_sub(2), true);
                    cycles = cycles.wrapping_add_signed(cpu9.code_cycles);
                    cpu9.code_read32(addr.wrapping_add(2), false);
                    cycles = cycles.wrapping_add_signed(cpu9.code_cycles);
                } else {
                    cpu9.code_read32(addr, true);
                    cycles = cycles.wrapping_add_signed(cpu9.code_cycles);
                }
            } else {
                addr &= !0x3;
                new_pc = addr.wrapping_add(4);

                cpu9.code_read32(addr, true);
                cycles = cycles.wrapping_add_signed(cpu9.code_cycles);
                cpu9.code_read32(addr.wrapping_add(4), false);
                cycles = cycles.wrapping_add_signed(cpu9.code_cycles);
            }

            cpu9.region_code_cycles = compile_time_code_cycles;
        } else {
            let cpu7 = self.cpu7();

            let code_region = addr >> 24;
            let code_cycles = addr >> 15; // cheato

            cpu7.code_region = code_region;
            cpu7.code_cycles = code_cycles as i32;

            if self.exit {
                self.emit.mov(32, MDisp(RCPU, arm_offset!(code_region)), Imm32(code_region));
                self.emit.mov(32, MDisp(RCPU, arm_offset!(code_cycles)), Imm32(code_cycles));
            }

            let timings = self.nds.arm7_mem_timings[code_cycles as usize].map(u32::from);
            if addr & 0x1 != 0 {
                addr &= !0x1;
                new_pc = addr.wrapping_add(2);

                // this is necessary because ARM7 bios protection
                let compile_time_pc = cpu7.r[15];
                cpu7.r[15] = new_pc;

                cycles = cycles.wrapping_add(timings[0]).wrapping_add(timings[1]);

                cpu7.r[15] = compile_time_pc;
            } else {
                addr &= !0x3;
                new_pc = addr.wrapping_add(4);

                let compile_time_pc = cpu7.r[15];
                cpu7.r[15] = new_pc;

                cycles = cycles.wrapping_add(timings[2]).wrapping_add(timings[3]);

                cpu7.r[15] = compile_time_pc;
            }

            cpu7.code_region = self.r15 >> 24;
            cpu7.code_cycles = (addr >> 15) as i32;
        }

        if self.exit {
            self.emit.mov(32, MDisp(RCPU, reg_offset(15)), Imm32(new_pc));
        }
        if (self.thumb || self.cur_instr.cond() >= 0xE) && !force_non_constant_cycles {
            self.constant_cycles = self.constant_cycles.wrapping_add(cycles);
        } else {
            self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), Imm8(cycles as u8));
        }
    }

    /// `Comp_JumpTo(Gen::X64Reg addr, ...)`.
    pub(super) fn comp_jump_to_reg(&mut self, addr: X64Reg, restore_cpsr: bool) {
        self.irregular_cycles = true;

        let cpsr_dirty = self.cpsr_dirty;
        self.save_cpsr(true);

        self.push_regs(restore_cpsr, true, true);

        let e = &mut self.emit;
        e.mov(64, R(ABI_PARAM1), R(RCPU));
        e.mov(32, R(ABI_PARAM2), R(addr));
        if restore_cpsr {
            e.mov(32, R(ABI_PARAM3), Imm32(1)); // what a waste
        } else {
            e.xor(32, R(ABI_PARAM3), R(ABI_PARAM3));
        }
        if self.num == 0 {
            e.call_abs(func!(jump_to_trampoline::<Armv5>));
        } else {
            e.call_abs(func!(jump_to_trampoline::<Armv4>));
        }

        self.pop_regs(restore_cpsr, true);

        self.load_cpsr();
        // in case this instruction is skipped
        if self.cur_instr.cond() < 0xE {
            self.cpsr_dirty = cpsr_dirty;
        }
    }

    pub(super) fn a_comp_branch_imm(&mut self) {
        let op = (self.cur_instr.instr >> 24) & 1;
        let offset = (self.cur_instr.instr << 8).cast_signed() >> 6;
        let mut target = self.r15.wrapping_add_signed(offset);
        let mut link = op != 0;

        if self.cur_instr.cond() == 0xF {
            // BLX_imm
            target = target.wrapping_add((op << 1) | 1);
            link = true;
        }

        if link {
            let lr = self.map_reg(14);
            self.emit.mov(32, lr, Imm32(self.r15.wrapping_sub(4)));
        }

        self.comp_jump_to_imm(target, false);
    }

    pub(super) fn a_comp_branch_xchange_reg(&mut self) {
        let rn = self.map_reg(self.cur_instr.a_reg(0));
        self.emit.mov(32, R(RSCRATCH), rn);
        if self.cur_instr.instr & 0xF0 == 0x30 {
            // BLX_reg
            let lr = self.map_reg(14);
            self.emit.mov(32, lr, Imm32(self.r15.wrapping_sub(4)));
        }
        self.comp_jump_to_reg(RSCRATCH, false);
    }

    pub(super) fn t_comp_bcond(&mut self) {
        let cond = (self.cur_instr.instr >> 8) & 0xF;
        let skip_execute = self.check_condition(cond);

        let offset = (self.cur_instr.instr << 24).cast_signed() >> 23;
        self.comp_jump_to_imm(self.r15.wrapping_add_signed(offset).wrapping_add(1), true);

        self.comp_special_branch_behaviour(true);

        let skip_failed = self.emit.j();
        self.emit.set_jump_target(skip_execute);

        self.comp_special_branch_behaviour(false);

        self.comp_add_cycles_c(true);
        self.emit.set_jump_target(skip_failed);
    }

    pub(super) fn t_comp_b(&mut self) {
        let offset = ((self.cur_instr.instr & 0x7FF) << 21).cast_signed() >> 20;
        self.comp_jump_to_imm(self.r15.wrapping_add_signed(offset).wrapping_add(1), false);
    }

    pub(super) fn t_comp_branch_xchange_reg(&mut self) {
        let link = self.cur_instr.instr & (1 << 7) != 0;

        if link {
            if self.num == 1 {
                warn!("BLX unsupported on ARM7!!!");
                return;
            }
            let rm = self.map_reg(self.cur_instr.a_reg(3));
            self.emit.mov(32, R(RSCRATCH), rm);
            let lr = self.map_reg(14);
            self.emit.mov(32, lr, Imm32(self.r15.wrapping_sub(1)));
            self.comp_jump_to_reg(RSCRATCH, false);
        } else {
            let rn = self.map_reg(self.cur_instr.a_reg(3));
            self.comp_jump_to_reg(rn.get_simple_reg(), false);
        }
    }

    pub(super) fn t_comp_bl_long_1(&mut self) {
        let offset = ((self.cur_instr.instr & 0x7FF) << 21).cast_signed() >> 9;
        let lr = self.map_reg(14);
        self.emit.mov(32, lr, Imm32(self.r15.wrapping_add_signed(offset)));
        self.comp_add_cycles_c(false);
    }

    pub(super) fn t_comp_bl_long_2(&mut self) {
        let lr = self.map_reg(14);
        let offset = ((self.cur_instr.instr & 0x7FF) << 1) as i32;
        self.emit.lea(32, RSCRATCH, MDisp(lr.get_simple_reg(), offset));
        self.emit.mov(32, lr, Imm32(self.r15.wrapping_sub(2) | 1));
        if self.num == 1 || self.cur_instr.instr & (1 << 12) != 0 {
            self.emit.or(32, R(RSCRATCH), Imm8(1));
        }
        self.comp_jump_to_reg(RSCRATCH, false);
    }

    pub(super) fn t_comp_bl_merged(&mut self) {
        self.comp_add_cycles_c(false);

        self.r15 = self.r15.wrapping_add(2);

        let upper_part = self.cur_instr.instr >> 16;
        let mut target = self
            .r15
            .wrapping_sub(2)
            .wrapping_add_signed(((self.cur_instr.instr & 0x7FF) << 21).cast_signed() >> 9);
        target = target.wrapping_add((upper_part & 0x7FF) << 1);

        if self.num == 1 || upper_part & (1 << 12) != 0 {
            target |= 1;
        }

        let lr = self.map_reg(14);
        self.emit.mov(32, lr, Imm32(self.r15.wrapping_sub(2) | 1));

        self.comp_jump_to_imm(target, false);
    }
}
