//! The part of Dolphin's `x64Emitter` that melonDS's JIT uses, over iced-x86.
//!
//! melonDS writes machine code straight into executable memory, switching
//! between a near area for the hot path and a far area for the slow paths, and
//! patches each forward branch once its target is known. Here the
//! instructions of one block are collected first, near and far in two lists,
//! and encoded together by iced's `BlockEncoder` when the block is done: a
//! branch is to a label, and the far code is laid out after the near code of
//! the same block instead of in an area of its own. The instructions are the
//! ones melonDS emits, operand for operand.
//!
//! Dolphin picks the encoding, iced picks it here, so the bytes can differ; the
//! semantics may not. Two of Dolphin's rules are semantics and are kept:
//! [`OpArg::Imm8`] on a 16/32/64-bit operation is a sign-extended byte (the
//! `0x83` form), and an `Imm32` on a 64-bit operation is sign-extended.

use iced_x86::{
    BlockEncoder, BlockEncoderOptions, Code, IcedError, Instruction, InstructionBlock,
    MemoryOperand, Register,
};

/// An x86-64 general purpose register, numbered as the hardware numbers it.
pub type X64Reg = u8;

pub const RAX: X64Reg = 0;
pub const RCX: X64Reg = 1;
pub const RDX: X64Reg = 2;
pub const RBX: X64Reg = 3;
pub const RSP: X64Reg = 4;
pub const RBP: X64Reg = 5;
pub const RSI: X64Reg = 6;
pub const RDI: X64Reg = 7;
pub const R8: X64Reg = 8;
pub const R9: X64Reg = 9;
pub const R10: X64Reg = 10;
pub const R11: X64Reg = 11;
pub const R12: X64Reg = 12;
pub const R13: X64Reg = 13;
pub const R14: X64Reg = 14;
pub const R15: X64Reg = 15;

/// Dolphin names the 32-bit views separately; they are the same numbers.
pub const EAX: X64Reg = RAX;
pub const ECX: X64Reg = RCX;
pub const EDX: X64Reg = RDX;

#[cfg(windows)]
pub const ABI_PARAM1: X64Reg = RCX;
#[cfg(windows)]
pub const ABI_PARAM2: X64Reg = RDX;
#[cfg(windows)]
pub const ABI_PARAM3: X64Reg = R8;
#[cfg(windows)]
pub const ABI_PARAM4: X64Reg = R9;

#[cfg(not(windows))]
pub const ABI_PARAM1: X64Reg = RDI;
#[cfg(not(windows))]
pub const ABI_PARAM2: X64Reg = RSI;
#[cfg(not(windows))]
pub const ABI_PARAM3: X64Reg = RDX;
#[cfg(not(windows))]
pub const ABI_PARAM4: X64Reg = RCX;

pub const SCALE_1: u8 = 1;
pub const SCALE_2: u8 = 2;
pub const SCALE_4: u8 = 4;

/// An operand: a register, an immediate or a memory reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpArg {
    Reg(X64Reg),
    /// A byte; on a wider operation, sign-extended.
    Imm8(u8),
    Imm16(u16),
    Imm32(u32),
    Imm64(u64),
    Mem {
        base: Option<X64Reg>,
        index: Option<X64Reg>,
        scale: u8,
        disp: i32,
    },
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn R(reg: X64Reg) -> OpArg {
    OpArg::Reg(reg)
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn Imm8(imm: u8) -> OpArg {
    OpArg::Imm8(imm)
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn Imm32(imm: u32) -> OpArg {
    OpArg::Imm32(imm)
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn Imm64(imm: u64) -> OpArg {
    OpArg::Imm64(imm)
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn MDisp(base: X64Reg, disp: i32) -> OpArg {
    OpArg::Mem { base: Some(base), index: None, scale: SCALE_1, disp }
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn MComplex(base: X64Reg, index: X64Reg, scale: u8, disp: i32) -> OpArg {
    OpArg::Mem { base: Some(base), index: Some(index), scale, disp }
}

#[allow(non_snake_case)]
#[inline]
#[must_use]
pub const fn MRegSum(base: X64Reg, offset: X64Reg) -> OpArg {
    MComplex(base, offset, SCALE_1, 0)
}

impl OpArg {
    #[must_use]
    pub const fn is_imm(&self) -> bool {
        matches!(self, Self::Imm8(_) | Self::Imm16(_) | Self::Imm32(_) | Self::Imm64(_))
    }

    #[must_use]
    pub const fn is_zero(&self) -> bool {
        matches!(self, Self::Imm8(0) | Self::Imm16(0) | Self::Imm32(0) | Self::Imm64(0))
    }

    #[must_use]
    pub const fn is_simple_reg(&self) -> bool {
        matches!(self, Self::Reg(_))
    }

    /// The register of an [`OpArg::Reg`].
    ///
    /// # Panics
    /// On any other operand: melonDS asserts the same.
    #[must_use]
    pub fn get_simple_reg(&self) -> X64Reg {
        match self {
            Self::Reg(reg) => *reg,
            other => panic!("JIT bug: {other:?} is not a register"),
        }
    }

    /// The value of an [`OpArg::Imm32`].
    ///
    /// # Panics
    /// On any other operand: melonDS asserts the same.
    #[must_use]
    pub fn imm32(&self) -> u32 {
        match self {
            Self::Imm32(imm) => *imm,
            other => panic!("JIT bug: {other:?} is not a 32-bit immediate"),
        }
    }
}

/// x86 condition codes, numbered as the hardware numbers them.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CCFlags {
    O = 0,
    NO = 1,
    B = 2,
    NB = 3,
    Z = 4,
    NZ = 5,
    BE = 6,
    NBE = 7,
    S = 8,
    NS = 9,
    P = 10,
    NP = 11,
    L = 12,
    NL = 13,
    LE = 14,
    NLE = 15,
}

pub const CC_O: CCFlags = CCFlags::O;
pub const CC_NO: CCFlags = CCFlags::NO;
pub const CC_C: CCFlags = CCFlags::B;
pub const CC_NC: CCFlags = CCFlags::NB;
pub const CC_E: CCFlags = CCFlags::Z;
pub const CC_Z: CCFlags = CCFlags::Z;
pub const CC_NZ: CCFlags = CCFlags::NZ;
pub const CC_S: CCFlags = CCFlags::S;
pub const CC_L: CCFlags = CCFlags::L;

/// The two-operand ALU instructions, for code that picks one at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Or,
    Adc,
    Sbb,
    And,
    Sub,
    Xor,
    Cmp,
}

/// The shift and rotate instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftOp {
    Rol,
    Ror,
    Rcl,
    Rcr,
    Shl,
    Shr,
    Sar,
}

/// A forward branch, waiting for [`Emitter::set_jump_target`].
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixupBranch(u64);

/// A place in the code, `GetWritableCodePtr()` at the time: its offset into
/// the encoded piece is known once it is [`Emitter::finish`]ed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mark(u64);

const GPR8: [Register; 16] = [
    Register::AL,
    Register::CL,
    Register::DL,
    Register::BL,
    Register::SPL,
    Register::BPL,
    Register::SIL,
    Register::DIL,
    Register::R8L,
    Register::R9L,
    Register::R10L,
    Register::R11L,
    Register::R12L,
    Register::R13L,
    Register::R14L,
    Register::R15L,
];
const GPR16: [Register; 16] = [
    Register::AX,
    Register::CX,
    Register::DX,
    Register::BX,
    Register::SP,
    Register::BP,
    Register::SI,
    Register::DI,
    Register::R8W,
    Register::R9W,
    Register::R10W,
    Register::R11W,
    Register::R12W,
    Register::R13W,
    Register::R14W,
    Register::R15W,
];
const GPR32: [Register; 16] = [
    Register::EAX,
    Register::ECX,
    Register::EDX,
    Register::EBX,
    Register::ESP,
    Register::EBP,
    Register::ESI,
    Register::EDI,
    Register::R8D,
    Register::R9D,
    Register::R10D,
    Register::R11D,
    Register::R12D,
    Register::R13D,
    Register::R14D,
    Register::R15D,
];
const GPR64: [Register; 16] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::RBX,
    Register::RSP,
    Register::RBP,
    Register::RSI,
    Register::RDI,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

fn gpr(bits: u32, reg: X64Reg) -> Register {
    let table = match bits {
        8 => &GPR8,
        16 => &GPR16,
        32 => &GPR32,
        64 => &GPR64,
        _ => panic!("JIT bug: no {bits}-bit registers"),
    };
    table[usize::from(reg & 0xF)]
}

/// The size-indexed codes of one instruction form: 8, 16, 32 and 64 bits.
type Sized4 = [Code; 4];

const fn size_index(bits: u32) -> usize {
    match bits {
        8 => 0,
        16 => 1,
        32 => 2,
        64 => 3,
        _ => panic!("JIT bug: unsupported operand size"),
    }
}

/// The encodings of one two-operand ALU instruction.
struct AluCodes {
    rm_r: Sized4,
    r_rm: Sized4,
    /// `rm, imm` of the operand's own size (imm32 for 64 bits, sign-extended).
    rm_imm: Sized4,
    /// `rm, imm8` sign-extended; the 8-bit slot is the plain `rm8, imm8`.
    rm_imm8: Sized4,
}

macro_rules! alu_codes {
    ($($rm_r:ident, $r_rm:ident, $rm_imm:ident, $rm_imm8:ident);* $(;)?) => {
        AluCodes {
            rm_r: [$(Code::$rm_r),*],
            r_rm: [$(Code::$r_rm),*],
            rm_imm: [$(Code::$rm_imm),*],
            rm_imm8: [$(Code::$rm_imm8),*],
        }
    };
}

const fn alu_codes(op: AluOp) -> AluCodes {
    match op {
        AluOp::Add => alu_codes!(
            Add_rm8_r8, Add_r8_rm8, Add_rm8_imm8, Add_rm8_imm8;
            Add_rm16_r16, Add_r16_rm16, Add_rm16_imm16, Add_rm16_imm8;
            Add_rm32_r32, Add_r32_rm32, Add_rm32_imm32, Add_rm32_imm8;
            Add_rm64_r64, Add_r64_rm64, Add_rm64_imm32, Add_rm64_imm8;
        ),
        AluOp::Or => alu_codes!(
            Or_rm8_r8, Or_r8_rm8, Or_rm8_imm8, Or_rm8_imm8;
            Or_rm16_r16, Or_r16_rm16, Or_rm16_imm16, Or_rm16_imm8;
            Or_rm32_r32, Or_r32_rm32, Or_rm32_imm32, Or_rm32_imm8;
            Or_rm64_r64, Or_r64_rm64, Or_rm64_imm32, Or_rm64_imm8;
        ),
        AluOp::Adc => alu_codes!(
            Adc_rm8_r8, Adc_r8_rm8, Adc_rm8_imm8, Adc_rm8_imm8;
            Adc_rm16_r16, Adc_r16_rm16, Adc_rm16_imm16, Adc_rm16_imm8;
            Adc_rm32_r32, Adc_r32_rm32, Adc_rm32_imm32, Adc_rm32_imm8;
            Adc_rm64_r64, Adc_r64_rm64, Adc_rm64_imm32, Adc_rm64_imm8;
        ),
        AluOp::Sbb => alu_codes!(
            Sbb_rm8_r8, Sbb_r8_rm8, Sbb_rm8_imm8, Sbb_rm8_imm8;
            Sbb_rm16_r16, Sbb_r16_rm16, Sbb_rm16_imm16, Sbb_rm16_imm8;
            Sbb_rm32_r32, Sbb_r32_rm32, Sbb_rm32_imm32, Sbb_rm32_imm8;
            Sbb_rm64_r64, Sbb_r64_rm64, Sbb_rm64_imm32, Sbb_rm64_imm8;
        ),
        AluOp::And => alu_codes!(
            And_rm8_r8, And_r8_rm8, And_rm8_imm8, And_rm8_imm8;
            And_rm16_r16, And_r16_rm16, And_rm16_imm16, And_rm16_imm8;
            And_rm32_r32, And_r32_rm32, And_rm32_imm32, And_rm32_imm8;
            And_rm64_r64, And_r64_rm64, And_rm64_imm32, And_rm64_imm8;
        ),
        AluOp::Sub => alu_codes!(
            Sub_rm8_r8, Sub_r8_rm8, Sub_rm8_imm8, Sub_rm8_imm8;
            Sub_rm16_r16, Sub_r16_rm16, Sub_rm16_imm16, Sub_rm16_imm8;
            Sub_rm32_r32, Sub_r32_rm32, Sub_rm32_imm32, Sub_rm32_imm8;
            Sub_rm64_r64, Sub_r64_rm64, Sub_rm64_imm32, Sub_rm64_imm8;
        ),
        AluOp::Xor => alu_codes!(
            Xor_rm8_r8, Xor_r8_rm8, Xor_rm8_imm8, Xor_rm8_imm8;
            Xor_rm16_r16, Xor_r16_rm16, Xor_rm16_imm16, Xor_rm16_imm8;
            Xor_rm32_r32, Xor_r32_rm32, Xor_rm32_imm32, Xor_rm32_imm8;
            Xor_rm64_r64, Xor_r64_rm64, Xor_rm64_imm32, Xor_rm64_imm8;
        ),
        AluOp::Cmp => alu_codes!(
            Cmp_rm8_r8, Cmp_r8_rm8, Cmp_rm8_imm8, Cmp_rm8_imm8;
            Cmp_rm16_r16, Cmp_r16_rm16, Cmp_rm16_imm16, Cmp_rm16_imm8;
            Cmp_rm32_r32, Cmp_r32_rm32, Cmp_rm32_imm32, Cmp_rm32_imm8;
            Cmp_rm64_r64, Cmp_r64_rm64, Cmp_rm64_imm32, Cmp_rm64_imm8;
        ),
    }
}

/// The encodings of one shift: by an immediate, by one, by `cl`.
struct ShiftCodes {
    imm8: Sized4,
    one: Sized4,
    cl: Sized4,
}

macro_rules! shift_codes {
    ($($imm8:ident, $one:ident, $cl:ident);* $(;)?) => {
        ShiftCodes { imm8: [$(Code::$imm8),*], one: [$(Code::$one),*], cl: [$(Code::$cl),*] }
    };
}

const fn shift_codes(op: ShiftOp) -> ShiftCodes {
    match op {
        ShiftOp::Rol => shift_codes!(
            Rol_rm8_imm8, Rol_rm8_1, Rol_rm8_CL;
            Rol_rm16_imm8, Rol_rm16_1, Rol_rm16_CL;
            Rol_rm32_imm8, Rol_rm32_1, Rol_rm32_CL;
            Rol_rm64_imm8, Rol_rm64_1, Rol_rm64_CL;
        ),
        ShiftOp::Ror => shift_codes!(
            Ror_rm8_imm8, Ror_rm8_1, Ror_rm8_CL;
            Ror_rm16_imm8, Ror_rm16_1, Ror_rm16_CL;
            Ror_rm32_imm8, Ror_rm32_1, Ror_rm32_CL;
            Ror_rm64_imm8, Ror_rm64_1, Ror_rm64_CL;
        ),
        ShiftOp::Rcl => shift_codes!(
            Rcl_rm8_imm8, Rcl_rm8_1, Rcl_rm8_CL;
            Rcl_rm16_imm8, Rcl_rm16_1, Rcl_rm16_CL;
            Rcl_rm32_imm8, Rcl_rm32_1, Rcl_rm32_CL;
            Rcl_rm64_imm8, Rcl_rm64_1, Rcl_rm64_CL;
        ),
        ShiftOp::Rcr => shift_codes!(
            Rcr_rm8_imm8, Rcr_rm8_1, Rcr_rm8_CL;
            Rcr_rm16_imm8, Rcr_rm16_1, Rcr_rm16_CL;
            Rcr_rm32_imm8, Rcr_rm32_1, Rcr_rm32_CL;
            Rcr_rm64_imm8, Rcr_rm64_1, Rcr_rm64_CL;
        ),
        ShiftOp::Shl => shift_codes!(
            Shl_rm8_imm8, Shl_rm8_1, Shl_rm8_CL;
            Shl_rm16_imm8, Shl_rm16_1, Shl_rm16_CL;
            Shl_rm32_imm8, Shl_rm32_1, Shl_rm32_CL;
            Shl_rm64_imm8, Shl_rm64_1, Shl_rm64_CL;
        ),
        ShiftOp::Shr => shift_codes!(
            Shr_rm8_imm8, Shr_rm8_1, Shr_rm8_CL;
            Shr_rm16_imm8, Shr_rm16_1, Shr_rm16_CL;
            Shr_rm32_imm8, Shr_rm32_1, Shr_rm32_CL;
            Shr_rm64_imm8, Shr_rm64_1, Shr_rm64_CL;
        ),
        ShiftOp::Sar => shift_codes!(
            Sar_rm8_imm8, Sar_rm8_1, Sar_rm8_CL;
            Sar_rm16_imm8, Sar_rm16_1, Sar_rm16_CL;
            Sar_rm32_imm8, Sar_rm32_1, Sar_rm32_CL;
            Sar_rm64_imm8, Sar_rm64_1, Sar_rm64_CL;
        ),
    }
}

const SETCC: [Code; 16] = [
    Code::Seto_rm8,
    Code::Setno_rm8,
    Code::Setb_rm8,
    Code::Setae_rm8,
    Code::Sete_rm8,
    Code::Setne_rm8,
    Code::Setbe_rm8,
    Code::Seta_rm8,
    Code::Sets_rm8,
    Code::Setns_rm8,
    Code::Setp_rm8,
    Code::Setnp_rm8,
    Code::Setl_rm8,
    Code::Setge_rm8,
    Code::Setle_rm8,
    Code::Setg_rm8,
];

const CMOVCC32: [Code; 16] = [
    Code::Cmovo_r32_rm32,
    Code::Cmovno_r32_rm32,
    Code::Cmovb_r32_rm32,
    Code::Cmovae_r32_rm32,
    Code::Cmove_r32_rm32,
    Code::Cmovne_r32_rm32,
    Code::Cmovbe_r32_rm32,
    Code::Cmova_r32_rm32,
    Code::Cmovs_r32_rm32,
    Code::Cmovns_r32_rm32,
    Code::Cmovp_r32_rm32,
    Code::Cmovnp_r32_rm32,
    Code::Cmovl_r32_rm32,
    Code::Cmovge_r32_rm32,
    Code::Cmovle_r32_rm32,
    Code::Cmovg_r32_rm32,
];

const JCC: [Code; 16] = [
    Code::Jo_rel8_64,
    Code::Jno_rel8_64,
    Code::Jb_rel8_64,
    Code::Jae_rel8_64,
    Code::Je_rel8_64,
    Code::Jne_rel8_64,
    Code::Jbe_rel8_64,
    Code::Ja_rel8_64,
    Code::Js_rel8_64,
    Code::Jns_rel8_64,
    Code::Jp_rel8_64,
    Code::Jnp_rel8_64,
    Code::Jl_rel8_64,
    Code::Jge_rel8_64,
    Code::Jle_rel8_64,
    Code::Jg_rel8_64,
];

fn mem(arg: OpArg) -> MemoryOperand {
    match arg {
        OpArg::Mem { base, index, scale, disp } => MemoryOperand::with_base_index_scale_displ_size(
            base.map_or(Register::None, |reg| gpr(64, reg)),
            index.map_or(Register::None, |reg| gpr(64, reg)),
            u32::from(scale),
            i64::from(disp),
            1,
        ),
        other => panic!("JIT bug: {other:?} is not a memory operand"),
    }
}

/// An immediate as the instruction encodes it: sign-extended from its own
/// width, as the CPU extends it.
const fn imm_value(arg: OpArg) -> Option<i64> {
    match arg {
        OpArg::Imm8(imm) => Some(imm as i8 as i64),
        OpArg::Imm16(imm) => Some(imm as i16 as i64),
        OpArg::Imm32(imm) => Some(imm as i32 as i64),
        OpArg::Imm64(imm) => Some(imm.cast_signed()),
        _ => None,
    }
}

fn ok(result: Result<Instruction, IcedError>) -> Instruction {
    result.unwrap_or_else(|error| panic!("JIT bug: unencodable instruction: {error}"))
}

/// The instructions of one piece of generated code, near and far.
#[derive(Default)]
pub struct Emitter {
    near: Vec<Instruction>,
    far: Vec<Instruction>,
    in_far: bool,
    next_label: u64,
    /// The marks of the piece being emitted.
    marks: Vec<Mark>,
    /// Where the marks of the last finished piece ended up.
    mark_offsets: std::collections::HashMap<Mark, u32>,
}

impl Emitter {
    /// Start a new piece of code, forgetting anything not yet [`Self::finish`]ed.
    pub fn begin(&mut self) {
        self.near.clear();
        self.far.clear();
        self.in_far = false;
        self.marks.clear();
    }

    fn push(&mut self, instr: Instruction) {
        if self.in_far {
            self.far.push(instr);
        } else {
            self.near.push(instr);
        }
    }

    /// Encode everything since [`Self::begin`] to run at `rip`: the near code,
    /// then the far code.
    ///
    /// # Panics
    /// If iced cannot encode it, which would be a bug in the code generator.
    #[must_use]
    pub fn finish(&mut self, rip: u64) -> Vec<u8> {
        let mut all = std::mem::take(&mut self.near);
        all.append(&mut self.far);
        let block = InstructionBlock::new(&all, rip);
        let options = if self.marks.is_empty() {
            BlockEncoderOptions::NONE
        } else {
            BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS
        };
        let result = BlockEncoder::encode(64, block, options)
            .unwrap_or_else(|error| panic!("JIT bug: cannot encode a block: {error}"));
        self.in_far = false;

        self.mark_offsets.clear();
        if !self.marks.is_empty() {
            for (instr, &offset) in all.iter().zip(&result.new_instruction_offsets) {
                let mark = Mark(instr.ip());
                if instr.code() == Code::Zero_bytes && self.marks.contains(&mark) {
                    self.mark_offsets.insert(mark, offset);
                }
            }
            self.marks.clear();
        }
        result.code_buffer
    }

    /// `GetWritableCodePtr()`: a place to find in the encoded code.
    pub fn mark(&mut self) -> Mark {
        let label = self.new_label();
        let mut here = Instruction::with(Code::Zero_bytes);
        here.set_ip(label);
        self.push(here);
        let mark = Mark(label);
        self.marks.push(mark);
        mark
    }

    /// Where `mark` is in the piece [`Self::finish`] last encoded.
    ///
    /// # Panics
    /// If `mark` is not of that piece.
    #[must_use]
    pub fn mark_offset(&self, mark: Mark) -> u32 {
        self.mark_offsets.get(&mark).copied().unwrap_or_else(|| panic!("JIT bug: no mark {mark:?}"))
    }

    pub fn switch_to_far_code(&mut self) {
        self.in_far = true;
    }

    pub fn switch_to_near_code(&mut self) {
        self.in_far = false;
    }

    fn new_label(&mut self) -> u64 {
        // Real targets are code addresses; a label is a small number no code
        // lives at.
        self.next_label = self.next_label.wrapping_add(1);
        self.next_label
    }

    pub fn j_cc(&mut self, cc: CCFlags) -> FixupBranch {
        let label = self.new_label();
        self.push(ok(Instruction::with_branch(JCC[cc as usize], label)));
        FixupBranch(label)
    }

    pub fn j(&mut self) -> FixupBranch {
        let label = self.new_label();
        self.push(ok(Instruction::with_branch(Code::Jmp_rel8_64, label)));
        FixupBranch(label)
    }

    pub fn set_jump_target(&mut self, branch: FixupBranch) {
        let mut target = Instruction::with(Code::Zero_bytes);
        target.set_ip(branch.0);
        self.push(target);
    }

    /// `ABI_TailCall` / `JMP` to code outside this piece.
    pub fn jmp_abs(&mut self, addr: u64) {
        self.push(ok(Instruction::with_branch(Code::Jmp_rel32_64, addr)));
    }

    /// `ABI_CallFunction` / `CALL`: iced turns a call that is out of `rel32`
    /// range into an indirect one through a slot after the code, as Dolphin
    /// turns it into a call through `rax`.
    pub fn call_abs(&mut self, addr: u64) {
        self.push(ok(Instruction::with_branch(Code::Call_rel32_64, addr)));
    }

    /// `JMP(R(reg))`: to an address in a register.
    pub fn jmp_reg(&mut self, reg: X64Reg) {
        self.push(ok(Instruction::with1(Code::Jmp_rm64, gpr(64, reg))));
    }

    pub fn ret(&mut self) {
        self.push(Instruction::with(Code::Retnq));
    }

    pub fn cmc(&mut self) {
        self.push(Instruction::with(Code::Cmc));
    }

    pub fn stc(&mut self) {
        self.push(Instruction::with(Code::Stc));
    }

    pub fn clc(&mut self) {
        self.push(Instruction::with(Code::Clc));
    }

    pub fn push_reg(&mut self, reg: X64Reg) {
        self.push(ok(Instruction::with1(Code::Push_r64, gpr(64, reg))));
    }

    pub fn pop_reg(&mut self, reg: X64Reg) {
        self.push(ok(Instruction::with1(Code::Pop_r64, gpr(64, reg))));
    }

    /// `op dst, src` for one of the ALU instructions.
    pub fn alu(&mut self, op: AluOp, bits: u32, dst: OpArg, src: OpArg) {
        let codes = alu_codes(op);
        let size = size_index(bits);
        let instr = match (dst, src) {
            (OpArg::Reg(d), OpArg::Reg(s)) => {
                Instruction::with2(codes.rm_r[size], gpr(bits, d), gpr(bits, s))
            }
            (OpArg::Reg(d), OpArg::Mem { .. }) => {
                Instruction::with2(codes.r_rm[size], gpr(bits, d), mem(src))
            }
            (OpArg::Mem { .. }, OpArg::Reg(s)) => {
                Instruction::with2(codes.rm_r[size], mem(dst), gpr(bits, s))
            }
            (OpArg::Reg(_) | OpArg::Mem { .. }, _) => {
                let imm = imm_value(src).expect("an immediate");
                // As Dolphin: a value that fits a sign-extended byte takes the
                // short form; the value the CPU sees is the same.
                let code = if bits == 8 || i8::try_from(imm).is_ok() {
                    codes.rm_imm8[size]
                } else {
                    codes.rm_imm[size]
                };
                let imm = i32::try_from(imm)
                    .unwrap_or_else(|_| panic!("JIT bug: {imm:#X} does not fit an ALU immediate"));
                match dst {
                    OpArg::Reg(d) => Instruction::with2(code, gpr(bits, d), imm),
                    _ => Instruction::with2(code, mem(dst), imm),
                }
            }
            _ => panic!("JIT bug: {op:?} {dst:?}, {src:?}"),
        };
        self.push(ok(instr));
    }

    pub fn add(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Add, bits, dst, src);
    }

    pub fn adc(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Adc, bits, dst, src);
    }

    pub fn sub(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Sub, bits, dst, src);
    }

    pub fn sbb(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Sbb, bits, dst, src);
    }

    pub fn and(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::And, bits, dst, src);
    }

    pub fn or(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Or, bits, dst, src);
    }

    pub fn xor(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Xor, bits, dst, src);
    }

    pub fn cmp(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        self.alu(AluOp::Cmp, bits, dst, src);
    }

    pub fn test(&mut self, bits: u32, a: OpArg, b: OpArg) {
        let size = size_index(bits);
        const RM_R: Sized4 =
            [Code::Test_rm8_r8, Code::Test_rm16_r16, Code::Test_rm32_r32, Code::Test_rm64_r64];
        const RM_IMM: Sized4 = [
            Code::Test_rm8_imm8,
            Code::Test_rm16_imm16,
            Code::Test_rm32_imm32,
            Code::Test_rm64_imm32,
        ];
        let instr = match (a, b) {
            (OpArg::Reg(x), OpArg::Reg(y)) => {
                Instruction::with2(RM_R[size], gpr(bits, x), gpr(bits, y))
            }
            (OpArg::Mem { .. }, OpArg::Reg(y)) => {
                Instruction::with2(RM_R[size], mem(a), gpr(bits, y))
            }
            // test is symmetric
            (OpArg::Reg(x), OpArg::Mem { .. }) => {
                Instruction::with2(RM_R[size], mem(b), gpr(bits, x))
            }
            (OpArg::Reg(_) | OpArg::Mem { .. }, _) => {
                let imm = imm_value(b).expect("an immediate");
                let imm = if bits == 8 { imm as i8 as i32 } else { imm as i32 };
                match a {
                    OpArg::Reg(x) => Instruction::with2(RM_IMM[size], gpr(bits, x), imm),
                    _ => Instruction::with2(RM_IMM[size], mem(a), imm),
                }
            }
            _ => panic!("JIT bug: test {a:?}, {b:?}"),
        };
        self.push(ok(instr));
    }

    pub fn mov(&mut self, bits: u32, dst: OpArg, src: OpArg) {
        let size = size_index(bits);
        const RM_R: Sized4 =
            [Code::Mov_rm8_r8, Code::Mov_rm16_r16, Code::Mov_rm32_r32, Code::Mov_rm64_r64];
        const R_RM: Sized4 =
            [Code::Mov_r8_rm8, Code::Mov_r16_rm16, Code::Mov_r32_rm32, Code::Mov_r64_rm64];
        const RM_IMM: Sized4 =
            [Code::Mov_rm8_imm8, Code::Mov_rm16_imm16, Code::Mov_rm32_imm32, Code::Mov_rm64_imm32];
        let instr = match (dst, src) {
            (OpArg::Reg(d), OpArg::Reg(s)) => {
                Instruction::with2(RM_R[size], gpr(bits, d), gpr(bits, s))
            }
            (OpArg::Reg(d), OpArg::Mem { .. }) => {
                Instruction::with2(R_RM[size], gpr(bits, d), mem(src))
            }
            (OpArg::Mem { .. }, OpArg::Reg(s)) => {
                Instruction::with2(RM_R[size], mem(dst), gpr(bits, s))
            }
            (OpArg::Reg(d), OpArg::Imm64(imm)) if bits == 64 => {
                Instruction::with2(Code::Mov_r64_imm64, gpr(64, d), imm)
            }
            (OpArg::Reg(d), _) if bits == 32 => {
                let imm = imm_value(src).expect("an immediate");
                Instruction::with2(Code::Mov_r32_imm32, gpr(32, d), imm as u32)
            }
            (OpArg::Reg(_) | OpArg::Mem { .. }, _) => {
                let imm = imm_value(src).expect("an immediate");
                let imm = match bits {
                    8 => imm as i8 as i32,
                    16 => imm as i16 as i32,
                    _ => i32::try_from(imm).unwrap_or_else(|_| {
                        panic!("JIT bug: {imm:#X} does not fit a mov immediate")
                    }),
                };
                match dst {
                    OpArg::Reg(d) => Instruction::with2(RM_IMM[size], gpr(bits, d), imm),
                    _ => Instruction::with2(RM_IMM[size], mem(dst), imm),
                }
            }
            _ => panic!("JIT bug: mov {dst:?}, {src:?}"),
        };
        self.push(ok(instr));
    }

    fn unary(&mut self, codes: Sized4, bits: u32, arg: OpArg) {
        let code = codes[size_index(bits)];
        let instr = match arg {
            OpArg::Reg(reg) => Instruction::with1(code, gpr(bits, reg)),
            OpArg::Mem { .. } => Instruction::with1(code, mem(arg)),
            other => panic!("JIT bug: unary op on {other:?}"),
        };
        self.push(ok(instr));
    }

    pub fn not(&mut self, bits: u32, arg: OpArg) {
        self.unary([Code::Not_rm8, Code::Not_rm16, Code::Not_rm32, Code::Not_rm64], bits, arg);
    }

    pub fn neg(&mut self, bits: u32, arg: OpArg) {
        self.unary([Code::Neg_rm8, Code::Neg_rm16, Code::Neg_rm32, Code::Neg_rm64], bits, arg);
    }

    /// A shift by an immediate or by `cl` (`R(ECX)`).
    pub fn shift(&mut self, op: ShiftOp, bits: u32, dst: OpArg, amount: OpArg) {
        let codes = shift_codes(op);
        let size = size_index(bits);
        let instr = match (dst, amount) {
            (OpArg::Reg(reg), OpArg::Reg(ECX)) => {
                Instruction::with2(codes.cl[size], gpr(bits, reg), Register::CL)
            }
            (_, OpArg::Reg(ECX)) => Instruction::with2(codes.cl[size], mem(dst), Register::CL),
            // Dolphin's own short form for a shift by one
            (OpArg::Reg(reg), OpArg::Imm8(1)) => {
                Instruction::with2(codes.one[size], gpr(bits, reg), 1u32)
            }
            (_, OpArg::Imm8(1)) => Instruction::with2(codes.one[size], mem(dst), 1u32),
            (OpArg::Reg(reg), OpArg::Imm8(imm)) => {
                Instruction::with2(codes.imm8[size], gpr(bits, reg), u32::from(imm))
            }
            (_, OpArg::Imm8(imm)) => Instruction::with2(codes.imm8[size], mem(dst), u32::from(imm)),
            (_, other) => panic!("JIT bug: shift by {other:?}"),
        };
        self.push(ok(instr));
    }

    pub fn shl(&mut self, bits: u32, dst: OpArg, amount: OpArg) {
        self.shift(ShiftOp::Shl, bits, dst, amount);
    }

    pub fn shr(&mut self, bits: u32, dst: OpArg, amount: OpArg) {
        self.shift(ShiftOp::Shr, bits, dst, amount);
    }

    pub fn sar(&mut self, bits: u32, dst: OpArg, amount: OpArg) {
        self.shift(ShiftOp::Sar, bits, dst, amount);
    }

    pub fn ror(&mut self, bits: u32, dst: OpArg, amount: OpArg) {
        self.shift(ShiftOp::Ror, bits, dst, amount);
    }

    pub fn rcr(&mut self, bits: u32, dst: OpArg, amount: OpArg) {
        self.shift(ShiftOp::Rcr, bits, dst, amount);
    }

    pub fn bt(&mut self, bits: u32, dst: OpArg, bit: OpArg) {
        let OpArg::Imm8(bit) = bit else { panic!("JIT bug: bt by {bit:?}") };
        let code = match bits {
            16 => Code::Bt_rm16_imm8,
            32 => Code::Bt_rm32_imm8,
            64 => Code::Bt_rm64_imm8,
            _ => panic!("JIT bug: {bits}-bit bt"),
        };
        let instr = match dst {
            OpArg::Reg(reg) => Instruction::with2(code, gpr(bits, reg), u32::from(bit)),
            _ => Instruction::with2(code, mem(dst), u32::from(bit)),
        };
        self.push(ok(instr));
    }

    pub fn setcc(&mut self, cc: CCFlags, dst: OpArg) {
        self.unary([SETCC[cc as usize]; 4], 8, dst);
    }

    pub fn cmovcc(&mut self, bits: u32, dst: X64Reg, src: OpArg, cc: CCFlags) {
        assert_eq!(bits, 32, "JIT bug: only 32-bit cmov is used");
        let code = CMOVCC32[cc as usize];
        let instr = match src {
            OpArg::Reg(reg) => Instruction::with2(code, gpr(32, dst), gpr(32, reg)),
            _ => Instruction::with2(code, gpr(32, dst), mem(src)),
        };
        self.push(ok(instr));
    }

    pub fn bsr(&mut self, bits: u32, dst: X64Reg, src: OpArg) {
        let code = match bits {
            16 => Code::Bsr_r16_rm16,
            32 => Code::Bsr_r32_rm32,
            64 => Code::Bsr_r64_rm64,
            _ => panic!("JIT bug: {bits}-bit bsr"),
        };
        let instr = match src {
            OpArg::Reg(reg) => Instruction::with2(code, gpr(bits, dst), gpr(bits, reg)),
            _ => Instruction::with2(code, gpr(bits, dst), mem(src)),
        };
        self.push(ok(instr));
    }

    /// The two-operand `imul reg, rm`.
    pub fn imul(&mut self, bits: u32, dst: X64Reg, src: OpArg) {
        let code = match bits {
            16 => Code::Imul_r16_rm16,
            32 => Code::Imul_r32_rm32,
            64 => Code::Imul_r64_rm64,
            _ => panic!("JIT bug: {bits}-bit imul"),
        };
        let instr = match src {
            OpArg::Reg(reg) => Instruction::with2(code, gpr(bits, dst), gpr(bits, reg)),
            OpArg::Mem { .. } => Instruction::with2(code, gpr(bits, dst), mem(src)),
            // Dolphin turns an immediate into the three-operand form
            _ => {
                let imm = imm_value(src).expect("an immediate");
                let imm = i32::try_from(imm)
                    .unwrap_or_else(|_| panic!("JIT bug: {imm:#X} does not fit an imul immediate"));
                let code = match bits {
                    16 => Code::Imul_r16_rm16_imm16,
                    32 => Code::Imul_r32_rm32_imm32,
                    _ => Code::Imul_r64_rm64_imm32,
                };
                Instruction::with3(code, gpr(bits, dst), gpr(bits, dst), imm)
            }
        };
        self.push(ok(instr));
    }

    pub fn lea(&mut self, bits: u32, dst: X64Reg, src: OpArg) {
        let code = match bits {
            16 => Code::Lea_r16_m,
            32 => Code::Lea_r32_m,
            64 => Code::Lea_r64_m,
            _ => panic!("JIT bug: {bits}-bit lea"),
        };
        self.push(ok(Instruction::with2(code, gpr(bits, dst), mem(src))));
    }

    fn extend(&mut self, code: Code, dbits: u32, sbits: u32, dst: X64Reg, src: OpArg) {
        let instr = match src {
            OpArg::Reg(reg) => Instruction::with2(code, gpr(dbits, dst), gpr(sbits, reg)),
            OpArg::Mem { .. } => Instruction::with2(code, gpr(dbits, dst), mem(src)),
            other => panic!("JIT bug: extend {other:?}"),
        };
        self.push(ok(instr));
    }

    pub fn movsx(&mut self, dbits: u32, sbits: u32, dst: X64Reg, src: OpArg) {
        if dbits == sbits {
            self.mov(dbits, R(dst), src);
            return;
        }
        let code = match (dbits, sbits) {
            (16, 8) => Code::Movsx_r16_rm8,
            (32, 8) => Code::Movsx_r32_rm8,
            (64, 8) => Code::Movsx_r64_rm8,
            (32, 16) => Code::Movsx_r32_rm16,
            (64, 16) => Code::Movsx_r64_rm16,
            (64, 32) => Code::Movsxd_r64_rm32,
            _ => panic!("JIT bug: movsx {dbits} from {sbits}"),
        };
        self.extend(code, dbits, sbits, dst, src);
    }

    pub fn movzx(&mut self, dbits: u32, sbits: u32, dst: X64Reg, src: OpArg) {
        if dbits == sbits {
            self.mov(dbits, R(dst), src);
            return;
        }
        match (dbits, sbits) {
            (16, 8) => self.extend(Code::Movzx_r16_rm8, 16, 8, dst, src),
            (32 | 64, 8) => self.extend(Code::Movzx_r32_rm8, 32, 8, dst, src),
            (32 | 64, 16) => self.extend(Code::Movzx_r32_rm16, 32, 16, dst, src),
            // the 32bit result is automatically zero extended to 64bit
            (64, 32) => self.mov(32, R(dst), src),
            _ => panic!("JIT bug: movzx {dbits} from {sbits}"),
        }
    }

    /// Dolphin's `MOV_sum`: `dest = a1 + a2` in as little code as it can.
    pub fn mov_sum(&mut self, bits: u32, dest: X64Reg, a1: OpArg, a2: OpArg) {
        // Zero shortcuts (note that this can generate no code in the case where a1 == dest && a2 == zero
        // or a2 == dest && a1 == zero)
        if a1.is_zero() {
            if a2 != R(dest) {
                self.mov(bits, R(dest), a2);
            }
            return;
        }
        if a2.is_zero() {
            if a1 != R(dest) {
                self.mov(bits, R(dest), a1);
            }
            return;
        }

        // If dest == a1 or dest == a2 we can simplify this
        if a1 == R(dest) {
            self.add(bits, R(dest), a2);
            return;
        }
        if a2 == R(dest) {
            self.add(bits, R(dest), a1);
            return;
        }

        if bits == 32 {
            match (a1, a2) {
                (OpArg::Imm32(x), OpArg::Imm32(y)) => {
                    self.mov(32, R(dest), Imm32(x.wrapping_add(y)));
                    return;
                }
                (OpArg::Reg(x), OpArg::Reg(y)) => {
                    self.lea(32, dest, MRegSum(x, y));
                    return;
                }
                (OpArg::Reg(x), OpArg::Imm32(y)) | (OpArg::Imm32(y), OpArg::Reg(x)) => {
                    self.lea(32, dest, MDisp(x, y.cast_signed()));
                    return;
                }
                _ => {}
            }
        }

        // Fallback
        self.mov(bits, R(dest), a1);
        self.add(bits, R(dest), a2);
    }
}

#[cfg(test)]
mod tests {
    use iced_x86::{Decoder, DecoderOptions, Formatter, IntelFormatter};

    use super::*;

    fn disassemble(code: &[u8], rip: u64) -> Vec<String> {
        let mut decoder = Decoder::with_ip(64, code, rip, DecoderOptions::NONE);
        let mut formatter = IntelFormatter::new();
        let mut out = Vec::new();
        for instr in &mut decoder {
            let mut text = String::new();
            formatter.format(&instr, &mut text);
            out.push(text);
        }
        out
    }

    #[test]
    fn operands_encode_as_dolphin_means_them() {
        let mut emit = Emitter::default();
        emit.begin();
        emit.add(32, MDisp(RBP, 0x0C), Imm8(0xFE));
        emit.and(32, R(RAX), Imm32(0xFFFF_FF00));
        emit.mov(32, R(RCX), Imm32(0));
        emit.shl(32, R(RAX), Imm8(1));
        emit.ror(32, R(RAX), R(ECX));
        emit.setcc(CC_C, R(RDX));
        emit.lea(32, RAX, MComplex(RAX, RCX, SCALE_2, 0));
        emit.movzx(32, 16, RBX, MRegSum(RAX, RCX));
        emit.mov_sum(32, RAX, R(RCX), Imm32(4));
        let code = emit.finish(0x1000);
        assert_eq!(
            disassemble(&code, 0x1000),
            [
                "add dword ptr [rbp+0Ch],0FFFFFFFEh",
                "and eax,0FFFFFF00h",
                "mov ecx,0",
                "shl eax,1",
                "ror eax,cl",
                "setb dl",
                "lea eax,[rax+rcx*2]",
                "movzx ebx,word ptr [rax+rcx]",
                "lea eax,[rcx+4]",
            ]
        );
    }

    #[test]
    fn branches_resolve_near_and_far() {
        let mut emit = Emitter::default();
        emit.begin();
        emit.test(32, R(RAX), R(RAX));
        let skip = emit.j_cc(CC_Z);
        emit.switch_to_far_code();
        let back = emit.j();
        emit.switch_to_near_code();
        emit.set_jump_target(skip);
        emit.set_jump_target(back);
        emit.ret();
        let code = emit.finish(0x2000);
        let text = disassemble(&code, 0x2000);
        assert_eq!(text[0], "test eax,eax");
        assert!(text[1].starts_with("je short"), "{text:?}");
        assert_eq!(text[2], "ret");
        // the far code follows the near code and jumps back to the ret
        assert!(text[3].starts_with("jmp short 0000000000002004"), "{text:?}");
    }
}
