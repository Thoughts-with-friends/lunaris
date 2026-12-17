//! `CartR4.cpp`: unlicensed R4 'cart'.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType, EncMode, command_address},
    sd::{CartSd, SECTOR_SIZE, SdCard},
};
use crate::{logging::warn, nds_header::read_u32_padded, savestate::Savestate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum R4Type {
    // non-SDHC carts
    M3Simply = 0,
    R4 = 1,
    // SDHC carts
    Ace3ds = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum R4Language {
    Japanese = (7 << 3) | 1,
    English = (7 << 3) | 2,
    French = (2 << 3) | 2,
    Korean = (4 << 3) | 2,
    SimplifiedChinese = (6 << 3) | 3,
    TraditionalChinese = (7 << 3) | 3,
}

const MENU_FILE: &str = "_DS_MENU.DAT";

/// Files as the commands name them: the ROM and its save memory.
const FILE_ROM: usize = 0;
const FILE_SAVE: usize = 1;

type Sector = [u8; SECTOR_SIZE];

/// Original algorithm discovered by yasu, 2007
///
/// <http://hp.vector.co.jp/authors/VA013928/>
/// <http://www.usay.jp/>
/// <http://www.yasu.nu/>
fn decrypt_sector(src: &Sector, mut key1: u16) -> Sector {
    src.map(|byte| {
        // Derive key2 from key1.
        let key2 = ((key1 >> 7) & 0x80)
            | ((key1 >> 6) & 0x60)
            | ((key1 >> 5) & 0x10)
            | ((key1 >> 4) & 0x0C)
            | (key1 & 0x03);

        // Derive next key1 from key2.
        let tmp = (u16::from(byte) << 8) ^ key1;
        let tmp_xor = (0..16).fold(0, |acc, i| acc ^ tmp.wrapping_shr(i));
        key1 = (((tmp_xor & 0x80) | (tmp & 0x7C)) << 8)
            | (((tmp ^ (tmp_xor >> 14)) << 8) & 0x0300)
            | ((((tmp >> 1) ^ tmp) >> 6) & 0xFC)
            | (((tmp ^ (tmp_xor >> 1)) >> 8) & 0x03);

        byte ^ key2 as u8
    })
}

pub struct CartR4 {
    pub sd: CartSd,
    r4_type: R4Type,
    language: R4Language,
    init_status: u32,

    encryption_key: Option<u16>,
    /// First clusters, by file.
    fat_entry_offset: [u32; 2],
    buffer: Sector,
    buffer_pos: u32,
    buffer_initialized: bool,
}

impl CartR4 {
    #[must_use]
    pub fn new(
        common: CartCommon,
        r4_type: R4Type,
        language: R4Language,
        sd: Option<Box<dyn SdCard>>,
    ) -> Self {
        Self {
            sd: CartSd::new(common, sd),
            r4_type,
            language,
            init_status: 0,
            encryption_key: None,
            fat_entry_offset: [u32::MAX; 2],
            buffer: [0; SECTOR_SIZE],
            buffer_pos: 0,
            buffer_initialized: false,
        }
    }

    fn accepts_r4_commands(&self) -> bool {
        !self.sd.common.reset_state && self.sd.common.cmd_enc_mode == EncMode::Key2
    }

    /// Older cartridges give byte addresses.
    fn adjusted_sector(&self, sector: u32) -> u32 {
        if self.r4_type >= R4Type::Ace3ds { sector } else { sector >> 9 }
    }

    fn encryption_key(&mut self, sector: u16) -> u16 {
        let key = *self.encryption_key.get_or_insert_with(|| {
            let mut encrypted = [0; SECTOR_SIZE];
            if let Some(sd) = &mut self.sd.sd {
                sd.read_file(MENU_FILE, 0, &mut encrypted);
            }
            (0..=u16::MAX)
                .find(|key| decrypt_sector(&encrypted, *key)[12..16] == *b"####")
                .unwrap_or_else(|| {
                    warn!("R4: could not find cartridge key");
                    0xFFFE // -2
                })
        });
        key ^ sector
    }

    fn read_sd_to_buffer(&mut self, addr: u32, file: usize) {
        let entry = self.fat_entry_offset[file];
        let Some(sd) = self.sd.sd.as_deref_mut() else { return };
        if file == FILE_ROM && entry == u32::MAX {
            // On first boot, read from _DS_MENU.DAT.
            sd.read_file(MENU_FILE, addr & !0x1FF, &mut self.buffer);
        } else {
            // Default mode.
            let sector = (address_in_file(sd, entry, addr) >> 9) as u32;
            sd.read_sectors(sector, &mut self.buffer);
        }
        self.buffer_initialized = true;
    }

    fn read_fat_entry(&mut self, addr: u32) {
        let Some(sd) = self.sd.sd.as_deref_mut() else { return };
        let mut buffer = [0; SECTOR_SIZE];
        // set FAT entry offset to the starting cluster, to gain a bit of speed
        sd.read_sectors(addr >> 9, &mut buffer);
        let entry = &buffer[(addr & 0x1E0) as usize..];
        let cluster = u32::from_le_bytes([entry[26], entry[27], entry[20], entry[21]]);
        self.fat_entry_offset[(addr & 0x01) as usize] = cluster;
    }
}

/// The address on the card of byte `addr` of the file whose first cluster is
/// `cluster`, or 0.
// melonDS: `SDFATEntrySectorGet`
fn address_in_file(sd: &mut dyn SdCard, mut cluster: u32, mut addr: u32) -> u64 {
    let half = |buffer: &Sector, at: usize| {
        u32::from(u16::from_le_bytes(*buffer[at..].first_chunk().expect("inside the sector")))
    };

    // Parse FAT header.
    let mut buffer = [0; SECTOR_SIZE];
    sd.read_sectors(0, &mut buffer);
    let bytes_per_sector = half(&buffer, 11);
    let sectors_per_cluster = u32::from(buffer[13]);
    let first_fat_sector = half(&buffer, 14);
    let fat_count = u32::from(buffer[16]);
    let Some(clusters_total) = (sd.sector_count() as u32).checked_div(sectors_per_cluster) else {
        return 0;
    };
    let is_fat32 = clusters_total >= 65526;

    let mut fat_size = half(&buffer, 22);
    if fat_size == 0 && is_fat32 {
        fat_size = read_u32_padded(&buffer, 36);
    }
    let bytes_per_cluster = bytes_per_sector.wrapping_mul(sectors_per_cluster);
    let mut root_dir_sectors = 0;
    if !is_fat32 {
        let bytes = half(&buffer, 17).wrapping_mul(32).wrapping_add(bytes_per_sector);
        let Some(sectors) = bytes.wrapping_sub(1).checked_div(bytes_per_sector) else {
            return 0;
        };
        root_dir_sectors = sectors;
    }
    let first_data_sector = first_fat_sector
        .wrapping_add(fat_count.wrapping_mul(fat_size))
        .wrapping_add(root_dir_sectors);

    // Parse cluster table.
    let (mask, last, entry_shift) =
        if is_fat32 { (0x0FFF_FFFF, 0x0FFF_FFF6, 2) } else { (0xFFFF, 0xFFF6, 1) };
    let mut buffer_sector = u32::MAX;
    loop {
        cluster &= mask;
        if addr < bytes_per_cluster {
            // Read from this cluster.
            let sector = cluster.wrapping_sub(2).wrapping_mul(sectors_per_cluster);
            let sector = u64::from(first_data_sector.wrapping_add(sector));
            return sector.wrapping_mul(bytes_per_sector.into()).wrapping_add(addr.into());
        }
        if !(2..=last).contains(&cluster) || bytes_per_cluster == 0 {
            // End of cluster table.
            return 0;
        }
        // Follow into next cluster.
        let entry = first_fat_sector
            .wrapping_mul(bytes_per_sector)
            .wrapping_add(cluster.wrapping_shl(entry_shift));
        if buffer_sector != entry >> 9 {
            buffer_sector = entry >> 9;
            sd.read_sectors(buffer_sector, &mut buffer);
        }
        let at = (entry & 0x1FF) as usize;
        cluster = if is_fat32 { read_u32_padded(&buffer, at) } else { half(&buffer, at) };
        addr = addr.wrapping_sub(bytes_per_cluster);
    }
}

// FIXME: Ace3DS/clone behavior is only partially verified.
impl Cart for CartR4 {
    fn cart_type(&self) -> CartType {
        CartType::Homebrew // as in melonDS, which never uses `UnlicensedR4`
    }

    fn common(&self) -> &CartCommon {
        &self.sd.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.sd.common
    }

    fn reset(&mut self) {
        self.sd.common.reset();

        self.buffer_initialized = false;
        self.encryption_key = None;
        self.fat_entry_offset = [u32::MAX; 2];

        self.init_status = match &mut self.sd.sd {
            None => 1,
            Some(sd) => match sd.read_file(MENU_FILE, 0, &mut [0; SECTOR_SIZE]) {
                0 => 3,
                _ => 4,
            },
        };
    }

    fn do_savestate(&mut self, file: &mut Savestate, _host: &mut CartHost) {
        self.sd.common.do_savestate(file);

        file.var(&mut self.fat_entry_offset);
        file.var(&mut self.buffer);
    }

    fn rom_command_start(&mut self, host: &mut CartHost, cmd: [u8; 8]) {
        if !self.accepts_r4_commands() {
            self.sd.common.rom_command_start(host, cmd);
            return;
        }

        self.sd.common.rom_cmd = cmd;
        let addr = command_address(cmd);
        match cmd[0] {
            0xB0 | 0xB8 => {} // card information, chip ID
            0xB4 => self.read_fat_entry(addr),
            0xB2 => self.read_sd_to_buffer(addr, FILE_SAVE),
            0xB6 => self.read_sd_to_buffer(addr, FILE_ROM),
            // SD read request
            0xB9 => {
                let sector = self.adjusted_sector(addr);
                if let Some(sd) = &mut self.sd.sd {
                    sd.read_sectors(sector, &mut self.buffer);
                }
            }
            // SD write start, save write start
            // melonDS does not rewind here, so that only the first write would work.
            0xBB | 0xBD => self.sd.sector_pos = 0,
            // SD write status, save write status
            0xBC | 0xBE => {
                if self.r4_type == R4Type::Ace3ds && cmd[0] == 0xBC {
                    let checksum = cmd[..7].iter().fold(0, |acc, byte| acc ^ byte);
                    if checksum != cmd[7] {
                        warn!("R4: invalid 0xBC command checksum ({} != {checksum})", cmd[7]);
                    }
                }
            }
            // ROM read data
            // If the buffer has not been initialized yet, emulate ROM.
            // TODO: When does the R4 do this exactly?
            0xB7 if !self.buffer_initialized => self.sd.common.rom_addr = addr,
            // ROM, save, SD read data
            0xB7 | 0xB3 | 0xBA => self.buffer_pos = 0,
            // ROM read decrypted data
            0xBF => {
                // TODO: Is decryption done using the sector from 0xBF or 0xB6?
                let key = self.encryption_key((addr >> 9) as u16);
                self.sd.sector_buffer = decrypt_sector(&self.buffer, key);
                self.sd.sector_pos = 0;
            }
            _ => warn!("R4: unknown command {cmd:02X?}"),
        }
    }

    fn rom_command_receive(&mut self) -> u32 {
        if !self.accepts_r4_commands() {
            return self.sd.common.rom_command_receive();
        }

        match self.sd.common.rom_cmd[0] {
            // Get card information
            0xB0 => {
                let kind = if self.r4_type >= R4Type::R4 { 4 } else { 0 };
                0x75A0_0000 | ((kind | self.language as u32) << 3) | self.init_status
            }
            // ? Get chip ID ?
            0xB8 => self.sd.common.chip_id,
            0xB7 if !self.buffer_initialized => {
                let common = &self.sd.common;
                read_u32_padded(&common.rom, (common.rom_addr & common.rom_mask()) as usize)
            }
            // TODO: Do these use separate buffers?
            0xB7 | 0xB3 | 0xBA => {
                let ret = read_u32_padded(&self.buffer, self.buffer_pos as usize);
                self.buffer_pos = self.buffer_pos.wrapping_add(4) & 0x1FF;
                ret
            }
            0xBF => {
                let ret = self.sd.read_buffer();
                self.sd.sector_pos &= 0x1FF;
                ret
            }
            _ => self.sd.common.rom_command_receive(),
        }
    }

    fn rom_command_transmit(&mut self, val: u32) {
        // SD write start, save write start
        if self.accepts_r4_commands()
            && matches!(self.sd.common.rom_cmd[0], 0xBB | 0xBD)
            && (self.sd.sector_pos as usize) < SECTOR_SIZE
        {
            self.sd.write_buffer(val);
        }
    }

    fn rom_command_finish(&mut self, _host: &mut CartHost) {
        if !self.accepts_r4_commands() {
            return;
        }

        let addr = command_address(self.sd.common.rom_cmd);
        match self.sd.common.rom_cmd[0] {
            // SD write start
            0xBB => {
                // The official R4 firmware sends a superfluous write to card
                // (sector 0, byte 1) on boot. TODO: Is this correct?
                let sector = self.adjusted_sector(addr);
                if sector == addr || addr & 0x1FF == 0 {
                    self.sd.write_sector(sector);
                }
            }
            // Save write start
            0xBD if addr & 0x1FF == 0 => {
                let entry = self.fat_entry_offset[FILE_SAVE];
                let Some(sd) = self.sd.sd.as_deref_mut() else { return };
                let sector = (address_in_file(sd, entry, addr) >> 9) as u32;
                self.sd.write_sector(sector);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            retail::tests::common,
            sd::tests::{SharedCard, TestCard},
        },
        *,
    };
    use crate::nds::Nds;

    const fn command(cmd: u8, addr: u32) -> [u8; 8] {
        let [a, b, c, d] = addr.to_be_bytes();
        [cmd, a, b, c, d, 0, 0, 0]
    }

    /// A FAT16 volume with one sector per cluster: FAT at 1, root directory at
    /// 2, clusters from 3. The file is in clusters 2 and 4.
    fn card() -> SharedCard {
        let mut sectors: Vec<Sector> = (0..8).map(|i| [i; SECTOR_SIZE]).collect();
        sectors[0] = [0; SECTOR_SIZE];
        sectors[0][11..24].copy_from_slice(&[0, 2, 1, 1, 0, 1, 16, 0, 8, 0, 0, 1, 0]);
        sectors[1] = [0; SECTOR_SIZE];
        sectors[1][4..10].copy_from_slice(&[4, 0, 0, 0, 0xFF, 0xFF]);
        sectors[2] = [0; SECTOR_SIZE];
        sectors[2][0x20 | 26] = 2;
        SharedCard::new(TestCard { sectors, ..Default::default() }.into())
    }

    fn cart(card: SharedCard) -> CartR4 {
        let mut cart =
            CartR4::new(common(0), R4Type::R4, R4Language::English, Some(Box::new(card)));
        cart.reset();
        cart.common_mut().set_reset_state(false);
        cart.common_mut().setup_direct_boot(0);
        cart
    }

    #[test]
    fn file_access_follows_the_fat() {
        let mut nds = Nds::new_for_test();
        let mut host = CartHost::new(nds.test_ptr());
        let card = card();
        let mut cart = cart(card.clone());

        cart.rom_command_start(&mut host, command(0xB0, 0));
        assert_eq!(cart.rom_command_receive(), 0x75A0_01F3);

        cart.rom_command_start(&mut host, command(0xB4, (2 << 9) | 0x20 | 1));
        for (addr, word) in [(0x10, 0x0303_0303), (0x210, 0x0505_0505)] {
            cart.rom_command_start(&mut host, command(0xB2, addr));
            cart.rom_command_start(&mut host, command(0xB3, addr));
            assert_eq!(cart.rom_command_receive(), word);
        }

        for (cmd, addr, sector) in [(0xBD, 0x200, 5), (0xBB, 7 << 9, 7)] {
            cart.rom_command_start(&mut host, command(cmd, addr));
            (0..128).for_each(|_| cart.rom_command_transmit(0x1111_1111 * sector));
            cart.rom_command_finish(&mut host);
            assert_eq!(card.borrow().sectors[sector as usize], [0x11 * sector as u8; SECTOR_SIZE]);
        }
    }

    #[test]
    fn finds_the_menu_key() {
        let card = card();
        // Find contents that decrypt to "####" with one key, byte by byte.
        let mut encrypted = [0; SECTOR_SIZE];
        for at in 12..16 {
            encrypted[at] = decrypt_sector(&encrypted, 0x1234)[at] ^ b'#';
        }
        card.borrow_mut().file = (MENU_FILE.into(), encrypted.to_vec());
        let mut cart = cart(card);
        assert_eq!(cart.init_status, 4);
        let key = cart.encryption_key(0);
        assert_eq!(decrypt_sector(&encrypted, key)[12..16], *b"####");
        assert_eq!(cart.encryption_key(0x55), key ^ 0x55);
    }
}
