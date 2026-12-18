//! `ARMJIT.cpp` / `ARMJIT.h` / `ARMJIT_Internal.h` / `JitBlock.h`: the block
//! cache, the analysis that decides what a block is, and the run loop that
//! dispatches into compiled code.
//!
//! The x86-64 code generation is in `armjit_x64`, the address bookkeeping in
//! `armjit_memory`.
//!
//! Where melonDS reaches the console through `NDS::Current`, the generated
//! code's callbacks here read [`CURRENT_NDS`], which the run loop sets.

use std::{cell::Cell, collections::HashMap};

use crate::{
    arm::{ArmCpu, Armv4, Armv5},
    arm_instr_info::{self as info, Info},
    arm_interpreter::{
        InstrTable, a_unk,
        branch::{a_blx_imm, t_bl_long_1, t_bl_long_2},
    },
    armjit_memory::{self as memory, MEMREGION_ITCM, MEMREGION_VWRAM, MEMREGIONS_COUNT, PAGE_SIZE},
    armjit_x64::Compiler,
    logging::{debug, error, warn},
    mem::{
        ARM7_BIOS_SIZE, ARM7_WRAM_SIZE, ARM9_BIOS_SIZE, BusWord, ITCM_PHYSICAL_SIZE,
        MAIN_RAM_MAX_SIZE, SHARED_WRAM_SIZE,
    },
    nds::{Nds, NdsPtr},
};

pub const BRANCH_IDLE_BRANCH: u8 = 1 << 0;
pub const BRANCH_FOLLOW_COND_TAKEN: u8 = 1 << 1;
pub const BRANCH_FOLLOW_COND_NOT_TAKEN: u8 = 1 << 2;
pub const BRANCH_STATIC_TARGET: u8 = 1 << 3;

/// What the analysis learnt of one instruction of a block.
#[derive(Debug, Default, Clone, Copy)]
pub struct FetchedInstr {
    pub branch_flags: u8,
    pub set_flags: u8,
    pub instr: u32,
    pub addr: u32,

    pub data_cycles: u8,
    pub code_cycles: u16,
    pub data_region: u32,

    pub info: Info,
}

impl FetchedInstr {
    #[inline]
    #[must_use]
    pub const fn a_reg(&self, pos: u32) -> u32 {
        (self.instr >> pos) & 0xF
    }

    #[inline]
    #[must_use]
    pub const fn t_reg(&self, pos: u32) -> u32 {
        (self.instr >> pos) & 0x7
    }

    #[inline]
    #[must_use]
    pub const fn cond(&self) -> u32 {
        self.instr >> 28
    }
}

/// The blocks whose code lies in one 512-byte piece of memory, and which of
/// its 16-byte lines hold code.
#[derive(Default, Clone)]
pub struct AddressRange {
    pub blocks: Vec<*mut JitBlock>,
    pub code: u32,
}

/// Machine code entry point of a compiled block.
pub type JitBlockEntry = *const u8;

pub struct JitBlock {
    pub start_addr: u32,
    pub start_addr_local: u32,
    pub instr_hash: u32,
    pub literal_hash: u32,
    pub num: u8,
    pub num_addresses: u16,
    pub num_literals: u16,

    pub entry_point: JitBlockEntry,

    data: Vec<u32>,
}

impl JitBlock {
    fn new(num: u32, num_addresses: u32, num_literals: u32) -> Self {
        let len = num_addresses.wrapping_mul(2).wrapping_add(num_literals) as usize;
        Self {
            start_addr: 0,
            start_addr_local: 0,
            instr_hash: 0,
            literal_hash: 0,
            num: num as u8,
            num_addresses: num_addresses as u16,
            num_literals: num_literals as u16,
            entry_point: std::ptr::null(),
            data: vec![0; len],
        }
    }

    #[must_use]
    pub fn address_ranges(&self) -> &[u32] {
        &self.data[..usize::from(self.num_addresses)]
    }

    pub fn address_ranges_mut(&mut self) -> &mut [u32] {
        let n = usize::from(self.num_addresses);
        &mut self.data[..n]
    }

    #[must_use]
    pub fn address_masks(&self) -> &[u32] {
        let n = usize::from(self.num_addresses);
        &self.data[n..n.wrapping_mul(2)]
    }

    pub fn address_masks_mut(&mut self) -> &mut [u32] {
        let n = usize::from(self.num_addresses);
        &mut self.data[n..n.wrapping_mul(2)]
    }

    #[must_use]
    pub fn literals(&self) -> &[u32] {
        let n = usize::from(self.num_addresses);
        &self.data[n.wrapping_mul(2)..]
    }

    pub fn literals_mut(&mut self) -> &mut [u32] {
        let n = usize::from(self.num_addresses);
        &mut self.data[n.wrapping_mul(2)..]
    }
}

/// `JITArgs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JitArgs {
    pub max_block_size: u32,
    pub literal_optimizations: bool,
    pub branch_optimizations: bool,
    /// On only where the host supports it (`IsFastMemSupported`).
    pub fast_memory: bool,
}

impl Default for JitArgs {
    fn default() -> Self {
        Self {
            max_block_size: 32,
            literal_optimizations: true,
            branch_optimizations: true,
            fast_memory: true,
        }
    }
}

/// `CodeRegionSizes`.
const CODE_REGION_SIZES: [u32; MEMREGIONS_COUNT] = [
    0,
    ITCM_PHYSICAL_SIZE as u32,
    0,
    ARM9_BIOS_SIZE as u32,
    MAIN_RAM_MAX_SIZE as u32,
    SHARED_WRAM_SIZE as u32,
    0,
    0x10_0000,
    ARM7_BIOS_SIZE as u32,
    ARM7_WRAM_SIZE as u32,
    0,
    0,
    0x4_0000,
    0x1_0000,
    0x1_0000,
    NWRAM_SIZE,
    NWRAM_SIZE,
    NWRAM_SIZE,
];

/// `NWRAMSize`, the DSi's new shared WRAM banks.
const NWRAM_SIZE: u32 = 0x4_0000;

thread_local! {
    /// `NDS::Current`: the console whose code is running on this thread.
    static CURRENT_NDS: Cell<*mut Nds> = const { Cell::new(std::ptr::null_mut()) };
}

/// The console the generated code is running for.
pub(crate) fn current_nds() -> &'static mut Nds {
    let nds = CURRENT_NDS.get();
    assert!(!nds.is_null(), "JIT callback outside of a JIT run");
    unsafe { &mut *nds }
}

/// [`current_nds`] for the fault handler, which may find none.
pub(crate) fn current_nds_ptr() -> *mut Nds {
    CURRENT_NDS.get()
}

fn set_current_nds(nds: NdsPtr) {
    CURRENT_NDS.set(std::ptr::from_ref::<Nds>(&nds).cast_mut());
}

/// `ARMJIT::LocaliseCodeAddress`: 0 where no code can be. A region holds
/// code exactly when it has a size in [`CODE_REGION_SIZES`].
#[must_use]
pub fn localise_code_address(nds: &Nds, num: u32, addr: u32) -> u32 {
    let region = if num == 0 {
        memory::classify_address9(nds, addr)
    } else {
        memory::classify_address7(nds, addr)
    };

    if CODE_REGION_SIZES[region as usize] == 0 {
        0
    } else {
        memory::localise_address(nds, region, num, addr)
    }
}

/// `PageContainsCode`.
pub(crate) fn page_contains_code(ranges: &[AddressRange]) -> bool {
    ranges.iter().any(|range| !range.blocks.is_empty())
}

/// The analysis-time view of a CPU that the JIT compiles for.
pub trait JitCpu: ArmCpu {
    /// Fetch the instruction after the next at `r15` the way `Execute` does
    /// in the interpreter, into `next`, and say what the fetch cost.
    fn jit_fetch(&mut self, r15: u32, thumb: bool, next: &mut u32) -> u16;
}

impl JitCpu for Armv5 {
    fn jit_fetch(&mut self, r15: u32, thumb: bool, next: &mut u32) -> u16 {
        if thumb && r15 & 0x2 != 0 {
            *next >>= 16;
            0
        } else {
            *next = self.code_read32(r15, false);
            self.code_cycles as u16
        }
    }
}

impl JitCpu for Armv4 {
    fn jit_fetch(&mut self, r15: u32, thumb: bool, next: &mut u32) -> u16 {
        let mut nds = self.nds;
        *next = if thumb { nds.arm7_read::<u16>(r15).into() } else { nds.arm7_read(r15) };
        self.code_cycles as u16
    }
}

pub struct ArmJit {
    nds: NdsPtr,
    max_block_size: usize,
    literal_optimizations: bool,
    branch_optimizations: bool,
    fast_memory: bool,

    pub invalid_literals: Vec<u32>,
    pub compiler: Compiler,
    jit_blocks9: HashMap<u32, *mut JitBlock>,
    jit_blocks7: HashMap<u32, *mut JitBlock>,
    restore_candidates: HashMap<u32, *mut JitBlock>,

    /// `CodeIndex*`, by region; empty where a region holds no code.
    code_mem_regions: [Vec<AddressRange>; MEMREGIONS_COUNT],
    /// `FastBlockLookup*`, by region; empty where a region holds no code.
    fast_block_lookup_regions: [Vec<u64>; MEMREGIONS_COUNT],
}

impl ArmJit {
    #[must_use]
    pub fn new(nds: NdsPtr, args: JitArgs) -> Box<Self> {
        let code_mem_regions = std::array::from_fn(|region| {
            vec![AddressRange::default(); (CODE_REGION_SIZES[region] >> 9) as usize]
        });
        let fast_block_lookup_regions =
            std::array::from_fn(|region| vec![u64::MAX; (CODE_REGION_SIZES[region] >> 1) as usize]);
        Box::new(Self {
            nds,
            max_block_size: args.max_block_size.clamp(1, 32) as usize,
            literal_optimizations: args.literal_optimizations,
            branch_optimizations: args.branch_optimizations,
            fast_memory: args.fast_memory && nds.jit_memory.is_fast_mem_supported(),
            invalid_literals: Vec::new(),
            compiler: Compiler::new(nds),
            jit_blocks9: HashMap::new(),
            jit_blocks7: HashMap::new(),
            restore_candidates: HashMap::new(),
            code_mem_regions,
            fast_block_lookup_regions,
        })
    }

    #[must_use]
    pub const fn literal_optimizations_enabled(&self) -> bool {
        self.literal_optimizations
    }

    #[must_use]
    pub const fn branch_optimizations_enabled(&self) -> bool {
        self.branch_optimizations
    }

    #[must_use]
    pub const fn fast_memory_enabled(&self) -> bool {
        self.fast_memory
    }

    pub fn set_jit_args(&mut self, args: JitArgs) {
        let fast_memory = args.fast_memory && self.nds.jit_memory.is_fast_mem_supported();
        let max_block_size = args.max_block_size.clamp(1, 32) as usize;
        if self.max_block_size != max_block_size
            || self.literal_optimizations != args.literal_optimizations
            || self.branch_optimizations != args.branch_optimizations
            || self.fast_memory != fast_memory
        {
            self.reset_block_cache();
        }

        self.max_block_size = max_block_size;
        self.literal_optimizations = args.literal_optimizations;
        self.branch_optimizations = args.branch_optimizations;
        self.fast_memory = fast_memory;
    }

    pub fn reset(&mut self) {
        self.reset_block_cache();

        self.nds.jit_memory.reset();
    }

    /// `CodeMemRegions[region]`: empty where the region holds no code.
    #[must_use]
    pub(crate) fn code_mem_region(&self, region: u32) -> &[AddressRange] {
        &self.code_mem_regions[region as usize]
    }

    /// `ARMJIT::LocaliseCodeAddress`.
    #[must_use]
    pub fn localise_code_address(&self, num: u32, addr: u32) -> u32 {
        localise_code_address(&self.nds, num, addr)
    }

    fn fast_lookup_entry(&mut self, local_addr: u32) -> &mut u64 {
        &mut self.fast_block_lookup_regions[(local_addr >> 27) as usize]
            [((local_addr & 0x7FF_FFFF) >> 1) as usize]
    }

    fn retire_jit_block(&mut self, block: *mut JitBlock) {
        let hash = unsafe { (*block).instr_hash };
        if let Some(old) = self.restore_candidates.insert(hash, block) {
            drop(unsafe { Box::from_raw(old) });
        }
    }

    /// `ARMJIT::CompileBlock`: analyse the block at the CPU's PC, interpreting
    /// it once as it goes, then compile it and enter it in the tables.
    #[allow(clippy::too_many_lines)]
    pub fn compile_block<C: JitCpu>(&mut self, cpu: &mut C) {
        let num = C::NUM;
        let thumb = cpu.cpsr & 0x20 != 0;

        let block_addr = cpu.r[15].wrapping_sub(if thumb { 2 } else { 4 });

        let local_addr = self.localise_code_address(num, block_addr);
        if local_addr == 0 {
            warn!("trying to compile non executable code? {block_addr:x}");
        }

        let existing = if num == 0 {
            self.jit_blocks9.get(&block_addr).copied()
        } else {
            self.jit_blocks7.get(&block_addr).copied()
        };
        if let Some(existing) = existing {
            // there's already a block, though it's not inside the fast map
            // could be that there are two blocks at the same physical addr
            // but different mirrors
            let other_local_addr = unsafe { (*existing).start_addr_local };

            if local_addr == other_local_addr {
                let entry_point = unsafe { (*existing).entry_point };
                let sub = self.compiler.sub_entry_offset(entry_point);
                *self.fast_lookup_entry(local_addr) =
                    (u64::from(block_addr | num) << 32) | u64::from(sub);
                return;
            }

            // some memory has been remapped
            self.retire_jit_block(existing);
            if num == 0 {
                self.jit_blocks9.remove(&block_addr);
            } else {
                self.jit_blocks7.remove(&block_addr);
            }
        }

        let max = self.max_block_size;
        let mut instrs = [FetchedInstr::default(); 32];
        let mut i = 0usize;
        let mut r15 = cpu.r[15];

        let mut address_ranges = [0u32; 32];
        let mut address_masks = [0u32; 32];
        let mut num_address_ranges = 0usize;

        let mut num_literals = 0usize;
        let mut literal_load_addrs = [0u32; 32];
        // they are going to be hashed
        let mut literal_values = [0u32; 32];
        let mut instr_values = [0u32; 32];
        // due to instruction merging i might not reflect the amount of actual instructions
        let mut num_instrs = 0usize;

        let mut write_addrs = [0u32; 32];
        let mut num_write_addrs = 0usize;

        cpu.fill_pipeline();
        let mut next_instr = cpu.next_instr;
        let mut next_instr_addr = [block_addr, r15];

        let mut last_segment_start = block_addr;
        let mut lr = 0u32;
        let mut has_link = false;

        let mut has_memory_instr = false;

        loop {
            r15 = r15.wrapping_add(if thumb { 2 } else { 4 });

            instrs[i].branch_flags = 0;
            instrs[i].set_flags = 0;
            instrs[i].instr = next_instr[0];
            next_instr[0] = next_instr[1];

            instrs[i].addr = next_instr_addr[0];
            next_instr_addr[0] = next_instr_addr[1];
            next_instr_addr[1] = r15;

            instr_values[num_instrs] = instrs[i].instr;
            num_instrs = num_instrs.wrapping_add(1);

            let translated_addr = self.localise_code_address(num, instrs[i].addr);
            debug_assert!(translated_addr >> 27 != 0);
            let translated_addr_rounded = translated_addr & !0x1FF;
            if i == 0
                || translated_addr_rounded != address_ranges[num_address_ranges.wrapping_sub(1)]
            {
                let mut returning = false;
                for j in 0..num_address_ranges {
                    if address_ranges[j] == translated_addr_rounded {
                        let last = num_address_ranges.wrapping_sub(1);
                        address_ranges.swap(j, last);
                        address_masks.swap(j, last);
                        returning = true;
                        break;
                    }
                }
                if !returning {
                    address_ranges[num_address_ranges] = translated_addr_rounded;
                    num_address_ranges = num_address_ranges.wrapping_add(1);
                }
            }
            address_masks[num_address_ranges.wrapping_sub(1)] |=
                1 << ((translated_addr & 0x1FF) >> 4);

            let mut next1 = next_instr[1];
            instrs[i].code_cycles = cpu.jit_fetch(r15, thumb, &mut next1);
            next_instr[1] = next1;
            instrs[i].info = info::decode(thumb, num, instrs[i].instr, self.literal_optimizations);

            has_memory_instr |= if thumb {
                (info::TK_LDR_PCREL..=info::TK_STMIA).contains(&instrs[i].info.kind)
            } else {
                (info::AK_STR_REG_LSL..=info::AK_STM).contains(&instrs[i].info.kind)
            };

            cpu.r[15] = r15;
            cpu.cur_instr = instrs[i].instr;
            cpu.code_cycles = i32::from(instrs[i].code_cycles);

            if instrs[i].info.dst_regs & (1 << 14) != 0
                || (!thumb
                    && (instrs[i].info.kind == info::AK_MSR_IMM
                        || instrs[i].info.kind == info::AK_MSR_REG)
                    && instrs[i].instr & (1 << 16) != 0)
            {
                has_link = false;
            }

            if thumb {
                interpret_thumb_kind(cpu, instrs[i].info.kind);
            } else if num == 0 && instrs[i].info.kind == info::AK_BLX_IMM {
                a_blx_imm(cpu);
            } else if cpu.check_condition(instrs[i].cond()) {
                interpret_arm_kind(cpu, instrs[i].info.kind);
            } else {
                cpu.add_cycles_c();
            }

            instrs[i].data_cycles = cpu.data_cycles as u8;
            instrs[i].data_region = cpu.data_region;

            if self.literal_optimizations
                && instrs[i].info.special_kind == info::SPECIAL_LOAD_LITERAL
                && let Some(literal_addr) = decode_literal(thumb, &instrs[i])
            {
                let translated_addr = self.localise_code_address(num, literal_addr);
                if translated_addr == 0 {
                    warn!("literal in non executable memory?");
                }
                if !self.invalid_literals.contains(&translated_addr) {
                    let translated_addr_rounded = translated_addr & !0x1FF;

                    let mut j = 0;
                    while j < num_address_ranges {
                        if address_ranges[j] == translated_addr_rounded {
                            break;
                        }
                        j = j.wrapping_add(1);
                    }
                    if j == num_address_ranges {
                        address_ranges[num_address_ranges] = translated_addr_rounded;
                        num_address_ranges = num_address_ranges.wrapping_add(1);
                    }
                    address_masks[j] |= 1 << ((translated_addr & 0x1FF) >> 4);
                    literal_values[num_literals] = cpu.data_read32(literal_addr).unwrap_or(0);
                    literal_load_addrs[num_literals] = translated_addr;
                    num_literals = num_literals.wrapping_add(1);
                }
            } else if instrs[i].info.special_kind == info::SPECIAL_WRITE_MEM {
                write_addrs[num_write_addrs] = instrs[i].data_region;
                num_write_addrs = num_write_addrs.wrapping_add(1);
            } else if thumb
                && instrs[i].info.kind == info::TK_BL_LONG_2
                && i > 0
                && instrs[i.wrapping_sub(1)].info.kind == info::TK_BL_LONG_1
            {
                i = i.wrapping_sub(1);
                instrs[i].info.kind = info::TK_BL_LONG;
                instrs[i].instr =
                    (instrs[i].instr & 0xFFFF) | (instrs[i.wrapping_add(1)].instr << 16);
                instrs[i].info.dst_regs = 0xC000;
                instrs[i].info.src_regs = 0;
                instrs[i].info.end_block = true;
            }

            if instrs[i].info.branches()
                && self.branch_optimizations
                && instrs[i].info.kind != (if thumb { info::TK_SVC } else { info::AK_SVC })
            {
                let has_branched = cpu.r[15] != r15;

                let branch = decode_branch(thumb, &instrs[i], has_link, lr);

                if let Some(branch) = branch {
                    instrs[i].branch_flags |= BRANCH_STATIC_TARGET;

                    let is_back_jump =
                        has_branched && instrs[..i].iter().any(|it| it.addr == branch.target);

                    if branch.cond < 0xE
                        && branch.target < instrs[i].addr
                        && branch.target >= last_segment_start
                    {
                        // we might have an idle loop
                        let backwards_offset = (instrs[i].addr.wrapping_sub(branch.target)
                            >> if thumb { 1 } else { 2 })
                            as usize;
                        if let Some(start) = i.checked_sub(backwards_offset)
                            && is_idle_loop(thumb, &instrs[start..=i])
                        {
                            instrs[i].branch_flags |= BRANCH_IDLE_BRANCH;
                        }
                    } else if has_branched && !is_back_jump && i.wrapping_add(1) < max {
                        if branch.link {
                            lr = branch.link_addr;
                            has_link = true;
                        }

                        r15 = branch.target.wrapping_add(if thumb { 2 } else { 4 });
                        debug_assert_eq!(r15, cpu.r[15]);

                        next_instr = cpu.next_instr;

                        next_instr_addr = [branch.target, r15];

                        last_segment_start = branch.target;

                        instrs[i].info.end_block = false;

                        if branch.cond < 0xE {
                            instrs[i].branch_flags |= BRANCH_FOLLOW_COND_TAKEN;
                        }
                    }
                }

                let cond = branch.map_or_else(
                    || if thumb { 0xE } else { instrs[i].cond() },
                    |branch| branch.cond,
                );
                if !has_branched && cond < 0xE && i.wrapping_add(1) < max {
                    instrs[i].info.end_block = false;
                    instrs[i].branch_flags |= BRANCH_FOLLOW_COND_NOT_TAKEN;
                }
            }

            i = i.wrapping_add(1);

            let last = instrs[i.wrapping_sub(1)];
            let can_compile = self.compiler.can_compile(thumb, last.info.kind);
            let secondary_flag_read_cond = !can_compile
                || last.branch_flags & (BRANCH_FOLLOW_COND_TAKEN | BRANCH_FOLLOW_COND_NOT_TAKEN)
                    != 0;
            if last.info.read_flags != 0 || secondary_flag_read_cond {
                flood_fill_set_flags(
                    &mut instrs,
                    i.checked_sub(2),
                    if secondary_flag_read_cond { 0xF } else { last.info.read_flags },
                );
            }

            if last.info.end_block
                || i >= max
                || cpu.halted != 0
                || (cpu.irq && cpu.cpsr & 0x80 == 0)
            {
                break;
            }
        }

        if num_literals != 0 {
            for &write_addr in &write_addrs[..num_write_addrs] {
                let translated_addr = self.localise_code_address(num, write_addr);
                if translated_addr != 0
                    && literal_load_addrs[..num_literals].contains(&translated_addr)
                    && !self.invalid_literals.contains(&translated_addr)
                {
                    self.invalid_literals.push(translated_addr);
                }
            }
        }

        let literal_hash = hash_words(&literal_values[..num_literals]);
        let instr_hash = hash_words(&instr_values[..num_instrs]);

        let mut prev_block = self.restore_candidates.remove(&instr_hash);
        let may_restore = prev_block.is_some_and(|prev| {
            let prev = unsafe { &*prev };
            prev.start_addr == block_addr
                && prev.literal_hash == literal_hash
                && usize::from(prev.num_addresses) == num_address_ranges
                && prev.address_ranges() == &address_ranges[..num_address_ranges]
                && prev.address_masks() == &address_masks[..num_address_ranges]
        });

        let block = if may_restore {
            prev_block.take().expect("checked above")
        } else {
            if let Some(prev) = prev_block.take() {
                drop(unsafe { Box::from_raw(prev) });
            }

            let mut block =
                Box::new(JitBlock::new(num, num_address_ranges as u32, num_literals as u32));
            block.literal_hash = literal_hash;
            block.instr_hash = instr_hash;
            block.address_ranges_mut().copy_from_slice(&address_ranges[..num_address_ranges]);
            block.address_masks_mut().copy_from_slice(&address_masks[..num_address_ranges]);
            block.literals_mut().copy_from_slice(&literal_load_addrs[..num_literals]);

            block.start_addr = block_addr;
            block.start_addr_local = local_addr;

            flood_fill_set_flags(&mut instrs, i.checked_sub(1), 0xF);

            if self.compiler.needs_reset() {
                self.reset_block_cache();
            }
            let _ = has_memory_instr;
            block.entry_point = self.compiler.compile_block(
                std::ptr::from_mut(cpu).cast(),
                num,
                thumb,
                &instrs[..i],
                self.literal_optimizations,
                self.fast_memory,
                &self.invalid_literals,
            );
            Box::into_raw(block)
        };

        debug_assert!(local_addr & 1 == 0);
        for j in 0..num_address_ranges {
            let range_addr = address_ranges[j];
            let region = &mut self.code_mem_regions[(range_addr >> 27) as usize];

            let page = ((range_addr & 0x7FF_F000 & !(PAGE_SIZE.wrapping_sub(1))) >> 9) as usize;
            if !page_contains_code(&region[page..][..(PAGE_SIZE >> 9) as usize]) {
                self.nds.jit_memory.set_code_protection(
                    range_addr >> 27,
                    range_addr & 0x7FF_FFFF,
                    true,
                );
            }

            let range = &mut region[((range_addr & 0x7FF_FFFF) >> 9) as usize];
            range.code |= address_masks[j];
            range.blocks.push(block);
        }

        if num == 0 {
            self.jit_blocks9.insert(block_addr, block);
        } else {
            self.jit_blocks7.insert(block_addr, block);
        }

        let entry_point = unsafe { (*block).entry_point };
        let sub = self.compiler.sub_entry_offset(entry_point);
        *self.fast_lookup_entry(local_addr) = (u64::from(block_addr | num) << 32) | u64::from(sub);
    }

    /// `ARMJIT::InvalidateByAddr`.
    pub fn invalidate_by_addr(&mut self, local_addr: u32) {
        let region_index = (local_addr >> 27) as usize;
        let range_index = ((local_addr & 0x7FF_FFFF) >> 9) as usize;

        self.code_mem_regions[region_index][range_index].code = 0;
        let mut i = 0;
        while i < self.code_mem_regions[region_index][range_index].blocks.len() {
            let block_ptr = self.code_mem_regions[region_index][range_index].blocks[i];
            let block = unsafe { &*block_ptr };

            // melonDS shadows the outer mask here (`AddressMasks()[j] & mask`
            // with `mask` just set to the same), so a block is invalidated
            // whenever it has a range in this 512-byte piece at all.
            let mut mask = 0;
            let mut invalidated = false;
            for (j, &range) in block.address_ranges().iter().enumerate() {
                if range == local_addr & !0x1FF {
                    mask = block.address_masks()[j];
                    invalidated = mask != 0;
                    debug_assert!(mask != 0);
                    break;
                }
            }
            debug_assert!(mask != 0);
            if !invalidated {
                self.code_mem_regions[region_index][range_index].code |= mask;
                i = i.wrapping_add(1);
                continue;
            }
            self.code_mem_regions[region_index][range_index].blocks.swap_remove(i);

            let page = ((local_addr & 0x7FF_F000 & !(PAGE_SIZE.wrapping_sub(1))) >> 9) as usize;
            if self.code_mem_regions[region_index][range_index].blocks.is_empty()
                && !page_contains_code(
                    &self.code_mem_regions[region_index][page..][..(PAGE_SIZE >> 9) as usize],
                )
            {
                self.nds.jit_memory.set_code_protection(
                    local_addr >> 27,
                    local_addr & 0x7FF_FFFF,
                    false,
                );
            }

            let literal_invalidation = block.literals().contains(&local_addr);
            if literal_invalidation && !self.invalid_literals.contains(&local_addr) {
                self.invalid_literals.push(local_addr);
            }
            for &addr in block.address_ranges() {
                if addr >> 9 != local_addr >> 9 {
                    let other = &mut self.code_mem_regions[(addr >> 27) as usize]
                        [((addr & 0x7FF_FFFF) >> 9) as usize];

                    let position = other.blocks.iter().position(|&it| it == block_ptr);
                    debug_assert!(position.is_some());
                    if let Some(position) = position {
                        other.blocks.swap_remove(position);
                    }

                    if other.blocks.is_empty() {
                        let other_region = &self.code_mem_regions[(addr >> 27) as usize];
                        let page =
                            ((addr & 0x7FF_F000 & !(PAGE_SIZE.wrapping_sub(1))) >> 9) as usize;
                        if !page_contains_code(&other_region[page..][..(PAGE_SIZE >> 9) as usize]) {
                            self.nds.jit_memory.set_code_protection(
                                addr >> 27,
                                addr & 0x7FF_FFFF,
                                false,
                            );
                        }

                        self.code_mem_regions[(addr >> 27) as usize]
                            [((addr & 0x7FF_FFFF) >> 9) as usize]
                            .code = 0;
                    }
                }
            }

            let start_addr_local = block.start_addr_local;
            let start_addr = block.start_addr;
            let num = block.num;
            *self.fast_lookup_entry(start_addr_local) = u64::from(u32::MAX) << 32;
            if num == 0 {
                self.jit_blocks9.remove(&start_addr);
            } else {
                self.jit_blocks7.remove(&start_addr);
            }

            if literal_invalidation {
                drop(unsafe { Box::from_raw(block_ptr) });
            } else {
                self.retire_jit_block(block_ptr);
            }
        }
    }

    /// `ARMJIT::CheckAndInvalidate<num, region>`: called on every write to
    /// memory code can run from.
    #[inline]
    pub fn check_and_invalidate(&mut self, num: u32, region: u32, addr: u32) {
        let local_addr = memory::localise_address(&self.nds, region, num, addr);
        let ranges = &self.code_mem_regions[region as usize];
        let Some(range) = ranges.get(((local_addr & 0x7FF_FFFF) >> 9) as usize) else {
            return;
        };
        if range.code & (1 << ((local_addr & 0x1FF) >> 4)) != 0 {
            self.invalidate_by_addr(local_addr);
        }
    }

    pub fn check_and_invalidate_itcm(&mut self) {
        for i in (0..ITCM_PHYSICAL_SIZE as u32).step_by(512) {
            let code = self.code_mem_regions[MEMREGION_ITCM as usize][(i >> 9) as usize].code;
            if code != 0 {
                // maybe using bitscan would be better here?
                // The thing is that in densely populated sets
                // The old fashioned way can actually be faster
                for j in (0..512u32).step_by(16) {
                    let code =
                        self.code_mem_regions[MEMREGION_ITCM as usize][(i >> 9) as usize].code;
                    if code & (1 << ((j & 0x1FF) >> 4)) != 0 {
                        self.invalidate_by_addr(i.wrapping_add(j) | (MEMREGION_ITCM << 27));
                    }
                }
            }
        }
    }

    pub fn check_and_invalidate_wvram(&mut self, bank: u32) {
        let start: u32 = if bank == 1 { 0x2_0000 } else { 0 };
        for i in (start..start.wrapping_add(0x2_0000)).step_by(512) {
            if self.code_mem_regions[MEMREGION_VWRAM as usize][(i >> 9) as usize].code != 0 {
                for j in (0..512u32).step_by(16) {
                    let code =
                        self.code_mem_regions[MEMREGION_VWRAM as usize][(i >> 9) as usize].code;
                    if code & (1 << ((j & 0x1FF) >> 4)) != 0 {
                        self.invalidate_by_addr(i.wrapping_add(j) | (MEMREGION_VWRAM << 27));
                    }
                }
            }
        }
    }

    /// `ARMJIT::LookUpBlock`.
    ///
    /// # Safety
    /// `entries` is what [`Self::setup_executable_region`] gave for the
    /// range `offset` is into.
    #[inline]
    #[must_use]
    pub unsafe fn look_up_block(
        &self,
        num: u32,
        entries: *const u64,
        offset: u32,
        addr: u32,
    ) -> Option<JitBlockEntry> {
        let entry = unsafe { *entries.add((offset >> 1) as usize) };
        (entry >> 32 == u64::from(addr | num)).then(|| self.compiler.add_entry_offset(entry as u32))
    }

    /// `ARMJIT::SetupExecutableRegion`: point the CPU's block table at the
    /// memory `block_addr` is in.
    pub fn setup_executable_region(
        &mut self,
        num: u32,
        block_addr: u32,
    ) -> Option<(*mut u64, u32, u32)> {
        // amazingly ignoring the DTCM is the proper behaviour for code fetches
        let nds = &*self.nds;
        let region = if num == 0 {
            memory::classify_address9(nds, block_addr)
        } else {
            memory::classify_address7(nds, block_addr)
        };

        if self.fast_block_lookup_regions[region as usize].is_empty() {
            return None;
        }
        let mirror = memory::get_mirror_location(nds, region, num, block_addr)?;
        let entries = &mut self.fast_block_lookup_regions[region as usize];
        let entry = unsafe { entries.as_mut_ptr().add((mirror.memory_offset >> 1) as usize) };
        Some((entry, mirror.start, mirror.size))
    }

    pub fn reset_block_cache(&mut self) {
        debug!("Resetting JIT block cache...");

        // could be replace through a function which only resets
        // the permissions but we're too lazy
        self.nds.jit_memory.reset();

        self.invalid_literals.clear();
        for entries in &mut self.fast_block_lookup_regions {
            entries.fill(u64::MAX);
        }
        for (_, block) in self.restore_candidates.drain() {
            drop(unsafe { Box::from_raw(block) });
        }
        for (_, block) in self.jit_blocks9.drain().chain(self.jit_blocks7.drain()) {
            let addrs = unsafe { (*block).address_ranges().to_vec() };
            for addr in addrs {
                let range = &mut self.code_mem_regions[(addr >> 27) as usize]
                    [((addr & 0x7FF_FFFF) >> 9) as usize];
                range.blocks.clear();
                range.code = 0;
            }
            drop(unsafe { Box::from_raw(block) });
        }

        self.compiler.reset();
    }
}

impl Drop for ArmJit {
    fn drop(&mut self) {
        self.reset_block_cache();
    }
}

/// The hash melonDS keys blocks by: XXH3 of the words, truncated.
fn hash_words(words: &[u32]) -> u32 {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    xxhash_rust::xxh3::xxh3_64(&bytes) as u32
}

/// `FloodFillSetFlags`: walk back from `start`, marking which instructions
/// must actually compute the flags something later reads.
fn flood_fill_set_flags(instrs: &mut [FetchedInstr], start: Option<usize>, mut flags: u8) {
    let Some(start) = start else { return };
    for instr in instrs[..=start].iter_mut().rev() {
        let matched = instr.info.write_flags & flags;
        let match_maybe = (instr.info.write_flags >> 4) & flags;
        if match_maybe != 0 {
            // writes flags maybe
            instr.set_flags |= match_maybe;
        }
        if matched != 0 {
            instr.set_flags |= matched;
            flags &= !matched;
            if flags == 0 {
                return;
            }
        }
    }
}

/// `DecodeLiteral`: where a literal load reads from.
fn decode_literal(thumb: bool, instr: &FetchedInstr) -> Option<u32> {
    let up = instr.instr & (1 << 23) != 0;
    let signed = |offset: u32| if up { offset } else { offset.wrapping_neg() };
    if !thumb {
        match instr.info.kind {
            info::AK_LDR_IMM | info::AK_LDRB_IMM => {
                return Some(instr.addr.wrapping_add(8).wrapping_add(signed(instr.instr & 0xFFF)));
            }
            info::AK_LDRH_IMM => {
                let offset = ((instr.instr & 0xF00) >> 4) | (instr.instr & 0xF);
                return Some(instr.addr.wrapping_add(8).wrapping_add(signed(offset)));
            }
            _ => {}
        }
    } else if instr.info.kind == info::TK_LDR_PCREL {
        return Some((instr.addr.wrapping_add(4) & !0x2).wrapping_add((instr.instr & 0xFF) << 2));
    }

    None
}

/// What `DecodeBranch` learns of a branch with a target known in advance.
#[derive(Clone, Copy)]
struct StaticBranch {
    cond: u32,
    link: bool,
    link_addr: u32,
    target: u32,
}

/// `DecodeBranch`.
fn decode_branch(
    thumb: bool,
    instr: &FetchedInstr,
    has_link: bool,
    lr: u32,
) -> Option<StaticBranch> {
    if thumb {
        let r15 = instr.addr.wrapping_add(4);
        let link = instr.info.kind == info::TK_BL_LONG;
        let link_addr = instr.addr.wrapping_add(4);
        let branch = |cond, target| Some(StaticBranch { cond, link, link_addr, target });

        if instr.info.kind == info::TK_BL_LONG && instr.instr & (1 << 12) == 0 {
            let target = r15.wrapping_add_signed(((instr.instr & 0x7FF) << 21).cast_signed() >> 9);
            let target = target.wrapping_add(((instr.instr >> 16) & 0x7FF) << 1);
            branch(0xE, target)
        } else if instr.info.kind == info::TK_B {
            let offset = ((instr.instr & 0x7FF) << 21).cast_signed() >> 20;
            branch(0xE, r15.wrapping_add_signed(offset))
        } else if instr.info.kind == info::TK_BCOND {
            let cond = (instr.instr >> 8) & 0xF;
            let offset = (instr.instr << 24).cast_signed() >> 23;
            branch(cond, r15.wrapping_add_signed(offset))
        } else if has_link && instr.info.kind == info::TK_BX && instr.a_reg(3) == 14 {
            branch(0xE, lr)
        } else {
            None
        }
    } else {
        let link = instr.info.kind == info::AK_BL;
        let link_addr = instr.addr.wrapping_add(4);
        let cond = instr.cond();
        let branch = |target| Some(StaticBranch { cond, link, link_addr, target });

        if instr.info.kind == info::AK_BL || instr.info.kind == info::AK_B {
            let offset = (instr.instr << 8).cast_signed() >> 6;
            let r15 = instr.addr.wrapping_add(8);
            branch(r15.wrapping_add_signed(offset))
        } else if has_link && instr.info.kind == info::AK_BX && instr.a_reg(0) == 14 {
            branch(lr)
        } else {
            None
        }
    }
}

/// `IsIdleLoop`: whether one iteration of a loop depends on another.
///
/// see <https://github.com/dolphin-emu/dolphin/blob/master/Source/Core/Core/PowerPC/PPCAnalyst.cpp#L678>
/// it basically checks if one iteration of a loop depends on another
/// the rules are quite simple
fn is_idle_loop(thumb: bool, instrs: &[FetchedInstr]) -> bool {
    let mut regs_written_to: u16 = 0;
    let mut regs_disallowed_to_write: u16 = 0;
    for (i, instr) in instrs.iter().enumerate() {
        if instr.info.special_kind == info::SPECIAL_WRITE_MEM {
            return false;
        }
        if !thumb && (info::AK_MSR_IMM..=info::AK_MRC).contains(&instr.info.kind) {
            return false;
        }
        if i.wrapping_add(1) < instrs.len() && instr.info.branches() {
            return false;
        }

        let src_regs = instr.info.src_regs & !(1 << 15);
        let dst_regs = instr.info.dst_regs & !(1 << 15);

        regs_disallowed_to_write |= src_regs & !regs_written_to;

        if dst_regs & regs_disallowed_to_write != 0 {
            return false;
        }
        regs_written_to |= dst_regs;
    }
    true
}

/// `InterpretARM[kind]`: the interpreter's function for an instruction the
/// table would dispatch on its bits, except where the kind says otherwise.
fn interpret_arm_kind<C: ArmCpu>(cpu: &mut C, kind: u16) {
    match kind {
        info::AK_NOP => {}
        info::AK_UNK => a_unk(cpu),
        _ => {
            let icode = ((cpu.cur_instr >> 4) & 0xF) | ((cpu.cur_instr >> 16) & 0xFF0);
            InstrTable::<C>::ARM[icode as usize](cpu);
        }
    }
}

/// `InterpretTHUMB[kind]`.
fn interpret_thumb_kind<C: ArmCpu>(cpu: &mut C, kind: u16) {
    if kind == info::TK_BL_LONG {
        t_bl_long(cpu);
    } else {
        let icode = (cpu.cur_instr >> 6) & 0x3FF;
        InstrTable::<C>::THUMB[icode as usize](cpu);
    }
}

/// `T_BL_LONG`: the two halves of a merged `bl`.
fn t_bl_long<C: ArmCpu>(cpu: &mut C) {
    t_bl_long_1(cpu);
    cpu.r[15] = cpu.r[15].wrapping_add(2);
    t_bl_long_2(cpu);
}

// ---- what the generated code calls
//
// Safety, for all of them: the generated code passes the CPU it runs for and
// buffers of the length it gives.

/// An interpreter fallback for an ARM instruction the compiler leaves alone;
/// `cur_instr` has been set.
pub(crate) unsafe extern "C" fn interpret_arm<C: ArmCpu>(cpu: *mut C) {
    let cpu = unsafe { &mut *cpu };
    let icode = ((cpu.cur_instr >> 4) & 0xF) | ((cpu.cur_instr >> 16) & 0xFF0);
    InstrTable::<C>::ARM[icode as usize](cpu);
}

/// The fallback for a kind melonDS maps to `A_UNK` whatever the table says.
pub(crate) unsafe extern "C" fn interpret_arm_unk<C: ArmCpu>(cpu: *mut C) {
    a_unk(unsafe { &mut *cpu });
}

pub(crate) unsafe extern "C" fn interpret_blx_imm<C: ArmCpu>(cpu: *mut C) {
    a_blx_imm(unsafe { &mut *cpu });
}

pub(crate) unsafe extern "C" fn interpret_thumb<C: ArmCpu>(cpu: *mut C) {
    let cpu = unsafe { &mut *cpu };
    let icode = (cpu.cur_instr >> 6) & 0x3FF;
    InstrTable::<C>::THUMB[icode as usize](cpu);
}

/// `SlowRead9`.
pub(crate) unsafe extern "C" fn slow_read9<T: BusWord>(addr: u32, cpu: *mut Armv5) -> u32 {
    let cpu = unsafe { &mut *cpu };
    let offset = addr & 0x3;
    let addr = T::align(addr);

    let val: u32 = if addr < cpu.itcm_size {
        T::read(&cpu.itcm[..], (addr & 0x7FFF) as usize).into()
    } else if addr & cpu.dtcm_mask == cpu.dtcm_base {
        T::read(cpu.dtcm.bytes(), (addr & 0x3FFF) as usize).into()
    } else {
        current_nds().arm9_read::<T>(addr).into()
    };

    if size_of::<T>() == 4 { val.rotate_right(offset << 3) } else { val }
}

/// `SlowRead7`.
pub(crate) unsafe extern "C" fn slow_read7<T: BusWord>(addr: u32) -> u32 {
    let offset = addr & 0x3;
    let addr = T::align(addr);

    let val: u32 = current_nds().arm7_read::<T>(addr).into();

    if size_of::<T>() == 4 { val.rotate_right(offset << 3) } else { val }
}

/// `SlowWrite9`.
pub(crate) unsafe extern "C" fn slow_write9<T: BusWord>(addr: u32, cpu: *mut Armv5, val: u32) {
    let cpu = unsafe { &mut *cpu };
    let addr = T::align(addr);

    if addr < cpu.itcm_size {
        let mut nds = cpu.nds;
        if let Some(jit) = nds.jit.as_mut() {
            jit.check_and_invalidate(0, MEMREGION_ITCM, addr);
        }
        T::from_u32(val).write(&mut cpu.itcm[..], (addr & 0x7FFF) as usize);
    } else if addr & cpu.dtcm_mask == cpu.dtcm_base {
        T::from_u32(val).write(cpu.dtcm.bytes_mut(), (addr & 0x3FFF) as usize);
    } else {
        current_nds().arm9_write::<T>(addr, T::from_u32(val));
    }
}

/// `SlowWrite7`.
pub(crate) unsafe extern "C" fn slow_write7<T: BusWord>(addr: u32, val: u32) {
    let addr = T::align(addr);
    current_nds().arm7_write::<T>(addr, T::from_u32(val));
}

/// `SlowBlockTransfer9`.
pub(crate) unsafe extern "C" fn slow_block_transfer9<const WRITE: bool>(
    addr: u32,
    data: *mut u64,
    num: u32,
    cpu: *mut Armv5,
) {
    let mut addr = addr & !0x3;
    let data = unsafe { std::slice::from_raw_parts_mut(data, num as usize) };
    for word in data {
        if WRITE {
            unsafe { slow_write9::<u32>(addr, cpu, *word as u32) };
        } else {
            *word = u64::from(unsafe { slow_read9::<u32>(addr, cpu) });
        }
        addr = addr.wrapping_add(4);
    }
}

/// `SlowBlockTransfer7`.
pub(crate) unsafe extern "C" fn slow_block_transfer7<const WRITE: bool>(
    addr: u32,
    data: *mut u64,
    num: u32,
) {
    let mut addr = addr & !0x3;
    let data = unsafe { std::slice::from_raw_parts_mut(data, num as usize) };
    for word in data {
        if WRITE {
            unsafe { slow_write7::<u32>(addr, *word as u32) };
        } else {
            *word = u64::from(unsafe { slow_read7::<u32>(addr) });
        }
        addr = addr.wrapping_add(4);
    }
}

// ---- the run loop: `ARMv5::Execute<CPUExecuteMode::JIT>` and the ARMv4 one

macro_rules! execute_jit {
    ($cpu:ident, $num:expr, $timestamp:ident, $target:ident, $name:literal) => {{
        let mut nds = $cpu.nds;
        set_current_nds(nds);

        if $cpu.halted != 0 {
            if $cpu.halted == 2 {
                $cpu.halted = 0;
            } else if nds.halt_interrupted($num) {
                $cpu.halted = 0;
                if nds.ime[$num as usize] & 0x1 != 0 {
                    $cpu.trigger_irq();
                }
            } else {
                nds.$timestamp = nds.$target;
                return;
            }
        }

        while nds.$timestamp < nds.$target {
            let instr_addr = $cpu.r[15].wrapping_sub(if $cpu.cpsr & 0x20 != 0 { 2 } else { 4 });

            let jit = nds.jit.as_mut().expect("execute_jit runs with the JIT");
            if instr_addr < $cpu.fast_block_lookup_start
                || instr_addr
                    >= $cpu.fast_block_lookup_start.wrapping_add($cpu.fast_block_lookup_size)
            {
                match jit.setup_executable_region($num, instr_addr) {
                    Some((entry, start, size)) => {
                        $cpu.fast_block_lookup = entry;
                        $cpu.fast_block_lookup_start = start;
                        $cpu.fast_block_lookup_size = size;
                    }
                    None => {
                        nds.$timestamp = nds.$target;
                        error!(concat!($name, " PC in non executable region {:08X}"), $cpu.r[15]);
                        return;
                    }
                }
            }

            let block = unsafe {
                jit.look_up_block(
                    $num,
                    $cpu.fast_block_lookup,
                    instr_addr.wrapping_sub($cpu.fast_block_lookup_start),
                    instr_addr,
                )
            };
            match block {
                Some(block) => {
                    let dispatch = jit.compiler.dispatcher();
                    unsafe { dispatch(std::ptr::from_mut(&mut *$cpu).cast(), block) };
                }
                None => jit.compile_block(&mut *$cpu),
            }

            if $cpu.halted != 0 || $cpu.irq || $cpu.idle_loop != 0 {
                // this order is crucial otherwise idle loops waiting for an IRQ won't function
                if $cpu.irq {
                    $cpu.trigger_irq();
                }

                if $cpu.halted != 0 || $cpu.idle_loop != 0 {
                    if ($cpu.halted == 1 || $cpu.idle_loop != 0) && nds.$timestamp < nds.$target {
                        $cpu.cycles = 0;
                        nds.$timestamp = nds.$target;
                    }
                    $cpu.idle_loop = 0;
                    break;
                }
            }

            nds.$timestamp = nds.$timestamp.wrapping_add_signed($cpu.cycles.into());
            $cpu.cycles = 0;
        }

        if $cpu.halted == 2 {
            $cpu.halted = 0;
        }

        // ARMv4 only: the DSi's soft reset
        if $num == 1 && $cpu.halted == 4 {
            debug_assert_eq!(nds.console_type, 1);
            nds.soft_reset();
            $cpu.halted = 2;
        }
    }};
}

impl Armv5 {
    /// `ARMv5::Execute<CPUExecuteMode::JIT>`.
    pub fn execute_jit(&mut self) {
        let cpu = self;
        execute_jit!(cpu, 0u32, arm9_timestamp, arm9_target, "ARMv5");
    }
}

impl Armv4 {
    /// `ARMv4::Execute<CPUExecuteMode::JIT>`.
    pub fn execute_jit(&mut self) {
        let cpu = self;
        execute_jit!(cpu, 1u32, arm7_timestamp, arm7_target, "ARMv4");
        // TODO(port): halted == 4, DSi soft reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state a program leaves: registers, CPSR, and the RAM it works in.
    #[derive(Debug, PartialEq, Eq)]
    struct Outcome {
        r: [u32; 16],
        cpsr: u32,
        ram: Vec<u8>,
    }

    /// Run `code` (words at 0x02000000) on the ARM9 until it spins at its
    /// end, `passes` times over.
    fn run(code: &[u32], passes: u64, jit: Option<JitArgs>) -> Outcome {
        let nds = run_nds(code, passes, jit);
        let mut r = nds.arm9.r;
        // where in the final `b .` it stopped depends on how it was run
        r[15] = 0;
        Outcome { r, cpsr: nds.arm9.cpsr, ram: nds.main_ram.bytes()[0x1000..0x3000].to_vec() }
    }

    /// [`run`], leaving the console as it ends.
    fn run_nds(code: &[u32], passes: u64, jit: Option<JitArgs>) -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.set_jit_args(jit);
        for (i, &word) in code.iter().enumerate() {
            nds.arm9_write(0x0200_0000_u32.wrapping_add((i as u32).wrapping_mul(4)), word);
        }
        // Compiling a block runs it once in the interpreter; the later passes
        // run the compiled code.
        for pass in 0..passes {
            nds.arm9.r[13] = 0x0200_3000;
            nds.arm9.jump_to(0x0200_0000, false);
            nds.arm9_target = pass.wrapping_add(1).wrapping_mul(20_000);
            if jit.is_some() {
                nds.arm9.execute_jit();
            } else {
                nds.arm9.execute();
            }
        }
        if let Some(jit) = nds.jit.as_ref() {
            assert!(!jit.jit_blocks9.is_empty(), "blocks were compiled");
        }
        nds
    }

    /// ARM and THUMB code: arithmetic and flags, a loop, multiplies, CLZ,
    /// loads and stores of each size, LDM/STM, MRS, conditional moves, BL and
    /// BX both ways, PUSH/POP and a literal load.
    const MIXED: [u32; 40] = [
        0xE3A0_0000, // 00 mov r0, #0
        0xE3A0_100A, // 04 mov r1, #10
        0xE080_0001, // 08 add r0, r0, r1
        0xE251_1001, // 0C subs r1, r1, #1
        0x1AFF_FFFC, // 10 bne 08
        0xE3A0_2402, // 14 mov r2, #0x02000000
        0xE282_2A01, // 18 add r2, r2, #0x1000
        0xE582_0000, // 1C str r0, [r2]
        0xE592_3000, // 20 ldr r3, [r2]
        0xE004_0093, // 24 mul r4, r3, r0
        0xE085_4394, // 28 umull r4, r5, r4, r3
        0xE16F_6F14, // 2C clz r6, r4
        0xE8A2_007F, // 30 stmia r2!, {r0-r6}
        0xE932_0380, // 34 ldmdb r2!, {r7-r9}
        0xE1D2_70B2, // 38 ldrh r7, [r2, #2]
        0xE1D2_80D1, // 3C ldrsb r8, [r2, #1]
        0xE1C2_70B6, // 40 strh r7, [r2, #6]
        0xE10F_9000, // 44 mrs r9, cpsr
        0xE3A0_A00D, // 48 mov r10, #13
        0xEB00_0002, // 4C bl 5C
        0xE28A_A001, // 50 add r10, r10, #1
        0xEA00_0005, // 54 b 70
        0xE1A0_0000, // 58 nop
        0xE35A_000D, // 5C cmp r10, #13
        0x03A0_B007, // 60 moveq r11, #7
        0x13A0_B009, // 64 movne r11, #9
        0xE12F_FF1E, // 68 bx lr
        0xE1A0_0000, // 6C nop
        0xE28F_C001, // 70 add r12, pc, #1
        0xE12F_FF1C, // 74 bx r12
        // 78 movs r0, #5; movs r1, #3
        0x2103_2005,
        // 7C adds r2, r0, r1; muls r0, r1
        0x4348_1842,
        // 80 push {r1, r2}; pop {r3, r4}
        0xBC18_B406,
        // 84 subs r1, #1; bne 84
        0xD1FD_3901,
        // 88 ldr r5, [pc, #8]; mov r6, sp
        0x466E_4D02,
        // 8C add r7, pc, #4; bx pc
        0x4778_A701,
        0xEA00_0000, // 90 b 98
        0xDEAD_BEEF, // 94 literal
        0xE1A0_0000, // 98 nop
        0xEAFF_FFFE, // 9C b .
    ];

    #[test]
    fn jit_matches_the_interpreter() {
        let interpreted = run(&MIXED, 3, None);
        assert_eq!(interpreted.r[5], 0xDEAD_BEEF, "the program ran to its end");
        assert_eq!(interpreted.r[11], 7);
        for args in [
            JitArgs::default(),
            JitArgs {
                literal_optimizations: false,
                branch_optimizations: false,
                ..JitArgs::default()
            },
            JitArgs { max_block_size: 1, ..JitArgs::default() },
            JitArgs { fast_memory: false, ..JitArgs::default() },
        ] {
            let jitted = run(&MIXED, 3, Some(args));
            assert_eq!(jitted, interpreted, "{args:?}");
        }
    }

    #[test]
    fn fast_memory_maps_what_the_code_touches() {
        let nds = run_nds(&MIXED, 3, Some(JitArgs::default()));
        let supported = cfg!(any(windows, target_os = "linux", target_os = "android"));
        assert_eq!(nds.jit_memory.is_fast_mem_supported(), supported);
        if !supported {
            return; // nothing to map on this host
        }
        assert!(nds.jit.as_ref().is_some_and(|jit| jit.fast_memory_enabled()));
        assert!(!nds.jit_memory.is_unmapped(0, 0x0200_1000), "main RAM is mapped");
        assert!(nds.jit_memory.is_unmapped(1, 0x0200_1000), "only for the CPU that ran");
    }

    #[test]
    fn fast_memory_patches_what_it_cannot_map() {
        // conditional accesses take the fast path whatever they touch, so
        // these fault on I/O and are rewritten to the slow path
        let code = [
            0xE3A0_0301, // 00 mov r0, #0x04000000
            0xE3A0_1001, // 04 mov r1, #1
            0xE150_0000, // 08 cmp r0, r0
            0x0580_1208, // 0C streq r1, [r0, #0x208] (IME)
            0x0590_2208, // 10 ldreq r2, [r0, #0x208]
            0x01D0_30B4, // 14 ldrheq r3, [r0, #4] (DISPSTAT)
            0xE3A0_4402, // 18 mov r4, #0x02000000
            0x0584_1100, // 1C streq r1, [r4, #0x100]
            0xEAFF_FFFE, // 20 b .
        ];
        let interpreted = run_nds(&code, 3, None);
        assert_eq!(interpreted.ime[0], 1);
        let jitted = run_nds(&code, 3, Some(JitArgs::default()));
        assert_eq!(jitted.ime[0], 1);
        assert_eq!(jitted.arm9.r[..5], interpreted.arm9.r[..5]);
        assert_eq!(jitted.main_ram.bytes()[0x100], 1);
        if jitted.jit_memory.is_fast_mem_supported() {
            assert!(!jitted.jit_memory.is_unmapped(0, 0x0200_0000), "main RAM is mapped");
            assert!(jitted.jit_memory.is_unmapped(0, 0x0400_0000), "I/O never is");
        }
    }

    #[test]
    fn writing_code_invalidates_it() {
        let code = [
            0xEB00_000A, // 00 bl 30
            0xE1A0_2001, // 04 mov r2, r1
            0xE59F_0018, // 08 ldr r0, [pc, #24]
            0xE58F_001C, // 0C str r0, [pc, #28] (to 30)
            0xEB00_0006, // 10 bl 30
            0xE1A0_3001, // 14 mov r3, r1
            0xEAFF_FFFE, // 18 b .
            0xE1A0_0000, // 1C
            0xE1A0_0000, // 20
            0xE1A0_0000, // 24
            0xE3A0_1063, // 28 literal: mov r1, #0x63
            0xE1A0_0000, // 2C
            0xE3A0_1001, // 30 mov r1, #1
            0xE12F_FF1E, // 34 bx lr
        ];
        let interpreted = run(&code, 1, None);
        assert_eq!((interpreted.r[2], interpreted.r[3]), (1, 0x63));
        // following the first BL would compile the old function into the
        // writing block, which keeps running it, as on melonDS
        let args = JitArgs { branch_optimizations: false, ..JitArgs::default() };
        assert_eq!(run(&code, 1, Some(args)), interpreted);
    }

    fn instr(info: Info) -> FetchedInstr {
        FetchedInstr { info, ..FetchedInstr::default() }
    }

    #[test]
    fn flags_are_set_only_where_read() {
        // adds; adds; beq - only the second adds has to compute Z
        let adds = info::decode(false, 0, 0xE291_0001, false);
        let mut instrs = [instr(adds), instr(adds)];
        flood_fill_set_flags(&mut instrs, Some(1), info::FLAG_Z);
        assert_eq!(instrs[1].set_flags, info::FLAG_Z);
        assert_eq!(instrs[0].set_flags, 0);
    }

    #[test]
    fn branches_decode_to_their_targets() {
        // b . (ARM, at 0x0200_0000)
        let mut b = instr(info::decode(false, 0, 0xEAFF_FFFE, false));
        b.instr = 0xEAFF_FFFE;
        b.addr = 0x0200_0000;
        let branch = decode_branch(false, &b, false, 0).unwrap();
        assert_eq!(branch.target, 0x0200_0000);
        assert_eq!(branch.cond, 0xE);

        // beq . (THUMB)
        let mut beq = instr(info::decode(true, 0, 0xD0FE, false));
        beq.instr = 0xD0FE;
        beq.addr = 0x0200_0100;
        let branch = decode_branch(true, &beq, false, 0).unwrap();
        assert_eq!((branch.target, branch.cond), (0x0200_0100, 0));
    }

    #[test]
    fn a_wait_loop_is_idle_and_a_counter_is_not() {
        // ldr r0, [r1]; cmp r0, #0; beq .-8 : reads only
        let wait = [
            instr(info::decode(false, 0, 0xE591_0000, false)),
            instr(info::decode(false, 0, 0xE350_0000, false)),
            instr(info::decode(false, 0, 0x0AFF_FFFC, false)),
        ];
        assert!(is_idle_loop(false, &wait));

        // add r0, r0, #1; cmp r0, #10; bne .-8 : depends on the last iteration
        let count = [
            instr(info::decode(false, 0, 0xE280_0001, false)),
            instr(info::decode(false, 0, 0xE350_000A, false)),
            instr(info::decode(false, 0, 0x1AFF_FFFC, false)),
        ];
        assert!(!is_idle_loop(false, &count));
    }

    #[test]
    fn literals_are_found() {
        let mut ldr = instr(info::decode(false, 0, 0xE59F_0004, false));
        ldr.instr = 0xE59F_0004;
        ldr.addr = 0x0200_0000;
        assert_eq!(decode_literal(false, &ldr), Some(0x0200_000C));
    }
}
