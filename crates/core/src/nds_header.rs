//! `NDS_Header.h`: the header of DS ROMs.

use std::ops::Range;

pub const NDS_HEADER_SIZE: usize = 0x1000;

const DSIWARE_TITLE_ID_HIGH: u32 = 0x0003_0004;

/// The little-endian word at `offset`; what is past the end reads as 0.
#[must_use]
pub fn read_u32_padded(data: &[u8], offset: usize) -> u32 {
    let mut bytes = [0; 4];
    let rest = data.get(offset..).unwrap_or_default();
    bytes.iter_mut().zip(rest).for_each(|(byte, src)| *byte = *src);
    u32::from_le_bytes(bytes)
}

/// The first bytes of a ROM. Consult GBATEK for info on what they are.
///
/// A copy, so that the modcrypt area can be decrypted without touching the
/// overall ROM data.
#[derive(Clone)]
pub struct NdsHeader(Box<[u8]>);

macro_rules! fields {
    ($($(#[$doc:meta])* $name:ident: $t:ty = $offset:literal;)*) => { $(
        $(#[$doc])*
        #[must_use]
        pub fn $name(&self) -> $t {
            <$t>::from_le_bytes(*self.0[$offset..].first_chunk().expect("inside the header"))
        }
    )* };
}

impl NdsHeader {
    /// The header of `rom`, which is taken to go on with zeros if it is short.
    #[must_use]
    pub fn new(rom: &[u8]) -> Self {
        let mut bytes = vec![0; NDS_HEADER_SIZE];
        bytes.iter_mut().zip(rom).for_each(|(byte, src)| *byte = *src);
        Self(bytes.into())
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8] {
        &self.0
    }

    fields! {
        game_code: u32 = 0x0C;
        unit_code: u8 = 0x12;

        arm9_rom_offset: u32 = 0x20;
        arm9_entry_address: u32 = 0x24;
        arm9_ram_address: u32 = 0x28;
        arm9_size: u32 = 0x2C;

        arm7_rom_offset: u32 = 0x30;
        arm7_entry_address: u32 = 0x34;
        arm7_ram_address: u32 = 0x38;
        arm7_size: u32 = 0x3C;

        banner_offset: u32 = 0x68;
        secure_area_crc16: u16 = 0x6C;

        /// In units of 0x80000 bytes.
        dsi_region_start: u16 = 0x92;

        /// Where the save memory of NAND games starts, in units of 0x20000 bytes.
        nand_rw_start: u16 = 0x96;

        header_crc16: u16 = 0x15E;

        dsi_region_mask: u32 = 0x1B0;
        dsi_arm9i_rom_offset: u32 = 0x1C0;
        dsi_arm9i_ram_address: u32 = 0x1C8;
        dsi_arm9i_size: u32 = 0x1CC;
        dsi_arm7i_rom_offset: u32 = 0x1D0;
        dsi_arm7i_ram_address: u32 = 0x1D8;
        dsi_arm7i_size: u32 = 0x1DC;
        dsi_title_id_high: u32 = 0x234;
    }

    #[must_use]
    pub fn game_title(&self) -> &[u8] {
        &self.0[..12]
    }

    #[must_use]
    pub fn nintendo_logo(&self) -> &[u8] {
        &self.0[0xC0..0x15C]
    }

    /// Whether the title is exclusive to the DSi, including `DSiWare`, or
    /// enhanced on it.
    #[must_use]
    pub fn is_dsi(&self) -> bool {
        self.unit_code() & 0x02 != 0
    }

    #[must_use]
    pub fn is_homebrew(&self) -> bool {
        self.arm9_rom_offset() < 0x4000 || self.game_code() == u32::from_le_bytes(*b"####")
    }

    #[must_use]
    pub fn is_dsiware(&self) -> bool {
        self.is_dsi() && self.dsi_title_id_high() == DSIWARE_TITLE_ID_HIGH
    }

    /// Where the banner is in a ROM of `rom_len` bytes, if it has one.
    #[must_use]
    pub fn banner_range(&self, rom_len: usize) -> Option<Range<usize>> {
        let size = if self.is_dsi() { 0x23C0 } else { 0xA40 };
        let start = self.banner_offset() as usize;
        let range = start..start.checked_add(size)?;
        (start >= 0x200 && range.end < rom_len).then_some(range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_and_kinds() {
        let mut rom = vec![0_u8; 0x400];
        rom[0x0C..0x10].copy_from_slice(b"ABCD");
        rom[0x12] = 2;
        rom[0x20..0x24].copy_from_slice(&0x4000_u32.to_le_bytes());
        rom[0x68..0x6C].copy_from_slice(&0x800_u32.to_le_bytes());
        rom[0x234..0x238].copy_from_slice(&DSIWARE_TITLE_ID_HIGH.to_le_bytes());
        let header = NdsHeader::new(&rom);
        assert_eq!(header.game_code(), 0x4443_4241);
        assert!(header.is_dsi() && header.is_dsiware() && !header.is_homebrew());
        assert_eq!(header.banner_range(0x1_0000), Some(0x800..0x2BC0));
        assert_eq!(header.banner_range(0x2000), None);

        rom[0x20..0x24].copy_from_slice(&0x200_u32.to_le_bytes());
        assert!(NdsHeader::new(&rom).is_homebrew());
    }

    #[test]
    fn padded_reads() {
        assert_eq!(read_u32_padded(&[1, 2, 3, 4, 5], 1), 0x0504_0302);
        assert_eq!(read_u32_padded(&[1, 2, 3, 4, 5], 3), 0x0504);
        assert_eq!(read_u32_padded(&[1], 9), 0);
    }
}
