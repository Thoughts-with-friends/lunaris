//! The part of `ARMJIT_Memory.cpp` the JIT needs without fast memory: which
//! region an address is in, where its code lives, and how far a mirror
//! reaches.
//!
//! Fast memory (mapping the emulated address space into the host's and
//! patching faulting accesses) is not ported; `ARMJIT::FastMemory` stays off,
//! which melonDS also does where fast memory is unsupported. The DSi regions
//! wait for the DSi itself: TODO(port).

use crate::{
    mem::{ARM7_WRAM_SIZE, DTCM_PHYSICAL_SIZE, ITCM_PHYSICAL_SIZE},
    nds::Nds,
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

/// `PageSize`: what melonDS protects at once for fast memory. Without fast
/// memory nothing is protected, but the page still bounds the
/// `PageContainsCode` scans, so it is the host's regular page.
pub const PAGE_SIZE: u32 = 0x1000;

/// How far a mirror reaches: `(memory_offset, mirror_start, mirror_size)`.
pub struct Mirror {
    pub memory_offset: u32,
    pub start: u32,
    pub size: u32,
}

/// `SharedWRAM`'s offset into the shared WRAM block.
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
        // TODO(port): the DSi BIOS when console_type == 1

        if addr & 0xFFFF_F000 == 0xFFFF_0000 {
            return MEMREGION_BIOS9;
        }

        match addr & 0xFF00_0000 {
            0x0200_0000 => MEMREGION_MAIN_RAM,
            0x0300_0000 => {
                // TODO(port): the DSi's new shared WRAM when console_type == 1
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
    // TODO(port): the DSi BIOS when console_type == 1

    if addr < 0x0000_4000 {
        MEMREGION_BIOS7
    } else {
        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 => MEMREGION_MAIN_RAM,
            0x0300_0000 => {
                // TODO(port): the DSi's new shared WRAM when console_type == 1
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
        // TODO(port): the DSi regions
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
        MEMREGION_BIOS9_DSI | MEMREGION_BIOS7_DSI => (addr & 0xFFFF) | (region << 27),
        // TODO(port): the DSi's new shared WRAM
        _ => MEMREGION_OTHER << 27,
    }
}
