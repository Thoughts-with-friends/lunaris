//! `SPI_Firmware.cpp`: the contents of the firmware flash.
//!
//! ```text
//! 0x00000            header, 0x200 bytes
//! user data - 0xA00  DSi: 3 extended access points, 0x200 each
//! user data - 0x400  3 access points, 0x100 each
//! user data          2 copies of the user settings, 0x100 each
//! ```
//!
//! melonDS overlays C structs on it; here the fields are offsets into blocks of
//! bytes. See <https://problemkaputt.de/gbatek.htm#dsfirmwareheader>.

use crate::logging::{debug, warn};

pub const DEFAULT_FIRMWARE_LENGTH: usize = 0x2_0000;
pub const DEFAULT_MAC: [u8; 6] = [0x00, 0x09, 0xBF, 0x11, 0x22, 0x33];
pub const DEFAULT_USERNAME: &str = "melonDS";

/// The DS profile has room for ten UTF-16 code units, not ten UTF-8 bytes.
pub fn nickname_prefix(name: &str) -> &str {
    let mut units = 0usize;
    for (at, ch) in name.char_indices() {
        units = units.saturating_add(ch.len_utf16());
        if units > 10 {
            return &name[..at];
        }
    }
    name
}
pub const DEFAULT_SSID: &str = "melonAP";

pub const GENERATED_FIRMWARE_IDENTIFIER: [u8; 4] = *b"MELN";

/// Offsets into [`Firmware::header`].
pub mod header {
    pub const GUI_WIFI_CODE_CHECKSUM: usize = 0x04;
    pub const IDENTIFIER: usize = 0x08;
    pub const CONSOLE_TYPE: usize = 0x1D;
    /// divided by 8
    pub const USER_SETTINGS_OFFSET: usize = 0x20;
    pub const DATA_GFX_CHECKSUM: usize = 0x26;
    pub const WIFI_CONFIG_CHECKSUM: usize = 0x2A;
    pub const WIFI_CONFIG_LENGTH: usize = 0x2C;
    pub const WIFI_VERSION: usize = 0x2F;
    pub const UNUSED3: usize = 0x30;
    pub const MAC_ADDRESS: usize = 0x36;
    pub const ENABLED_CHANNELS: usize = 0x3C;
    pub const RF_CHIP_TYPE: usize = 0x40;
    pub const INITIAL_VALUES: usize = 0x44;
    pub const INITIAL_BB_VALUES: usize = 0x64;
    pub const INITIAL_RF_VALUES: usize = 0xCE;
    pub const BB_INDICES_PER_CHANNEL: usize = 0xF7;
    pub const CHANNEL_DATA: usize = 0xF8;
    pub const WIFI_BOARD: usize = 0x1FD;
    pub const WIFI_FLASH: usize = 0x1FE;
}

/// Offsets into a block of [`Firmware::user_data`].
pub mod user_data {
    pub const VERSION: usize = 0x00;
    pub const FAVORITE_COLOR: usize = 0x02;
    pub const BIRTHDAY_MONTH: usize = 0x03;
    pub const BIRTHDAY_DAY: usize = 0x04;
    /// UTF-16, 10 characters
    pub const NICKNAME: usize = 0x06;
    pub const NAME_LENGTH: usize = 0x1A;
    /// UTF-16, 26 characters
    pub const MESSAGE: usize = 0x1C;
    pub const MESSAGE_LENGTH: usize = 0x50;
    /// Two points: x and y from the ADC (16 bits), then in pixels (8 bits).
    pub const TOUCH_CALIBRATION: usize = 0x58;
    /// bits 0-2: language, 3: GBA screen, 4-5: backlight, 6: autostart
    pub const SETTINGS: usize = 0x64;
    pub const RTC_OFFSET: usize = 0x68;
    pub const UPDATE_COUNTER: usize = 0x70;
    pub const CHECKSUM: usize = 0x72;
    /// 1 if the extended settings exist
    pub const EXTENDED: usize = 0x74;
    pub const EXTENDED_LANGUAGE: usize = 0x75;
    pub const SUPPORTED_LANGUAGE_MASK: usize = 0x76;
    pub const EXTENDED_CHECKSUM: usize = 0xFE;
}

/// Offsets into a block of [`Firmware::access_point`].
pub mod access_point {
    pub const SSID: usize = 0x40;
    pub const STATUS: usize = 0xE7;
    pub const MTU: usize = 0xEA;
    pub const CONNECTION_CONFIGURED: usize = 0xEF;
    pub const CHECKSUM: usize = 0xFE;

    pub const STATUS_NORMAL: u8 = 0;
    pub const STATUS_NOT_CONFIGURED: u8 = 0xFF;
}

pub const CONSOLE_DS: u8 = 0xFF;
pub const CONSOLE_DS_LITE: u8 = 0x20;
pub const CONSOLE_DSI: u8 = 0x57;

const WIFI_VERSION_W006: u8 = 6;
const WIFI_VERSION_W015: u8 = 15;
const WIFI_BOARD_W015: u8 = 1;

const LANGUAGE_ENGLISH: u8 = 1;
const BACKLIGHT_MAX: u8 = 3 << 4;

const WIFI_CONFIG_LENGTH: u16 = 0x138;

const BB_INIT: [u8; 0x69] = [
    0x03, 0x17, 0x40, 0x00, 0x1B, 0x6C, 0x48, 0x80, 0x38, 0x00, 0x35, 0x07, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC7, 0xBB, 0x01, 0x24, 0x7F,
    0x5A, 0x01, 0x3F, 0x01, 0x3F, 0x36, 0x1D, 0x00, 0x78, 0x35, 0x55, 0x12, 0x34, 0x1C, 0x00, 0x01,
    0x0E, 0x38, 0x03, 0x70, 0xC5, 0x2A, 0x0A, 0x08, 0x04, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFE,
    0xFE, 0xFE, 0xFE, 0xFC, 0xFC, 0xFA, 0xFA, 0xFA, 0xFA, 0xFA, 0xF8, 0xF8, 0xF6, 0x00, 0x12, 0x14,
    0x12, 0x41, 0x23, 0x03, 0x04, 0x70, 0x35, 0x0E, 0x2C, 0x2C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x0E, 0x00, 0x00, 0x12, 0x28, 0x1C,
];

const RF_INIT: [u8; 0x29] = [
    0x31, 0x4C, 0x4F, 0x21, 0x00, 0x10, 0xB0, 0x08, 0xFA, 0x15, 0x26, 0xE6, 0xC1, 0x01, 0x0E, 0x50,
    0x05, 0x00, 0x6D, 0x12, 0x00, 0x00, 0x01, 0xFF, 0x0E, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x06,
    0x06, 0x00, 0x00, 0x00, 0x18, 0x00, 0x02, 0x00, 0x00,
];

const CHANNEL_DATA: [u8; 0x3C] = [
    0x1E, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0E, 0x0E, 0x0E, 0x0E, 0x0E, 0x0E, 0x0E, 0x16, 0x26,
    0x1C, 0x1C, 0x1C, 0x1D, 0x1D, 0x1D, 0x1E, 0x1E, 0x1E, 0x1E, 0x1F, 0x1E, 0x1F, 0x18, 0x01, 0x4B,
    0x4B, 0x4B, 0x4B, 0x4C, 0x4C, 0x4C, 0x4C, 0x4C, 0x4C, 0x4C, 0x4D, 0x4D, 0x4D, 0x02, 0x6C, 0x71,
    0x76, 0x5B, 0x40, 0x45, 0x4A, 0x2F, 0x34, 0x39, 0x3E, 0x03, 0x08, 0x14,
];

/// 0x44-0x63, the initial values of wifi registers
const INITIAL_VALUES: [u16; 16] = [
    0x0002, 0x0017, 0x0026, 0x1818, 0x0048, 0x4840, 0x0058, 0x0042, 0x0146, 0x8064, 0xE6E6, 0x2443,
    0x000E, 0x0001, 0x0001, 0x0402,
];

pub type Block = [u8; 0x100];

/// `CRC16` of `SPI.cpp`
#[must_use]
pub fn crc16(data: &[u8], start: u16) -> u16 {
    const POLYNOMIALS: [u32; 8] = [0xC0C1, 0xC181, 0xC301, 0xC601, 0xCC01, 0xD801, 0xF001, 0xA001];

    let mut crc = u32::from(start);
    for byte in data {
        crc ^= u32::from(*byte);
        for (shift, polynomial) in (0..8_u32).rev().zip(POLYNOMIALS) {
            let carry = crc & 0x1 != 0;
            crc >>= 1;
            if carry {
                crc ^= polynomial.wrapping_shl(shift);
            }
        }
    }
    crc as u16
}

#[must_use]
pub fn read16(block: &[u8], at: usize) -> u16 {
    block[at..].first_chunk().map_or(0, |bytes| u16::from_le_bytes(*bytes))
}

pub fn write16(block: &mut [u8], at: usize, val: u16) {
    block[at..][..2].copy_from_slice(&val.to_le_bytes());
}

fn put(block: &mut [u8], at: usize, bytes: &[u8]) {
    block[at..][..bytes.len()].copy_from_slice(bytes);
}

fn update_header_checksum(block: &mut [u8; 0x200]) {
    let start = header::WIFI_CONFIG_LENGTH;
    // A real one is 0x138; a longer one would leave the header.
    let len = usize::from(read16(block, header::WIFI_CONFIG_LENGTH));
    let end = start.wrapping_add(len).min(block.len());
    let crc = crc16(&block[start..end], 0);
    write16(block, header::WIFI_CONFIG_CHECKSUM, crc);
}

fn update_access_point_checksum(block: &mut [u8]) {
    let crc = crc16(&block[..access_point::CHECKSUM], 0);
    write16(block, access_point::CHECKSUM, crc);
}

/// Call this after changing a block of user data.
pub fn update_user_data_checksum(block: &mut Block) {
    let crc = crc16(&block[..0x70], 0xFFFF);
    write16(block, user_data::CHECKSUM, crc);
    if block[user_data::EXTENDED] == 1 {
        let crc = crc16(&block[user_data::EXTENDED..user_data::EXTENDED_CHECKSUM], 0xFFFF);
        write16(block, user_data::EXTENDED_CHECKSUM, crc);
    }
}

fn user_data_checksum_valid(block: &Block) -> bool {
    let base = read16(block, user_data::CHECKSUM) == crc16(&block[..0x70], 0xFFFF);
    // For our purposes, the extended checksum is OK if we're not using extended data
    base && (block[user_data::EXTENDED] != 1
        || read16(block, user_data::EXTENDED_CHECKSUM)
            == crc16(&block[user_data::EXTENDED..user_data::EXTENDED_CHECKSUM], 0xFFFF))
}

fn new_header(console_type: u32) -> [u8; 0x200] {
    let mut block = [0; 0x200];
    if console_type == 1 {
        block[header::CONSOLE_TYPE] = CONSOLE_DSI;
        block[header::WIFI_VERSION] = WIFI_VERSION_W015;
        block[header::WIFI_BOARD] = WIFI_BOARD_W015;
        block[header::WIFI_FLASH] = 0x20;
    } else {
        block[header::CONSOLE_TYPE] = CONSOLE_DS_LITE; // TODO: make configurable?
        block[header::WIFI_VERSION] = WIFI_VERSION_W006;
    }
    put(&mut block, header::IDENTIFIER, &GENERATED_FIRMWARE_IDENTIFIER);

    // wifi calibration
    write16(&mut block, header::WIFI_CONFIG_LENGTH, WIFI_CONFIG_LENGTH);
    put(&mut block, header::UNUSED3, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    put(&mut block, header::MAC_ADDRESS, &DEFAULT_MAC);
    write16(&mut block, header::ENABLED_CHANNELS, 0x3FFE);
    // Unknown2, chip type 3, bits per entry, entries, Unknown3
    put(&mut block, 0x3E, &[0xFF, 0xFF, 0x03, 0x94, 0x29, 0x02]);
    for (i, val) in INITIAL_VALUES.iter().enumerate() {
        write16(&mut block, header::INITIAL_VALUES.wrapping_add(i << 1), *val);
    }
    put(&mut block, header::INITIAL_BB_VALUES, &BB_INIT);
    put(&mut block, header::INITIAL_RF_VALUES, &RF_INIT);
    block[header::BB_INDICES_PER_CHANNEL] = 0x02;
    put(&mut block, header::CHANNEL_DATA, &CHANNEL_DATA);
    put(&mut block, 0x134, &[0xFF; 46]);

    update_header_checksum(&mut block);
    block
}

fn new_user_data(console_type: u32) -> Block {
    let mut block = [0; 0x100];
    write16(&mut block, user_data::VERSION, 5);
    block[user_data::BIRTHDAY_MONTH] = 1;
    block[user_data::BIRTHDAY_DAY] = 1;
    block[user_data::SETTINGS] = LANGUAGE_ENGLISH | BACKLIGHT_MAX;
    write_nickname(&mut block, DEFAULT_USERNAME);
    if console_type == 1 {
        // The firmware header console type's bit 6 implies the existence of a
        // valid extended header with a valid supported language mask. This is
        // required for header checksum checks to pass.
        block[user_data::EXTENDED] = 0x01;
        block[user_data::EXTENDED_LANGUAGE] = LANGUAGE_ENGLISH;
        write16(&mut block, user_data::SUPPORTED_LANGUAGE_MASK, 0x7F);
    }
    update_user_data_checksum(&mut block);
    block
}

/// An unconfigured access point.
fn new_access_point() -> Block {
    let mut block = [0; 0x100];
    block[access_point::STATUS] = access_point::STATUS_NOT_CONFIGURED;
    block[access_point::CONNECTION_CONFIGURED] = 0x01;
    update_access_point_checksum(&mut block);
    block
}

/// An access point configured with melonDS's defaults.
fn default_access_point(console_type: u32) -> Block {
    let mut block = [0; 0x100];
    put(&mut block, access_point::SSID, DEFAULT_SSID.as_bytes());
    if console_type == 1 {
        write16(&mut block, access_point::MTU, 1400);
    }
    block[access_point::STATUS] = access_point::STATUS_NORMAL;
    block[access_point::CONNECTION_CONFIGURED] = 0x01;
    update_access_point_checksum(&mut block);
    block
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firmware {
    /// 128, 256 or 512 KiB.
    buffer: Box<[u8]>,
}

fn write_nickname(block: &mut Block, name: &str) {
    let name = nickname_prefix(name);
    block[user_data::NICKNAME..user_data::NAME_LENGTH].fill(0);
    for (i, ch) in name.encode_utf16().enumerate() {
        write16(block, user_data::NICKNAME.wrapping_add(i << 1), ch);
    }
    write16(block, user_data::NAME_LENGTH, name.encode_utf16().count() as u16);
}

impl Firmware {
    /// Keep both redundant records valid, including the one selected at boot.
    pub fn set_username(&mut self, name: &str) {
        let name = if name.trim().is_empty() { DEFAULT_USERNAME } else { name };
        for i in 0..2 {
            let block = self.user_data_mut(i);
            write_nickname(block, name);
            update_user_data_checksum(block);
        }
    }

    /// A default firmware blob filled with data necessary for booting and
    /// configuring NDS games. The Wi-fi section has one access point configured
    /// with melonDS's defaults. Will not contain executable code.
    ///
    /// `console_type`: 1 for `DSi`, 0 for NDS.
    #[must_use]
    pub fn new(console_type: u32) -> Self {
        let buffer = vec![0xFF; DEFAULT_FIRMWARE_LENGTH].into_boxed_slice();
        let mut firmware = Self { buffer };
        let user_settings = 0x7_FE00 & firmware.mask();

        put(&mut firmware.buffer, 0, &new_header(console_type));
        firmware.buffer[0x2FF] = 0x80; // boot0: use NAND as stage2 medium
        write16(&mut firmware.buffer, header::USER_SETTINGS_OFFSET, (user_settings >> 3) as u16);

        for i in 0..2 {
            *firmware.user_data_mut(i) = new_user_data(console_type);
        }

        // TODO upstream: WFC ID??
        *firmware.access_point_mut(0) = default_access_point(console_type);
        *firmware.access_point_mut(1) = new_access_point();
        *firmware.access_point_mut(2) = new_access_point();

        if console_type == 1 {
            for i in 0..3 {
                let block = firmware.extended_access_point_mut(i);
                block.fill(0);
                put(block, 0, &new_access_point());
                update_access_point_checksum(&mut block[0x100..]);
            }
        }
        firmware
    }

    /// A copy of `data`, padded with zeroes or cut to a valid length.
    #[must_use]
    pub fn from_bytes(data: &[u8]) -> Self {
        let mut buffer = vec![0; fix_firmware_length(data.len())].into_boxed_slice();
        let len = data.len().min(buffer.len());
        buffer[..len].copy_from_slice(&data[..len]);
        Self { buffer }
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8] {
        &self.buffer
    }

    pub const fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.buffer
    }

    #[must_use]
    pub const fn mask(&self) -> usize {
        self.buffer.len().wrapping_sub(1)
    }

    /// The `N` bytes at `offset`, or the last ones if it is out of range.
    fn block<const N: usize>(&self, offset: usize) -> &[u8; N] {
        let offset = offset.min(self.buffer.len().saturating_sub(N));
        self.buffer[offset..].first_chunk().expect("a firmware is larger than its blocks")
    }

    fn block_mut<const N: usize>(&mut self, offset: usize) -> &mut [u8; N] {
        let offset = offset.min(self.buffer.len().saturating_sub(N));
        self.buffer[offset..].first_chunk_mut().expect("a firmware is larger than its blocks")
    }

    #[must_use]
    pub fn header(&self) -> &[u8; 0x200] {
        self.block(0)
    }

    pub fn header_mut(&mut self) -> &mut [u8; 0x200] {
        self.block_mut(0)
    }

    #[must_use]
    pub fn mac_address(&self) -> [u8; 6] {
        std::array::from_fn(|i| self.buffer[header::MAC_ADDRESS.wrapping_add(i)])
    }

    #[must_use]
    pub fn user_data_offset(&self) -> usize {
        usize::from(read16(&self.buffer, header::USER_SETTINGS_OFFSET)) << 3
    }

    fn user_data_at(&self, i: usize) -> usize {
        self.user_data_offset().wrapping_add(i << 8)
    }

    /// One of the two copies of the user settings.
    #[must_use]
    pub fn user_data(&self, i: usize) -> &Block {
        self.block(self.user_data_at(i))
    }

    /// Remember to call [`update_user_data_checksum`] after modifying it.
    pub fn user_data_mut(&mut self, i: usize) -> &mut Block {
        self.block_mut(self.user_data_at(i))
    }

    /// Which copy of the user settings the firmware will use: the one with a
    /// valid checksum, or the newer one if they're both valid.
    #[must_use]
    pub fn effective_user_data_index(&self) -> usize {
        let counter = |i| read16(self.user_data(i), user_data::UPDATE_COUNTER);
        match [0, 1].map(|i| user_data_checksum_valid(self.user_data(i))) {
            [true, true] => usize::from(counter(0) < counter(1)),
            [false, true] => 1,
            _ => 0,
        }
    }

    #[must_use]
    pub fn effective_user_data(&self) -> &Block {
        self.user_data(self.effective_user_data_index())
    }

    /// The offset of the first basic Wi-fi settings block
    /// (not the extended Wi-fi settings block used by the `DSi`).
    #[must_use]
    pub fn access_point_offset(&self) -> usize {
        self.user_data_offset().saturating_sub(0x400)
    }

    /// One of the three access points.
    #[must_use]
    pub fn access_point(&self, i: usize) -> &Block {
        self.block(self.access_point_offset().wrapping_add(i << 8))
    }

    pub fn access_point_mut(&mut self, i: usize) -> &mut Block {
        self.block_mut(self.access_point_offset().wrapping_add(i << 8))
    }

    /// Only meaningful if this is `DSi` firmware.
    pub fn extended_access_point_mut(&mut self, i: usize) -> &mut [u8; 0x200] {
        let offset = self.user_data_offset().saturating_sub(0xA00);
        self.block_mut(offset.wrapping_add(i << 9))
    }

    /// Whether this image contains bootable code.
    ///
    /// Non-bootable firmware can still be valid; `DSi` firmware is non-bootable
    /// for instance. Then melonDS should use direct-boot mode.
    #[must_use]
    pub fn is_bootable(&self) -> bool {
        self.buffer.len() != DEFAULT_FIRMWARE_LENGTH && !self.is_generated()
    }

    /// Whether it comes from [`Self::new`].
    #[must_use]
    pub fn is_generated(&self) -> bool {
        self.buffer[header::IDENTIFIER..].starts_with(&GENERATED_FIRMWARE_IDENTIFIER)
    }

    /// Updates the checksums of all used sections of the firmware.
    pub fn update_checksums(&mut self) {
        update_header_checksum(self.header_mut());
        for i in 0..3 {
            update_access_point_checksum(self.access_point_mut(i));
        }
        if self.buffer[header::CONSOLE_TYPE] == CONSOLE_DSI {
            for i in 0..3 {
                let (base, extended) = self.extended_access_point_mut(i).split_at_mut(0x100);
                update_access_point_checksum(base);
                update_access_point_checksum(extended);
            }
        }
        for i in 0..2 {
            update_user_data_checksum(self.user_data_mut(i));
        }
    }
}

/// Fix the given firmware length to an acceptable length
fn fix_firmware_length(len: usize) -> usize {
    if matches!(len, 0x2_0000 | 0x4_0000 | 0x8_0000) {
        return len;
    }
    warn!("Bad firmware size {len}");
    // pick the nearest power-of-two length, and ensure it's a sane one
    let fixed = len.saturating_add(1).checked_next_power_of_two().unwrap_or(usize::MAX);
    let fixed = fixed.clamp(0x2_0000, 0x8_0000);
    debug!("assuming {fixed}");
    fixed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_check_values() {
        assert_eq!(crc16(b"123456789", 0), 0xBB3D); // CRC-16/ARC
        assert_eq!(crc16(b"123456789", 0xFFFF), 0x4B37); // CRC-16/MODBUS
    }

    #[test]
    fn nickname_updates_both_records_without_splitting_surrogates() {
        let mut firmware = Firmware::new(0);
        assert_eq!(nickname_prefix("123456789🌙"), "123456789");
        firmware.set_username("あい🌙");
        for i in 0..2 {
            let block = firmware.user_data(i);
            assert_eq!(read16(block, user_data::NAME_LENGTH), 4);
            assert_eq!(read16(block, user_data::NICKNAME), 0x3042);
            assert_eq!(read16(block, user_data::NICKNAME + 8), 0);
            assert!(user_data_checksum_valid(block));
        }
    }

    #[test]
    fn generated_firmware_is_consistent() {
        for console_type in [0, 1] {
            let firmware = Firmware::new(console_type);
            assert_eq!(firmware.user_data_offset(), 0x1_FE00);
            assert!(firmware.is_generated() && !firmware.is_bootable());
            assert_eq!(firmware.mac_address(), DEFAULT_MAC);
            assert_eq!(firmware.effective_user_data_index(), 0);
            let mut updated = firmware.clone();
            updated.update_checksums();
            assert!(updated == firmware);
        }
    }

    #[test]
    fn the_newer_valid_user_data_is_used() {
        let mut firmware = Firmware::new(0);
        let block = firmware.user_data_mut(1);
        write16(block, user_data::UPDATE_COUNTER, 1);
        assert_eq!(firmware.effective_user_data_index(), 1);
        firmware.user_data_mut(1)[user_data::BIRTHDAY_DAY] = 2; // wrong checksum
        assert_eq!(firmware.effective_user_data_index(), 0);
    }

    #[test]
    fn lengths() {
        for (len, fixed) in [(0, 0x2_0000), (0x4_0000, 0x4_0000), (0x4_0001, 0x8_0000)] {
            assert_eq!(fix_firmware_length(len), fixed);
        }
        assert_eq!(fix_firmware_length(0x100_0000), 0x8_0000);
    }
}
