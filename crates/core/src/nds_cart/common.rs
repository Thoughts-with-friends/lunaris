//! `CartCommon.cpp`: base functionality common to all NDS cartridges.
//!
//! ```text
//!   reset ─► unencrypted ──3C/3D──► KEY1 commands ──A0──► KEY2 commands
//!            header, ID             secure area           the ROM
//! ```

use super::CartHost;
use crate::{
    crc32::crc32,
    nds::Nds,
    nds_header::{NdsHeader, read_u32_padded},
    rom_list::RomListEntry,
    savestate::Savestate,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CartType {
    Default = 0x001,
    Retail = 0x101,
    RetailNand = 0x102,
    RetailIr = 0x103,
    RetailBt = 0x104,
    Homebrew = 0x201,
    UnlicensedR4 = 0x301,
}

/// A cartridge. The defaults are those of one with only a ROM.
pub trait Cart {
    fn cart_type(&self) -> CartType;
    fn common(&self) -> &CartCommon;
    fn common_mut(&mut self) -> &mut CartCommon;

    fn reset(&mut self) {
        self.common_mut().reset();
    }

    fn setup_direct_boot(&mut self, _rom_name: &str, nds: &mut Nds) {
        self.common_mut().setup_direct_boot(nds.console_type);
    }

    fn do_savestate(&mut self, file: &mut Savestate, _host: &mut CartHost) {
        self.common_mut().do_savestate(file);
    }

    fn rom_command_start(&mut self, host: &mut CartHost, cmd: [u8; 8]) {
        self.common_mut().rom_command_start(host, cmd);
    }

    fn rom_command_receive(&mut self) -> u32 {
        self.common_mut().rom_command_receive()
    }

    fn rom_command_transmit(&mut self, _val: u32) {}
    fn rom_command_finish(&mut self, _host: &mut CartHost) {}

    fn spi_select(&mut self) {
        self.common_mut().spi_selected = true;
    }

    fn spi_release(&mut self, _host: &mut CartHost) {
        self.common_mut().spi_selected = false;
    }

    fn spi_transmit_receive(&mut self, _val: u8) -> u8 {
        0xFF
    }

    fn save_memory(&self) -> Option<&[u8]> {
        None
    }

    fn set_save_memory(&mut self, _save: &[u8], _host: &mut CartHost) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncMode {
    None,
    Key1,
    Key2,
}

/// The address in the parameters of most commands.
#[must_use]
pub const fn command_address(cmd: [u8; 8]) -> u32 {
    u32::from_be_bytes([cmd[1], cmd[2], cmd[3], cmd[4]])
}

/// Reads a word whose address wraps around within 4 KiB, moving to the next.
pub fn read_in_page(data: &[u8], addr: &mut u32) -> u32 {
    let page = *addr & !0xFFF;
    let bytes = [0, 1, 2, 3].map(|i| data[(page | (addr.wrapping_add(i) & 0xFFF)) as usize]);
    *addr = page | (addr.wrapping_add(4) & 0xFFF);
    u32::from_le_bytes(bytes)
}

pub struct CartCommon {
    pub header: NdsHeader,
    pub rom_params: RomListEntry,
    pub chip_id: u32,
    /// Its length is a power of two, at least 0x1000.
    pub rom: Box<[u8]>,
    is_dsi: bool,
    dsi_base: u32,
    /// Do not redirect ROM accesses below 0x8000 etc.
    pub(super) lenient_addressing: bool,

    pub(super) reset_state: bool,
    dsi_mode: bool,
    pub(super) cmd_enc_mode: EncMode,
    data_enc_mode: u32,

    /// Decrypted.
    pub(super) rom_cmd: [u8; 8],
    pub(super) rom_addr: u32,

    pub(super) spi_selected: bool,
}

impl CartCommon {
    #[must_use]
    pub fn new(
        rom: Box<[u8]>,
        header: NdsHeader,
        chip_id: u32,
        bad_dsi_dump: bool,
        rom_params: RomListEntry,
    ) -> Self {
        Self {
            is_dsi: header.is_dsi() && !bad_dsi_dump,
            dsi_base: u32::from(header.dsi_region_start()) << 19,
            header,
            rom_params,
            chip_id,
            rom,
            lenient_addressing: false,
            reset_state: false,
            dsi_mode: false,
            cmd_enc_mode: EncMode::None,
            data_enc_mode: 0,
            rom_cmd: [0; 8],
            rom_addr: 0,
            spi_selected: false,
        }
    }

    pub(super) const fn rom_mask(&self) -> u32 {
        (self.rom.len() as u32).wrapping_sub(1)
    }

    #[must_use]
    pub fn banner(&self) -> Option<&[u8]> {
        self.rom.get(self.header.banner_range(self.rom.len())?)
    }

    #[must_use]
    pub fn checksum(&self) -> u32 {
        let part = |start: u32, len: u32| {
            let rom = self.rom.get(start as usize..).unwrap_or_default();
            rom.get(..len as usize).unwrap_or(rom)
        };
        let header = &self.header;
        let mut crc = crc32(&self.rom[..0x40], 0);
        crc = crc32(part(header.arm9_rom_offset(), header.arm9_size()), crc);
        crc = crc32(part(header.arm7_rom_offset(), header.arm7_size()), crc);
        if self.is_dsi {
            crc = crc32(part(header.dsi_arm9i_rom_offset(), header.dsi_arm9i_size()), crc);
            crc = crc32(part(header.dsi_arm7i_rom_offset(), header.dsi_arm7i_size()), crc);
        }
        crc
    }

    pub fn reset(&mut self) {
        // TODO: do we need this function?
        self.reset_state = false;
        self.set_reset_state(true);
        self.spi_selected = false;
    }

    pub const fn setup_direct_boot(&mut self, console_type: u32) {
        self.cmd_enc_mode = EncMode::Key2;
        self.data_enc_mode = 2;
        self.dsi_mode = self.is_dsi && console_type == 1;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"NDCS");

        file.var_bool(&mut self.reset_state);

        let mut mode = self.cmd_enc_mode as u32;
        file.var(&mut mode);
        self.cmd_enc_mode = match mode {
            0 => EncMode::None,
            1 => EncMode::Key1,
            _ => EncMode::Key2,
        };
        file.var(&mut self.data_enc_mode);
        file.var_bool(&mut self.dsi_mode);

        file.var(&mut self.rom_cmd);
        file.var(&mut self.rom_addr);

        file.var_bool(&mut self.spi_selected);
    }

    pub const fn set_reset_state(&mut self, reset: bool) {
        if reset == self.reset_state {
            return;
        }

        self.cmd_enc_mode = EncMode::None;
        self.data_enc_mode = 0;
        self.dsi_mode = false;

        self.rom_cmd = [0; 8];
        self.rom_addr = 0;

        self.reset_state = reset;
    }

    fn rom_read32(&mut self) -> u32 {
        self.rom_addr &= self.rom_mask();
        read_in_page(&self.rom, &mut self.rom_addr)
    }

    pub fn rom_command_start(&mut self, host: &mut CartHost, cmd: [u8; 8]) {
        if self.reset_state {
            return;
        }

        match self.cmd_enc_mode {
            EncMode::None => {
                self.rom_cmd = cmd;
                match cmd[0] {
                    // TODO: some more recent carts allow this, but older ones probably don't
                    0x00 => self.rom_addr = command_address(cmd) & 0xFFF,
                    0x3C => {
                        self.cmd_enc_mode = EncMode::Key1;
                        host.key1_init_keycode(false, read_u32_padded(&self.rom, 0xC), 2);
                        self.dsi_mode = false;
                    }
                    0x3D if self.is_dsi => {
                        self.cmd_enc_mode = EncMode::Key1;
                        host.key1_init_keycode(true, read_u32_padded(&self.rom, 0xC), 1);
                        self.dsi_mode = true;
                    }
                    _ => {}
                }
            }
            EncMode::Key1 => self.key1_command_start(host, cmd),
            EncMode::Key2 => {
                self.rom_cmd = cmd;
                if cmd[0] == 0xB7 {
                    self.rom_addr = self.redirect(command_address(cmd) & self.rom_mask());
                }
            }
        }
    }

    fn key1_command_start(&mut self, host: &CartHost, cmd: [u8; 8]) {
        // decrypt the KEY1 command as needed
        // (KEY2 commands do not need decrypted because KEY2 is handled entirely by hardware,
        // but KEY1 is not, so DS software is responsible for encrypting KEY1 commands)
        let cmd = u64::from_be_bytes(cmd);
        let mut data = [cmd as u32, (cmd >> 32) as u32];
        host.key1_decrypt(&mut data);
        self.rom_cmd = (u64::from(data[0]) | (u64::from(data[1]) << 32)).to_be_bytes();

        // TODO eventually: verify all the command parameters and shit

        match self.rom_cmd[0] & 0xF0 {
            0x40 => self.data_enc_mode = 2,
            0x20 => {
                self.rom_addr = u32::from(self.rom_cmd[2] & 0xF0) << 8;
                if self.dsi_mode {
                    // the DSi region starts with 0x3000 unreadable bytes
                    // similarly to how the DS region starts at 0x1000 with 0x3000 unreadable bytes
                    // these contain data for KEY1 crypto
                    let base = self.dsi_base.wrapping_sub(0x1000);
                    self.rom_addr = self.rom_addr.wrapping_add(base);
                }
            }
            0xA0 => self.cmd_enc_mode = EncMode::Key2,
            _ => {}
        }
    }

    /// Where a read of `addr` really goes.
    const fn redirect(&self, addr: u32) -> u32 {
        if self.lenient_addressing {
            return addr;
        }

        let addr = if addr < 0x8000 { 0x8000 | (addr & 0x1FF) } else { addr };

        // for DSi carts:
        // * in DSi mode: block the first 0x3000 bytes of the DSi area
        // * in DS mode: block the entire DSi area
        if self.is_dsi
            && addr >= self.dsi_base
            && (!self.dsi_mode || addr < self.dsi_base.wrapping_add(0x3000))
        {
            0x8000 | (addr & 0x1FF)
        } else {
            addr
        }
    }

    pub fn rom_command_receive(&mut self) -> u32 {
        if self.reset_state {
            return 0;
        }

        match (self.cmd_enc_mode, self.rom_cmd[0]) {
            (EncMode::None, 0x9F) => 0xFFFF_FFFF,
            (EncMode::None, 0x00) | (EncMode::Key1, 0x20..=0x2F) | (EncMode::Key2, 0xB7) => {
                self.rom_read32()
            }
            (EncMode::None, 0x90) | (EncMode::Key1, 0x10..=0x1F) | (EncMode::Key2, 0xB8) => {
                self.chip_id
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::test_rom, *};
    use crate::rom_list::RomListEntry;

    fn cart(rom: Vec<u8>) -> CartCommon {
        let header = NdsHeader::new(&rom);
        let params = RomListEntry { game_code: 0, rom_size: 0, save_mem_type: 0 };
        CartCommon::new(rom.into(), header, 0x1234, false, params)
    }

    fn word(rom: &[u8], at: usize) -> u32 {
        read_u32_padded(rom, at)
    }

    #[test]
    fn reads_wrap_within_a_page() {
        let data: Vec<u8> = (0..0x2000_u32).map(|i| (i >> 4) as u8 ^ i as u8).collect();
        let mut addr = 0x1FFE;
        let bytes = [0x1FFE, 0x1FFF, 0x1000, 0x1001].map(|i| data[i]);
        assert_eq!(read_in_page(&data, &mut addr), u32::from_le_bytes(bytes));
        assert_eq!(addr, 0x1002);
    }

    /// The boot protocol, the KEY1 commands encrypted as the BIOS would.
    #[test]
    fn boot_protocol() {
        let mut nds = crate::nds::Nds::new_for_test();
        let mut host = CartHost::new(nds.test_ptr());
        let rom = test_rom(b"ABCD");
        let mut cart = cart(rom.clone());
        cart.reset();
        assert_eq!(cart.rom_command_receive(), 0, "held in reset");
        cart.set_reset_state(false);

        cart.rom_command_start(&mut host, [0x90, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cart.rom_command_receive(), 0x1234);
        cart.rom_command_start(&mut host, [0x00, 0, 0, 0, 0x0C, 0, 0, 0]);
        assert_eq!(cart.rom_command_receive(), u32::from_le_bytes(*b"ABCD"));
        cart.rom_command_start(&mut host, [0x3C, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cart.cmd_enc_mode, EncMode::Key1);

        let key1 = |cart: &mut CartCommon, host: &mut CartHost, cmd: u64| {
            let mut data = [cmd as u32, (cmd >> 32) as u32];
            host.key1_encrypt(&mut data);
            let cmd = u64::from(data[0]) | (u64::from(data[1]) << 32);
            cart.rom_command_start(host, cmd.to_be_bytes());
            cart.rom_command_receive()
        };
        assert_eq!(key1(&mut cart, &mut host, 0x1012_3456_789A_BCDE), 0x1234);
        assert_eq!(key1(&mut cart, &mut host, 0x2000_4456_789A_BCDE), word(&rom, 0x4000));
        key1(&mut cart, &mut host, 0xA012_3456_789A_BCDE);
        assert_eq!(cart.cmd_enc_mode, EncMode::Key2);

        for (addr, at) in [(0x9004_u32, 0x9004), (0x4010, 0x8010), (0x2_9004, 0x9004)] {
            let [a, b, c, d] = addr.to_be_bytes();
            cart.rom_command_start(&mut host, [0xB7, a, b, c, d, 0, 0, 0]);
            assert_eq!(cart.rom_command_receive(), word(&rom, at), "{addr:X}");
        }
        cart.rom_command_start(&mut host, [0xB8, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cart.rom_command_receive(), 0x1234);
    }
}
