//! `ARM_InstrTable.h`, converted by script.

use super::{
    InstrTable, a_mcr, a_mrc, a_mrs, a_msr_imm, a_msr_reg, a_svc, a_unk, alu::*, branch::*,
    load_store::*, t_svc, t_unk,
};
use crate::arm::ArmCpu;

#[rustfmt::skip]
impl<C: ArmCpu> InstrTable<C> {
    pub const ARM: &'static [fn(&mut C); 4096] = &[
        // 0000 0000 0000
        a_alu::<C, AND, LSL_IMM, false>, a_alu::<C, AND, LSL_REG, false>, a_alu::<C, AND, LSR_IMM, false>, a_alu::<C, AND, LSR_REG, false>,
        a_alu::<C, AND, ASR_IMM, false>, a_alu::<C, AND, ASR_REG, false>, a_alu::<C, AND, ROR_IMM, false>, a_alu::<C, AND, ROR_REG, false>,
        a_alu::<C, AND, LSL_IMM, false>, a_mul, a_alu::<C, AND, LSR_IMM, false>, a_strh::<C, true, true>,
        a_alu::<C, AND, ASR_IMM, false>, a_ldrd::<C, true, true>, a_alu::<C, AND, ROR_IMM, false>, a_strd::<C, true, true>,
        // 0000 0001 0000
        a_alu::<C, AND, LSL_IMM, true>, a_alu::<C, AND, LSL_REG, true>, a_alu::<C, AND, LSR_IMM, true>, a_alu::<C, AND, LSR_REG, true>,
        a_alu::<C, AND, ASR_IMM, true>, a_alu::<C, AND, ASR_REG, true>, a_alu::<C, AND, ROR_IMM, true>, a_alu::<C, AND, ROR_REG, true>,
        a_alu::<C, AND, LSL_IMM, true>, a_mul, a_alu::<C, AND, LSR_IMM, true>, a_ldrh::<C, true, true>,
        a_alu::<C, AND, ASR_IMM, true>, a_ldrsb::<C, true, true>, a_alu::<C, AND, ROR_IMM, true>, a_ldrsh::<C, true, true>,
        // 0000 0010 0000
        a_alu::<C, EOR, LSL_IMM, false>, a_alu::<C, EOR, LSL_REG, false>, a_alu::<C, EOR, LSR_IMM, false>, a_alu::<C, EOR, LSR_REG, false>,
        a_alu::<C, EOR, ASR_IMM, false>, a_alu::<C, EOR, ASR_REG, false>, a_alu::<C, EOR, ROR_IMM, false>, a_alu::<C, EOR, ROR_REG, false>,
        a_alu::<C, EOR, LSL_IMM, false>, a_mla, a_alu::<C, EOR, LSR_IMM, false>, a_unk,
        a_alu::<C, EOR, ASR_IMM, false>, a_unk, a_alu::<C, EOR, ROR_IMM, false>, a_unk,
        // 0000 0011 0000
        a_alu::<C, EOR, LSL_IMM, true>, a_alu::<C, EOR, LSL_REG, true>, a_alu::<C, EOR, LSR_IMM, true>, a_alu::<C, EOR, LSR_REG, true>,
        a_alu::<C, EOR, ASR_IMM, true>, a_alu::<C, EOR, ASR_REG, true>, a_alu::<C, EOR, ROR_IMM, true>, a_alu::<C, EOR, ROR_REG, true>,
        a_alu::<C, EOR, LSL_IMM, true>, a_mla, a_alu::<C, EOR, ROR_IMM, true>, a_unk,
        a_alu::<C, EOR, ASR_IMM, true>, a_unk, a_alu::<C, EOR, ROR_IMM, true>, a_unk,
        // 0000 0100 0000
        a_alu::<C, SUB, LSL_IMM, false>, a_alu::<C, SUB, LSL_REG, false>, a_alu::<C, SUB, LSR_IMM, false>, a_alu::<C, SUB, LSR_REG, false>,
        a_alu::<C, SUB, ASR_IMM, false>, a_alu::<C, SUB, ASR_REG, false>, a_alu::<C, SUB, ROR_IMM, false>, a_alu::<C, SUB, ROR_REG, false>,
        a_alu::<C, SUB, LSL_IMM, false>, a_unk, a_alu::<C, SUB, LSR_IMM, false>, a_strh::<C, false, true>,
        a_alu::<C, SUB, ASR_IMM, false>, a_ldrd::<C, false, true>, a_alu::<C, SUB, ROR_IMM, false>, a_strd::<C, false, true>,
        // 0000 0101 0000
        a_alu::<C, SUB, LSL_IMM, true>, a_alu::<C, SUB, LSL_REG, true>, a_alu::<C, SUB, LSR_IMM, true>, a_alu::<C, SUB, LSR_REG, true>,
        a_alu::<C, SUB, ASR_IMM, true>, a_alu::<C, SUB, ASR_REG, true>, a_alu::<C, SUB, ROR_IMM, true>, a_alu::<C, SUB, ROR_REG, true>,
        a_alu::<C, SUB, LSL_IMM, true>, a_unk, a_alu::<C, SUB, LSR_IMM, true>, a_ldrh::<C, false, true>,
        a_alu::<C, SUB, ASR_IMM, true>, a_ldrsb::<C, false, true>, a_alu::<C, SUB, ROR_IMM, true>, a_ldrsh::<C, false, true>,
        // 0000 0110 0000
        a_alu::<C, RSB, LSL_IMM, false>, a_alu::<C, RSB, LSL_REG, false>, a_alu::<C, RSB, LSR_IMM, false>, a_alu::<C, RSB, LSR_REG, false>,
        a_alu::<C, RSB, ASR_IMM, false>, a_alu::<C, RSB, ASR_REG, false>, a_alu::<C, RSB, ROR_IMM, false>, a_alu::<C, RSB, ROR_REG, false>,
        a_alu::<C, RSB, LSL_IMM, false>, a_unk, a_alu::<C, RSB, LSR_IMM, false>, a_unk,
        a_alu::<C, RSB, ASR_IMM, false>, a_unk, a_alu::<C, RSB, ROR_IMM, false>, a_unk,
        // 0000 0111 0000
        a_alu::<C, RSB, LSL_IMM, true>, a_alu::<C, RSB, LSL_REG, true>, a_alu::<C, RSB, LSR_IMM, true>, a_alu::<C, RSB, LSR_REG, true>,
        a_alu::<C, RSB, ASR_IMM, true>, a_alu::<C, RSB, ASR_REG, true>, a_alu::<C, RSB, ROR_IMM, true>, a_alu::<C, RSB, ROR_REG, true>,
        a_alu::<C, RSB, LSL_IMM, true>, a_unk, a_alu::<C, RSB, LSR_IMM, true>, a_unk,
        a_alu::<C, RSB, ASR_IMM, true>, a_unk, a_alu::<C, RSB, ROR_IMM, true>, a_unk,
        // 0000 1000 0000
        a_alu::<C, ADD, LSL_IMM, false>, a_alu::<C, ADD, LSL_REG, false>, a_alu::<C, ADD, LSR_IMM, false>, a_alu::<C, ADD, LSR_REG, false>,
        a_alu::<C, ADD, ASR_IMM, false>, a_alu::<C, ADD, ASR_REG, false>, a_alu::<C, ADD, ROR_IMM, false>, a_alu::<C, ADD, ROR_REG, false>,
        a_alu::<C, ADD, LSL_IMM, false>, a_umull, a_alu::<C, ADD, LSR_IMM, false>, a_strh::<C, true, true>,
        a_alu::<C, ADD, ASR_IMM, false>, a_ldrd::<C, true, true>, a_alu::<C, ADD, ROR_IMM, false>, a_strd::<C, true, true>,
        // 0000 1001 0000
        a_alu::<C, ADD, LSL_IMM, true>, a_alu::<C, ADD, LSL_REG, true>, a_alu::<C, ADD, LSR_IMM, true>, a_alu::<C, ADD, LSR_REG, true>,
        a_alu::<C, ADD, ASR_IMM, true>, a_alu::<C, ADD, ASR_REG, true>, a_alu::<C, ADD, ROR_IMM, true>, a_alu::<C, ADD, ROR_REG, true>,
        a_alu::<C, ADD, LSL_IMM, true>, a_umull, a_alu::<C, ADD, LSR_IMM, true>, a_ldrh::<C, true, true>,
        a_alu::<C, ADD, ASR_IMM, true>, a_ldrsb::<C, true, true>, a_alu::<C, ADD, ROR_IMM, true>, a_ldrsh::<C, true, true>,
        // 0000 1010 0000
        a_alu::<C, ADC, LSL_IMM, false>, a_alu::<C, ADC, LSL_REG, false>, a_alu::<C, ADC, LSR_IMM, false>, a_alu::<C, ADC, LSR_REG, false>,
        a_alu::<C, ADC, ASR_IMM, false>, a_alu::<C, ADC, ASR_REG, false>, a_alu::<C, ADC, ROR_IMM, false>, a_alu::<C, ADC, ROR_REG, false>,
        a_alu::<C, ADC, LSL_IMM, false>, a_umlal, a_alu::<C, ADC, LSR_IMM, false>, a_unk,
        a_alu::<C, ADC, ASR_IMM, false>, a_unk, a_alu::<C, ADC, ROR_IMM, false>, a_unk,
        // 0000 1011 0000
        a_alu::<C, ADC, LSL_IMM, true>, a_alu::<C, ADC, LSL_REG, true>, a_alu::<C, ADC, LSR_IMM, true>, a_alu::<C, ADC, LSR_REG, true>,
        a_alu::<C, ADC, ASR_IMM, true>, a_alu::<C, ADC, ASR_REG, true>, a_alu::<C, ADC, ROR_IMM, true>, a_alu::<C, ADC, ROR_REG, true>,
        a_alu::<C, ADC, LSL_IMM, true>, a_umlal, a_alu::<C, ADC, LSR_IMM, true>, a_unk,
        a_alu::<C, ADC, ASR_IMM, true>, a_unk, a_alu::<C, ADC, ROR_IMM, true>, a_unk,
        // 0000 1100 0000
        a_alu::<C, SBC, LSL_IMM, false>, a_alu::<C, SBC, LSL_REG, false>, a_alu::<C, SBC, LSR_IMM, false>, a_alu::<C, SBC, LSR_REG, false>,
        a_alu::<C, SBC, ASR_IMM, false>, a_alu::<C, SBC, ASR_REG, false>, a_alu::<C, SBC, ROR_IMM, false>, a_alu::<C, SBC, ROR_REG, false>,
        a_alu::<C, SBC, LSL_IMM, false>, a_smull, a_alu::<C, SBC, LSR_IMM, false>, a_strh::<C, false, true>,
        a_alu::<C, SBC, ASR_IMM, false>, a_ldrd::<C, false, true>, a_alu::<C, SBC, ROR_IMM, false>, a_strd::<C, false, true>,
        // 0000 1101 0000
        a_alu::<C, SBC, LSL_IMM, true>, a_alu::<C, SBC, LSL_REG, true>, a_alu::<C, SBC, LSR_IMM, true>, a_alu::<C, SBC, LSR_REG, true>,
        a_alu::<C, SBC, ASR_IMM, true>, a_alu::<C, SBC, ASR_REG, true>, a_alu::<C, SBC, ROR_IMM, true>, a_alu::<C, SBC, ROR_REG, true>,
        a_alu::<C, SBC, LSL_IMM, true>, a_smull, a_alu::<C, SBC, LSR_IMM, true>, a_ldrh::<C, false, true>,
        a_alu::<C, SBC, ASR_IMM, true>, a_ldrsb::<C, false, true>, a_alu::<C, SBC, ROR_IMM, true>, a_ldrsh::<C, false, true>,
        // 0000 1110 0000
        a_alu::<C, RSC, LSL_IMM, false>, a_alu::<C, RSC, LSL_REG, false>, a_alu::<C, RSC, LSR_IMM, false>, a_alu::<C, RSC, LSR_REG, false>,
        a_alu::<C, RSC, ASR_IMM, false>, a_alu::<C, RSC, ASR_REG, false>, a_alu::<C, RSC, ROR_IMM, false>, a_alu::<C, RSC, ROR_REG, false>,
        a_alu::<C, RSC, LSL_IMM, false>, a_smlal, a_alu::<C, RSC, LSR_IMM, false>, a_unk,
        a_alu::<C, RSC, ASR_IMM, false>, a_unk, a_alu::<C, RSC, ROR_IMM, false>, a_unk,
        // 0000 1111 0000
        a_alu::<C, RSC, LSL_IMM, true>, a_alu::<C, RSC, LSL_REG, true>, a_alu::<C, RSC, LSR_IMM, true>, a_alu::<C, RSC, LSR_REG, true>,
        a_alu::<C, RSC, ASR_IMM, true>, a_alu::<C, RSC, ASR_REG, true>, a_alu::<C, RSC, ROR_IMM, true>, a_alu::<C, RSC, ROR_REG, true>,
        a_alu::<C, RSC, LSL_IMM, true>, a_smlal, a_alu::<C, RSC, LSR_IMM, true>, a_unk,
        a_alu::<C, RSC, ASR_IMM, true>, a_unk, a_alu::<C, RSC, ROR_IMM, true>, a_unk,
        // 0001 0000 0000
        a_mrs, a_unk, a_unk, a_unk,
        a_unk, a_qadd::<C, false, false>, a_unk, a_unk,
        a_smla_xy, a_swp, a_smla_xy, a_strh::<C, true, false>,
        a_smla_xy, a_ldrd::<C, true, false>, a_smla_xy, a_strd::<C, true, false>,
        // 0001 0001 0000
        a_alu::<C, TST, LSL_IMM, true>, a_alu::<C, TST, LSL_REG, true>, a_alu::<C, TST, LSR_IMM, true>, a_alu::<C, TST, LSR_REG, true>,
        a_alu::<C, TST, ASR_IMM, true>, a_alu::<C, TST, ASR_REG, true>, a_alu::<C, TST, ROR_IMM, true>, a_alu::<C, TST, ROR_REG, true>,
        a_alu::<C, TST, LSL_IMM, true>, a_unk, a_alu::<C, TST, LSR_IMM, true>, a_ldrh::<C, true, false>,
        a_alu::<C, TST, ASR_IMM, true>, a_ldrsb::<C, true, false>, a_alu::<C, TST, ROR_IMM, true>, a_ldrsh::<C, true, false>,
        // 0001 0010 0000
        a_msr_reg, a_bx, a_unk, a_blx_reg,
        a_unk, a_qadd::<C, true, false>, a_unk, a_unk,
        a_smlaw_y, a_unk, a_smulw_y, a_strh::<C, true, false>,
        a_smlaw_y, a_ldrd::<C, true, false>, a_smulw_y, a_strd::<C, true, false>,
        // 0001 0011 0000
        a_alu::<C, TEQ, LSL_IMM, true>, a_alu::<C, TEQ, LSL_REG, true>, a_alu::<C, TEQ, LSR_IMM, true>, a_alu::<C, TEQ, LSR_REG, true>,
        a_alu::<C, TEQ, ASR_IMM, true>, a_alu::<C, TEQ, ASR_REG, true>, a_alu::<C, TEQ, ROR_IMM, true>, a_alu::<C, TEQ, ROR_REG, true>,
        a_alu::<C, TEQ, LSL_IMM, true>, a_unk, a_alu::<C, TEQ, LSR_IMM, true>, a_ldrh::<C, true, false>,
        a_alu::<C, TEQ, ASR_IMM, true>, a_ldrsb::<C, true, false>, a_alu::<C, TEQ, ROR_IMM, true>, a_ldrsh::<C, true, false>,
        // 0001 0100 0000
        a_mrs, a_unk, a_unk, a_unk,
        a_unk, a_qadd::<C, false, true>, a_unk, a_unk,
        a_smlal_xy, a_swpb, a_smlal_xy, a_strh::<C, false, false>,
        a_smlal_xy, a_ldrd::<C, false, false>, a_smlal_xy, a_strd::<C, false, false>,
        // 0001 0101 0000
        a_alu::<C, CMP, LSL_IMM, true>, a_alu::<C, CMP, LSL_REG, true>, a_alu::<C, CMP, LSR_IMM, true>, a_alu::<C, CMP, LSR_REG, true>,
        a_alu::<C, CMP, ASR_IMM, true>, a_alu::<C, CMP, ASR_REG, true>, a_alu::<C, CMP, ROR_IMM, true>, a_alu::<C, CMP, ROR_REG, true>,
        a_alu::<C, CMP, LSL_IMM, true>, a_unk, a_alu::<C, CMP, LSR_IMM, true>, a_ldrh::<C, false, false>,
        a_alu::<C, CMP, ASR_IMM, true>, a_ldrsb::<C, false, false>, a_alu::<C, CMP, ROR_IMM, true>, a_ldrsh::<C, false, false>,
        // 0001 0110 0000
        a_msr_reg, a_clz, a_unk, a_unk,
        a_unk, a_qadd::<C, true, true>, a_unk, a_unk,
        a_smul_xy, a_unk, a_smul_xy, a_strh::<C, false, false>,
        a_smul_xy, a_ldrd::<C, false, false>, a_smul_xy, a_strd::<C, false, false>,
        // 0001 0111 0000
        a_alu::<C, CMN, LSL_IMM, true>, a_alu::<C, CMN, LSL_REG, true>, a_alu::<C, CMN, LSR_IMM, true>, a_alu::<C, CMN, LSR_REG, true>,
        a_alu::<C, CMN, ASR_IMM, true>, a_alu::<C, CMN, ASR_REG, true>, a_alu::<C, CMN, ROR_IMM, true>, a_alu::<C, CMN, ROR_REG, true>,
        a_alu::<C, CMN, LSL_IMM, true>, a_unk, a_alu::<C, CMN, LSR_IMM, true>, a_ldrh::<C, false, false>,
        a_alu::<C, CMN, ASR_IMM, true>, a_ldrsb::<C, false, false>, a_alu::<C, CMN, ROR_IMM, true>, a_ldrsh::<C, false, false>,
        // 0001 1000 0000
        a_alu::<C, ORR, LSL_IMM, false>, a_alu::<C, ORR, LSL_REG, false>, a_alu::<C, ORR, LSR_IMM, false>, a_alu::<C, ORR, LSR_REG, false>,
        a_alu::<C, ORR, ASR_IMM, false>, a_alu::<C, ORR, ASR_REG, false>, a_alu::<C, ORR, ROR_IMM, false>, a_alu::<C, ORR, ROR_REG, false>,
        a_alu::<C, ORR, LSL_IMM, false>, a_unk, a_alu::<C, ORR, LSR_IMM, false>, a_strh::<C, true, false>,
        a_alu::<C, ORR, ASR_IMM, false>, a_ldrd::<C, true, false>, a_alu::<C, ORR, ROR_IMM, false>, a_strd::<C, true, false>,
        // 0001 1001 0000
        a_alu::<C, ORR, LSL_IMM, true>, a_alu::<C, ORR, LSL_REG, true>, a_alu::<C, ORR, LSR_IMM, true>, a_alu::<C, ORR, LSR_REG, true>,
        a_alu::<C, ORR, ASR_IMM, true>, a_alu::<C, ORR, ASR_REG, true>, a_alu::<C, ORR, ROR_IMM, true>, a_alu::<C, ORR, ROR_REG, true>,
        a_alu::<C, ORR, LSL_IMM, true>, a_unk, a_alu::<C, ORR, LSR_IMM, true>, a_ldrh::<C, true, false>,
        a_alu::<C, ORR, ASR_IMM, true>, a_ldrsb::<C, true, false>, a_alu::<C, ORR, ROR_IMM, true>, a_ldrsh::<C, true, false>,
        // 0001 1010 0000
        a_mov_reg_lsl_imm_dbg, a_alu::<C, MOV, LSL_REG, false>, a_alu::<C, MOV, LSR_IMM, false>, a_alu::<C, MOV, LSR_REG, false>,
        a_alu::<C, MOV, ASR_IMM, false>, a_alu::<C, MOV, ASR_REG, false>, a_alu::<C, MOV, ROR_IMM, false>, a_alu::<C, MOV, ROR_REG, false>,
        a_alu::<C, MOV, LSL_IMM, false>, a_unk, a_alu::<C, MOV, LSR_IMM, false>, a_strh::<C, true, false>,
        a_alu::<C, MOV, ASR_IMM, false>, a_ldrd::<C, true, false>, a_alu::<C, MOV, ROR_IMM, false>, a_strd::<C, true, false>,
        // 0001 1011 0000
        a_alu::<C, MOV, LSL_IMM, true>, a_alu::<C, MOV, LSL_REG, true>, a_alu::<C, MOV, LSR_IMM, true>, a_alu::<C, MOV, LSR_REG, true>,
        a_alu::<C, MOV, ASR_IMM, true>, a_alu::<C, MOV, ASR_REG, true>, a_alu::<C, MOV, ROR_IMM, true>, a_alu::<C, MOV, ROR_REG, true>,
        a_alu::<C, MOV, LSL_IMM, true>, a_unk, a_alu::<C, MOV, LSR_IMM, true>, a_ldrh::<C, true, false>,
        a_alu::<C, MOV, ASR_IMM, true>, a_ldrsb::<C, true, false>, a_alu::<C, MOV, ROR_IMM, true>, a_ldrsh::<C, true, false>,
        // 0001 1100 0000
        a_alu::<C, BIC, LSL_IMM, false>, a_alu::<C, BIC, LSL_REG, false>, a_alu::<C, BIC, LSR_IMM, false>, a_alu::<C, BIC, LSR_REG, false>,
        a_alu::<C, BIC, ASR_IMM, false>, a_alu::<C, BIC, ASR_REG, false>, a_alu::<C, BIC, ROR_IMM, false>, a_alu::<C, BIC, ROR_REG, false>,
        a_alu::<C, BIC, LSL_IMM, false>, a_unk, a_alu::<C, BIC, LSR_IMM, false>, a_strh::<C, false, false>,
        a_alu::<C, BIC, ASR_IMM, false>, a_ldrd::<C, false, false>, a_alu::<C, BIC, ROR_IMM, false>, a_strd::<C, false, false>,
        // 0001 1101 0000
        a_alu::<C, BIC, LSL_IMM, true>, a_alu::<C, BIC, LSL_REG, true>, a_alu::<C, BIC, LSR_IMM, true>, a_alu::<C, BIC, LSR_REG, true>,
        a_alu::<C, BIC, ASR_IMM, true>, a_alu::<C, BIC, ASR_REG, true>, a_alu::<C, BIC, ROR_IMM, true>, a_alu::<C, BIC, ROR_REG, true>,
        a_alu::<C, BIC, LSL_IMM, true>, a_unk, a_alu::<C, BIC, LSR_IMM, true>, a_ldrh::<C, false, false>,
        a_alu::<C, BIC, ASR_IMM, true>, a_ldrsb::<C, false, false>, a_alu::<C, BIC, ROR_IMM, true>, a_ldrsh::<C, false, false>,
        // 0001 1110 0000
        a_alu::<C, MVN, LSL_IMM, false>, a_alu::<C, MVN, LSL_REG, false>, a_alu::<C, MVN, LSR_IMM, false>, a_alu::<C, MVN, LSR_REG, false>,
        a_alu::<C, MVN, ASR_IMM, false>, a_alu::<C, MVN, ASR_REG, false>, a_alu::<C, MVN, ROR_IMM, false>, a_alu::<C, MVN, ROR_REG, false>,
        a_alu::<C, MVN, LSL_IMM, false>, a_unk, a_alu::<C, MVN, LSR_IMM, false>, a_strh::<C, false, false>,
        a_alu::<C, MVN, ASR_IMM, false>, a_ldrd::<C, false, false>, a_alu::<C, MVN, ROR_IMM, false>, a_strd::<C, false, false>,
        // 0001 1111 0000
        a_alu::<C, MVN, LSL_IMM, true>, a_alu::<C, MVN, LSL_REG, true>, a_alu::<C, MVN, LSR_IMM, true>, a_alu::<C, MVN, LSR_REG, true>,
        a_alu::<C, MVN, ASR_IMM, true>, a_alu::<C, MVN, ASR_REG, true>, a_alu::<C, MVN, ROR_IMM, true>, a_alu::<C, MVN, ROR_REG, true>,
        a_alu::<C, MVN, LSL_IMM, true>, a_unk, a_alu::<C, MVN, LSR_IMM, true>, a_ldrh::<C, false, false>,
        a_alu::<C, MVN, ASR_IMM, true>, a_ldrsb::<C, false, false>, a_alu::<C, MVN, ROR_IMM, true>, a_ldrsh::<C, false, false>,
        // 0010 0000 0000
        a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>,
        a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>,
        a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>,
        a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>, a_alu::<C, AND, IMM, false>,
        // 0010 0001 0000
        a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>,
        a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>,
        a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>,
        a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>, a_alu::<C, AND, IMM, true>,
        // 0010 0010 0000
        a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>,
        a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>,
        a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>,
        a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>, a_alu::<C, EOR, IMM, false>,
        // 0010 0011 0000
        a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>,
        a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>,
        a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>,
        a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>, a_alu::<C, EOR, IMM, true>,
        // 0010 0100 0000
        a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>,
        a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>,
        a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>,
        a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>, a_alu::<C, SUB, IMM, false>,
        // 0010 0101 0000
        a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>,
        a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>,
        a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>,
        a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>, a_alu::<C, SUB, IMM, true>,
        // 0010 0110 0000
        a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>,
        a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>,
        a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>,
        a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>, a_alu::<C, RSB, IMM, false>,
        // 0010 0111 0000
        a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>,
        a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>,
        a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>,
        a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>, a_alu::<C, RSB, IMM, true>,
        // 0010 1000 0000
        a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>,
        a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>,
        a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>,
        a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>, a_alu::<C, ADD, IMM, false>,
        // 0010 1001 0000
        a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>,
        a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>,
        a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>,
        a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>, a_alu::<C, ADD, IMM, true>,
        // 0010 1010 0000
        a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>,
        a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>,
        a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>,
        a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>, a_alu::<C, ADC, IMM, false>,
        // 0010 1011 0000
        a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>,
        a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>,
        a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>,
        a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>, a_alu::<C, ADC, IMM, true>,
        // 0010 1100 0000
        a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>,
        a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>,
        a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>,
        a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>, a_alu::<C, SBC, IMM, false>,
        // 0010 1101 0000
        a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>,
        a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>,
        a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>,
        a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>, a_alu::<C, SBC, IMM, true>,
        // 0010 1110 0000
        a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>,
        a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>,
        a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>,
        a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>, a_alu::<C, RSC, IMM, false>,
        // 0010 1111 0000
        a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>,
        a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>,
        a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>,
        a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>, a_alu::<C, RSC, IMM, true>,
        // 0011 0000 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 0011 0001 0000
        a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>,
        a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>,
        a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>,
        a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>, a_alu::<C, TST, IMM, true>,
        // 0011 0010 0000
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        // 0011 0011 0000
        a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>,
        a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>,
        a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>,
        a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>, a_alu::<C, TEQ, IMM, true>,
        // 0011 0100 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 0011 0101 0000
        a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>,
        a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>,
        a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>,
        a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>, a_alu::<C, CMP, IMM, true>,
        // 0011 0110 0000
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        a_msr_imm, a_msr_imm, a_msr_imm, a_msr_imm,
        // 0011 0111 0000
        a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>,
        a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>,
        a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>,
        a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>, a_alu::<C, CMN, IMM, true>,
        // 0011 1000 0000
        a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>,
        a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>,
        a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>,
        a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>, a_alu::<C, ORR, IMM, false>,
        // 0011 1001 0000
        a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>,
        a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>,
        a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>,
        a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>, a_alu::<C, ORR, IMM, true>,
        // 0011 1010 0000
        a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>,
        a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>,
        a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>,
        a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>, a_alu::<C, MOV, IMM, false>,
        // 0011 1011 0000
        a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>,
        a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>,
        a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>,
        a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>, a_alu::<C, MOV, IMM, true>,
        // 0011 1100 0000
        a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>,
        a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>,
        a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>,
        a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>, a_alu::<C, BIC, IMM, false>,
        // 0011 1101 0000
        a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>,
        a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>,
        a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>,
        a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>, a_alu::<C, BIC, IMM, true>,
        // 0011 1110 0000
        a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>,
        a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>,
        a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>,
        a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>, a_alu::<C, MVN, IMM, false>,
        // 0011 1111 0000
        a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>,
        a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>,
        a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>,
        a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>, a_alu::<C, MVN, IMM, true>,
        // 0100 0000 0000
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        // 0100 0001 0000
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        // 0100 0010 0000
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        // 0100 0011 0000
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        // 0100 0100 0000
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        // 0100 0101 0000
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        // 0100 0110 0000
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        // 0100 0111 0000
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        // 0100 1000 0000
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        // 0100 1001 0000
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        // 0100 1010 0000
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>, a_str::<C, IMM, true>,
        // 0100 1011 0000
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>, a_ldr::<C, IMM, true>,
        // 0100 1100 0000
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        // 0100 1101 0000
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        // 0100 1110 0000
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>, a_strb::<C, IMM, true>,
        // 0100 1111 0000
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>, a_ldrb::<C, IMM, true>,
        // 0101 0000 0000
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        // 0101 0001 0000
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        // 0101 0010 0000
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        // 0101 0011 0000
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        // 0101 0100 0000
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        // 0101 0101 0000
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        // 0101 0110 0000
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        // 0101 0111 0000
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        // 0101 1000 0000
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        // 0101 1001 0000
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        // 0101 1010 0000
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>, a_str::<C, IMM, false>,
        // 0101 1011 0000
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>, a_ldr::<C, IMM, false>,
        // 0101 1100 0000
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        // 0101 1101 0000
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        // 0101 1110 0000
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>, a_strb::<C, IMM, false>,
        // 0101 1111 0000
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>, a_ldrb::<C, IMM, false>,
        // 0110 0000 0000
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        // 0110 0001 0000
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        // 0110 0010 0000
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        // 0110 0011 0000
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        // 0110 0100 0000
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        // 0110 0101 0000
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        // 0110 0110 0000
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        // 0110 0111 0000
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        // 0110 1000 0000
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        // 0110 1001 0000
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        // 0110 1010 0000
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        a_str::<C, LSL_IMM, true>, a_unk, a_str::<C, LSR_IMM, true>, a_unk,
        a_str::<C, ASR_IMM, true>, a_unk, a_str::<C, ROR_IMM, true>, a_unk,
        // 0110 1011 0000
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        a_ldr::<C, LSL_IMM, true>, a_unk, a_ldr::<C, LSR_IMM, true>, a_unk,
        a_ldr::<C, ASR_IMM, true>, a_unk, a_ldr::<C, ROR_IMM, true>, a_unk,
        // 0110 1100 0000
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        // 0110 1101 0000
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        // 0110 1110 0000
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        a_strb::<C, LSL_IMM, true>, a_unk, a_strb::<C, LSR_IMM, true>, a_unk,
        a_strb::<C, ASR_IMM, true>, a_unk, a_strb::<C, ROR_IMM, true>, a_unk,
        // 0110 1111 0000
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        a_ldrb::<C, LSL_IMM, true>, a_unk, a_ldrb::<C, LSR_IMM, true>, a_unk,
        a_ldrb::<C, ASR_IMM, true>, a_unk, a_ldrb::<C, ROR_IMM, true>, a_unk,
        // 0111 0000 0000
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        // 0111 0001 0000
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        // 0111 0010 0000
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        // 0111 0011 0000
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        // 0111 0100 0000
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        // 0111 0101 0000
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        // 0111 0110 0000
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        // 0111 0111 0000
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        // 0111 1000 0000
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        // 0111 1001 0000
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        // 0111 1010 0000
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        a_str::<C, LSL_IMM, false>, a_unk, a_str::<C, LSR_IMM, false>, a_unk,
        a_str::<C, ASR_IMM, false>, a_unk, a_str::<C, ROR_IMM, false>, a_unk,
        // 0111 1011 0000
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        a_ldr::<C, LSL_IMM, false>, a_unk, a_ldr::<C, LSR_IMM, false>, a_unk,
        a_ldr::<C, ASR_IMM, false>, a_unk, a_ldr::<C, ROR_IMM, false>, a_unk,
        // 0111 1100 0000
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        // 0111 1101 0000
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        // 0111 1110 0000
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        a_strb::<C, LSL_IMM, false>, a_unk, a_strb::<C, LSR_IMM, false>, a_unk,
        a_strb::<C, ASR_IMM, false>, a_unk, a_strb::<C, ROR_IMM, false>, a_unk,
        // 0111 1111 0000
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        a_ldrb::<C, LSL_IMM, false>, a_unk, a_ldrb::<C, LSR_IMM, false>, a_unk,
        a_ldrb::<C, ASR_IMM, false>, a_unk, a_ldrb::<C, ROR_IMM, false>, a_unk,
        // 1000 0000 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 0001 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 0010 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 0011 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 0100 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 0101 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 0110 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 0111 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 1000 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 1001 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 1010 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 1011 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 1100 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 1101 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1000 1110 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1000 1111 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 0000 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 0001 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 0010 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 0011 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 0100 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 0101 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 0110 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 0111 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 1000 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 1001 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 1010 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 1011 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 1100 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 1101 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1001 1110 0000
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        a_stm, a_stm, a_stm, a_stm,
        // 1001 1111 0000
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        a_ldm, a_ldm, a_ldm, a_ldm,
        // 1010 0000 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0001 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0010 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0011 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0100 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0101 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0110 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 0111 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1000 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1001 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1010 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1011 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1100 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1101 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1110 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1010 1111 0000
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        a_b, a_b, a_b, a_b,
        // 1011 0000 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0001 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0010 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0011 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0100 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0101 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0110 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 0111 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1000 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1001 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1010 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1011 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1100 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1101 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1110 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1011 1111 0000
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        a_bl, a_bl, a_bl, a_bl,
        // 1100 0000 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0001 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0010 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0011 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0100 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0101 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0110 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 0111 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1000 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1001 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1010 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1011 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1100 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1101 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1110 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1100 1111 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0000 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0001 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0010 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0011 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0100 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0101 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0110 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 0111 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1000 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1001 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1010 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1011 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1100 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1101 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1110 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1101 1111 0000
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        a_unk, a_unk, a_unk, a_unk,
        // 1110 0000 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 0001 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 0010 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 0011 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 0100 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 0101 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 0110 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 0111 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 1000 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 1001 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 1010 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 1011 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 1100 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 1101 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1110 1110 0000
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        a_unk, a_mcr, a_unk, a_mcr,
        // 1110 1111 0000
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        a_unk, a_mrc, a_unk, a_mrc,
        // 1111 0000 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0001 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0010 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0011 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0100 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0101 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0110 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 0111 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1000 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1001 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1010 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1011 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1100 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1101 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1110 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        // 1111 1111 0000
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
        a_svc, a_svc, a_svc, a_svc,
    ];
    pub const THUMB: &'static [fn(&mut C); 1024] = &[
        // 0000 0000 00
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        // 0000 0100 00
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>, t_shift_imm::<C, LSL_IMM>,
        // 0000 1000 00
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        // 0000 1100 00
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>, t_shift_imm::<C, LSR_IMM>,
        // 0001 0000 00
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        // 0001 0100 00
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>, t_shift_imm::<C, ASR_IMM>,
        // 0001 1000 00
        t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>,
        t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>, t_add_sub_3::<C, false, true>,
        t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>,
        t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>, t_add_sub_3::<C, true, true>,
        // 0001 1100 00
        t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>,
        t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>, t_add_sub_3::<C, false, false>,
        t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>,
        t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>, t_add_sub_3::<C, true, false>,
        // 0010 0000 00
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        // 0010 0100 00
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>, t_imm8::<C, MOV>,
        // 0010 1000 00
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        // 0010 1100 00
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>, t_imm8::<C, CMP>,
        // 0011 0000 00
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        // 0011 0100 00
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>, t_imm8::<C, ADD>,
        // 0011 1000 00
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        // 0011 1100 00
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>, t_imm8::<C, SUB>,
        // 0100 0000 00
        t_alu::<C, AND>, t_alu::<C, EOR>, t_shift_reg::<C, LSL_REG>, t_shift_reg::<C, LSR_REG>,
        t_shift_reg::<C, ASR_REG>, t_alu::<C, ADC>, t_alu::<C, SBC>, t_shift_reg::<C, ROR_REG>,
        t_alu::<C, TST>, t_alu::<C, RSB>, t_alu::<C, CMP>, t_alu::<C, CMN>,
        t_alu::<C, ORR>, t_mul_reg, t_alu::<C, BIC>, t_alu::<C, MVN>,
        // 0100 0100 00
        t_add_hireg, t_add_hireg, t_add_hireg, t_add_hireg,
        t_cmp_hireg, t_cmp_hireg, t_cmp_hireg, t_cmp_hireg,
        t_mov_hireg, t_mov_hireg, t_mov_hireg, t_mov_hireg,
        t_bx, t_bx, t_blx_reg, t_blx_reg,
        // 0100 1000 00
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        // 0100 1100 00
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>, t_load::<C, WORD, PC_IMM>,
        // 0101 0000 00
        t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>,
        t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>, t_store::<C, WORD, REG_REG>,
        t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>,
        t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>, t_store::<C, HALF, REG_REG>,
        // 0101 0100 00
        t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>,
        t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>, t_store::<C, BYTE, REG_REG>,
        t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>,
        t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>, t_load::<C, SIGNED_BYTE, REG_REG>,
        // 0101 1000 00
        t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>,
        t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>, t_load::<C, WORD, REG_REG>,
        t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>,
        t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>, t_load::<C, HALF, REG_REG>,
        // 0101 1100 00
        t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>,
        t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>, t_load::<C, BYTE, REG_REG>,
        t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>,
        t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>, t_load::<C, SIGNED_HALF, REG_REG>,
        // 0110 0000 00
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        // 0110 0100 00
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>, t_store::<C, WORD, REG_IMM>,
        // 0110 1000 00
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        // 0110 1100 00
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>, t_load::<C, WORD, REG_IMM>,
        // 0111 0000 00
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        // 0111 0100 00
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>, t_store::<C, BYTE, REG_IMM>,
        // 0111 1000 00
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        // 0111 1100 00
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>, t_load::<C, BYTE, REG_IMM>,
        // 1000 0000 00
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        // 1000 0100 00
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>, t_store::<C, HALF, REG_IMM>,
        // 1000 1000 00
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        // 1000 1100 00
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>, t_load::<C, HALF, REG_IMM>,
        // 1001 0000 00
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        // 1001 0100 00
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>, t_store::<C, WORD, SP_IMM>,
        // 1001 1000 00
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        // 1001 1100 00
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>, t_load::<C, WORD, SP_IMM>,
        // 1010 0000 00
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        // 1010 0100 00
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>, t_add_rel::<C, false>,
        // 1010 1000 00
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        // 1010 1100 00
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>, t_add_rel::<C, true>,
        // 1011 0000 00
        t_add_sp, t_add_sp, t_add_sp, t_add_sp,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        // 1011 0100 00
        t_push, t_push, t_push, t_push,
        t_push, t_push, t_push, t_push,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        // 1011 1000 00
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        // 1011 1100 00
        t_pop, t_pop, t_pop, t_pop,
        t_pop, t_pop, t_pop, t_pop,
        t_unk, t_unk, t_unk, t_unk,
        t_unk, t_unk, t_unk, t_unk,
        // 1100 0000 00
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        // 1100 0100 00
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        t_stmia, t_stmia, t_stmia, t_stmia,
        // 1100 1000 00
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        // 1100 1100 00
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        t_ldmia, t_ldmia, t_ldmia, t_ldmia,
        // 1101 0000 00
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        // 1101 0100 00
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        // 1101 1000 00
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        // 1101 1100 00
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_bcond, t_bcond, t_bcond, t_bcond,
        t_unk, t_unk, t_unk, t_unk,
        t_svc, t_svc, t_svc, t_svc,
        // 1110 0000 00
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        // 1110 0100 00
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        t_b, t_b, t_b, t_b,
        // 1110 1000 00
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        // 1110 1100 00
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        // 1111 0000 00
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        // 1111 0100 00
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        t_bl_long_1, t_bl_long_1, t_bl_long_1, t_bl_long_1,
        // 1111 1000 00
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        // 1111 1100 00
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
        t_bl_long_2, t_bl_long_2, t_bl_long_2, t_bl_long_2,
    ];
}
