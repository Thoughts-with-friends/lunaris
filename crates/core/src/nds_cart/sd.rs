//! `CartSD.cpp`: base class for homebrew cartridges with a SD card. Provides
//! support for DLDI patching.

use std::ops::Range;

use super::common::CartCommon;
use crate::{
    logging::{debug, error, info},
    nds_header::read_u32_padded,
};

pub const SECTOR_SIZE: usize = 512;

/// `FATStorage`, as the cartridges see it: an SD card with a FAT volume.
pub trait SdCard {
    fn is_read_only(&self) -> bool;
    fn sector_count(&self) -> u64;
    /// Fills `data` from sector `start`, returning the number of sectors read.
    fn read_sectors(&mut self, start: u32, data: &mut [u8]) -> u32;
    /// Returns the number of sectors written.
    fn write_sectors(&mut self, start: u32, data: &[u8]) -> u32;
    /// Writes a whole file, returning whether that worked.
    fn inject_file(&mut self, path: &str, data: &[u8]) -> bool;
    /// Fills `data` from byte `start` of a file, returning the number of bytes
    /// read.
    fn read_file(&mut self, path: &str, start: u32, data: &mut [u8]) -> u32;
}

/// What any 'cart' with an SD card slot has.
pub struct CartSd {
    pub(super) common: CartCommon,
    pub sd: Option<Box<dyn SdCard>>,
    pub(super) sector_addr: u32,
    pub(super) sector_pos: u32,
    pub(super) sector_buffer: [u8; SECTOR_SIZE],
}

const DLDI_MAGIC: &[u8; 12] = b"\xED\xA5\x8D\xBF Chishm\0";

/// Addresses in the DLDI header: the sections, then the functions.
const DLDI_POINTERS: [Range<usize>; 2] = [0x40..0x60, 0x68..0x80];

fn write_u32(data: &mut [u8], at: usize, val: u32) {
    data[at..][..4].copy_from_slice(&val.to_le_bytes());
}

fn add_u32(data: &mut [u8], at: usize, delta: u32) {
    write_u32(data, at, read_u32_padded(data, at).wrapping_add(delta));
}

/// Puts the driver `patch` over the one at the start of `driver`.
fn apply_dldi_patch_at(driver: &mut [u8], patch: &[u8], read_only: bool) {
    let size_shift = u32::from(patch[0x0D]);
    let patch_size = 1_u32.wrapping_shl(size_shift);
    let available = driver.get(0x0F).copied().unwrap_or_default();
    if patch[0x0D] > available || driver.len() < (patch_size as usize).max(patch.len()) {
        error!("DLDI driver ain't gonna fit, sorry");
        return;
    }

    info!("existing driver is: {}", String::from_utf8_lossy(&driver[0x10..0x40]));
    info!("new driver is: {}", String::from_utf8_lossy(&patch[0x10..0x40]));

    let mem_addr = match read_u32_padded(driver, 0x40) {
        0 => read_u32_padded(driver, 0x68).wrapping_sub(0x80),
        addr => addr,
    };
    let patch_base = read_u32_padded(patch, 0x40);
    let delta = mem_addr.wrapping_sub(patch_base);
    let patch_range = patch_base..patch_base.wrapping_add(patch_size);

    driver[..patch.len()].copy_from_slice(patch);

    for at in DLDI_POINTERS.into_iter().flat_map(|range| range.step_by(4)) {
        add_u32(driver, at, delta);
    }

    let fix_mask = patch[0x0E];
    let section = |num: usize| {
        let at = |at: usize| read_u32_padded(patch, at).wrapping_sub(patch_base) as usize;
        at(0x40_usize.wrapping_add(num << 3))..at(0x44_usize.wrapping_add(num << 3))
    };
    // everything, the glue and the GOT
    for num in 0..3 {
        if fix_mask.wrapping_shr(num) & 1 != 0 {
            for at in section(num as usize).step_by(4) {
                if patch_range.contains(&read_u32_padded(driver, at)) {
                    add_u32(driver, at, delta);
                }
            }
        }
    }
    // the BSS
    if fix_mask & 0x08 != 0 {
        driver[section(3)].fill(0);
    }

    if read_only {
        // clear the can-write feature flag
        driver[0x64] &= !0x02;

        // make writeSectors() return failure
        let at = read_u32_padded(driver, 0x74).wrapping_sub(mem_addr) as usize;
        write_u32(driver, at, 0xE3A0_0000); // mov r0, #0
        write_u32(driver, at.wrapping_add(4), 0xE12F_FF1E); // bx lr
    }
}

impl CartSd {
    pub(super) fn new(mut common: CartCommon, sd: Option<Box<dyn SdCard>>) -> Self {
        common.lenient_addressing = true;
        Self { common, sd, sector_addr: 0, sector_pos: 0, sector_buffer: [0; SECTOR_SIZE] }
    }

    /// Reads a sector into the buffer; without a card that stays the same.
    pub(super) fn read_sector(&mut self, sector: u32) {
        if let Some(sd) = &mut self.sd {
            sd.read_sectors(sector, &mut self.sector_buffer);
        }
    }

    /// Writes the buffer, if that is possible.
    pub(super) fn write_sector(&mut self, sector: u32) {
        if let Some(sd) = &mut self.sd
            && !sd.is_read_only()
        {
            sd.write_sectors(sector, &self.sector_buffer);
        }
    }

    /// The next word of the buffer.
    pub(super) fn read_buffer(&mut self) -> u32 {
        let val = read_u32_padded(&self.sector_buffer, self.sector_pos as usize);
        self.sector_pos = self.sector_pos.wrapping_add(4);
        val
    }

    pub(super) fn write_buffer(&mut self, val: u32) {
        write_u32(&mut self.sector_buffer, self.sector_pos as usize, val);
        self.sector_pos = self.sector_pos.wrapping_add(4);
    }

    /// Replaces every DLDI driver in the ARM9 binary.
    pub(super) fn apply_dldi_patch(&mut self, patch: &[u8], read_only: bool) {
        if !patch.starts_with(DLDI_MAGIC) {
            error!("bad DLDI patch");
            return;
        }

        let offset = self.common.header.arm9_rom_offset() as usize;
        let size = self.common.header.arm9_size() as usize;
        let binary = &mut self.common.rom[offset..];

        let mut at = 0_usize;
        while at < size {
            if binary[at..].starts_with(DLDI_MAGIC) {
                debug!("DLDI structure found at {at:08X}");
                apply_dldi_patch_at(&mut binary[at..], patch, read_only);
                at = at.wrapping_add(patch.len());
            } else {
                at = at.wrapping_add(1);
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;

    /// Sectors and one file, shared with the test.
    #[derive(Default)]
    pub struct TestCard {
        pub sectors: Vec<[u8; SECTOR_SIZE]>,
        pub file: (String, Vec<u8>),
    }

    pub type SharedCard = Rc<RefCell<TestCard>>;

    impl SdCard for SharedCard {
        fn is_read_only(&self) -> bool {
            false
        }

        fn sector_count(&self) -> u64 {
            self.borrow().sectors.len() as u64
        }

        fn read_sectors(&mut self, start: u32, data: &mut [u8]) -> u32 {
            let card = self.borrow();
            let Some(sector) = card.sectors.get(start as usize) else { return 0 };
            data.copy_from_slice(sector);
            1
        }

        fn write_sectors(&mut self, start: u32, data: &[u8]) -> u32 {
            self.borrow_mut().sectors[start as usize].copy_from_slice(data);
            1
        }

        fn inject_file(&mut self, path: &str, data: &[u8]) -> bool {
            self.borrow_mut().file = (path.into(), data.into());
            true
        }

        fn read_file(&mut self, path: &str, start: u32, data: &mut [u8]) -> u32 {
            let card = self.borrow();
            if card.file.0 != path {
                return 0;
            }
            let file = card.file.1.get(start as usize..).unwrap_or_default();
            data.iter_mut().zip(file).for_each(|(byte, src)| *byte = *src);
            file.len().min(data.len()) as u32
        }
    }
}
