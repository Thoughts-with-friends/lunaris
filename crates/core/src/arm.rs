//! `ARM.cpp` / `ARM.h`: the two CPUs and their main loops.
//!
//! ```text
//!            trait ArmCpu            what melonDS makes virtual in `ARM`
//!           /            \
//!   Armv5 (ARM9)      Armv4 (ARM7)   bus, TCM/PU, cycle counting
//!           \            /
//!              Arm                   registers, reached through Deref
//! ```
//!
//! The interpreter is generic over `ArmCpu`, so those calls are static.

use std::{
    marker::PhantomPinned,
    mem::swap,
    ops::{Deref, DerefMut},
};

use crate::{
    arm_interpreter::{InstrTable, branch::a_blx_imm},
    debug::{
        GdbArgs,
        gdb_arch::Register,
        gdb_stub::{GdbStub, StubCallbacks, StubState, TgtStatus},
    },
    logging::{error, info, warn},
    mem::{DTCM_PHYSICAL_SIZE, HeapMem, ITCM_PHYSICAL_SIZE, MemRegion, boxed_array},
    nds::{IRQ_VBLANK, NdsPtr},
    platform::StopReason,
    savestate::Savestate,
};

pub const CPSR_N: u32 = 1 << 31;
pub const CPSR_Z: u32 = 1 << 30;
pub const CPSR_C: u32 = 1 << 29;
pub const CPSR_V: u32 = 1 << 28;
pub const CPSR_Q: u32 = 1 << 27;
pub const CPSR_THUMB: u32 = 1 << 5;

// instruction timing notes
//
// * simple instruction: 1S (code)
// * LDR: 1N+1N+1I (code/data/internal)
// * STR: 1N+1N (code/data)
// * LDM: 1N+1N+(n-1)S+1I
// * STM: 1N+1N+(n-1)S
// * MUL/etc: 1N+xI (code/internal)
// * branch: 1N+1S (code/code) (pipeline refill)
//
// MUL/MLA seems to take 1I on ARM9

/// Bit `cpsr >> 28` of the entry says whether the condition holds.
pub(crate) static CONDITION_TABLE: [u32; 16] = [
    0xF0F0, // EQ
    0x0F0F, // NE
    0xCCCC, // CS
    0x3333, // CC
    0xFF00, // MI
    0x00FF, // PL
    0xAAAA, // VS
    0x5555, // VC
    0x0C0C, // HI
    0xF3F3, // LS
    0xAA55, // GE
    0x55AA, // LT
    0x0A05, // GT
    0xF5FA, // LE
    0xFFFF, // AL
    0x0000, // NE
];

/// What both CPUs have.
pub struct Arm {
    pub nds: NdsPtr,

    pub cycles: i32,
    /// 1 = until an interrupt, 2 = until the current event is over, 4 = DSi
    /// soft reset.
    pub halted: u8,
    /// An interrupt is waiting.
    pub irq: bool,
    /// The JIT found the block to be an idle loop; with `halted` and `irq`,
    /// melonDS's `StopExecution`.
    pub idle_loop: u8,

    pub code_region: u32,
    pub code_cycles: i32,
    pub data_region: u32,
    pub data_cycles: i32,

    pub r: [u32; 16],
    pub cpsr: u32,
    /// R8-R14, then SPSR.
    pub r_fiq: [u32; 8],
    /// R13, R14, SPSR; likewise below.
    pub r_svc: [u32; 3],
    pub r_abt: [u32; 3],
    pub r_irq: [u32; 3],
    pub r_und: [u32; 3],
    pub cur_instr: u32,
    pub next_instr: [u32; 2],

    pub exception_base: u32,
    pub code_mem: MemRegion,

    /// The JIT's block table for the memory the code runs from, and the
    /// address range it covers.
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub fast_block_lookup: *mut u64,
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub fast_block_lookup_start: u32,
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub fast_block_lookup_size: u32,

    /// The GDB stub, once [`ArmCpu::set_gdb_args`] gave it a port.
    pub gdb_stub: Option<Box<GdbStub>>,
    pub break_on_startup: bool,
    pub is_single_step: bool,
    pub break_req: bool,

    _pin: PhantomPinned,
}

impl Arm {
    const fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            cycles: 0,
            halted: 0,
            irq: false,
            idle_loop: 0,
            code_region: 0,
            code_cycles: 0,
            data_region: 0,
            data_cycles: 0,
            r: [0; 16],
            cpsr: 0,
            r_fiq: [0; 8],
            r_svc: [0; 3],
            r_abt: [0; 3],
            r_irq: [0; 3],
            r_und: [0; 3],
            cur_instr: 0,
            next_instr: [0; 2],
            exception_base: 0,
            code_mem: MemRegion::NONE,
            #[cfg(all(feature = "jit", target_arch = "x86_64"))]
            fast_block_lookup: std::ptr::null_mut(),
            #[cfg(all(feature = "jit", target_arch = "x86_64"))]
            fast_block_lookup_start: 0,
            #[cfg(all(feature = "jit", target_arch = "x86_64"))]
            fast_block_lookup_size: 0,
            gdb_stub: None,
            break_on_startup: false,
            is_single_step: false,
            break_req: false,
            _pin: PhantomPinned,
        }
    }

    pub const fn halt(&mut self, halt: u8) {
        if halt == 2 && self.halted == 1 {
            return;
        }
        self.halted = halt;
    }

    #[inline(always)]
    #[must_use]
    pub const fn check_condition(&self, code: u32) -> bool {
        code == 0xE || CONDITION_TABLE[(code & 0xF) as usize].wrapping_shr(self.cpsr >> 28) & 1 != 0
    }

    /// Register number in the instruction's 4-bit field at `shift`.
    #[inline(always)]
    #[must_use]
    pub const fn reg_id(&self, shift: u32) -> usize {
        (self.cur_instr.wrapping_shr(shift) & 0xF) as usize
    }

    /// The same, for THUMB's 3-bit fields.
    #[inline(always)]
    #[must_use]
    pub const fn lo_reg_id(&self, shift: u32) -> usize {
        (self.cur_instr.wrapping_shr(shift) & 0x7) as usize
    }

    #[inline(always)]
    #[must_use]
    pub const fn instr_bit(&self, bit: u32) -> bool {
        self.cur_instr.wrapping_shr(bit) & 1 != 0
    }

    #[inline(always)]
    #[must_use]
    pub const fn carry(&self) -> u32 {
        (self.cpsr >> 29) & 1
    }

    #[inline(always)]
    pub const fn set_c(&mut self, c: bool) {
        self.cpsr = (self.cpsr & !CPSR_C) | ((c as u32) << 29);
    }

    /// N and Z from a result.
    #[inline(always)]
    pub const fn set_nz(&mut self, res: u32) {
        self.cpsr = (self.cpsr & !(CPSR_N | CPSR_Z)) | (res & CPSR_N) | (((res == 0) as u32) << 30);
    }

    #[inline(always)]
    pub const fn set_nzcv(&mut self, res: u32, c: bool, v: bool) {
        self.set_nz(res);
        self.cpsr = (self.cpsr & !(CPSR_C | CPSR_V)) | ((c as u32) << 29) | ((v as u32) << 28);
    }

    /// SPSR of the current mode, if it has one.
    pub const fn spsr_mut(&mut self) -> Option<&mut u32> {
        match self.cpsr & 0x1F {
            0x11 => Some(&mut self.r_fiq[7]),
            0x12 => Some(&mut self.r_irq[2]),
            0x13 => Some(&mut self.r_svc[2]),
            0x14..=0x17 => Some(&mut self.r_abt[2]),
            0x18..=0x1B => Some(&mut self.r_und[2]),
            _ => None,
        }
    }

    /// Exchanges the visible registers with the bank of `mode`.
    fn swap_bank(&mut self, mode: u32) {
        let bank = match mode & 0x1F {
            0x11 => {
                self.r[8..15].swap_with_slice(&mut self.r_fiq[..7]);
                return;
            }
            0x12 => &mut self.r_irq,
            0x13 => &mut self.r_svc,
            0x17 => &mut self.r_abt,
            0x1B => &mut self.r_und,
            _ => return,
        };
        swap(&mut self.r[13], &mut bank[0]);
        swap(&mut self.r[14], &mut bank[1]);
    }

    #[inline(always)]
    pub const fn add_cycles(&mut self, cycles: i32) {
        self.cycles = self.cycles.wrapping_add(cycles);
    }

    /// Shifts the prefetched instructions along; the caller fetches the new
    /// second one.
    #[inline(always)]
    const fn advance_pipeline(&mut self, size: u32) {
        self.r[15] = self.r[15].wrapping_add(size);
        self.cur_instr = self.next_instr[0];
        self.next_instr[0] = self.next_instr[1];
    }
}

#[inline(always)]
fn parallel_cycles(num_c: i32, num_d: i32, overlap: i32) -> i32 {
    num_c.wrapping_add(num_d).wrapping_sub(overlap).max(num_c).max(num_d)
}

/// The operations in which the CPUs differ.
///
/// Data reads give `None` after a data abort. By then the abort has switched
/// register banks, so melonDS's destination pointer would write to the wrong
/// bank; callers leave the register alone.
pub trait ArmCpu: DerefMut<Target = Arm> + StubCallbacks + Sized + 'static {
    /// 0 = ARM9, 1 = ARM7.
    const NUM: u32;
    /// `NUM` as it is in log messages.
    const NAME: u32 = if Self::NUM == 0 { 9 } else { 7 };

    fn fill_pipeline(&mut self);

    /// Bit 0 of `addr` selects THUMB, unless the state comes from SPSR.
    fn jump_to(&mut self, addr: u32, restore_cpsr: bool);

    fn data_read8(&mut self, addr: u32) -> Option<u32>;
    fn data_read16(&mut self, addr: u32) -> Option<u32>;
    fn data_read32(&mut self, addr: u32) -> Option<u32>;
    /// Sequential: adds to the cycles of the preceding access.
    fn data_read32s(&mut self, addr: u32) -> Option<u32>;
    fn data_write8(&mut self, addr: u32, val: u8);
    fn data_write16(&mut self, addr: u32, val: u16);
    fn data_write32(&mut self, addr: u32, val: u32);
    fn data_write32s(&mut self, addr: u32, val: u32);

    /// Code only.
    fn add_cycles_c(&mut self);
    /// Code and internal.
    fn add_cycles_ci(&mut self, num: i32);
    /// Code, data and internal: loads.
    fn add_cycles_cdi(&mut self);
    /// Code and data: stores.
    fn add_cycles_cd(&mut self);

    /// The CPU entered or left user mode.
    fn select_pu_map(&mut self, _user: bool) {}

    fn cp15_write(&mut self, _id: u32, _val: u32) {}

    fn cp15_read(&self, _id: u32) -> u32 {
        0
    }

    /// `ARM::SetGdbArgs`: `None` closes the stub.
    fn set_gdb_args(&mut self, gdb: Option<GdbArgs>) {
        if let Some(stub) = self.gdb_stub.as_mut() {
            stub.close();
        }
        if let Some(gdb) = gdb {
            let port = if Self::NUM != 0 { gdb.port_arm7 } else { gdb.port_arm9 };
            let mut stub = self.gdb_stub.take().unwrap_or_default();
            stub.init(Self::NAME, port);
            self.gdb_stub = Some(stub);
            self.break_on_startup =
                if Self::NUM != 0 { gdb.arm7_break_on_startup } else { gdb.arm9_break_on_startup };
        }
        self.is_single_step = false;
    }

    fn reset_common(&mut self) {
        self.cycles = 0;
        self.halted = 0;
        self.irq = false;

        self.is_single_step = false;
        self.break_req = false;

        self.r = [0; 16];
        self.cpsr = 0x0000_00D3;

        self.r_fiq = [0, 0, 0, 0, 0, 0, 0, 0x10];
        self.r_svc = [0, 0, 0x10];
        self.r_abt = [0, 0, 0x10];
        self.r_irq = [0, 0, 0x10];
        self.r_und = [0, 0, 0x10];

        self.exception_base = if Self::NUM == 0 { 0xFFFF_0000 } else { 0 };
        self.code_mem.mem = std::ptr::null_mut();

        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        {
            self.fast_block_lookup = std::ptr::null_mut();
            self.fast_block_lookup_start = 0;
            self.fast_block_lookup_size = 0;
        }

        // zorp
        let base = self.exception_base;
        self.jump_to(base, false);
    }

    fn do_savestate_common(&mut self, file: &mut Savestate) {
        file.section(if Self::NUM == 0 { b"ARM9" } else { b"ARM7" });

        file.var(&mut self.cycles);

        // hack to make save states compatible
        let mut halted = u32::from(self.halted);
        file.var(&mut halted);
        self.halted = halted as u8;

        file.var(&mut self.r);
        file.var(&mut self.cpsr);
        file.var(&mut self.r_fiq);
        file.var(&mut self.r_svc);
        file.var(&mut self.r_abt);
        file.var(&mut self.r_irq);
        file.var(&mut self.r_und);
        file.var(&mut self.cur_instr);
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if file.saving() && self.nds.jit.is_some() {
            // hack, the JIT doesn't really pipeline
            // but we still want JIT save states to be
            // loaded while running the interpreter
            self.fill_pipeline();
        }
        file.var(&mut self.next_instr);
        file.var(&mut self.exception_base);

        if !file.saving() {
            self.cpsr |= 0x10;
            self.r_fiq[7] |= 0x10;
            self.r_svc[2] |= 0x10;
            self.r_abt[2] |= 0x10;
            self.r_irq[2] |= 0x10;
            self.r_und[2] |= 0x10;
        }
    }

    fn restore_cpsr(&mut self) {
        let old = self.cpsr;
        if let Some(spsr) = self.spsr_mut() {
            self.cpsr = *spsr;
        } else {
            warn!(
                "!! attempt to restore CPSR under bad mode {:02X}, {:08X}",
                old & 0x1F,
                self.r[15]
            );
        }
        self.cpsr |= 0x10;

        let new = self.cpsr;
        self.update_mode(old, new, false);
    }

    /// Switches register banks. `phony` is for LDM/STM with user registers,
    /// which keep the current mode's access rights.
    fn update_mode(&mut self, old: u32, new: u32, phony: bool) {
        if (old ^ new) & 0x1F == 0 {
            return;
        }
        self.swap_bank(old);
        self.swap_bank(new);
        if !phony {
            self.select_pu_map(new & 0x1F == 0x10);
        }
    }

    /// Replaces CPSR's bits in `mask` by `mode`, returning the old CPSR.
    fn enter_mode(&mut self, mask: u32, mode: u32) -> u32 {
        let old = self.cpsr;
        self.cpsr = (old & !mask) | mode;
        let new = self.cpsr;
        self.update_mode(old, new, false);
        old
    }

    fn jump_to_exception(&mut self, vector: u32) {
        let addr = self.exception_base.wrapping_add(vector);
        self.jump_to(addr, false);
    }

    fn trigger_irq(&mut self) {
        if self.cpsr & 0x80 != 0 {
            return;
        }
        let old = self.enter_mode(0xFF, 0xD2);
        self.r_irq[2] = old;
        self.r[14] = self.r[15].wrapping_add(if old & CPSR_THUMB != 0 { 2 } else { 0 });
        self.jump_to_exception(0x18);

        // ARDS cheat support
        // normally, those work by hijacking the ARM7 VBlank handler
        if Self::NUM == 1 && self.nds.if_[1] & self.nds.ie[1] & (1 << IRQ_VBLANK) != 0 {
            self.nds.ar_engine.run_cheats();
        }
    }
}

/// ARM946E-S, the ARM9. Its TCM, protection unit and data accesses are in
/// `cp15.rs`.
///
/// `repr(C)` with `arm` first, as for [`Armv4`]: the JIT's generated code
/// reaches the registers of either CPU at the same offsets.
#[repr(C)]
pub struct Armv5 {
    pub arm: Arm,

    pub cp15_control: u32,
    pub rng_seed: u32,
    pub trace_process_id: u32,
    pub dtcm_setting: u32,
    pub itcm_setting: u32,

    pub itcm_size: u32,
    pub dtcm_base: u32,
    pub dtcm_mask: u32,
    pub region_code_cycles: i32,

    pub itcm: Box<[u8; ITCM_PHYSICAL_SIZE]>,
    pub dtcm: HeapMem,

    pub icache: Box<[u8; 0x2000]>,
    pub icache_tags: [u32; 256],
    pub icache_count: [u8; 64],

    pub pu_code_cacheable: u32,
    pub pu_data_cacheable: u32,
    pub pu_data_cache_write: u32,
    pub pu_code_rw: u32,
    pub pu_data_rw: u32,
    pub pu_region: [u32; 8],

    /// Access rights per 4 KiB page:
    /// 0=dataR 1=dataW 2=codeR 4=datacache 5=datawrite 6=codecache
    pub pu_priv_map: Box<[u8; 0x10_0000]>,
    pub pu_user_map: Box<[u8; 0x10_0000]>,
    /// The one of the two that applies now.
    pub pu_user: bool,

    /// code/16N/32N/32S
    pub mem_timings: Box<[[u8; 4]; 0x10_0000]>,
}

impl Deref for Armv5 {
    type Target = Arm;
    #[inline(always)]
    fn deref(&self) -> &Arm {
        &self.arm
    }
}

impl DerefMut for Armv5 {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Arm {
        &mut self.arm
    }
}

impl Armv5 {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        Self {
            arm: Arm::new(nds),
            cp15_control: 0,
            rng_seed: 0,
            trace_process_id: 0,
            dtcm_setting: 0,
            itcm_setting: 0,
            itcm_size: 0,
            dtcm_base: 0,
            dtcm_mask: 0,
            region_code_cycles: 0,
            itcm: boxed_array(0),
            dtcm: HeapMem::new(DTCM_PHYSICAL_SIZE),
            icache: boxed_array(0),
            icache_tags: [0; 256],
            icache_count: [0; 64],
            pu_code_cacheable: 0,
            pu_data_cacheable: 0,
            pu_data_cache_write: 0,
            pu_code_rw: 0,
            pu_data_rw: 0,
            pu_region: [0; 8],
            pu_priv_map: boxed_array(0),
            pu_user_map: boxed_array(0),
            pu_user: false,
            mem_timings: boxed_array([0; 4]),
        }
    }

    pub fn reset(&mut self) {
        self.pu_user = false;
        self.reset_common();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        self.do_savestate_common(file);
        if !file.saving() {
            let pc = self.r[15];
            self.setup_code_mem(pc); // should fix it
            self.region_code_cycles = i32::from(self.mem_timings[(pc >> 12) as usize][0]);
            self.pu_user = self.cpsr & 0x1F == 0x10;
        }
        self.cp15_do_savestate(file);
    }

    /// Access rights of the page `addr` is on.
    #[inline(always)]
    #[must_use]
    pub fn pu_rights(&self, addr: u32) -> u8 {
        let map = if self.pu_user { &self.pu_user_map } else { &self.pu_priv_map };
        map[(addr >> 12) as usize]
    }

    fn setup_code_mem(&mut self, addr: u32) {
        self.code_mem = self.nds.arm9_get_mem_region(addr, false).unwrap_or(MemRegion::NONE);
    }

    /// Fetches and counts the cycles.
    fn fetch(&mut self, addr: u32, branch: bool) -> u32 {
        let instr = self.code_read32(addr, branch);
        let cycles = self.code_cycles;
        self.add_cycles(cycles);
        instr
    }

    fn prefetch_abort(&mut self) {
        warn!("ARM9: prefetch abort ({:08X})", self.r[15]);

        let old = self.enter_mode(0xBF, 0x97);

        // this shouldn't happen, but if it does, we're stuck in some nasty endless loop
        // so better take care of it
        if self.pu_rights(self.exception_base) & 0x04 == 0 {
            error!("!!!!! EXCEPTION REGION NOT EXECUTABLE. THIS IS VERY BAD!!");
            self.nds.stop(StopReason::BadExceptionRegion);
            return;
        }

        self.r_abt[2] = old;
        self.r[14] = self.r[15].wrapping_add(if old & CPSR_THUMB != 0 { 2 } else { 0 });
        self.jump_to_exception(0x0C);
    }

    pub(crate) fn data_abort(&mut self) {
        warn!("ARM9: data abort ({:08X})", self.r[15]);

        let old = self.enter_mode(0xBF, 0x97);
        self.r_abt[2] = old;
        self.r[14] = self.r[15].wrapping_add(if old & CPSR_THUMB != 0 { 4 } else { 0 });
        self.jump_to_exception(0x10);
    }

    /// Code cycles, which the second THUMB half of a word does not cost.
    #[inline(always)]
    fn code_fetch_cycles(&self) -> i32 {
        if self.r[15] & 0x2 != 0 { 0 } else { self.code_cycles }
    }

    /// Runs until `arm9_target`; `GDB` is melonDS's `InterpreterGDB` mode.
    pub fn execute<const GDB: bool>(&mut self) {
        if GDB {
            gdb_check_b(self);
        }

        let mut nds = self.nds;

        if self.halted != 0 {
            if self.halted == 2 {
                self.halted = 0;
            } else if nds.halt_interrupted(0) {
                self.halted = 0;
                if nds.ime[0] & 0x1 != 0 {
                    self.trigger_irq();
                }
            } else {
                nds.arm9_timestamp = nds.arm9_target;
                return;
            }
        }

        while nds.arm9_timestamp < nds.arm9_target {
            if self.cpsr & CPSR_THUMB != 0 {
                if GDB {
                    gdb_check_c(self);
                }

                // prefetch
                self.advance_pipeline(2);
                if self.r[15] & 0x2 != 0 {
                    self.next_instr[1] >>= 16;
                    self.code_cycles = 0;
                } else {
                    self.next_instr[1] = self.code_read32(self.arm.r[15], false);
                }

                let icode = (self.cur_instr >> 6) & 0x3FF;
                InstrTable::<Self>::THUMB[icode as usize](self);
            } else {
                if GDB {
                    gdb_check_c(self);
                }

                // prefetch
                self.advance_pipeline(4);
                self.next_instr[1] = self.code_read32(self.arm.r[15], false);

                if self.check_condition(self.cur_instr >> 28) {
                    let icode = ((self.cur_instr >> 4) & 0xF) | ((self.cur_instr >> 16) & 0xFF0);
                    InstrTable::<Self>::ARM[icode as usize](self);
                } else if self.cur_instr & 0xFE00_0000 == 0xFA00_0000 {
                    a_blx_imm(self);
                } else {
                    self.add_cycles_c();
                }
            }

            // TODO optimize this shit!!!
            if self.halted != 0 {
                if self.halted == 1 && nds.arm9_timestamp < nds.arm9_target {
                    nds.arm9_timestamp = nds.arm9_target;
                }
                break;
            }
            if self.irq {
                self.trigger_irq();
            }

            nds.arm9_timestamp = nds.arm9_timestamp.wrapping_add_signed(self.cycles.into());
            self.cycles = 0;
        }

        if self.halted == 2 {
            self.halted = 0;
        }
    }
}

impl ArmCpu for Armv5 {
    const NUM: u32 = 0;

    fn fill_pipeline(&mut self) {
        let pc = self.r[15];
        self.setup_code_mem(pc);

        self.next_instr = if self.cpsr & CPSR_THUMB == 0 {
            [self.code_read32(pc.wrapping_sub(4), false), self.code_read32(pc, false)]
        } else if pc.wrapping_sub(2) & 0x2 != 0 {
            [self.code_read32(pc.wrapping_sub(4), false) >> 16, self.code_read32(pc, false)]
        } else {
            let both = self.code_read32(pc.wrapping_sub(2), false);
            [both, both >> 16]
        };
    }

    fn jump_to(&mut self, mut addr: u32, restore_cpsr: bool) {
        if restore_cpsr {
            self.restore_cpsr();
            addr = (addr & !1) | u32::from(self.cpsr & CPSR_THUMB != 0);
        }

        let old_region = self.r[15] >> 24;
        let new_region = addr >> 24;

        self.region_code_cycles = i32::from(self.mem_timings[(addr >> 12) as usize][0]);

        if addr & 0x1 != 0 {
            addr &= !0x1;
            self.r[15] = addr.wrapping_add(2);

            if new_region != old_region {
                self.setup_code_mem(addr);
            }

            // two-opcodes-at-once fetch
            // doesn't matter if we put garbage in the MSbs there
            if addr & 0x2 != 0 {
                self.next_instr[0] = self.fetch(addr.wrapping_sub(2), true) >> 16;
                self.next_instr[1] = self.fetch(addr.wrapping_add(2), false);
            } else {
                self.next_instr[0] = self.fetch(addr, true);
                self.next_instr[1] = self.next_instr[0] >> 16;
            }
            self.cpsr |= CPSR_THUMB;
        } else {
            addr &= !0x3;
            self.r[15] = addr.wrapping_add(4);

            if new_region != old_region {
                self.setup_code_mem(addr);
            }

            self.next_instr[0] = self.fetch(addr, true);
            self.next_instr[1] = self.fetch(addr.wrapping_add(4), false);
            self.cpsr &= !CPSR_THUMB;
        }

        if self.pu_rights(addr) & 0x04 == 0 {
            self.prefetch_abort();
            return;
        }

        self.nds.monitor_arm9_jump(addr);
    }

    fn data_read8(&mut self, addr: u32) -> Option<u32> {
        self.data_read::<u8>(addr)
    }

    fn data_read16(&mut self, addr: u32) -> Option<u32> {
        self.data_read::<u16>(addr)
    }

    fn data_read32(&mut self, addr: u32) -> Option<u32> {
        self.data_read::<u32>(addr)
    }

    fn data_read32s(&mut self, addr: u32) -> Option<u32> {
        Some(self.data_read_seq(addr))
    }

    fn data_write8(&mut self, addr: u32, val: u8) {
        self.data_write(addr, val);
    }

    fn data_write16(&mut self, addr: u32, val: u16) {
        self.data_write(addr, val);
    }

    fn data_write32(&mut self, addr: u32, val: u32) {
        self.data_write(addr, val);
    }

    fn data_write32s(&mut self, addr: u32, val: u32) {
        self.data_write_seq(addr, val);
    }

    #[inline(always)]
    fn add_cycles_c(&mut self) {
        // code only. always nonseq 32-bit for ARM9.
        let num_c = self.code_fetch_cycles();
        self.add_cycles(num_c);
    }

    #[inline(always)]
    fn add_cycles_ci(&mut self, num: i32) {
        let num_c = self.code_fetch_cycles();
        self.add_cycles(num_c.wrapping_add(num));
    }

    #[inline(always)]
    fn add_cycles_cdi(&mut self) {
        // LDR/LDM cycles. ARM9 seems to skip the internal cycle there.
        // TODO: ITCM data fetches shouldn't be parallelized, they say
        self.add_cycles_cd();
    }

    #[inline(always)]
    fn add_cycles_cd(&mut self) {
        // TODO: ITCM data fetches shouldn't be parallelized, they say
        let cycles = parallel_cycles(self.code_fetch_cycles(), self.data_cycles, 6);
        self.add_cycles(cycles);
    }

    fn select_pu_map(&mut self, user: bool) {
        self.pu_user = user;
    }

    fn cp15_write(&mut self, id: u32, val: u32) {
        Self::cp15_write(self, id, val);
    }

    fn cp15_read(&self, id: u32) -> u32 {
        Self::cp15_read(self, id)
    }
}

/// ARM7TDMI, the ARM7.
#[repr(C)]
pub struct Armv4 {
    pub arm: Arm,
}

impl Deref for Armv4 {
    type Target = Arm;
    #[inline(always)]
    fn deref(&self) -> &Arm {
        &self.arm
    }
}

impl DerefMut for Armv4 {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Arm {
        &mut self.arm
    }
}

// Columns of `arm7_mem_timings`.
const N16: usize = 0;
const S16: usize = 1;
const N32: usize = 2;
const S32: usize = 3;

impl Armv4 {
    #[must_use]
    pub const fn new(nds: NdsPtr) -> Self {
        Self { arm: Arm::new(nds) }
    }

    pub fn reset(&mut self) {
        self.reset_common();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        self.do_savestate_common(file);
        if !file.saving() {
            self.code_region = self.r[15] >> 24;
            self.code_cycles = (self.r[15] >> 15) as i32; // cheato
        }
    }

    #[inline(always)]
    fn timing(&self, addr: u32, kind: usize) -> i32 {
        i32::from(self.nds.arm7_mem_timings[(addr >> 15) as usize][kind])
    }

    /// Timing of the region the code runs in, whose index `code_cycles` holds.
    #[inline(always)]
    fn code_timing(&self, thumb: usize, arm: usize) -> i32 {
        let kind = if self.cpsr & CPSR_THUMB != 0 { thumb } else { arm };
        i32::from(self.nds.arm7_mem_timings[(self.code_cycles & 0x1_FFFF) as usize][kind])
    }

    #[inline(always)]
    fn nonseq_access(&mut self, addr: u32, kind: usize) {
        self.data_region = addr;
        self.data_cycles = self.timing(addr, kind);
    }

    #[inline(always)]
    fn seq_access(&mut self, addr: u32) {
        self.data_cycles = self.data_cycles.wrapping_add(self.timing(addr, S32));
    }

    /// Runs until `arm7_target`; `GDB` is melonDS's `InterpreterGDB` mode.
    pub fn execute<const GDB: bool>(&mut self) {
        if GDB {
            gdb_check_b(self);
        }

        let mut nds = self.nds;

        if self.halted != 0 {
            if self.halted == 2 {
                self.halted = 0;
            } else if nds.halt_interrupted(1) {
                self.halted = 0;
                if nds.ime[1] & 0x1 != 0 {
                    self.trigger_irq();
                }
            } else {
                nds.arm7_timestamp = nds.arm7_target;
                return;
            }
        }

        while nds.arm7_timestamp < nds.arm7_target {
            if self.cpsr & CPSR_THUMB != 0 {
                if GDB {
                    gdb_check_c(self);
                }

                // prefetch
                self.advance_pipeline(2);
                self.next_instr[1] = nds.arm7_read::<u16>(self.r[15]).into();

                let icode = (self.cur_instr >> 6) & 0x3FF;
                InstrTable::<Self>::THUMB[icode as usize](self);
            } else {
                if GDB {
                    gdb_check_c(self);
                }

                // prefetch
                self.advance_pipeline(4);
                self.next_instr[1] = nds.arm7_read(self.r[15]);

                if self.check_condition(self.cur_instr >> 28) {
                    let icode = ((self.cur_instr >> 4) & 0xF) | ((self.cur_instr >> 16) & 0xFF0);
                    InstrTable::<Self>::ARM[icode as usize](self);
                } else {
                    self.add_cycles_c();
                }
            }

            // TODO optimize this shit!!!
            if self.halted != 0 {
                if self.halted == 1 && nds.arm7_timestamp < nds.arm7_target {
                    nds.arm7_timestamp = nds.arm7_target;
                }
                break;
            }
            if self.irq {
                self.trigger_irq();
            }

            nds.arm7_timestamp = nds.arm7_timestamp.wrapping_add_signed(self.cycles.into());
            self.cycles = 0;
        }

        if self.halted == 2 {
            self.halted = 0;
        }

        if self.halted == 4 {
            debug_assert_eq!(nds.console_type, 1);
            nds.soft_reset();
            self.halted = 2;
        }
    }
}

impl ArmCpu for Armv4 {
    const NUM: u32 = 1;

    fn fill_pipeline(&mut self) {
        let pc = self.r[15];
        let mut nds = self.nds;
        self.next_instr = if self.cpsr & CPSR_THUMB != 0 {
            [nds.arm7_read::<u16>(pc.wrapping_sub(2)).into(), nds.arm7_read::<u16>(pc).into()]
        } else {
            [nds.arm7_read(pc.wrapping_sub(4)), nds.arm7_read(pc)]
        };
    }

    fn jump_to(&mut self, mut addr: u32, restore_cpsr: bool) {
        if restore_cpsr {
            self.restore_cpsr();
            addr = (addr & !1) | u32::from(self.cpsr & CPSR_THUMB != 0);
        }

        self.code_region = addr >> 24;
        self.code_cycles = (addr >> 15) as i32; // cheato
        let timings = self.nds.arm7_mem_timings[(addr >> 15) as usize].map(i32::from);

        if addr & 0x1 != 0 {
            addr &= !0x1;
            self.r[15] = addr.wrapping_add(2);

            self.next_instr[0] = self.nds.arm7_read::<u16>(addr).into();
            self.next_instr[1] = self.nds.arm7_read::<u16>(addr.wrapping_add(2)).into();
            self.add_cycles(timings[N16].wrapping_add(timings[S16]));
            self.cpsr |= CPSR_THUMB;
        } else {
            addr &= !0x3;
            self.r[15] = addr.wrapping_add(4);

            self.next_instr[0] = self.nds.arm7_read(addr);
            self.next_instr[1] = self.nds.arm7_read(addr.wrapping_add(4));
            self.add_cycles(timings[N32].wrapping_add(timings[S32]));
            self.cpsr &= !CPSR_THUMB;
        }
    }

    fn data_read8(&mut self, addr: u32) -> Option<u32> {
        let val = self.nds.arm7_read::<u8>(addr);
        self.nonseq_access(addr, N16);
        Some(val.into())
    }

    fn data_read16(&mut self, addr: u32) -> Option<u32> {
        let val = self.nds.arm7_read::<u16>(addr);
        self.nonseq_access(addr & !1, N16);
        Some(val.into())
    }

    fn data_read32(&mut self, addr: u32) -> Option<u32> {
        let val = self.nds.arm7_read(addr);
        self.nonseq_access(addr & !3, N32);
        Some(val)
    }

    fn data_read32s(&mut self, addr: u32) -> Option<u32> {
        let val = self.nds.arm7_read(addr);
        self.seq_access(addr);
        Some(val)
    }

    fn data_write8(&mut self, addr: u32, val: u8) {
        self.nds.arm7_write(addr, val);
        self.nonseq_access(addr, N16);
    }

    fn data_write16(&mut self, addr: u32, val: u16) {
        self.nds.arm7_write(addr, val);
        self.nonseq_access(addr & !1, N16);
    }

    fn data_write32(&mut self, addr: u32, val: u32) {
        self.nds.arm7_write(addr, val);
        self.nonseq_access(addr & !3, N32);
    }

    fn data_write32s(&mut self, addr: u32, val: u32) {
        self.nds.arm7_write(addr, val);
        self.seq_access(addr);
    }

    #[inline(always)]
    fn add_cycles_c(&mut self) {
        // code only. this code fetch is sequential.
        let cycles = self.code_timing(S16, S32);
        self.add_cycles(cycles);
    }

    #[inline(always)]
    fn add_cycles_ci(&mut self, num: i32) {
        // code+internal. results in a nonseq code fetch.
        let cycles = self.code_timing(N16, N32).wrapping_add(num);
        self.add_cycles(cycles);
    }

    fn add_cycles_cdi(&mut self) {
        // LDR/LDM cycles.
        let num_c = self.code_timing(N16, N32);
        let num_d = self.data_cycles;

        let cycles = match (self.data_region >> 24 == 0x02, self.code_region == 0x02) {
            (true, true) => num_c.wrapping_add(num_d),
            (true, false) => parallel_cycles(num_c.wrapping_add(1), num_d, 3),
            (false, true) => parallel_cycles(num_c, num_d.wrapping_add(1), 3),
            (false, false) => num_c.wrapping_add(num_d).wrapping_add(1),
        };
        self.add_cycles(cycles);
    }

    fn add_cycles_cd(&mut self) {
        // TODO: max gain should be 5c when writing to mainRAM
        let num_c = self.code_timing(N16, N32);
        let num_d = self.data_cycles;

        let cycles = if (self.data_region >> 24 == 0x02) == (self.code_region == 0x02) {
            num_c.wrapping_add(num_d)
        } else {
            parallel_cycles(num_c, num_d, 3)
        };
        self.add_cycles(cycles);
    }
}

// ---- GDB ------------------------------------------------------------------

/// Hands `cpu` to its stub as the CPU the stub debugs, if it has one.
fn with_gdb_stub<C: ArmCpu>(
    cpu: &mut C,
    f: impl FnOnce(&mut GdbStub, &mut C) -> StubState,
) -> Option<StubState> {
    let mut stub = cpu.gdb_stub.take()?;
    let st = f(&mut stub, cpu);
    cpu.gdb_stub = Some(stub);
    Some(st)
}

impl Arm {
    fn set_gdb_state(&mut self, st: StubState) {
        self.is_single_step = st == StubState::Step;
        self.break_req = matches!(st, StubState::Attach | StubState::Break);
    }

    /// The address of the instruction about to run.
    const fn gdb_pc(&self) -> u32 {
        self.r[15].wrapping_sub(if self.cpsr & CPSR_THUMB != 0 { 2 } else { 4 })
    }

    const fn mode_is(&self, mode: u32) -> bool {
        self.cpsr & 0x1F == mode
    }
}

/// `ARM::GdbCheckA`, at the start of a frame (`CheckGdbIncoming`).
pub fn gdb_check_a<C: ArmCpu>(cpu: &mut C) {
    if !cpu.is_single_step && !cpu.break_req {
        // check if eg. break signal is incoming etc.
        let wait = cpu.break_on_startup;
        let st =
            with_gdb_stub(cpu, |stub, cpu| stub.enter(cpu, false, TgtStatus::NoEvent, !0, wait));
        cpu.break_on_startup = false;
        if let Some(st) = st {
            cpu.set_gdb_state(st);
        }
    }
}

/// `ARM::GdbCheckB`, when `Execute` starts.
fn gdb_check_b<C: ArmCpu>(cpu: &mut C) {
    if cpu.is_single_step || cpu.break_req {
        // use else here or we single-step the same insn twice in gdb
        let pc_real = cpu.gdb_pc();
        if let Some(st) = with_gdb_stub(cpu, |stub, cpu| {
            stub.enter(cpu, true, TgtStatus::SingleStep, pc_real, false)
        }) {
            cpu.set_gdb_state(st);
        }
    }
}

/// `ARM::GdbCheckC`, before each instruction.
#[inline]
fn gdb_check_c<C: ArmCpu>(cpu: &mut C) {
    let pc_real = cpu.gdb_pc();
    let st = with_gdb_stub(cpu, |stub, cpu| stub.check_bkpt(cpu, pc_real, true, true));
    match st {
        Some(StubState::CheckNoHit) | None => gdb_check_b(cpu),
        Some(st) => cpu.set_gdb_state(st),
    }
}

/// An undefined instruction at `pc`: the client hears of it, and stops the CPU
/// there if it is connected.
pub fn gdb_fault_insn<C: ArmCpu>(cpu: &mut C, pc: u32) {
    with_gdb_stub(cpu, |stub, cpu| {
        let stay = stub.is_connected();
        stub.enter(cpu, stay, TgtStatus::FaultInsn, pc, false)
    });
}

/// `ARM::ReadReg`: 15 is the pc of the instruction about to run.
fn gdb_read_reg(arm: &Arm, reg: Register) -> u32 {
    use Register as R;
    let r = reg.index();

    match reg {
        _ if reg < R::Pc => arm.r[r],
        R::Pc => arm.gdb_pc(),
        R::Cpsr => arm.cpsr,
        R::SpUsr | R::LrUsr => {
            let r = r.wrapping_sub(R::SpUsr.index());
            if arm.mode_is(0x10) || arm.mode_is(0x1F) {
                return arm.r[13_usize.wrapping_add(r)];
            }
            match arm.cpsr & 0x1F {
                0x11 => arm.r_fiq[5_usize.wrapping_add(r)],
                0x12 => arm.r_irq[r],
                0x13 => arm.r_svc[r],
                0x17 => arm.r_abt[r],
                0x1B => arm.r_und[r],
                _ => {
                    warn!("GDB reg read: unknown reg no {r}");
                    0xDEAD_BEEF
                }
            }
        }
        R::R8Fiq | R::R9Fiq | R::R10Fiq | R::R11Fiq | R::R12Fiq | R::SpFiq | R::LrFiq => {
            let r = r.wrapping_sub(R::R8Fiq.index());
            if arm.mode_is(0x11) { arm.r[8_usize.wrapping_add(r)] } else { arm.r_fiq[r] }
        }
        R::SpIrq | R::LrIrq => {
            let r = r.wrapping_sub(R::SpIrq.index());
            if arm.mode_is(0x12) { arm.r[13_usize.wrapping_add(r)] } else { arm.r_irq[r] }
        }
        R::SpSvc | R::LrSvc => {
            let r = r.wrapping_sub(R::SpSvc.index());
            if arm.mode_is(0x13) { arm.r[13_usize.wrapping_add(r)] } else { arm.r_svc[r] }
        }
        R::SpAbt | R::LrAbt => {
            let r = r.wrapping_sub(R::SpAbt.index());
            if arm.mode_is(0x17) { arm.r[13_usize.wrapping_add(r)] } else { arm.r_abt[r] }
        }
        R::SpUnd | R::LrUnd => {
            let r = r.wrapping_sub(R::SpUnd.index());
            if arm.mode_is(0x1B) { arm.r[13_usize.wrapping_add(r)] } else { arm.r_und[r] }
        }
        R::SpsrFiq => {
            if arm.mode_is(0x11) {
                arm.cpsr
            } else {
                arm.r_fiq[7]
            }
        }
        R::SpsrIrq => {
            if arm.mode_is(0x12) {
                arm.cpsr
            } else {
                arm.r_irq[2]
            }
        }
        R::SpsrSvc => {
            if arm.mode_is(0x13) {
                arm.cpsr
            } else {
                arm.r_svc[2]
            }
        }
        R::SpsrAbt => {
            if arm.mode_is(0x17) {
                arm.cpsr
            } else {
                arm.r_abt[2]
            }
        }
        R::SpsrUnd => {
            if arm.mode_is(0x1B) {
                arm.cpsr
            } else {
                arm.r_und[2]
            }
        }
        _ => {
            warn!("GDB reg read: unknown reg no {r}");
            0xDEAD_BEEF
        }
    }
}

/// `ARM::WriteReg`: writing the pc jumps there.
fn gdb_write_reg<C: ArmCpu>(cpu: &mut C, reg: Register, v: u32) {
    use Register as R;
    let r = reg.index();
    let arm: &mut Arm = cpu;

    let slot: &mut u32 = match reg {
        R::Pc => {
            cpu.jump_to(v, false);
            return;
        }
        _ if reg < R::Pc => &mut arm.r[r],
        R::Cpsr => &mut arm.cpsr,
        R::SpUsr | R::LrUsr => {
            let r = r.wrapping_sub(R::SpUsr.index());
            if arm.mode_is(0x10) || arm.mode_is(0x1F) {
                &mut arm.r[13_usize.wrapping_add(r)]
            } else {
                match arm.cpsr & 0x1F {
                    0x11 => &mut arm.r_fiq[5_usize.wrapping_add(r)],
                    0x12 => &mut arm.r_irq[r],
                    0x13 => &mut arm.r_svc[r],
                    0x17 => &mut arm.r_abt[r],
                    0x1B => &mut arm.r_und[r],
                    _ => return,
                }
            }
        }
        R::R8Fiq | R::R9Fiq | R::R10Fiq | R::R11Fiq | R::R12Fiq | R::SpFiq | R::LrFiq => {
            let r = r.wrapping_sub(R::R8Fiq.index());
            if arm.mode_is(0x11) { &mut arm.r[8_usize.wrapping_add(r)] } else { &mut arm.r_fiq[r] }
        }
        R::SpIrq | R::LrIrq => {
            let r = r.wrapping_sub(R::SpIrq.index());
            if arm.mode_is(0x12) { &mut arm.r[13_usize.wrapping_add(r)] } else { &mut arm.r_irq[r] }
        }
        R::SpSvc | R::LrSvc => {
            let r = r.wrapping_sub(R::SpSvc.index());
            if arm.mode_is(0x13) { &mut arm.r[13_usize.wrapping_add(r)] } else { &mut arm.r_svc[r] }
        }
        R::SpAbt | R::LrAbt => {
            let r = r.wrapping_sub(R::SpAbt.index());
            if arm.mode_is(0x17) { &mut arm.r[13_usize.wrapping_add(r)] } else { &mut arm.r_abt[r] }
        }
        R::SpUnd | R::LrUnd => {
            let r = r.wrapping_sub(R::SpUnd.index());
            if arm.mode_is(0x1B) { &mut arm.r[13_usize.wrapping_add(r)] } else { &mut arm.r_und[r] }
        }
        R::SpsrFiq => {
            if arm.mode_is(0x11) {
                &mut arm.cpsr
            } else {
                &mut arm.r_fiq[7]
            }
        }
        R::SpsrIrq => {
            if arm.mode_is(0x12) {
                &mut arm.cpsr
            } else {
                &mut arm.r_irq[2]
            }
        }
        R::SpsrSvc => {
            if arm.mode_is(0x13) {
                &mut arm.cpsr
            } else {
                &mut arm.r_svc[2]
            }
        }
        R::SpsrAbt => {
            if arm.mode_is(0x17) {
                &mut arm.cpsr
            } else {
                &mut arm.r_abt[2]
            }
        }
        R::SpsrUnd => {
            if arm.mode_is(0x1B) {
                &mut arm.cpsr
            } else {
                &mut arm.r_und[2]
            }
        }
        _ => {
            warn!("GDB reg write: unknown reg no {r} (write 0x{v:08x})");
            return;
        }
    };
    *slot = v;
}

/// `ARM::ResetGdb`
fn gdb_reset(arm: &Arm) {
    let mut nds = arm.nds;
    nds.reset();
    nds.gpu.start_frame(); // need this to properly kick off the scheduler & frame output
}

/// `ARM::RemoteCmd`: whether `cmd`, a C string, asks for a reset.
fn gdb_is_reset_cmd(cmd: &[u8]) -> bool {
    let cmd = cmd.split(|&b| b == 0).next().unwrap_or_default();
    info!("[ARMGDB] Rcmd: \"{}\"", String::from_utf8_lossy(cmd));
    cmd == b"reset" || cmd == b"r"
}

/// A TCM's little-endian value of `bits` at `offset`, which wraps in it.
fn tcm_read(mem: &[u8], offset: usize, bits: u32) -> u32 {
    let mask = mem.len().wrapping_sub(1);
    (0..(bits >> 3) as usize).fold(0, |v, i| {
        v | u32::from(mem[offset.wrapping_add(i) & mask]).wrapping_shl(i.wrapping_mul(8) as u32)
    })
}

fn tcm_write(mem: &mut [u8], offset: usize, bits: u32, v: u32) {
    let mask = mem.len().wrapping_sub(1);
    for (i, b) in v.to_le_bytes().into_iter().take((bits >> 3) as usize).enumerate() {
        mem[offset.wrapping_add(i) & mask] = b;
    }
}

impl StubCallbacks for Armv5 {
    fn get_cpu(&self) -> u32 {
        9
    }

    fn read_reg(&mut self, reg: Register) -> u32 {
        gdb_read_reg(self, reg)
    }

    fn write_reg(&mut self, reg: Register, value: u32) {
        gdb_write_reg(self, reg, value);
    }

    fn read_mem(&mut self, addr: u32, len: u32) -> u32 {
        if !matches!(len, 8 | 16 | 32) {
            return 0xFEED_FACE;
        }
        if let Some((tcm, offset)) = self.tcm(addr) {
            return tcm_read(tcm, offset, len);
        }

        let mut nds = self.nds;
        match len {
            8 => nds.arm9_read::<u8>(addr).into(),
            16 => nds.arm9_read::<u16>(addr).into(),
            _ => nds.arm9_read::<u32>(addr),
        }
    }

    fn write_mem(&mut self, addr: u32, len: u32, value: u32) {
        if !matches!(len, 8 | 16 | 32) {
            return;
        }
        if let Some((tcm, offset)) = self.tcm(addr) {
            tcm_write(tcm, offset, len, value);
            return;
        }

        let mut nds = self.nds;
        match len {
            8 => nds.arm9_write(addr, value as u8),
            16 => nds.arm9_write(addr, value as u16),
            _ => nds.arm9_write(addr, value),
        }
    }

    fn reset_gdb(&mut self) {
        gdb_reset(self);
    }

    fn remote_cmd(&mut self, cmd: &[u8]) -> i32 {
        if gdb_is_reset_cmd(cmd) {
            self.reset();
            return 0;
        }

        1 // not implemented (yet)
    }
}

impl StubCallbacks for Armv4 {
    fn get_cpu(&self) -> u32 {
        7
    }

    fn read_reg(&mut self, reg: Register) -> u32 {
        gdb_read_reg(self, reg)
    }

    fn write_reg(&mut self, reg: Register, value: u32) {
        gdb_write_reg(self, reg, value);
    }

    fn read_mem(&mut self, addr: u32, len: u32) -> u32 {
        let mut nds = self.nds;
        match len {
            8 => nds.arm7_read::<u8>(addr).into(),
            16 => nds.arm7_read::<u16>(addr).into(),
            32 => nds.arm7_read::<u32>(addr),
            _ => 0xFEED_FACE,
        }
    }

    fn write_mem(&mut self, addr: u32, len: u32, value: u32) {
        let mut nds = self.nds;
        match len {
            8 => nds.arm7_write(addr, value as u8),
            16 => nds.arm7_write(addr, value as u16),
            32 => nds.arm7_write(addr, value),
            _ => {}
        }
    }

    fn reset_gdb(&mut self) {
        gdb_reset(self);
    }

    fn remote_cmd(&mut self, cmd: &[u8]) -> i32 {
        if gdb_is_reset_cmd(cmd) {
            self.reset();
            return 0;
        }

        1 // not implemented (yet)
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, thread};

    use crate::{
        arm::ArmCpu,
        debug::{
            GdbArgs,
            tests::{ask, connect, packet, reply},
        },
        nds::Nds,
    };

    #[test]
    fn a_breakpoint_stops_the_arm9_for_gdb() {
        let mut nds = Nds::new_for_test();
        let code = [
            0xE280_0001_u32, // add r0, r0, #1
            0xE280_0001,     // add r0, r0, #1
            0xE280_0001,     // add r0, r0, #1
            0xEAFF_FFFE,     // b .
        ];
        for (i, instr) in code.iter().enumerate() {
            nds.arm9_write(0x0200_0000_u32.wrapping_add((i as u32).wrapping_mul(4)), *instr);
        }
        nds.arm9.jump_to(0x0200_0000, false);
        nds.set_gdb_args(Some(GdbArgs { arm9_break_on_startup: true, ..GdbArgs::default() }));
        let port = nds.arm9.gdb_stub.as_ref().and_then(|s| s.local_port()).unwrap();

        let client = thread::spawn(move || {
            let mut c = connect(port);
            assert_eq!(ask(&mut c, "?"), "S02");
            assert_eq!(ask(&mut c, "Z0,2000008,4"), "OK");
            c.write_all(&packet("c")).unwrap();
            // the stop, once the CPU reaches the breakpoint
            let stop = reply(&mut c);
            let r0 = ask(&mut c, "p0");
            let pc = ask(&mut c, "pf");
            assert_eq!(ask(&mut c, "z0,2000008,4"), "OK");
            assert_eq!(ask(&mut c, "D"), "OK");
            (stop, r0, pc)
        });

        // the start of a frame waits for the client, which lets it go on
        crate::arm::gdb_check_a(&mut nds.arm9);
        nds.arm9_target = 1000;
        nds.arm9.execute::<true>();

        let (stop, r0, pc) = client.join().unwrap();
        assert_eq!(stop, "S05");
        assert_eq!(r0, "02000000", "two adds ran before it");
        assert_eq!(pc, "08000002");
        assert_eq!(nds.arm9.r[0], 3, "the third ran after it");
    }
}
