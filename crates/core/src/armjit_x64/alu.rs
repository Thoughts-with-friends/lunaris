//! `ARMJIT_x64/ARMJIT_ALU.cpp`.

use super::{
    Compiler, RCPSR, RSCRATCH, RSCRATCH2, RSCRATCH3,
    emitter::{
        AluOp, CC_C, CC_L, CC_NC, CC_NZ, CC_O, CC_S, CC_Z, ECX, Imm8, Imm32, MComplex, MRegSum,
        OpArg, R, SCALE_2, SCALE_4, ShiftOp,
    },
};

pub const OP_SETS_FLAGS: u32 = 1 << 0;
pub const OP_SYMMETRIC: u32 = 1 << 1;
pub const OP_RETRIVE_CV: u32 = 1 << 2;
pub const OP_INVERT_CARRY: u32 = 1 << 3;
pub const OP_SYNC_CARRY: u32 = 1 << 4;
pub const OP_INVERT_OP2: u32 = 1 << 5;

impl Compiler {
    /// Uses `RSCRATCH3`.
    pub(super) fn comp_arith_tri_op(
        &mut self,
        op: AluOp,
        rd: OpArg,
        rn: OpArg,
        mut op2: OpArg,
        carry_used: bool,
        op_flags: u32,
    ) {
        let e = &mut self.emit;
        if op_flags & OP_SYNC_CARRY != 0 {
            e.bt(32, R(RCPSR), Imm8(29));
            if op_flags & OP_INVERT_CARRY != 0 {
                e.cmc();
            }
        }

        if rd == rn && op_flags & OP_INVERT_OP2 == 0 {
            e.alu(op, 32, rd, op2);
        } else if op_flags & OP_SYMMETRIC != 0 && op2 == R(RSCRATCH) {
            if op_flags & OP_INVERT_OP2 != 0 {
                e.not(32, op2);
            }
            e.alu(op, 32, op2, rn);
            e.mov(32, rd, op2);
        } else {
            if op_flags & OP_INVERT_OP2 != 0 {
                if op2 != R(RSCRATCH) {
                    e.mov(32, R(RSCRATCH), op2);
                    op2 = R(RSCRATCH);
                }
                e.not(32, op2);
            }
            e.mov(32, R(RSCRATCH3), rn);
            e.alu(op, 32, R(RSCRATCH3), op2);
            e.mov(32, rd, R(RSCRATCH3));
        }

        if op_flags & OP_SETS_FLAGS != 0 {
            self.comp_retrive_flags(
                op_flags & OP_INVERT_CARRY != 0,
                op_flags & OP_RETRIVE_CV != 0,
                carry_used,
            );
        }
    }

    pub(super) fn comp_arith_tri_op_reverse(
        &mut self,
        op: AluOp,
        rd: OpArg,
        rn: OpArg,
        mut op2: OpArg,
        carry_used: bool,
        op_flags: u32,
    ) {
        let e = &mut self.emit;
        if op_flags & OP_SYNC_CARRY != 0 {
            e.bt(32, R(RCPSR), Imm8(29));
            if op_flags & OP_INVERT_CARRY != 0 {
                e.cmc();
            }
        }

        if op2 != R(RSCRATCH) {
            e.mov(32, R(RSCRATCH), op2);
            op2 = R(RSCRATCH);
        }
        e.alu(op, 32, op2, rn);
        e.mov(32, rd, op2);

        if op_flags & OP_SETS_FLAGS != 0 {
            self.comp_retrive_flags(
                op_flags & OP_INVERT_CARRY != 0,
                op_flags & OP_RETRIVE_CV != 0,
                carry_used,
            );
        }
    }

    pub(super) fn comp_cmp_op(&mut self, op: u32, mut rn: OpArg, op2: OpArg, carry_used: bool) {
        let e = &mut self.emit;
        match op {
            0 => {
                // TST
                if rn.is_imm() {
                    e.mov(32, R(RSCRATCH3), rn);
                    rn = R(RSCRATCH3);
                }
                e.test(32, rn, op2);
            }
            1 => {
                // TEQ
                e.mov(32, R(RSCRATCH3), rn);
                e.xor(32, R(RSCRATCH3), op2);
            }
            2 => {
                // CMP
                if rn.is_imm() {
                    e.mov(32, R(RSCRATCH3), rn);
                    rn = R(RSCRATCH3);
                }
                e.cmp(32, rn, op2);
            }
            3 => {
                // CMN
                e.mov(32, R(RSCRATCH3), rn);
                e.add(32, R(RSCRATCH3), op2);
            }
            _ => {}
        }

        self.comp_retrive_flags(op == 2, op >= 2, carry_used);
    }

    /// Also calculates cycles.
    fn a_comp_get_alu_op2(&mut self, s: bool, carry_used: &mut bool) -> OpArg {
        let s = s && self.cur_instr.set_flags & 0x2 != 0;
        let instr = self.cur_instr.instr;

        if instr & (1 << 25) != 0 {
            self.comp_add_cycles_c(false);

            let shift = (instr >> 7) & 0x1E;
            let imm = (instr & 0xFF).rotate_right(shift);

            *carry_used = false;
            if s && shift != 0 {
                self.cpsr_dirty = true;
                *carry_used = true;
                if imm & 0x8000_0000 != 0 {
                    self.emit.mov(32, R(RSCRATCH2), Imm32(1));
                } else {
                    self.emit.xor(32, R(RSCRATCH2), R(RSCRATCH2));
                }
            }

            Imm32(imm)
        } else {
            let op = (instr >> 5) & 0x3;
            if instr & (1 << 4) != 0 {
                self.comp_add_cycles_ci(1);
                let mut rm = self.map_reg(self.cur_instr.a_reg(0));
                if rm.is_imm() && self.cur_instr.a_reg(0) == 15 {
                    rm = Imm32(rm.imm32().wrapping_add(4));
                }
                let rs = self.map_reg(self.cur_instr.a_reg(8));
                self.comp_reg_shift_reg(op, rs, rm, s, carry_used)
            } else {
                self.comp_add_cycles_c(false);
                let rm = self.map_reg(self.cur_instr.a_reg(0));
                self.comp_reg_shift_imm(op, (instr >> 7) & 0x1F, rm, s, carry_used)
            }
        }
    }

    pub(super) fn a_comp_cmp_op(&mut self) {
        let op = (self.cur_instr.instr >> 21) & 0xF;

        let mut carry_used = false;
        let rn = self.map_reg(self.cur_instr.a_reg(16));
        let op2 = self.a_comp_get_alu_op2((1 << op) & 0xF303 != 0, &mut carry_used);

        self.comp_cmp_op(op.wrapping_sub(0x8), rn, op2, carry_used);
    }

    pub(super) fn a_comp_arith(&mut self) {
        let s = self.cur_instr.instr & (1 << 20) != 0;
        let op = (self.cur_instr.instr >> 21) & 0xF;

        let mut carry_used = false;
        let rn = self.map_reg(self.cur_instr.a_reg(16));
        let rd = self.map_reg(self.cur_instr.a_reg(12));
        let op2 = self.a_comp_get_alu_op2(s && (1 << op) & 0xF303 != 0, &mut carry_used);

        let s_flag = if s { OP_SETS_FLAGS } else { 0 };
        match op {
            0x0 => {
                self.comp_arith_tri_op(AluOp::And, rd, rn, op2, carry_used, OP_SYMMETRIC | s_flag)
            }
            0x1 => {
                self.comp_arith_tri_op(AluOp::Xor, rd, rn, op2, carry_used, OP_SYMMETRIC | s_flag)
            }
            0x2 => self.comp_arith_tri_op(
                AluOp::Sub,
                rd,
                rn,
                op2,
                carry_used,
                s_flag | OP_RETRIVE_CV | OP_INVERT_CARRY,
            ),
            0x3 => {
                // RSB
                if op2.is_zero() {
                    if rd != rn {
                        self.emit.mov(32, rd, rn);
                    }
                    self.emit.neg(32, rd);
                    if s {
                        self.comp_retrive_flags(true, true, false);
                    }
                } else {
                    self.comp_arith_tri_op_reverse(
                        AluOp::Sub,
                        rd,
                        rn,
                        op2,
                        carry_used,
                        s_flag | OP_RETRIVE_CV | OP_INVERT_CARRY,
                    );
                }
            }
            0x4 => self.comp_arith_tri_op(
                AluOp::Add,
                rd,
                rn,
                op2,
                carry_used,
                OP_SYMMETRIC | s_flag | OP_RETRIVE_CV,
            ),
            0x5 => self.comp_arith_tri_op(
                AluOp::Adc,
                rd,
                rn,
                op2,
                carry_used,
                OP_SYMMETRIC | s_flag | OP_RETRIVE_CV | OP_SYNC_CARRY,
            ),
            0x6 => self.comp_arith_tri_op(
                AluOp::Sbb,
                rd,
                rn,
                op2,
                carry_used,
                s_flag | OP_RETRIVE_CV | OP_SYNC_CARRY | OP_INVERT_CARRY,
            ),
            0x7 => self.comp_arith_tri_op_reverse(
                AluOp::Sbb,
                rd,
                rn,
                op2,
                carry_used,
                s_flag | OP_RETRIVE_CV | OP_INVERT_CARRY | OP_SYNC_CARRY,
            ),
            0xC => {
                self.comp_arith_tri_op(AluOp::Or, rd, rn, op2, carry_used, OP_SYMMETRIC | s_flag)
            }
            0xE => self.comp_arith_tri_op(
                AluOp::And,
                rd,
                rn,
                op2,
                carry_used,
                s_flag | OP_SYMMETRIC | OP_INVERT_OP2,
            ),
            _ => {
                crate::logging::error!("this is a JIT bug! {op:04x}");
                std::process::abort();
            }
        }

        if self.cur_instr.a_reg(12) == 15 {
            self.comp_jump_to_reg(rd.get_simple_reg(), s);
        }
    }

    pub(super) fn a_comp_mov_op(&mut self) {
        let mut carry_used = false;
        let s = self.cur_instr.instr & (1 << 20) != 0;
        let op2 = self.a_comp_get_alu_op2(s, &mut carry_used);
        let rd = self.map_reg(self.cur_instr.a_reg(12));

        if rd != op2 {
            self.emit.mov(32, rd, op2);
        }

        if (self.cur_instr.instr >> 21) & 0xF == 0xF {
            self.emit.not(32, rd);
            if op2.is_imm() && self.cur_instr.cond() == 0xE {
                self.reg_cache.put_literal(self.cur_instr.a_reg(12), !op2.imm32());
            }
        } else if op2.is_imm() && self.cur_instr.cond() == 0xE {
            self.reg_cache.put_literal(self.cur_instr.a_reg(12), op2.imm32());
        }

        if s {
            if self.flags_nz_required() {
                self.emit.test(32, rd, rd);
            }
            self.comp_retrive_flags(false, false, carry_used);
        }

        if self.cur_instr.a_reg(12) == 15 {
            self.comp_jump_to_reg(rd.get_simple_reg(), s);
        }
    }

    pub(super) fn a_comp_clz(&mut self) {
        let rd = self.map_reg(self.cur_instr.a_reg(12));
        let rm = self.map_reg(self.cur_instr.a_reg(0));

        let e = &mut self.emit;
        e.mov(32, R(RSCRATCH), Imm32(32));
        e.test(32, rm, rm);
        let skip_zero = e.j_cc(CC_Z);
        e.bsr(32, RSCRATCH, rm);
        e.xor(32, R(RSCRATCH), Imm8(0x1F)); // 31 - RSCRATCH
        e.set_jump_target(skip_zero);
        e.mov(32, rd, R(RSCRATCH));
    }

    fn comp_mul_op(
        &mut self,
        s: bool,
        add: bool,
        rd: OpArg,
        rm: OpArg,
        rs: OpArg,
        rn: Option<OpArg>,
    ) {
        if self.num == 0 {
            self.comp_add_cycles_ci(if s { 3 } else { 1 });
        } else {
            let e = &mut self.emit;
            e.xor(32, R(RSCRATCH), R(RSCRATCH));
            e.mov(32, R(RSCRATCH3), rs);
            e.test(32, R(RSCRATCH3), R(RSCRATCH3));
            let zero_bsr = e.j_cc(CC_Z);
            e.bsr(32, RSCRATCH2, R(RSCRATCH3));
            e.not(32, R(RSCRATCH3));
            e.bsr(32, RSCRATCH, R(RSCRATCH3));
            e.cmp(32, R(RSCRATCH2), R(RSCRATCH));
            e.cmovcc(32, RSCRATCH, R(RSCRATCH2), CC_L);
            e.shr(32, R(RSCRATCH), Imm8(3));
            e.set_jump_target(zero_bsr); // fortunately that's even right
            self.comp_add_cycles_ci_reg(RSCRATCH, if add { 2 } else { 1 });
        }

        let nz = s && self.flags_nz_required();
        let e = &mut self.emit;
        e.mov(32, R(RSCRATCH), rm);
        if add {
            let rn = rn.expect("MLA has an accumulator");
            e.imul(32, RSCRATCH, rs);
            e.lea(32, rd.get_simple_reg(), MRegSum(RSCRATCH, rn.get_simple_reg()));
            if nz {
                e.test(32, rd, rd);
            }
        } else {
            e.imul(32, RSCRATCH, rs);
            e.mov(32, rd, R(RSCRATCH));
            if nz {
                e.test(32, R(RSCRATCH), R(RSCRATCH));
            }
        }

        if s {
            self.comp_retrive_flags(false, false, false);
        }
    }

    pub(super) fn a_comp_mul_mla(&mut self) {
        let s = self.cur_instr.instr & (1 << 20) != 0;
        let add = self.cur_instr.instr & (1 << 21) != 0;
        let rd = self.map_reg(self.cur_instr.a_reg(16));
        let rm = self.map_reg(self.cur_instr.a_reg(0));
        let rs = self.map_reg(self.cur_instr.a_reg(8));
        let rn = add.then(|| self.map_reg(self.cur_instr.a_reg(12)));

        self.comp_mul_op(s, add, rd, rm, rs, rn);
    }

    pub(super) fn a_comp_mul_long(&mut self) {
        let s = self.cur_instr.instr & (1 << 20) != 0;
        let add = self.cur_instr.instr & (1 << 21) != 0;
        let sign = self.cur_instr.instr & (1 << 22) != 0;
        let rd = self.map_reg(self.cur_instr.a_reg(16));
        let rm = self.map_reg(self.cur_instr.a_reg(0));
        let rs = self.map_reg(self.cur_instr.a_reg(8));
        let rn = self.map_reg(self.cur_instr.a_reg(12));

        if self.num == 0 {
            self.comp_add_cycles_ci(if s { 3 } else { 1 });
        } else {
            let e = &mut self.emit;
            e.xor(32, R(RSCRATCH), R(RSCRATCH));
            e.mov(32, R(RSCRATCH3), rs);
            e.test(32, R(RSCRATCH3), R(RSCRATCH3));
            let zero_bsr = e.j_cc(CC_Z);
            if sign {
                e.bsr(32, RSCRATCH2, R(RSCRATCH3));
                e.not(32, R(RSCRATCH3));
                e.bsr(32, RSCRATCH, R(RSCRATCH3));
                e.cmp(32, R(RSCRATCH2), R(RSCRATCH));
                e.cmovcc(32, RSCRATCH, R(RSCRATCH2), CC_L);
            } else {
                e.bsr(32, RSCRATCH, R(RSCRATCH3));
            }

            e.shr(32, R(RSCRATCH), Imm8(3));
            e.set_jump_target(zero_bsr); // fortunately that's even right
            self.comp_add_cycles_ci_reg(RSCRATCH, 2);
        }

        let nz = s && self.flags_nz_required();
        let e = &mut self.emit;
        if sign {
            e.movsx(64, 32, RSCRATCH2, rm);
            e.movsx(64, 32, RSCRATCH3, rs);
        } else {
            e.mov(32, R(RSCRATCH2), rm);
            e.mov(32, R(RSCRATCH3), rs);
        }
        if add {
            e.mov(32, R(RSCRATCH), rd);
            e.shl(64, R(RSCRATCH), Imm8(32));
            e.or(64, R(RSCRATCH), rn);

            e.imul(64, RSCRATCH2, R(RSCRATCH3));
            e.add(64, R(RSCRATCH2), R(RSCRATCH));
        } else {
            e.imul(64, RSCRATCH2, R(RSCRATCH3));
            if nz {
                e.test(64, R(RSCRATCH2), R(RSCRATCH2));
            }
        }

        if s {
            self.comp_retrive_flags(false, false, false);
        }

        let e = &mut self.emit;
        e.mov(32, rn, R(RSCRATCH2));
        e.shr(64, R(RSCRATCH2), Imm8(32));
        e.mov(32, rd, R(RSCRATCH2));
    }

    pub(super) fn comp_retrive_flags(
        &mut self,
        sign: bool,
        mut retrive_cv: bool,
        mut carry_used: bool,
    ) {
        let set_flags = self.cur_instr.set_flags;
        if set_flags == 0 {
            return;
        }
        if retrive_cv && set_flags & 0x3 == 0 {
            retrive_cv = false;
        }

        let mut carry_only = !retrive_cv && carry_used;
        if carry_only && set_flags & 0x2 == 0 {
            carry_used = false;
            carry_only = false;
        }

        self.cpsr_dirty = true;

        let nz = self.flags_nz_required();
        let e = &mut self.emit;
        if retrive_cv {
            e.setcc(CC_O, R(RSCRATCH));
            e.setcc(if sign { CC_NC } else { CC_C }, R(RSCRATCH3));
            e.lea(32, RSCRATCH2, MComplex(RSCRATCH, RSCRATCH3, SCALE_2, 0));
        }

        let keep = !(u32::from(carry_used) << 29) & !((if retrive_cv { 3 } else { 0 }) << 28);
        if nz {
            e.setcc(CC_S, R(RSCRATCH));
            e.setcc(CC_Z, R(RSCRATCH3));
            e.lea(32, RSCRATCH, MComplex(RSCRATCH3, RSCRATCH, SCALE_2, 0));
            let mut shift_amount = 30;
            if retrive_cv || carry_used {
                e.lea(
                    32,
                    RSCRATCH,
                    MComplex(RSCRATCH2, RSCRATCH, if carry_only { SCALE_2 } else { SCALE_4 }, 0),
                );
                shift_amount = if carry_only { 29 } else { 28 };
            }
            e.shl(32, R(RSCRATCH), Imm8(shift_amount));

            e.and(32, R(RCPSR), Imm32(0x3FFF_FFFF & keep));
            e.or(32, R(RCPSR), R(RSCRATCH));
        } else if carry_used || retrive_cv {
            e.shl(32, R(RSCRATCH2), Imm8(if carry_only { 29 } else { 28 }));
            e.and(32, R(RCPSR), Imm32(keep));
            e.or(32, R(RCPSR), R(RSCRATCH2));
        }
    }

    /// Always uses `RSCRATCH`, `RSCRATCH2` only if `s`.
    pub(super) fn comp_reg_shift_reg(
        &mut self,
        op: u32,
        rs: OpArg,
        rm: OpArg,
        s: bool,
        carry_used: &mut bool,
    ) -> OpArg {
        *carry_used = s;

        let e = &mut self.emit;
        if s {
            e.xor(32, R(RSCRATCH2), R(RSCRATCH2));
            e.test(32, R(RCPSR), Imm32(1 << 29));
            e.setcc(CC_NZ, R(RSCRATCH2));
        }

        e.mov(32, R(RSCRATCH), rm);
        e.mov(32, R(ECX), rs);
        e.and(32, R(ECX), Imm32(0xFF));

        let zero = e.j_cc(CC_Z);
        if op < 3 {
            let shift_op = match op {
                0 => ShiftOp::Shl,
                1 => ShiftOp::Shr,
                _ => ShiftOp::Sar,
            };

            e.cmp(32, R(ECX), Imm8(32));
            let lt32 = e.j_cc(CC_L);
            let mut done1 = None;
            if op < 2 {
                let eq32 = e.j_cc(super::emitter::CC_E);
                e.xor(32, R(RSCRATCH), R(RSCRATCH));
                if s {
                    e.xor(32, R(RSCRATCH2), R(RSCRATCH2));
                }
                done1 = Some(e.j());
                e.set_jump_target(eq32);
            }
            e.shift(shift_op, 32, R(RSCRATCH), Imm8(31));
            e.shift(shift_op, 32, R(RSCRATCH), Imm8(1));
            if s {
                e.setcc(CC_C, R(RSCRATCH2));
            }

            let done2 = e.j();

            e.set_jump_target(lt32);
            e.shift(shift_op, 32, R(RSCRATCH), R(ECX));
            if s {
                e.setcc(CC_C, R(RSCRATCH2));
            }

            if let Some(done1) = done1 {
                e.set_jump_target(done1);
            }
            e.set_jump_target(done2);
        } else if op == 3 {
            if s {
                e.bt(32, R(RSCRATCH), Imm8(31));
            }
            e.ror(32, R(RSCRATCH), R(ECX));
            if s {
                e.setcc(CC_C, R(RSCRATCH2));
            }
        }
        e.set_jump_target(zero);

        R(RSCRATCH)
    }

    /// May use `RSCRATCH` for op2 and `RSCRATCH2` for the carry value.
    pub(super) fn comp_reg_shift_imm(
        &mut self,
        op: u32,
        amount: u32,
        rm: OpArg,
        s: bool,
        carry_used: &mut bool,
    ) -> OpArg {
        *carry_used = true;

        let e = &mut self.emit;
        let amount8 = amount as u8;
        match op {
            0 => {
                // LSL
                if amount > 0 {
                    e.mov(32, R(RSCRATCH), rm);
                    e.shl(32, R(RSCRATCH), Imm8(amount8));
                    if s {
                        e.setcc(CC_C, R(RSCRATCH2));
                    }

                    R(RSCRATCH)
                } else {
                    *carry_used = false;
                    rm
                }
            }
            1 => {
                // LSR
                if amount > 0 {
                    e.mov(32, R(RSCRATCH), rm);
                    e.shr(32, R(RSCRATCH), Imm8(amount8));
                    if s {
                        e.setcc(CC_C, R(RSCRATCH2));
                    }
                    R(RSCRATCH)
                } else {
                    if s {
                        e.mov(32, R(RSCRATCH2), rm);
                        e.shr(32, R(RSCRATCH2), Imm8(31));
                    }
                    Imm32(0)
                }
            }
            2 => {
                // ASR
                e.mov(32, R(RSCRATCH), rm);
                e.sar(32, R(RSCRATCH), Imm8(if amount != 0 { amount8 } else { 31 }));
                if s {
                    if amount == 0 {
                        e.bt(32, rm, Imm8(31));
                    }
                    e.setcc(CC_C, R(RSCRATCH2));
                }
                R(RSCRATCH)
            }
            _ => {
                // ROR
                e.mov(32, R(RSCRATCH), rm);
                if amount > 0 {
                    e.ror(32, R(RSCRATCH), Imm8(amount8));
                } else {
                    e.bt(32, R(RCPSR), Imm8(29));
                    e.rcr(32, R(RSCRATCH), Imm8(1));
                }
                if s {
                    e.setcc(CC_C, R(RSCRATCH2));
                }
                R(RSCRATCH)
            }
        }
    }

    pub(super) fn t_comp_shift_imm(&mut self) {
        let rd = self.map_reg(self.cur_instr.t_reg(0));
        let rs = self.map_reg(self.cur_instr.t_reg(3));

        let op = (self.cur_instr.instr >> 11) & 0x3;
        let amount = (self.cur_instr.instr >> 6) & 0x1F;

        self.comp_add_cycles_c(false);

        let mut carry_used = false;
        let shifted = self.comp_reg_shift_imm(op, amount, rs, true, &mut carry_used);

        if shifted != rd {
            self.emit.mov(32, rd, shifted);
        }

        if self.flags_nz_required() {
            self.emit.test(32, rd, rd);
        }
        self.comp_retrive_flags(false, false, carry_used);
    }

    pub(super) fn t_comp_add_sub_(&mut self) {
        let rd = self.map_reg(self.cur_instr.t_reg(0));
        let rs = self.map_reg(self.cur_instr.t_reg(3));

        let op = (self.cur_instr.instr >> 9) & 0x3;

        let rn = if op >= 2 {
            Imm32((self.cur_instr.instr >> 6) & 0x7)
        } else {
            self.map_reg(self.cur_instr.t_reg(6))
        };

        self.comp_add_cycles_c(false);

        // special case for thumb mov being alias to add rd, rn, #0
        if self.cur_instr.set_flags == 0 && rn == Imm32(0) {
            if rd != rs {
                self.emit.mov(32, rd, rs);
            }
        } else if op & 1 != 0 {
            self.comp_arith_tri_op(
                AluOp::Sub,
                rd,
                rs,
                rn,
                false,
                OP_SETS_FLAGS | OP_INVERT_CARRY | OP_RETRIVE_CV,
            );
        } else {
            self.comp_arith_tri_op(
                AluOp::Add,
                rd,
                rs,
                rn,
                false,
                OP_SETS_FLAGS | OP_SYMMETRIC | OP_RETRIVE_CV,
            );
        }
    }

    pub(super) fn t_comp_alu_imm8(&mut self) {
        let rd = self.map_reg(self.cur_instr.t_reg(8));

        let op = (self.cur_instr.instr >> 11) & 0x3;
        let imm = Imm32(self.cur_instr.instr & 0xFF);

        self.comp_add_cycles_c(false);

        match op {
            0x0 => {
                self.emit.mov(32, rd, imm);
                if self.flags_nz_required() {
                    self.emit.test(32, rd, rd);
                }
                self.comp_retrive_flags(false, false, false);
            }
            0x1 => self.comp_cmp_op(2, rd, imm, false),
            0x2 => self.comp_arith_tri_op(
                AluOp::Add,
                rd,
                rd,
                imm,
                false,
                OP_SETS_FLAGS | OP_SYMMETRIC | OP_RETRIVE_CV,
            ),
            _ => self.comp_arith_tri_op(
                AluOp::Sub,
                rd,
                rd,
                imm,
                false,
                OP_SETS_FLAGS | OP_INVERT_CARRY | OP_RETRIVE_CV,
            ),
        }
    }

    pub(super) fn t_comp_mul(&mut self) {
        let rd = self.map_reg(self.cur_instr.t_reg(0));
        let rs = self.map_reg(self.cur_instr.t_reg(3));
        self.comp_mul_op(true, false, rd, rd, rs, None);
    }

    pub(super) fn t_comp_alu(&mut self) {
        let rd = self.map_reg(self.cur_instr.t_reg(0));
        let rs = self.map_reg(self.cur_instr.t_reg(3));

        let op = (self.cur_instr.instr >> 6) & 0xF;

        if (0x2..0x4).contains(&op) || op == 0x7 {
            self.comp_add_cycles_ci(1); // shift by reg
        } else {
            self.comp_add_cycles_c(false);
        }

        match op {
            0x0 => {
                self.comp_arith_tri_op(AluOp::And, rd, rd, rs, false, OP_SETS_FLAGS | OP_SYMMETRIC)
            }
            0x1 => {
                self.comp_arith_tri_op(AluOp::Xor, rd, rd, rs, false, OP_SETS_FLAGS | OP_SYMMETRIC)
            }
            0x2 | 0x3 | 0x4 | 0x7 => {
                let shift_op = if op == 0x7 { 3 } else { op.wrapping_sub(0x2) };
                let mut carry_used = false;
                let shifted = self.comp_reg_shift_reg(shift_op, rs, rd, true, &mut carry_used);
                if self.flags_nz_required() {
                    self.emit.test(32, shifted, shifted);
                }
                self.emit.mov(32, rd, shifted);
                self.comp_retrive_flags(false, false, true);
            }
            0x5 => self.comp_arith_tri_op(
                AluOp::Adc,
                rd,
                rd,
                rs,
                false,
                OP_SETS_FLAGS | OP_SYMMETRIC | OP_SYNC_CARRY | OP_RETRIVE_CV,
            ),
            0x6 => self.comp_arith_tri_op(
                AluOp::Sbb,
                rd,
                rd,
                rs,
                false,
                OP_SETS_FLAGS | OP_SYNC_CARRY | OP_INVERT_CARRY | OP_RETRIVE_CV,
            ),
            0x8 => self.comp_cmp_op(0, rd, rs, false),
            0x9 => {
                // NEG
                if rd != rs {
                    self.emit.mov(32, rd, rs);
                }
                self.emit.neg(32, rd);
                self.comp_retrive_flags(true, true, false);
            }
            0xA => self.comp_cmp_op(2, rd, rs, false),
            0xB => self.comp_cmp_op(3, rd, rs, false),
            0xC => {
                self.comp_arith_tri_op(AluOp::Or, rd, rd, rs, false, OP_SETS_FLAGS | OP_SYMMETRIC)
            }
            0xE => self.comp_arith_tri_op(
                AluOp::And,
                rd,
                rd,
                rs,
                false,
                OP_SETS_FLAGS | OP_SYMMETRIC | OP_INVERT_OP2,
            ),
            0xF => {
                // MVN
                if rd != rs {
                    self.emit.mov(32, rd, rs);
                }
                self.emit.not(32, rd);
                self.comp_retrive_flags(false, false, false);
            }
            _ => {}
        }
    }

    pub(super) fn t_comp_alu_hi_reg(&mut self) {
        let rd = (self.cur_instr.instr & 0x7) | ((self.cur_instr.instr >> 4) & 0x8);
        let rd_mapped = self.map_reg(rd);
        let rs = self.map_reg((self.cur_instr.instr >> 3) & 0xF);

        let op = (self.cur_instr.instr >> 8) & 0x3;

        self.comp_add_cycles_c(false);

        match op {
            0x0 => {
                self.comp_arith_tri_op(AluOp::Add, rd_mapped, rd_mapped, rs, false, OP_SYMMETRIC)
            }
            0x1 => {
                self.comp_cmp_op(2, rd_mapped, rs, false);
                return; // this is on purpose
            }
            0x2 if rd_mapped != rs => self.emit.mov(32, rd_mapped, rs),
            _ => {}
        }

        if rd == 15 {
            self.emit.or(32, rd_mapped, Imm8(1));
            self.comp_jump_to_reg(rd_mapped.get_simple_reg(), false);
        }
    }

    pub(super) fn t_comp_add_sp(&mut self) {
        self.comp_add_cycles_c(false);

        let sp = self.map_reg(13);
        let offset = Imm32((self.cur_instr.instr & 0x7F) << 2);
        if self.cur_instr.instr & (1 << 7) != 0 {
            self.emit.sub(32, sp, offset);
        } else {
            self.emit.add(32, sp, offset);
        }
    }

    pub(super) fn t_comp_rel_addr(&mut self) {
        self.comp_add_cycles_c(false);

        let rd = self.map_reg(self.cur_instr.t_reg(8));
        let offset = (self.cur_instr.instr & 0xFF) << 2;
        if self.cur_instr.instr & (1 << 11) != 0 {
            let sp = self.map_reg(13);
            self.emit.lea(
                32,
                rd.get_simple_reg(),
                super::emitter::MDisp(sp.get_simple_reg(), offset as i32),
            );
        } else {
            self.emit.mov(32, rd, Imm32((self.r15 & !2).wrapping_add(offset)));
        }
    }
}
