//! `ARMJIT_x64/ARMJIT_Compiler.cpp` and `ARMJIT_Linkage.S`: turning the blocks
//! `armjit` found into x86-64 code.
//!
//! The code memory is one read-write-execute allocation per compiler. Its
//! start holds what melonDS has as assembly (`ARM_Dispatch`, `ARM_Ret`) and
//! what it generates at start-up (`ReadBanked`, `WriteBanked`, and the
//! fast-memory patch functions); the blocks follow.
//!
//! Code the blocks call is `extern "C"`, the ABI melonDS's `ABI_CallFunction`
//! calls with; the dispatcher leaves the stack aligned and, on Windows, the
//! shadow space in place, as `ARMJIT_Linkage.S` does.

mod alu;
mod branch;
// Dolphin's emitter has more than melonDS uses.
#[allow(dead_code)]
pub mod emitter;
mod load_store;

use std::{collections::HashMap, mem::offset_of};

use emitter::{
    ABI_PARAM1, ABI_PARAM2, ABI_PARAM3, CC_E, CC_NZ, CC_Z, Emitter, FixupBranch, Imm8, Imm32,
    MComplex, MDisp, Mark, OpArg, R, R8, R10, R11, R12, R13, R14, R15, RAX, RBP, RBX, RCX, RDX,
    RSP, SCALE_4, X64Reg,
};

use crate::{
    arm::{Arm, ArmCpu, Armv4, Armv5, CONDITION_TABLE},
    arm_instr_info as info,
    armjit::{
        BRANCH_FOLLOW_COND_NOT_TAKEN, BRANCH_FOLLOW_COND_TAKEN, BRANCH_IDLE_BRANCH, FetchedInstr,
        JitBlockEntry, interpret_arm, interpret_arm_unk, interpret_blx_imm, interpret_thumb,
        slow_read7, slow_read9, slow_write7, slow_write9,
    },
    armjit_register_cache::{RegisterCache, bits},
    logging::debug,
    nds::NdsPtr,
};

pub const RCPU: X64Reg = RBP;
pub const RCPSR: X64Reg = R15;

pub const RSCRATCH: X64Reg = RAX;
pub const RSCRATCH2: X64Reg = RDX;
pub const RSCRATCH3: X64Reg = RCX;
pub const RSCRATCH4: X64Reg = R8;

/// `ARMJIT_Global::CodeMemorySliceSize`.
const CODE_MEM_SIZE: usize = 32 * 1024 * 1024;

#[cfg(windows)]
const CALLER_SAVED_PUSH_REGS: u32 = (1 << R10) | (1 << R11);
#[cfg(not(windows))]
const CALLER_SAVED_PUSH_REGS: u32 = (1 << emitter::R9) | (1 << R10) | (1 << R11);

/// `ABI_PushRegistersAndAdjustStack(CallerSavedPushRegs, 8)`: around a call
/// from code that was itself called, with the stack 8 bytes off alignment.
fn push_caller_saved_regs(e: &mut Emitter) {
    for reg in bits(CALLER_SAVED_PUSH_REGS) {
        e.push_reg(reg as X64Reg);
    }
    // the pushes realign the stack on Linux; Windows also needs the shadow
    #[cfg(windows)]
    e.sub(64, R(RSP), Imm8(0x28));
}

/// `ABI_PopRegistersAndAdjustStack(CallerSavedPushRegs, 8)`.
fn pop_caller_saved_regs(e: &mut Emitter) {
    #[cfg(windows)]
    e.add(64, R(RSP), Imm8(0x28));
    let regs: Vec<u32> = bits(CALLER_SAVED_PUSH_REGS).collect();
    for &reg in regs.iter().rev() {
        e.pop_reg(reg as X64Reg);
    }
}

/// `LoadStorePatch`: what to write over a fast memory access that faulted
/// for good.
#[derive(Debug, Clone, Copy)]
struct LoadStorePatch {
    /// The slow path to call.
    patch_func: u64,
    /// From the access to where the call goes.
    offset: isize,
    /// How much the call and its padding cover.
    size: usize,
}

/// The slow path of a patch: a fixed function, or far code of the block.
#[derive(Debug, Clone, Copy)]
enum PatchFunc {
    At(u64),
    Here(Mark),
}

/// A [`LoadStorePatch`] of the block being compiled, until its code has
/// addresses.
#[derive(Debug, Clone, Copy)]
struct PendingPatch {
    access: Mark,
    start: Mark,
    end: Mark,
    func: PatchFunc,
}

/// `ARM_Dispatch`: enter a block with the CPU in `RCPU`.
pub type DispatchFn = unsafe extern "C" fn(cpu: *mut u8, entry: JitBlockEntry);

/// The offset of a field of [`Arm`], as a displacement off `RCPU`.
macro_rules! arm_offset {
    ($field:ident) => {
        std::mem::offset_of!(crate::arm::Arm, $field) as i32
    };
}
pub(crate) use arm_offset;

/// `offsetof(ARM, R) + reg*4`.
#[must_use]
pub const fn reg_offset(reg: u32) -> i32 {
    (offset_of!(Arm, r) as i32).wrapping_add((reg as i32).wrapping_mul(4))
}

/// `Compiler::LoadReg`.
pub fn load_reg(emit: &mut Emitter, r15: u32, reg: u32, native: X64Reg) {
    if reg == 15 {
        emit.mov(32, R(native), Imm32(r15));
    } else {
        emit.mov(32, R(native), MDisp(RCPU, reg_offset(reg)));
    }
}

/// `Compiler::SaveReg`.
pub fn save_reg(emit: &mut Emitter, reg: u32, native: X64Reg) {
    emit.mov(32, MDisp(RCPU, reg_offset(reg)), R(native));
}

/// A function the generated code calls, as an address.
macro_rules! func {
    ($f:expr) => {
        $f as *const () as usize as u64
    };
}
pub(crate) use func;

extern "C" fn update_mode_trampoline<C: ArmCpu>(arm: *mut C, old: u32, new: u32) {
    unsafe { &mut *arm }.update_mode(old, new, false);
}

type CompileFunc = fn(&mut Compiler);

/// `A_Comp`: how each ARM kind is compiled, `None` where it is interpreted.
fn a_comp(kind: u16) -> Option<CompileFunc> {
    use info::*;
    Some(match kind {
        AK_AND_REG_LSL_IMM..=AK_ORR_IMM_S | AK_BIC_REG_LSL_IMM..=AK_BIC_IMM_S => {
            Compiler::a_comp_arith
        }
        AK_MOV_REG_LSL_IMM..=AK_MOV_IMM_S | AK_MVN_REG_LSL_IMM..=AK_MVN_IMM_S => {
            Compiler::a_comp_mov_op
        }
        AK_TST_REG_LSL_IMM..=AK_CMN_IMM => Compiler::a_comp_cmp_op,
        AK_MUL | AK_MLA => Compiler::a_comp_mul_mla,
        AK_UMULL..=AK_SMLAL => Compiler::a_comp_mul_long,
        AK_CLZ => Compiler::a_comp_clz,
        AK_STR_REG_LSL..=AK_LDRB_POST_IMM => Compiler::a_comp_mem_wb,
        // LDRD, STRD never used by anything so they stay interpreted (by anything I mean the 5 games I checked)
        AK_STRH_REG..=AK_STRH_POST_IMM | AK_LDRH_REG..=AK_LDRSH_POST_IMM => {
            Compiler::a_comp_mem_half
        }
        AK_LDM | AK_STM => Compiler::a_comp_ldm_stm,
        AK_B | AK_BL | AK_BLX_IMM => Compiler::a_comp_branch_imm,
        AK_BX | AK_BLX_REG => Compiler::a_comp_branch_xchange_reg,
        AK_MSR_IMM | AK_MSR_REG => Compiler::a_comp_msr,
        AK_MRS => Compiler::a_comp_mrs,
        AK_NOP => Compiler::nop,
        _ => return None,
    })
}

/// `T_Comp`.
fn t_comp(kind: u16) -> Option<CompileFunc> {
    use info::*;
    Some(match kind {
        TK_LSL_IMM..=TK_ASR_IMM => Compiler::t_comp_shift_imm,
        TK_ADD_REG_..=TK_SUB_IMM_ => Compiler::t_comp_add_sub_,
        TK_MOV_IMM..=TK_SUB_IMM => Compiler::t_comp_alu_imm8,
        TK_MUL_REG => Compiler::t_comp_mul,
        TK_AND_REG..=TK_MVN_REG => Compiler::t_comp_alu,
        TK_ADD_HIREG..=TK_MOV_HIREG => Compiler::t_comp_alu_hi_reg,
        TK_ADD_PCREL | TK_ADD_SPREL => Compiler::t_comp_rel_addr,
        TK_ADD_SP => Compiler::t_comp_add_sp,
        TK_LDR_PCREL => Compiler::t_comp_load_pc_rel,
        TK_STR_REG..=TK_LDRB_REG => Compiler::t_comp_mem_reg,
        TK_STRH_REG..=TK_LDRSH_REG => Compiler::t_comp_mem_reg_half,
        TK_STR_IMM..=TK_LDRB_IMM => Compiler::t_comp_mem_imm,
        TK_STRH_IMM | TK_LDRH_IMM => Compiler::t_comp_mem_imm_half,
        TK_STR_SPREL | TK_LDR_SPREL => Compiler::t_comp_mem_sp_rel,
        TK_PUSH | TK_POP => Compiler::t_comp_push_pop,
        TK_LDMIA | TK_STMIA => Compiler::t_comp_ldmia_stmia,
        TK_BCOND => Compiler::t_comp_bcond,
        TK_BX | TK_BLX_REG => Compiler::t_comp_branch_xchange_reg,
        TK_B => Compiler::t_comp_b,
        TK_BL_LONG_1 => Compiler::t_comp_bl_long_1,
        TK_BL_LONG_2 => Compiler::t_comp_bl_long_2,
        TK_BL_LONG => Compiler::t_comp_bl_merged,
        _ => return None,
    })
}

pub struct Compiler {
    nds: NdsPtr,

    code_mem: region::Allocation,
    /// Where the blocks start, past the fixed functions.
    reset_start: usize,
    /// How far the blocks reach past `reset_start`.
    code_offset: usize,

    dispatch: DispatchFn,
    arm_ret: u64,
    read_banked: u64,
    write_banked: u64,

    /// `PatchedStoreFuncs[0]`: by CPU, `log2(size) - 3` and the register
    /// with the value; 0 for the registers the calls need.
    patched_store_funcs: [[[u64; 16]; 3]; 2],
    /// `PatchedLoadFuncs[0]`: by CPU, `log2(size) - 3`, sign extension and
    /// the register loaded into.
    patched_load_funcs: [[[[u64; 16]; 2]; 3]; 2],
    /// `LoadStorePatches`: by the address of the access that faults.
    load_store_patches: HashMap<usize, LoadStorePatch>,
    pending_patches: Vec<PendingPatch>,

    pub emit: Emitter,

    exit: bool,
    irregular_cycles: bool,
    cpsr_dirty: bool,

    cur_instr: FetchedInstr,
    instrs: Vec<FetchedInstr>,

    reg_cache: RegisterCache,

    thumb: bool,
    num: u32,
    r15: u32,
    code_region: u32,

    constant_cycles: u32,

    cur_cpu: *mut Arm,

    /// What the block's analysis knew, for literal loads.
    literal_optimizations: bool,
    /// `NDS.JIT.FastMemoryEnabled()`.
    fast_memory: bool,
    invalid_literals: Vec<u32>,
}

impl Compiler {
    /// # Panics
    /// If the host refuses executable memory.
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        let mut code_mem = region::alloc(CODE_MEM_SIZE, region::Protection::READ_WRITE_EXECUTE)
            .unwrap_or_else(|error| panic!("JIT: no executable memory: {error}"));
        let base = code_mem.as_mut_ptr::<u8>() as usize;
        unsafe { std::ptr::write_bytes(base as *mut u8, 0xCC, CODE_MEM_SIZE) };

        let mut this = Self {
            nds,
            code_mem,
            reset_start: base,
            code_offset: 0,
            dispatch: {
                unsafe extern "C" fn unset(_: *mut u8, _: JitBlockEntry) {
                    unreachable!("the dispatcher is generated first");
                }
                unset
            },
            arm_ret: 0,
            read_banked: 0,
            write_banked: 0,
            patched_store_funcs: [[[0; 16]; 3]; 2],
            patched_load_funcs: [[[[0; 16]; 2]; 3]; 2],
            load_store_patches: HashMap::new(),
            pending_patches: Vec::new(),
            emit: Emitter::default(),
            exit: false,
            irregular_cycles: false,
            cpsr_dirty: false,
            cur_instr: FetchedInstr::default(),
            instrs: Vec::new(),
            reg_cache: RegisterCache::default(),
            thumb: false,
            num: 0,
            r15: 0,
            code_region: 0,
            constant_cycles: 0,
            cur_cpu: std::ptr::null_mut(),
            literal_optimizations: false,
            fast_memory: false,
            invalid_literals: Vec::new(),
        };
        this.generate_fixed_functions();
        this
    }

    /// Encode what was emitted since `begin` at the next free address and
    /// return that address.
    fn write_code(&mut self) -> *const u8 {
        let rip = self.reset_start.wrapping_add(self.code_offset);
        let code = self.emit.finish(rip as u64);
        let end = self.code_offset.wrapping_add(code.len());
        assert!(end <= self.code_mem_size(), "JIT: out of code memory");
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), rip as *mut u8, code.len()) };
        self.code_offset = end;
        rip as *const u8
    }

    fn code_mem_size(&self) -> usize {
        let base = self.code_mem.as_ptr::<u8>() as usize;
        CODE_MEM_SIZE.wrapping_sub(self.reset_start.wrapping_sub(base))
    }

    #[allow(clippy::too_many_lines)]
    fn generate_fixed_functions(&mut self) {
        // ARM_Dispatch
        self.emit.begin();
        #[cfg(windows)]
        {
            self.emit.push_reg(emitter::RDI);
            self.emit.push_reg(emitter::RSI);
        }
        for reg in [RBX, R12, R13, R14, R15, RBP] {
            self.emit.push_reg(reg);
        }
        #[cfg(windows)]
        self.emit.sub(64, R(RSP), Imm8(0x28));
        #[cfg(not(windows))]
        self.emit.sub(64, R(RSP), Imm8(0x8));
        self.emit.mov(64, R(RCPU), R(ABI_PARAM1));
        self.emit.mov(32, R(RCPSR), MDisp(RCPU, arm_offset!(cpsr)));
        self.emit.jmp_reg(ABI_PARAM2);
        let dispatch = self.write_code();
        self.dispatch = unsafe { std::mem::transmute::<*const u8, DispatchFn>(dispatch) };

        // ARM_Ret
        self.emit.begin();
        self.emit.mov(32, MDisp(RCPU, arm_offset!(cpsr)), R(RCPSR));
        #[cfg(windows)]
        self.emit.add(64, R(RSP), Imm8(0x28));
        #[cfg(not(windows))]
        self.emit.add(64, R(RSP), Imm8(0x8));
        for reg in [RBP, R15, R14, R13, R12, RBX] {
            self.emit.pop_reg(reg);
        }
        #[cfg(windows)]
        {
            self.emit.pop_reg(emitter::RSI);
            self.emit.pop_reg(emitter::RDI);
        }
        self.emit.ret();
        self.arm_ret = self.write_code() as u64;

        let banked =
            [arm_offset!(r_irq), arm_offset!(r_svc), arm_offset!(r_abt), arm_offset!(r_und)];
        {
            // RSCRATCH mode
            // RSCRATCH2 reg number
            // RSCRATCH3 value in current mode
            // ret - RSCRATCH3
            let e = &mut self.emit;
            e.begin();
            e.cmp(32, R(RSCRATCH), Imm8(0x11));
            let fiq = e.j_cc(CC_E);
            e.sub(32, R(RSCRATCH2), Imm8(13 - 8));
            let not_everything = e.j_cc(emitter::CC_L);
            let mut modes = Vec::new();
            for mode in [0x12, 0x13, 0x17, 0x1B] {
                e.cmp(32, R(RSCRATCH), Imm8(mode));
                modes.push(e.j_cc(CC_E));
            }
            e.set_jump_target(not_everything);
            e.ret();

            e.set_jump_target(fiq);
            e.mov(32, R(RSCRATCH3), MComplex(RCPU, RSCRATCH2, SCALE_4, arm_offset!(r_fiq)));
            e.ret();
            for (branch, offset) in modes.into_iter().zip(banked) {
                e.set_jump_target(branch);
                e.mov(32, R(RSCRATCH3), MComplex(RCPU, RSCRATCH2, SCALE_4, offset));
                e.ret();
            }
        }
        self.read_banked = self.write_code() as u64;
        {
            // RSCRATCH  mode
            // RSCRATCH2 reg n
            // RSCRATCH3 value
            // carry flag set if the register isn't banked
            let e = &mut self.emit;
            e.begin();
            e.cmp(32, R(RSCRATCH), Imm8(0x11));
            let fiq = e.j_cc(CC_E);
            e.sub(32, R(RSCRATCH2), Imm8(13 - 8));
            let not_everything = e.j_cc(emitter::CC_L);
            let mut modes = Vec::new();
            for mode in [0x12, 0x13, 0x17, 0x1B] {
                e.cmp(32, R(RSCRATCH), Imm8(mode));
                modes.push(e.j_cc(CC_E));
            }
            e.set_jump_target(not_everything);
            e.stc();
            e.ret();

            e.set_jump_target(fiq);
            e.mov(32, MComplex(RCPU, RSCRATCH2, SCALE_4, arm_offset!(r_fiq)), R(RSCRATCH3));
            e.clc();
            e.ret();
            for (branch, offset) in modes.into_iter().zip(banked) {
                e.set_jump_target(branch);
                e.mov(32, MComplex(RCPU, RSCRATCH2, SCALE_4, offset), R(RSCRATCH3));
                e.clc();
                e.ret();
            }
        }
        self.write_banked = self.write_code() as u64;

        // melonDS makes these once per console type, for its slow paths are
        // templates on it; ours ask `console_type` themselves.
        for num in 0..2usize {
            for size in 0..3usize {
                for reg in 0..16u8 {
                    if reg == RSCRATCH || reg == ABI_PARAM1 || reg == ABI_PARAM2 {
                        continue;
                    }

                    let rd_mapped = reg;
                    let e = &mut self.emit;
                    e.begin();
                    if RSCRATCH3 != ABI_PARAM1 {
                        e.mov(32, R(ABI_PARAM1), R(RSCRATCH3));
                    }
                    if num == 0 {
                        e.mov(64, R(ABI_PARAM2), R(RCPU));
                        if rd_mapped != ABI_PARAM3 {
                            e.mov(32, R(ABI_PARAM3), R(rd_mapped));
                        }
                    } else {
                        e.mov(32, R(ABI_PARAM2), R(rd_mapped));
                    }
                    push_caller_saved_regs(e);
                    e.call_abs(match (8 << size) | num {
                        32 => func!(slow_write9::<u32>),
                        33 => func!(slow_write7::<u32>),
                        16 => func!(slow_write9::<u16>),
                        17 => func!(slow_write7::<u16>),
                        8 => func!(slow_write9::<u8>),
                        _ => func!(slow_write7::<u8>),
                    });
                    pop_caller_saved_regs(e);
                    e.ret();
                    self.patched_store_funcs[num][size][usize::from(reg)] =
                        self.write_code() as u64;

                    for sign_extend in 0..2usize {
                        let e = &mut self.emit;
                        e.begin();
                        if RSCRATCH3 != ABI_PARAM1 {
                            e.mov(32, R(ABI_PARAM1), R(RSCRATCH3));
                        }
                        if num == 0 {
                            e.mov(64, R(ABI_PARAM2), R(RCPU));
                        }
                        push_caller_saved_regs(e);
                        e.call_abs(match (8 << size) | num {
                            32 => func!(slow_read9::<u32>),
                            33 => func!(slow_read7::<u32>),
                            16 => func!(slow_read9::<u16>),
                            17 => func!(slow_read7::<u16>),
                            8 => func!(slow_read9::<u8>),
                            _ => func!(slow_read7::<u8>),
                        });
                        pop_caller_saved_regs(e);
                        if sign_extend != 0 {
                            e.movsx(32, 8 << size, rd_mapped, R(RSCRATCH));
                        } else {
                            e.movzx(32, 8 << size, rd_mapped, R(RSCRATCH));
                        }
                        e.ret();
                        self.patched_load_funcs[num][size][sign_extend][usize::from(reg)] =
                            self.write_code() as u64;
                    }
                }
            }
        }

        // move the region forward to prevent overwriting the generated functions
        self.reset_start = self.reset_start.wrapping_add(self.code_offset);
        self.code_offset = 0;
    }

    /// `ARM_Dispatch`.
    #[must_use]
    pub const fn dispatcher(&self) -> DispatchFn {
        self.dispatch
    }

    pub fn reset(&mut self) {
        unsafe { std::ptr::write_bytes(self.reset_start as *mut u8, 0xCC, self.code_mem_size()) };
        self.code_offset = 0;

        self.load_store_patches.clear();
    }

    /// `Compiler::IsJITFault`: whether `addr` is in a block's code.
    #[must_use]
    pub fn is_jit_fault(&self, addr: usize) -> bool {
        addr >= self.reset_start && addr < self.reset_start.wrapping_add(self.code_mem_size())
    }

    /// `Compiler::RewriteMemAccess`: turn the fast memory access at `pc` into
    /// a call to its slow path, and say where to go on; `None` if there is
    /// no access there, which would be a bug.
    pub fn rewrite_mem_access(&mut self, pc: usize) -> Option<usize> {
        let patch = self.load_store_patches.remove(&pc)?;

        let start = pc.wrapping_add_signed(patch.offset);
        debug_assert!(patch.size >= 5);
        // CALL rel32, then NOPs over what is left
        let next = start.wrapping_add(5) as u64;
        let rel = i32::try_from(patch.patch_func.wrapping_sub(next).cast_signed()).ok()?;
        unsafe {
            let code = std::slice::from_raw_parts_mut(start as *mut u8, patch.size);
            code[0] = 0xE8;
            code[1..5].copy_from_slice(&rel.to_le_bytes());
            code[5..].fill(0x90);
        }

        Some(start)
    }

    /// Whether the code memory is too full for another block; melonDS
    /// checks this as a block's compilation starts and resets the block
    /// cache.
    #[must_use]
    pub fn needs_reset(&self) -> bool {
        let full = self.code_mem_size().wrapping_sub(self.code_offset) < 1024 * 32; // guess...
        if full {
            debug!("near reset");
        }
        full
    }

    #[must_use]
    pub fn add_entry_offset(&self, offset: u32) -> JitBlockEntry {
        self.reset_start.wrapping_add(offset as usize) as JitBlockEntry
    }

    #[must_use]
    pub fn sub_entry_offset(&self, entry: JitBlockEntry) -> u32 {
        (entry as usize).wrapping_sub(self.reset_start) as u32
    }

    #[must_use]
    pub fn can_compile(&self, thumb: bool, kind: u16) -> bool {
        if thumb { t_comp(kind) } else { a_comp(kind) }.is_some()
    }

    // ---- helpers

    fn map_reg(&self, reg: u32) -> OpArg {
        if reg == 15 && self.reg_cache.loaded_regs & (1 << 15) == 0 {
            return Imm32(self.r15);
        }

        R(self.reg_cache.mapping[reg as usize]
            .unwrap_or_else(|| panic!("JIT bug: r{reg} is not mapped")))
    }

    const fn flags_nz_required(&self) -> bool {
        self.cur_instr.set_flags & 0xC != 0
    }

    fn mapped(&self, reg: u32) -> X64Reg {
        self.reg_cache.mapping[reg as usize]
            .unwrap_or_else(|| panic!("JIT bug: r{reg} is not mapped"))
    }

    fn arm7_mem_timing(&self, kind: usize) -> i32 {
        i32::from(self.nds.arm7_mem_timings[usize::from(self.cur_instr.code_cycles)][kind])
    }

    fn cpu9<'a>(&self) -> &'a mut Armv5 {
        debug_assert_eq!(self.num, 0);
        unsafe { &mut *self.cur_cpu.cast::<Armv5>() }
    }

    fn cpu7<'a>(&self) -> &'a mut Armv4 {
        debug_assert_eq!(self.num, 1);
        unsafe { &mut *self.cur_cpu.cast::<Armv4>() }
    }

    fn cur_cpu<'a>(&self) -> &'a mut Arm {
        unsafe { &mut *self.cur_cpu }
    }

    fn interpret_arm_func(&self, kind: u16) -> u64 {
        match (self.num, kind) {
            (0, info::AK_UNK) => func!(interpret_arm_unk::<Armv5>),
            (_, info::AK_UNK) => func!(interpret_arm_unk::<Armv4>),
            (0, _) => func!(interpret_arm::<Armv5>),
            _ => func!(interpret_arm::<Armv4>),
        }
    }

    fn interpret_thumb_func(&self) -> u64 {
        if self.num == 0 {
            func!(interpret_thumb::<Armv5>)
        } else {
            func!(interpret_thumb::<Armv4>)
        }
    }

    pub fn push_regs(
        &mut self,
        save_hi_regs: bool,
        save_regs_to_be_changed: bool,
        allow_unload: bool,
    ) {
        let mut loaded_regs = u32::from(self.reg_cache.loaded_regs);
        let unconditional = self.thumb || self.cur_instr.cond() == 0xE;

        if save_hi_regs {
            let hi_regs_loaded = u32::from(self.reg_cache.loaded_regs) & 0x7F00;
            for reg in bits(hi_regs_loaded) {
                if unconditional {
                    self.reg_cache.unload_register(&mut self.emit, reg);
                } else {
                    let native = self.mapped(reg);
                    save_reg(&mut self.emit, reg, native);
                }
                // prevent saving the register twice
                loaded_regs &= !(1 << reg);
            }
        }

        let dst = u32::from(self.cur_instr.info.dst_regs);
        let src = u32::from(self.cur_instr.info.src_regs);
        for reg in bits(loaded_regs) {
            let native = self.mapped(reg);
            if CALLER_SAVED_PUSH_REGS & (1 << native) != 0
                && (save_regs_to_be_changed || !((1 << reg) & dst != 0 && (1 << reg) & src == 0))
            {
                if unconditional && (1 << reg) & (dst | src) == 0 && allow_unload {
                    self.reg_cache.unload_register(&mut self.emit, reg);
                } else {
                    save_reg(&mut self.emit, reg, native);
                }
            }
        }
    }

    pub fn pop_regs(&mut self, save_hi_regs: bool, save_regs_to_be_changed: bool) {
        let dst = u32::from(self.cur_instr.info.dst_regs);
        let src = u32::from(self.cur_instr.info.src_regs);
        for reg in bits(self.reg_cache.loaded_regs.into()) {
            let native = self.mapped(reg);
            if (save_hi_regs && (8..15).contains(&reg))
                || (CALLER_SAVED_PUSH_REGS & (1 << native) != 0
                    && (save_regs_to_be_changed
                        || !((1 << reg) & dst != 0 && (1 << reg) & src == 0)))
            {
                load_reg(&mut self.emit, self.r15, reg, native);
            }
        }
    }

    fn a_comp_mrs(&mut self) {
        self.comp_add_cycles_c(false);

        let rd = self.map_reg(self.cur_instr.a_reg(12));

        if self.cur_instr.instr & (1 << 22) != 0 {
            let e = &mut self.emit;
            e.mov(32, R(RSCRATCH), R(RCPSR));
            e.and(32, R(RSCRATCH), Imm8(0x1F));
            e.xor(32, R(RSCRATCH3), R(RSCRATCH3));
            e.mov(32, R(RSCRATCH2), Imm32(15 - 8));
            e.call_abs(self.read_banked);
            e.mov(32, rd, R(RSCRATCH3));
        } else {
            self.emit.mov(32, rd, R(RCPSR));
        }
    }

    fn a_comp_msr(&mut self) {
        self.comp_add_cycles_c(false);

        let instr = self.cur_instr.instr;
        let val = if instr & (1 << 25) != 0 {
            Imm32((instr & 0xFF).rotate_right((instr >> 7) & 0x1E))
        } else {
            self.map_reg(self.cur_instr.a_reg(0))
        };

        let mut mask = 0u32;
        if instr & (1 << 16) != 0 {
            mask |= 0x0000_00FF;
        }
        if instr & (1 << 17) != 0 {
            mask |= 0x0000_FF00;
        }
        if instr & (1 << 18) != 0 {
            mask |= 0x00FF_0000;
        }
        if instr & (1 << 19) != 0 {
            mask |= 0xFF00_0000;
        }

        if instr & (1 << 22) != 0 {
            let e = &mut self.emit;
            e.mov(32, R(RSCRATCH), R(RCPSR));
            e.and(32, R(RSCRATCH), Imm8(0x1F));
            e.xor(32, R(RSCRATCH3), R(RSCRATCH3));
            e.mov(32, R(RSCRATCH2), Imm32(15 - 8));
            e.call_abs(self.read_banked);

            e.mov(32, R(RSCRATCH2), Imm32(mask));
            e.mov(32, R(RSCRATCH4), R(RSCRATCH2));
            e.and(32, R(RSCRATCH4), Imm32(0xFFFF_FF00));
            e.mov(32, R(RSCRATCH), R(RCPSR));
            e.and(32, R(RSCRATCH), Imm8(0x1F));
            e.cmp(32, R(RSCRATCH), Imm8(0x10));
            e.cmovcc(32, RSCRATCH2, R(RSCRATCH4), CC_E);

            e.mov(32, R(RSCRATCH4), R(RSCRATCH2));
            e.not(32, R(RSCRATCH4));
            e.and(32, R(RSCRATCH3), R(RSCRATCH4));

            e.and(32, R(RSCRATCH2), val);
            e.or(32, R(RSCRATCH3), R(RSCRATCH2));

            e.mov(32, R(RSCRATCH2), Imm32(15 - 8));
            e.call_abs(self.write_banked);
        } else {
            mask &= 0xFFFF_FFDF;
            self.cpsr_dirty = true;

            if mask & 0xFF == 0 {
                self.emit.and(32, R(RCPSR), Imm32(!mask));
                if val.is_imm() {
                    self.emit.or(32, R(RCPSR), Imm32(val.imm32() & mask));
                } else {
                    self.emit.mov(32, R(RSCRATCH), val);
                    self.emit.and(32, R(RSCRATCH), Imm32(mask));
                    self.emit.or(32, R(RCPSR), R(RSCRATCH));
                }
            } else {
                let e = &mut self.emit;
                e.mov(32, R(RSCRATCH2), Imm32(mask));
                e.mov(32, R(RSCRATCH3), R(RSCRATCH2));
                e.and(32, R(RSCRATCH3), Imm32(0xFFFF_FF00));
                e.mov(32, R(RSCRATCH), R(RCPSR));
                e.and(32, R(RSCRATCH), Imm8(0x1F));
                e.cmp(32, R(RSCRATCH), Imm8(0x10));
                e.cmovcc(32, RSCRATCH2, R(RSCRATCH3), CC_E);

                e.mov(32, R(RSCRATCH3), R(RCPSR));

                // I need you ANDN
                e.mov(32, R(RSCRATCH), R(RSCRATCH2));
                e.not(32, R(RSCRATCH));
                e.and(32, R(RCPSR), R(RSCRATCH));

                e.and(32, R(RSCRATCH2), val);
                e.or(32, R(RCPSR), R(RSCRATCH2));

                self.push_regs(true, true, true);

                let e = &mut self.emit;
                e.mov(32, R(ABI_PARAM3), R(RCPSR));
                e.mov(32, R(ABI_PARAM2), R(RSCRATCH3));
                e.mov(64, R(ABI_PARAM1), R(RCPU));
                if self.num == 0 {
                    e.call_abs(func!(update_mode_trampoline::<Armv5>));
                } else {
                    e.call_abs(func!(update_mode_trampoline::<Armv4>));
                }

                self.pop_regs(true, true);
            }
        }
    }

    fn load_cpsr(&mut self) {
        assert!(!self.cpsr_dirty, "JIT bug: CPSR is dirty");

        self.emit.mov(32, R(RCPSR), MDisp(RCPU, arm_offset!(cpsr)));
    }

    fn save_cpsr(&mut self, flag_clean: bool) {
        if self.cpsr_dirty {
            self.emit.mov(32, MDisp(RCPU, arm_offset!(cpsr)), R(RCPSR));
            if flag_clean {
                self.cpsr_dirty = false;
            }
        }
    }

    /// Invalidates `RSCRATCH` and `RSCRATCH3`.
    fn check_condition(&mut self, cond: u32) -> FixupBranch {
        let e = &mut self.emit;
        if cond >= 0x8 {
            e.mov(32, R(RSCRATCH3), R(RCPSR));
            e.shr(32, R(RSCRATCH3), Imm8(28));
            e.mov(32, R(RSCRATCH), Imm32(1));
            e.shl(32, R(RSCRATCH), R(RSCRATCH3));
            e.test(32, R(RSCRATCH), Imm32(CONDITION_TABLE[cond as usize]));

            e.j_cc(CC_Z)
        } else {
            // could have used a LUT, but then where would be the fun?
            let bit = 28u32
                .wrapping_add(((!(cond >> 1) & 1) << 1) | (((cond >> 2) & 1) ^ ((cond >> 1) & 1)));
            e.test(32, R(RCPSR), Imm32(1 << bit));

            e.j_cc(if cond & 1 != 0 { CC_NZ } else { CC_Z })
        }
    }

    fn nop(&mut self) {}

    fn comp_special_branch_behaviour(&mut self, taken: bool) {
        let flags = self.cur_instr.branch_flags;
        if taken && flags & BRANCH_IDLE_BRANCH != 0 {
            self.emit.or(8, MDisp(RCPU, arm_offset!(idle_loop)), Imm8(0x1));
        }

        if (flags & BRANCH_FOLLOW_COND_NOT_TAKEN != 0 && taken)
            || (flags & BRANCH_FOLLOW_COND_TAKEN != 0 && !taken)
        {
            self.reg_cache.prepare_exit(&mut self.emit);

            if self.constant_cycles != 0 {
                self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), Imm32(self.constant_cycles));
            }
            self.emit.jmp_abs(self.arm_ret);
        }
    }

    /// `Compiler::CompileBlock`.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    pub fn compile_block(
        &mut self,
        cpu: *mut Arm,
        num: u32,
        thumb: bool,
        instrs: &[FetchedInstr],
        literal_optimizations: bool,
        fast_memory: bool,
        invalid_literals: &[u32],
    ) -> JitBlockEntry {
        self.constant_cycles = 0;
        self.thumb = thumb;
        self.num = num;
        self.code_region = instrs[0].addr >> 24;
        self.cur_cpu = cpu;
        // CPSR might have been modified in a previous block
        self.cpsr_dirty = false;
        self.literal_optimizations = literal_optimizations;
        self.fast_memory = fast_memory;
        self.pending_patches.clear();
        self.invalid_literals.clear();
        self.invalid_literals.extend_from_slice(invalid_literals);

        self.emit.begin();

        self.instrs.clear();
        self.instrs.extend_from_slice(instrs);
        self.reg_cache = RegisterCache::new(instrs.len(), false);

        let count = instrs.len();
        for i in 0..count {
            self.cur_instr = self.instrs[i];
            self.r15 = self.cur_instr.addr.wrapping_add(if thumb { 4 } else { 8 });
            self.code_region = self.r15 >> 24;

            self.exit = i == count.wrapping_sub(1)
                || self.cur_instr.branch_flags & BRANCH_FOLLOW_COND_NOT_TAKEN != 0;

            let kind = self.cur_instr.info.kind;
            let comp = if thumb { t_comp(kind) } else { a_comp(kind) };

            let is_conditional =
                if thumb { kind == info::TK_BCOND } else { self.cur_instr.cond() < 0xE };
            if comp.is_none()
                || self.cur_instr.branch_flags & BRANCH_FOLLOW_COND_TAKEN != 0
                || (i == count.wrapping_sub(1)
                    && (!self.cur_instr.info.branches() || is_conditional))
            {
                self.emit.mov(32, MDisp(RCPU, reg_offset(15)), Imm32(self.r15));
                if comp.is_none() {
                    self.emit.mov(
                        32,
                        MDisp(RCPU, arm_offset!(code_cycles)),
                        Imm32(u32::from(self.cur_instr.code_cycles)),
                    );
                    self.emit.mov(
                        32,
                        MDisp(RCPU, arm_offset!(cur_instr)),
                        Imm32(self.cur_instr.instr),
                    );

                    self.save_cpsr(true);
                }
            }

            if comp.is_some() {
                self.reg_cache.prepare(&mut self.emit, self.r15, &self.instrs, thumb, i);
            } else {
                self.reg_cache.flush(&mut self.emit);
            }

            if thumb {
                match comp {
                    None => {
                        self.emit.mov(64, R(ABI_PARAM1), R(RCPU));
                        self.emit.call_abs(self.interpret_thumb_func());
                    }
                    Some(comp) => comp(self),
                }
            } else {
                let cond = self.cur_instr.cond();
                if kind == info::AK_BLX_IMM {
                    match comp {
                        Some(comp) => comp(self),
                        None => {
                            self.emit.mov(64, R(ABI_PARAM1), R(RCPU));
                            let blx = if num == 0 {
                                func!(interpret_blx_imm::<Armv5>)
                            } else {
                                func!(interpret_blx_imm::<Armv4>)
                            };
                            self.emit.call_abs(blx);
                        }
                    }
                } else if cond == 0xF {
                    self.comp_add_cycles_c(false);
                } else {
                    self.irregular_cycles = comp.is_none();

                    let skip_execute = (cond < 0xE).then(|| self.check_condition(cond));

                    match comp {
                        None => {
                            self.emit.mov(64, R(ABI_PARAM1), R(RCPU));
                            self.emit.call_abs(self.interpret_arm_func(kind));
                        }
                        Some(comp) => comp(self),
                    }

                    self.comp_special_branch_behaviour(true);

                    if let Some(skip_execute) = skip_execute {
                        if self.irregular_cycles
                            || self.cur_instr.branch_flags & BRANCH_FOLLOW_COND_TAKEN != 0
                        {
                            let skip_failed = self.emit.j();
                            self.emit.set_jump_target(skip_execute);

                            self.comp_add_cycles_c(true);

                            self.comp_special_branch_behaviour(false);

                            self.emit.set_jump_target(skip_failed);
                        } else {
                            self.emit.set_jump_target(skip_execute);
                        }
                    }
                }
            }

            if comp.is_none() {
                self.load_cpsr();
            }
        }

        self.reg_cache.flush(&mut self.emit);

        if self.constant_cycles != 0 {
            self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), Imm32(self.constant_cycles));
        }
        self.emit.jmp_abs(self.arm_ret);

        let entry = self.write_code();
        let base = entry as usize;
        let at = |emit: &Emitter, mark: Mark| base.wrapping_add(emit.mark_offset(mark) as usize);
        for patch in std::mem::take(&mut self.pending_patches) {
            let access = at(&self.emit, patch.access);
            let start = at(&self.emit, patch.start);
            let end = at(&self.emit, patch.end);
            let patch_func = match patch.func {
                PatchFunc::At(func) => func,
                PatchFunc::Here(mark) => at(&self.emit, mark) as u64,
            };
            self.load_store_patches.insert(
                access,
                LoadStorePatch {
                    patch_func,
                    offset: start.wrapping_sub(access).cast_signed(),
                    size: end.wrapping_sub(start),
                },
            );
        }
        entry
    }

    fn add_cycles(&mut self, constant: bool, cycles: i32) {
        if constant {
            self.constant_cycles = self.constant_cycles.wrapping_add_signed(cycles);
        } else {
            self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), Imm8(cycles as u8));
        }
    }

    fn code_cycles9(&self) -> i32 {
        if self.r15 & 0x2 != 0 { 0 } else { i32::from(self.cur_instr.code_cycles) }
    }

    fn comp_add_cycles_c(&mut self, force_non_constant: bool) {
        let cycles = if self.num != 0 {
            self.arm7_mem_timing(if self.thumb { 1 } else { 3 })
        } else {
            self.code_cycles9()
        };

        let conditional = !self.thumb && self.cur_instr.cond() < 0xE;
        self.add_cycles(!(conditional || force_non_constant), cycles);
    }

    fn comp_add_cycles_ci(&mut self, i: u32) {
        let cycles = if self.num != 0 {
            self.arm7_mem_timing(if self.thumb { 0 } else { 2 })
        } else {
            self.code_cycles9()
        }
        .wrapping_add_unsigned(i);

        let conditional = !self.thumb && self.cur_instr.cond() < 0xE;
        self.add_cycles(!conditional, cycles);
    }

    fn comp_add_cycles_ci_reg(&mut self, i: X64Reg, add: i32) {
        let cycles = if self.num != 0 {
            self.arm7_mem_timing(if self.thumb { 0 } else { 2 })
        } else {
            self.code_cycles9()
        };

        if !self.thumb && self.cur_instr.cond() < 0xE {
            self.emit.lea(32, RSCRATCH, MDisp(i, add.wrapping_add(cycles)));
            self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), R(RSCRATCH));
        } else {
            self.constant_cycles = self.constant_cycles.wrapping_add_signed(cycles);
            self.emit.add(32, MDisp(RCPU, arm_offset!(cycles)), R(i));
        }
    }

    fn comp_add_cycles_cdi(&mut self) {
        if self.num == 0 {
            self.comp_add_cycles_cd();
        } else {
            self.irregular_cycles = true;

            let mut num_c = self.arm7_mem_timing(if self.thumb { 0 } else { 2 });
            let mut num_d = i32::from(self.cur_instr.data_cycles);

            let cycles = if self.cur_instr.data_region >> 24 == 0x02 {
                // mainRAM
                if self.code_region == 0x02 {
                    num_c.wrapping_add(num_d)
                } else {
                    num_c = num_c.wrapping_add(1);
                    num_c.wrapping_add(num_d).wrapping_sub(3).max(num_c.max(num_d))
                }
            } else if self.code_region == 0x02 {
                num_d = num_d.wrapping_add(1);
                num_c.wrapping_add(num_d).wrapping_sub(3).max(num_c.max(num_d))
            } else {
                num_c.wrapping_add(num_d).wrapping_add(1)
            };

            let conditional = !self.thumb && self.cur_instr.cond() < 0xE;
            self.add_cycles(!conditional, cycles);
        }
    }

    fn comp_add_cycles_cd(&mut self) {
        let cycles;
        if self.num == 0 {
            let num_c = self.code_cycles9();
            let num_d = i32::from(self.cur_instr.data_cycles);

            //if (DataRegion != CodeRegion)
            cycles = num_c.wrapping_add(num_d).wrapping_sub(6).max(num_c.max(num_d));

            self.irregular_cycles = cycles != num_c;
        } else {
            let num_c = self.arm7_mem_timing(if self.thumb { 0 } else { 2 });
            let num_d = i32::from(self.cur_instr.data_cycles);

            // melonDS shifts by 4 here where the other checks shift by 24
            cycles = if self.cur_instr.data_region >> 4 == 0x02 {
                if self.code_region == 0x02 {
                    num_c.wrapping_add(num_d)
                } else {
                    num_c.wrapping_add(num_d).wrapping_sub(3).max(num_c.max(num_d))
                }
            } else if self.code_region == 0x02 {
                num_c.wrapping_add(num_d).wrapping_sub(3).max(num_c.max(num_d))
            } else {
                num_c.wrapping_add(num_d)
            };

            self.irregular_cycles = true;
        }

        let non_constant = self.irregular_cycles && !self.thumb && self.cur_instr.cond() < 0xE;
        self.add_cycles(!non_constant, cycles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kinds_compile_as_melonds_lists_them() {
        let compiled = (0..info::AK_COUNT).filter(|&kind| a_comp(kind).is_some()).count();
        // 349 kinds, of which the SMLAxy family (5), the saturating adds (4),
        // LDRD/STRD (8), SWP/SWPB, UNK, MCR, MRC and SVC are interpreted
        assert_eq!(compiled, 349 - 5 - 4 - 8 - 2 - 1 - 3);
        let compiled = (0..info::TK_COUNT).filter(|&kind| t_comp(kind).is_some()).count();
        assert_eq!(compiled, 63 - 2);
    }
}
