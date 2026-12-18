//! `ARMJIT_Memory.cpp`: which region an address is in, where its code lives
//! and how far a mirror reaches, and fast memory.
//!
//! Fast memory, as melonDS's comment has it: "Basically we're repurposing a
//! big piece of virtual memory and map the memory regions as they're
//! structured on the DS in it." Main RAM, shared WRAM, the ARM7's WRAM and
//! the DTCM live in one block of shared memory; the ARM9's and the ARM7's
//! address spaces are 4 GB views of the host's address space past it, where a
//! mirror is mapped the first time an access faults on it. An access the
//! mapping cannot serve (I/O, VRAM, code that has to be invalidated) faults
//! for good, and the handler rewrites it into a call to the slow path.
//!
//! Supported on Windows (`VirtualAlloc2` placeholders) and Linux (`shm_open`
//! and `mmap`); elsewhere, as melonDS on Apple, the block is ordinary memory
//! and fast memory stays off. TODO(port): the BSDs.

use crate::{
    logging::{debug, error, info},
    mem::{
        ARM7_WRAM_SIZE, DTCM_PHYSICAL_SIZE, ITCM_PHYSICAL_SIZE, MAIN_RAM_MAX_SIZE, SHARED_WRAM_SIZE,
    },
    nds::{Nds, NdsPtr},
};

pub const MEMREGION_OTHER: u32 = 0;
pub const MEMREGION_ITCM: u32 = 1;
pub const MEMREGION_DTCM: u32 = 2;
pub const MEMREGION_BIOS9: u32 = 3;
pub const MEMREGION_MAIN_RAM: u32 = 4;
pub const MEMREGION_SHARED_WRAM: u32 = 5;
pub const MEMREGION_IO9: u32 = 6;
pub const MEMREGION_VRAM: u32 = 7;
pub const MEMREGION_BIOS7: u32 = 8;
pub const MEMREGION_WRAM7: u32 = 9;
pub const MEMREGION_IO7: u32 = 10;
pub const MEMREGION_WIFI: u32 = 11;
pub const MEMREGION_VWRAM: u32 = 12;
// DSi
#[allow(dead_code)]
pub const MEMREGION_BIOS9_DSI: u32 = 13;
pub const MEMREGION_BIOS7_DSI: u32 = 14;
#[allow(dead_code)]
pub const MEMREGION_NEW_SHARED_WRAM_A: u32 = 15;
#[allow(dead_code)]
pub const MEMREGION_NEW_SHARED_WRAM_B: u32 = 16;
#[allow(dead_code)]
pub const MEMREGION_NEW_SHARED_WRAM_C: u32 = 17;
pub const MEMREGIONS_COUNT: usize = 18;

/// `PageSize`: what fast memory maps and protects at once, which also bounds
/// the `PageContainsCode` scans. melonDS takes the host's page, 4 or 16 KB;
/// an x86-64 host's is 4 KB, and fast memory stays off on any other.
pub const PAGE_SIZE: u32 = REGULAR_PAGE_SIZE;
/// `PageShift`.
pub const PAGE_SHIFT: u32 = PAGE_SIZE.trailing_zeros();

pub const LARGE_PAGE_SIZE: u32 = 0x4000;
pub const REGULAR_PAGE_SIZE: u32 = 0x1000;

/// `RoundUp`: to a large page.
const fn round_up(size: u32) -> u32 {
    size.wrapping_add(LARGE_PAGE_SIZE.wrapping_sub(1)) & !LARGE_PAGE_SIZE.wrapping_sub(1)
}

/// `NWRAMSize`, the DSi's new shared WRAM banks.
const NWRAM_SIZE: u32 = 0x4_0000;

pub const MEM_BLOCK_MAIN_RAM_OFFSET: u32 = 0;
pub const MEM_BLOCK_SWRAM_OFFSET: u32 = round_up(MAIN_RAM_MAX_SIZE as u32);
pub const MEM_BLOCK_ARM7_WRAM_OFFSET: u32 =
    MEM_BLOCK_SWRAM_OFFSET.wrapping_add(round_up(SHARED_WRAM_SIZE as u32));
pub const MEM_BLOCK_DTCM_OFFSET: u32 =
    MEM_BLOCK_ARM7_WRAM_OFFSET.wrapping_add(round_up(ARM7_WRAM_SIZE as u32));
pub const MEM_BLOCK_NWRAM_A_OFFSET: u32 =
    MEM_BLOCK_DTCM_OFFSET.wrapping_add(round_up(DTCM_PHYSICAL_SIZE as u32));
pub const MEM_BLOCK_NWRAM_B_OFFSET: u32 =
    MEM_BLOCK_NWRAM_A_OFFSET.wrapping_add(round_up(NWRAM_SIZE));
pub const MEM_BLOCK_NWRAM_C_OFFSET: u32 =
    MEM_BLOCK_NWRAM_B_OFFSET.wrapping_add(round_up(NWRAM_SIZE));
pub const MEMORY_TOTAL_SIZE: u32 = MEM_BLOCK_NWRAM_C_OFFSET.wrapping_add(round_up(NWRAM_SIZE));

const ADDR_SPACE_SIZE: u64 = 0x1_0000_0000;
const VIRTMEM_AREA_SIZE: u64 =
    ADDR_SPACE_SIZE.wrapping_mul(2).wrapping_add(MEMORY_TOTAL_SIZE as u64);

/// How far a mirror reaches: `(memory_offset, mirror_start, mirror_size)`.
pub struct Mirror {
    pub memory_offset: u32,
    pub start: u32,
    pub size: u32,
}

/// `SharedWRAM`'s offset into the shared WRAM block.
/// The bank of the new shared WRAM a `memregion_NewSharedWRAM_*` is.
const fn region_bank(region: u32) -> usize {
    region.wrapping_sub(MEMREGION_NEW_SHARED_WRAM_A) as usize
}

fn swram_offset(nds: &Nds, mem: *mut u8) -> u32 {
    let base = nds.shared_wram.bytes().as_ptr();
    let offset = (mem as usize).wrapping_sub(base as usize);
    u32::try_from(offset).unwrap_or(0)
}

/// `ARMJIT_Memory::ClassifyAddress9`.
#[must_use]
pub fn classify_address9(nds: &Nds, addr: u32) -> u32 {
    if addr < nds.arm9.itcm_size {
        MEMREGION_ITCM
    } else if addr & nds.arm9.dtcm_mask == nds.arm9.dtcm_base {
        MEMREGION_DTCM
    } else {
        if nds.console_type == 1 && addr >= 0xFFFF_0000 && nds.dsi.scfg_bios & (1 << 1) == 0 {
            if addr >= 0xFFFF_8000 && nds.dsi.scfg_bios & (1 << 0) != 0 {
                return MEMREGION_OTHER;
            }

            return MEMREGION_BIOS9_DSI;
        }

        if addr & 0xFFFF_F000 == 0xFFFF_0000 {
            return MEMREGION_BIOS9;
        }

        match addr & 0xFF00_0000 {
            0x0200_0000 => MEMREGION_MAIN_RAM,
            0x0300_0000 => {
                if nds.console_type == 1
                    && let Some(bank) = nds.nwram_bank_at(0, addr)
                {
                    return MEMREGION_NEW_SHARED_WRAM_A.wrapping_add(bank as u32);
                }

                if nds.swram_arm9.mem.is_null() { MEMREGION_OTHER } else { MEMREGION_SHARED_WRAM }
            }
            0x0400_0000 => MEMREGION_IO9,
            0x0600_0000 => MEMREGION_VRAM,
            0x0C00_0000 => {
                if nds.console_type == 1 {
                    MEMREGION_MAIN_RAM
                } else {
                    MEMREGION_OTHER
                }
            }
            _ => MEMREGION_OTHER,
        }
    }
}

/// `ARMJIT_Memory::ClassifyAddress7`.
#[must_use]
pub fn classify_address7(nds: &Nds, addr: u32) -> u32 {
    if nds.console_type == 1 && addr < 0x0001_0000 && nds.dsi.scfg_bios & (1 << 9) == 0 {
        if addr >= 0x0000_8000 && nds.dsi.scfg_bios & (1 << 8) != 0 {
            return MEMREGION_OTHER;
        }

        return MEMREGION_BIOS7_DSI;
    }

    if addr < 0x0000_4000 {
        MEMREGION_BIOS7
    } else {
        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 => MEMREGION_MAIN_RAM,
            0x0300_0000 => {
                if nds.console_type == 1
                    && let Some(bank) = nds.nwram_bank_at(1, addr)
                {
                    return MEMREGION_NEW_SHARED_WRAM_A.wrapping_add(bank as u32);
                }

                if nds.swram_arm7.mem.is_null() { MEMREGION_WRAM7 } else { MEMREGION_SHARED_WRAM }
            }
            0x0380_0000 => MEMREGION_WRAM7,
            0x0400_0000 => MEMREGION_IO7,
            0x0480_0000 => MEMREGION_WIFI,
            0x0600_0000 | 0x0680_0000 => MEMREGION_VWRAM,
            0x0C00_0000 | 0x0C80_0000 => {
                if nds.console_type == 1 {
                    MEMREGION_MAIN_RAM
                } else {
                    MEMREGION_OTHER
                }
            }
            _ => MEMREGION_OTHER,
        }
    }
}

/// `ARMJIT_Memory::GetMirrorLocation`.
#[must_use]
pub fn get_mirror_location(nds: &Nds, region: u32, num: u32, addr: u32) -> Option<Mirror> {
    let mirror = |start: u32, size: u32| Some(Mirror { memory_offset: 0, start, size });
    match region {
        MEMREGION_ITCM if num == 0 => {
            mirror(addr & !(ITCM_PHYSICAL_SIZE as u32).wrapping_sub(1), ITCM_PHYSICAL_SIZE as u32)
        }
        MEMREGION_DTCM if num == 0 => {
            mirror(addr & !(DTCM_PHYSICAL_SIZE as u32).wrapping_sub(1), DTCM_PHYSICAL_SIZE as u32)
        }
        MEMREGION_MAIN_RAM => mirror(addr & !nds.main_ram_mask, nds.main_ram_mask.wrapping_add(1)),
        MEMREGION_BIOS9 if num == 0 => mirror(addr & !0xFFF, 0x1000),
        MEMREGION_BIOS7 if num == 1 => mirror(0, 0x4000),
        MEMREGION_SHARED_WRAM => {
            let swram = if num == 0 { nds.swram_arm9 } else { nds.swram_arm7 };
            if swram.mem.is_null() {
                return None;
            }
            Some(Mirror {
                memory_offset: swram_offset(nds, swram.mem),
                start: addr & !swram.mask,
                size: swram.mask.wrapping_add(1),
            })
        }
        MEMREGION_WRAM7 if num == 1 => {
            mirror(addr & !(ARM7_WRAM_SIZE as u32).wrapping_sub(1), ARM7_WRAM_SIZE as u32)
        }
        MEMREGION_VRAM if num == 0 => mirror(addr & !0xF_FFFF, 0x10_0000),
        MEMREGION_VWRAM if num == 1 => mirror(addr & !0x3_FFFF, 0x4_0000),
        MEMREGION_NEW_SHARED_WRAM_A..=MEMREGION_NEW_SHARED_WRAM_C => {
            // `None` where the slot is zero filled memory
            let (part_offset, size) = nds.nwram_part_at(region_bank(region), num, addr)?;
            Some(Mirror { memory_offset: part_offset, start: addr & !size.wrapping_sub(1), size })
        }
        MEMREGION_BIOS9_DSI if num == 0 => {
            let size = if nds.dsi.scfg_bios & (1 << 0) != 0 { 0x8000 } else { 0x1_0000 };
            mirror(addr & !0xFFFF, size)
        }
        MEMREGION_BIOS7_DSI if num == 1 => {
            let size = if nds.dsi.scfg_bios & (1 << 8) != 0 { 0x8000 } else { 0x1_0000 };
            mirror(addr & !0xFFFF, size)
        }
        _ => None,
    }
}

/// `ARMJIT_Memory::LocaliseAddress`: the region in the top five bits, the
/// offset into its memory below.
#[must_use]
pub fn localise_address(nds: &Nds, region: u32, num: u32, addr: u32) -> u32 {
    match region {
        MEMREGION_ITCM => {
            (addr & (ITCM_PHYSICAL_SIZE as u32).wrapping_sub(1)) | (MEMREGION_ITCM << 27)
        }
        MEMREGION_MAIN_RAM => (addr & nds.main_ram_mask) | (MEMREGION_MAIN_RAM << 27),
        MEMREGION_BIOS9 => (addr & 0xFFF) | (MEMREGION_BIOS9 << 27),
        MEMREGION_BIOS7 => (addr & 0x3FFF) | (MEMREGION_BIOS7 << 27),
        MEMREGION_SHARED_WRAM => {
            let swram = if num == 0 { nds.swram_arm9 } else { nds.swram_arm7 };
            (addr & swram.mask).wrapping_add(swram_offset(nds, swram.mem))
                | (MEMREGION_SHARED_WRAM << 27)
        }
        MEMREGION_WRAM7 => {
            (addr & (ARM7_WRAM_SIZE as u32).wrapping_sub(1)) | (MEMREGION_WRAM7 << 27)
        }
        // TODO: take mapping properly into account
        MEMREGION_VRAM => (addr & 0xF_FFFF) | (MEMREGION_VRAM << 27),
        // same here
        MEMREGION_VWRAM => (addr & 0x3_FFFF) | (MEMREGION_VWRAM << 27),
        MEMREGION_NEW_SHARED_WRAM_A..=MEMREGION_NEW_SHARED_WRAM_C => {
            match nds.nwram_part_at(region_bank(region), num, addr) {
                Some((part_offset, size)) => {
                    part_offset.wrapping_add(addr & size.wrapping_sub(1)) | (region << 27)
                }
                None => MEMREGION_OTHER << 27, // zero filled memory
            }
        }
        MEMREGION_BIOS9_DSI | MEMREGION_BIOS7_DSI => (addr & 0xFFFF) | (region << 27),
        _ => MEMREGION_OTHER << 27,
    }
}

#[cfg(windows)]
#[path = "armjit_memory/windows.rs"]
mod os;
#[cfg(any(target_os = "linux", target_os = "android"))]
#[path = "armjit_memory/linux.rs"]
mod os;
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
#[path = "armjit_memory/other.rs"]
mod os;

// ---- fast memory

/// `OffsetsPerRegion`: where a region lives in the memory block, `u32::MAX`
/// where it cannot be mapped.
const OFFSETS_PER_REGION: [u32; MEMREGIONS_COUNT] = [
    u32::MAX,
    u32::MAX,
    MEM_BLOCK_DTCM_OFFSET,
    u32::MAX,
    MEM_BLOCK_MAIN_RAM_OFFSET,
    MEM_BLOCK_SWRAM_OFFSET,
    u32::MAX,
    u32::MAX,
    u32::MAX,
    MEM_BLOCK_ARM7_WRAM_OFFSET,
    u32::MAX,
    u32::MAX,
    u32::MAX,
    u32::MAX,
    u32::MAX,
    MEM_BLOCK_NWRAM_A_OFFSET,
    MEM_BLOCK_NWRAM_B_OFFSET,
    MEM_BLOCK_NWRAM_C_OFFSET,
];

const MEMSTATE_UNMAPPED: u8 = 0;
const MEMSTATE_MAPPED_RW: u8 = 1;
const MEMSTATE_MAPPED_PROTECTED: u8 = 2;

/// `Mapping`: a mirror mapped into one of the address spaces.
#[derive(Debug, Clone, Copy)]
struct Mapping {
    addr: u32,
    size: u32,
    local_offset: u32,
    num: u32,
}

/// `ARMJIT_Memory`.
pub struct ArmJitMemory {
    nds: NdsPtr,
    /// `MemoryBase`: the block, then the two address spaces when
    /// [`Self::is_fast_mem_supported`].
    memory_base: *mut u8,
    pub fast_mem9_start: *mut u8,
    pub fast_mem7_start: *mut u8,
    host: os::Host,
    mapping_status9: Box<[u8]>,
    mapping_status7: Box<[u8]>,
    mappings: [Vec<Mapping>; MEMREGIONS_COUNT],
}

impl ArmJitMemory {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Box<Self> {
        let (memory_base, host) = os::Host::create();
        let fast_mem9_start = memory_base.wrapping_add(MEMORY_TOTAL_SIZE as usize);
        Box::new(Self {
            nds,
            memory_base,
            fast_mem9_start,
            fast_mem7_start: fast_mem9_start.wrapping_add(ADDR_SPACE_SIZE as usize),
            host,
            mapping_status9: vec![MEMSTATE_UNMAPPED; 1 << (32 - PAGE_SHIFT)].into_boxed_slice(),
            mapping_status7: vec![MEMSTATE_UNMAPPED; 1 << (32 - PAGE_SHIFT)].into_boxed_slice(),
            mappings: std::array::from_fn(|_| Vec::new()),
        })
    }

    /// `IsFastMemSupported`: whether this block has the address spaces.
    #[must_use]
    pub fn is_fast_mem_supported(&self) -> bool {
        self.host.has_address_spaces()
    }

    #[must_use]
    pub const fn main_ram(&self) -> *mut u8 {
        self.memory_base.wrapping_add(MEM_BLOCK_MAIN_RAM_OFFSET as usize)
    }

    #[must_use]
    pub const fn shared_wram(&self) -> *mut u8 {
        self.memory_base.wrapping_add(MEM_BLOCK_SWRAM_OFFSET as usize)
    }

    #[must_use]
    pub const fn arm7_wram(&self) -> *mut u8 {
        self.memory_base.wrapping_add(MEM_BLOCK_ARM7_WRAM_OFFSET as usize)
    }

    /// `GetNWRAM_A`, `_B` or `_C`.
    #[must_use]
    pub const fn nwram(&self, bank: usize) -> *mut u8 {
        let offset = match bank {
            0 => MEM_BLOCK_NWRAM_A_OFFSET,
            1 => MEM_BLOCK_NWRAM_B_OFFSET,
            _ => MEM_BLOCK_NWRAM_C_OFFSET,
        };
        self.memory_base.wrapping_add(offset as usize)
    }

    #[must_use]
    pub const fn arm9_dtcm(&self) -> *mut u8 {
        self.memory_base.wrapping_add(MEM_BLOCK_DTCM_OFFSET as usize)
    }

    /// `FastMem9Start` or `FastMem7Start`.
    #[must_use]
    pub const fn fast_mem_start(&self, num: u32) -> *mut u8 {
        if num == 0 { self.fast_mem9_start } else { self.fast_mem7_start }
    }

    /// The ARM9's `DTCMBase` and the DTCM's size, `~DTCMMask + 1`.
    fn dtcm(&self) -> (u32, u32) {
        let arm9 = &self.nds.arm9;
        (arm9.dtcm_base, (!arm9.dtcm_mask).wrapping_add(1))
    }

    fn statuses(&mut self, num: u32) -> &mut [u8] {
        if num == 0 { &mut self.mapping_status9 } else { &mut self.mapping_status7 }
    }

    fn map_into_range(&mut self, addr: u32, num: u32, offset: u32, size: u32) -> bool {
        debug_assert!(addr & PAGE_SIZE.wrapping_sub(1) == 0);
        debug_assert!(offset & PAGE_SIZE.wrapping_sub(1) == 0);
        debug_assert!(size & PAGE_SIZE.wrapping_sub(1) == 0);

        let dst = self.fast_mem_start(num).wrapping_add(addr as usize);
        self.host.map(dst, offset, size)
    }

    fn unmap_from_range(&mut self, addr: u32, num: u32, offset: u32, size: u32) -> bool {
        debug_assert!(addr & PAGE_SIZE.wrapping_sub(1) == 0);
        debug_assert!(offset & PAGE_SIZE.wrapping_sub(1) == 0);
        debug_assert!(size & PAGE_SIZE.wrapping_sub(1) == 0);

        let dst = self.fast_mem_start(num).wrapping_add(addr as usize);
        self.host.unmap(dst, offset, size)
    }

    /// `SetCodeProtectionRange`: 0 no access, 1 read-only, 2 read-write.
    fn set_code_protection_range(&self, addr: u32, size: u32, num: u32, protection: u8) {
        debug_assert!(addr & PAGE_SIZE.wrapping_sub(1) == 0);
        debug_assert!(size & PAGE_SIZE.wrapping_sub(1) == 0);

        let dst = self.fast_mem_start(num).wrapping_add(addr as usize);
        os::protect(dst, size, protection);
    }

    /// `Mapping::Unmap`.
    fn unmap_mapping(&mut self, mapping: Mapping, region: u32) {
        let (dtcm_start, dtcm_size) = self.dtcm();
        let skip_dtcm = mapping.num == 0 && region != MEMREGION_DTCM;
        let statuses = self.statuses(mapping.num);
        let page = |addr: u32| (addr >> PAGE_SHIFT) as usize;
        let mut offset = 0u32;
        while offset < mapping.size {
            if skip_dtcm && mapping.addr.wrapping_add(offset) == dtcm_start {
                offset = offset.wrapping_add(dtcm_size);
            } else {
                let status = statuses[page(mapping.addr.wrapping_add(offset))];
                while offset < mapping.size
                    && statuses[page(mapping.addr.wrapping_add(offset))] == status
                    && (!skip_dtcm || mapping.addr.wrapping_add(offset) != dtcm_start)
                {
                    let at = page(mapping.addr.wrapping_add(offset));
                    debug_assert!(statuses[at] != MEMSTATE_UNMAPPED);
                    statuses[at] = MEMSTATE_UNMAPPED;
                    offset = offset.wrapping_add(PAGE_SIZE);
                }
            }
        }

        let base = OFFSETS_PER_REGION[region as usize].wrapping_add(mapping.local_offset);
        let dtcm_end = dtcm_start.wrapping_add(dtcm_size);
        if mapping.num == 0
            && dtcm_end >= mapping.addr
            && dtcm_start < mapping.addr.wrapping_add(mapping.size)
        {
            if dtcm_start > mapping.addr {
                let size = dtcm_start.wrapping_sub(mapping.addr);
                let success = self.unmap_from_range(mapping.addr, 0, base, size);
                debug_assert!(success);
            }
            if dtcm_end < mapping.addr.wrapping_add(mapping.size) {
                let offset = dtcm_start.wrapping_sub(mapping.addr).wrapping_add(dtcm_size);
                let success = self.unmap_from_range(
                    dtcm_end,
                    0,
                    base.wrapping_add(offset),
                    mapping.size.wrapping_sub(offset),
                );
                debug_assert!(success);
            }
        } else {
            let success = self.unmap_from_range(mapping.addr, mapping.num, base, mapping.size);
            debug_assert!(success);
        }
    }

    /// `ARMJIT_Memory::SetCodeProtection`: whether writes to the page of
    /// `region` at `offset` fault, as they have to while it holds code.
    pub fn set_code_protection(&mut self, region: u32, offset: u32, protect: bool) {
        let offset = offset & !PAGE_SIZE.wrapping_sub(1);

        let (dtcm_base, dtcm_mask) = (self.nds.arm9.dtcm_base, self.nds.arm9.dtcm_mask);
        for i in 0..self.mappings[region as usize].len() {
            let mapping = self.mappings[region as usize][i];

            if offset < mapping.local_offset
                || offset >= mapping.local_offset.wrapping_add(mapping.size)
            {
                continue;
            }

            let effective_addr =
                mapping.addr.wrapping_add(offset.wrapping_sub(mapping.local_offset));
            if mapping.num == 0
                && region != MEMREGION_DTCM
                && effective_addr & dtcm_mask == dtcm_base
            {
                continue;
            }

            let states = self.statuses(mapping.num);
            let at = (effective_addr >> PAGE_SHIFT) as usize;
            debug_assert_eq!(
                states[at],
                if protect { MEMSTATE_MAPPED_RW } else { MEMSTATE_MAPPED_PROTECTED }
            );
            states[at] = if protect { MEMSTATE_MAPPED_PROTECTED } else { MEMSTATE_MAPPED_RW };

            self.set_code_protection_range(
                effective_addr,
                PAGE_SIZE,
                mapping.num,
                if protect { 1 } else { 2 },
            );
        }
    }

    /// `ARMJIT_Memory::RemapDTCM`: before the ARM9's DTCM moves, while its
    /// `DTCMBase` and `DTCMMask` still say where it was.
    pub fn remap_dtcm(&mut self, new_base: u32, new_size: u32) {
        // this first part could be made more efficient
        // by unmapping DTCM first and then map the holes
        let old_dtcm_base = self.nds.arm9.dtcm_base;
        let old_dtcm_size = (!self.nds.arm9.dtcm_mask).wrapping_add(1);
        let old_dtcm_end = old_dtcm_base.wrapping_add(self.nds.arm9.dtcm_mask);

        let new_end = new_base.wrapping_add(new_size);

        debug!("remapping DTCM {new_base:x} {new_end:x} {old_dtcm_base:x} {old_dtcm_end:x}");
        // unmap all regions containing the old or the current DTCM mapping
        for region in 0..MEMREGIONS_COUNT as u32 {
            if region == MEMREGION_DTCM {
                continue;
            }

            let mut i = 0;
            while i < self.mappings[region as usize].len() {
                let mapping = self.mappings[region as usize][i];

                let start = mapping.addr;
                let end = mapping.addr.wrapping_add(mapping.size);

                debug!(
                    "unmapping {region} {:x} {:x} {:x} {:x}",
                    mapping.addr, mapping.size, mapping.num, mapping.local_offset
                );

                let overlap = (old_dtcm_size > 0 && old_dtcm_base < end && old_dtcm_end > start)
                    || (new_size > 0 && new_base < end && new_end > start);

                if mapping.num == 0 && overlap {
                    self.unmap_mapping(mapping, region);
                    self.mappings[region as usize].remove(i);
                } else {
                    i = i.wrapping_add(1);
                }
            }
        }

        for mapping in std::mem::take(&mut self.mappings[MEMREGION_DTCM as usize]) {
            self.unmap_mapping(mapping, MEMREGION_DTCM);
        }
    }

    /// `ARMJIT_Memory::RemapNWRAM`: before bank `num` of the new shared WRAM
    /// or its windows change.
    pub fn remap_nwram(&mut self, num: usize) {
        let nds = self.nds;
        if nds.console_type == 0 {
            return;
        }

        let mut i = 0;
        while i < self.mappings[MEMREGION_SHARED_WRAM as usize].len() {
            let mapping = self.mappings[MEMREGION_SHARED_WRAM as usize][i];
            let (start, end) = nds.nwram_window(mapping.num as usize, num);
            if start < mapping.addr.wrapping_add(mapping.size) && end > mapping.addr {
                self.unmap_mapping(mapping, MEMREGION_SHARED_WRAM);
                self.mappings[MEMREGION_SHARED_WRAM as usize].remove(i);
            } else {
                i = i.wrapping_add(1);
            }
        }
        let region = MEMREGION_NEW_SHARED_WRAM_A.wrapping_add(num as u32);
        for mapping in std::mem::take(&mut self.mappings[region as usize]) {
            self.unmap_mapping(mapping, region);
        }
    }

    /// `ARMJIT_Memory::RemapSWRAM`: before the shared WRAM changes hands.
    pub fn remap_swram(&mut self) {
        debug!("remapping SWRAM");
        let mut i = 0;
        while i < self.mappings[MEMREGION_WRAM7 as usize].len() {
            let mapping = self.mappings[MEMREGION_WRAM7 as usize][i];
            if mapping.addr.wrapping_add(mapping.size) <= 0x0380_0000 {
                self.unmap_mapping(mapping, MEMREGION_WRAM7);
                self.mappings[MEMREGION_WRAM7 as usize].remove(i);
            } else {
                i = i.wrapping_add(1);
            }
        }
        for mapping in std::mem::take(&mut self.mappings[MEMREGION_SHARED_WRAM as usize]) {
            self.unmap_mapping(mapping, MEMREGION_SHARED_WRAM);
        }
    }

    /// `ARMJIT_Memory::MapAtAddress`: map the mirror the current CPU faulted
    /// on, if it can be.
    pub fn map_at_address(&mut self, addr: u32) -> bool {
        let nds = self.nds;
        let num = nds.cur_cpu;

        let region =
            if num == 0 { classify_address9(&nds, addr) } else { classify_address7(&nds, addr) };

        if !self.is_fastmem_compatible(region) {
            return false;
        }

        let Some(Mirror { memory_offset, start: mirror_start, size: mirror_size }) =
            get_mirror_location(&nds, region, num, addr)
        else {
            return false;
        };

        let ranges = nds.jit.as_ref().map_or(&[][..], |jit| jit.code_mem_region(region));
        let is_executable = !ranges.is_empty();

        let (dtcm_start, dtcm_size) = self.dtcm();
        let dtcm_end = dtcm_start.wrapping_add(dtcm_size);
        let base = OFFSETS_PER_REGION[region as usize].wrapping_add(memory_offset);
        if num == 0
            && dtcm_end >= mirror_start
            && dtcm_start < mirror_start.wrapping_add(mirror_size)
        {
            if dtcm_size < PAGE_SIZE {
                // we could technically mask out the DTCM by setting a hole to access permissions
                // but realistically there isn't much of a point in mapping less than 16kb of DTCM
                // so it isn't worth more complex support
                info!("DTCM size smaller than 16kb skipping mapping entirely");
                return false;
            }

            if dtcm_start > mirror_start {
                let size = dtcm_start.wrapping_sub(mirror_start);
                let success = self.map_into_range(mirror_start, 0, base, size);
                debug_assert!(success);
            }
            if dtcm_end < mirror_start.wrapping_add(mirror_size) {
                let offset = dtcm_start.wrapping_sub(mirror_start).wrapping_add(dtcm_size);
                let success = self.map_into_range(
                    dtcm_end,
                    0,
                    base.wrapping_add(offset),
                    mirror_size.wrapping_sub(offset),
                );
                debug_assert!(success);
            }
        } else {
            let success = self.map_into_range(mirror_start, num, base, mirror_size);
            debug_assert!(success);
        }

        let page_has_code = |offset: u32| {
            let first = (memory_offset.wrapping_add(offset) >> 9) as usize;
            let count = (PAGE_SIZE >> 9) as usize;
            ranges
                .get(first..first.wrapping_add(count))
                .is_some_and(crate::armjit::page_contains_code)
        };

        // this overcomplicated piece of code basically just finds whole pieces of code memory
        // which can be mapped/protected
        let mut offset = 0u32;
        let skip_dtcm = num == 0 && region != MEMREGION_DTCM;
        while offset < mirror_size {
            if skip_dtcm && mirror_start.wrapping_add(offset) == dtcm_start {
                offset = offset.wrapping_add(dtcm_size);
            } else {
                let section_offset = offset;
                let has_code = is_executable && page_has_code(offset);
                while offset < mirror_size
                    && (!is_executable || page_has_code(offset) == has_code)
                    && (!skip_dtcm || mirror_start.wrapping_add(offset) != dtcm_start)
                {
                    let states = self.statuses(num);
                    let at = (mirror_start.wrapping_add(offset) >> PAGE_SHIFT) as usize;
                    debug_assert_eq!(states[at], MEMSTATE_UNMAPPED);
                    states[at] =
                        if has_code { MEMSTATE_MAPPED_PROTECTED } else { MEMSTATE_MAPPED_RW };
                    offset = offset.wrapping_add(PAGE_SIZE);
                }

                let section_size = offset.wrapping_sub(section_offset);

                if has_code {
                    self.set_code_protection_range(
                        mirror_start.wrapping_add(section_offset),
                        section_size,
                        num,
                        1,
                    );
                }
            }
        }

        debug_assert!(num == 0 || num == 1);
        self.mappings[region as usize].push(Mapping {
            addr: mirror_start,
            size: mirror_size,
            local_offset: memory_offset,
            num,
        });

        true
    }

    /// `ARMJIT_Memory::Reset`: unmap everything.
    pub fn reset(&mut self) {
        for region in 0..MEMREGIONS_COUNT as u32 {
            for mapping in std::mem::take(&mut self.mappings[region as usize]) {
                self.unmap_mapping(mapping, region);
            }
        }

        debug_assert!(self.mapping_status9.iter().all(|&status| status == MEMSTATE_UNMAPPED));
        debug_assert!(self.mapping_status7.iter().all(|&status| status == MEMSTATE_UNMAPPED));

        debug!("done resetting jit mem");
    }

    /// `ARMJIT_Memory::IsFastmemCompatible`.
    #[must_use]
    pub const fn is_fastmem_compatible(&self, region: u32) -> bool {
        OFFSETS_PER_REGION[region as usize] != u32::MAX
    }

    /// Whether `MappingStatus9` or `MappingStatus7` has the page of `addr`
    /// unmapped.
    pub(crate) fn is_unmapped(&self, num: u32, addr: u32) -> bool {
        let statuses = if num == 0 { &self.mapping_status9 } else { &self.mapping_status7 };
        statuses[(addr >> PAGE_SHIFT) as usize] == MEMSTATE_UNMAPPED
    }
}

impl Drop for ArmJitMemory {
    fn drop(&mut self) {
        self.host.destroy(self.memory_base);
    }
}

/// `ARMJIT_Memory::FaultHandler`: whether a fault of the JIT's code at `pc`
/// on the host address `fault_addr` was taken care of, by mapping the mirror
/// it hit or by rewriting the access to the slow path; `pc` is then where to
/// go on.
fn fault_handler(fault_addr: usize, pc: &mut usize) -> bool {
    let nds = crate::armjit::current_nds_ptr();
    if nds.is_null() {
        return false;
    }
    let nds = unsafe { &mut *nds };
    let cur_cpu = nds.cur_cpu;
    let memory = &mut *nds.jit_memory;
    let Some(jit) = nds.jit.as_mut() else {
        return false;
    };
    if !jit.compiler.is_jit_fault(*pc) {
        return false;
    }

    let cur_area = memory.fast_mem_start(cur_cpu) as usize;
    let emulated_fault_addr = fault_addr.wrapping_sub(cur_area) as u32;

    let mut rewrite_to_slow_path = true;
    if memory.is_unmapped(cur_cpu, emulated_fault_addr) {
        rewrite_to_slow_path = !memory.map_at_address(emulated_fault_addr);
    }

    if rewrite_to_slow_path {
        let Some(new_pc) = jit.compiler.rewrite_mem_access(*pc) else {
            error!("this is a JIT bug {:x}", *pc);
            std::process::abort();
        };
        *pc = new_pc;
    }

    true
}

/// The layout of the block when it is ordinary memory.
fn ordinary_layout() -> std::alloc::Layout {
    std::alloc::Layout::from_size_align(MEMORY_TOTAL_SIZE as usize, LARGE_PAGE_SIZE as usize)
        .unwrap_or_else(|_| unreachable!("a valid layout"))
}

/// `new u8[MemoryTotalSize]`, zeroed as the shared memory is.
fn ordinary_block() -> *mut u8 {
    let layout = ordinary_layout();
    let block = unsafe { std::alloc::alloc_zeroed(layout) };
    if block.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    block
}

fn free_ordinary_block(block: *mut u8) {
    unsafe { std::alloc::dealloc(block, ordinary_layout()) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mem::{ARM7_BIOS_SIZE, ARM9_BIOS_SIZE},
        platform::NullPlatform,
    };

    fn dsi() -> Box<Nds> {
        let mut nds = Nds::new(1, Box::new(NullPlatform));
        nds.set_arm9_bios(&[0; ARM9_BIOS_SIZE]);
        nds.set_arm7_bios(&[0; ARM7_BIOS_SIZE]);
        nds.reset();
        nds
    }

    #[test]
    fn the_dsi_regions_are_classified_and_localised() {
        let mut nds = dsi();
        // all of bank A to the ARM9 from 03000000; part 2 in slot 1
        nds.map_nwram_range(0, 0, (0x4 << 20) | (3 << 12));
        nds.map_nwram_a(2, 0x80 | (1 << 2));

        assert_eq!(classify_address9(&nds, 0x0301_0040), MEMREGION_NEW_SHARED_WRAM_A);
        assert_eq!(
            localise_address(&nds, MEMREGION_NEW_SHARED_WRAM_A, 0, 0x0301_0040),
            0x2_0040 | (MEMREGION_NEW_SHARED_WRAM_A << 27)
        );
        let mirror = get_mirror_location(&nds, MEMREGION_NEW_SHARED_WRAM_A, 0, 0x0301_0040);
        assert!(matches!(
            mirror,
            Some(Mirror { memory_offset: 0x2_0000, start: 0x0301_0000, size: 0x1_0000 })
        ));
        // slot 0 is zero filled memory
        assert_eq!(localise_address(&nds, MEMREGION_NEW_SHARED_WRAM_A, 0, 0x0300_0040), 0);

        // as the reset leaves it without whole BIOS dumps
        nds.dsi.scfg_bios = 0x0101;
        assert_eq!(classify_address9(&nds, 0xFFFF_0100), MEMREGION_BIOS9_DSI);
        assert_eq!(classify_address9(&nds, 0xFFFF_8100), MEMREGION_OTHER);
        assert_eq!(classify_address7(&nds, 0x0000_0100), MEMREGION_BIOS7_DSI);
    }
}
