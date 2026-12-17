//! `CartHomebrew.cpp`: high-level "flashcart" for homebrew ROMs.
//!
//! Implements simple SD card access commands, which are used by the melonDS
//! DLDI driver. This does not reflect any actual hardware.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType, EncMode, command_address},
    sd::{CartSd, SECTOR_SIZE, SdCard},
};
use crate::{logging::debug, nds::Nds};

/// `melonDLDI.h`, built from `melonDS/dldi`.
pub(super) static MELON_DLDI: &[u8] = include_bytes!("melon_dldi.dat");

const CMD_SD_READ: u8 = 0xC0;
const CMD_SD_WRITE: u8 = 0xC1;

pub struct CartHomebrew {
    pub sd: CartSd,
}

impl CartHomebrew {
    #[must_use]
    pub fn new(common: CartCommon, sd: Option<Box<dyn SdCard>>) -> Self {
        Self { sd: CartSd::new(common, sd) }
    }

    /// The command running, if it can be one of those above.
    fn command(&self) -> Option<u8> {
        let common = &self.sd.common;
        (!common.reset_state && common.cmd_enc_mode == EncMode::Key2).then_some(common.rom_cmd[0])
    }

    const fn sector_done(&self) -> bool {
        self.sd.sector_pos as usize >= SECTOR_SIZE
    }

    const fn next_sector(&mut self) {
        self.sd.sector_addr = self.sd.sector_addr.wrapping_add(1);
        self.sd.sector_pos = 0;
    }
}

impl Cart for CartHomebrew {
    fn cart_type(&self) -> CartType {
        CartType::Homebrew
    }

    fn common(&self) -> &CartCommon {
        &self.sd.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.sd.common
    }

    fn reset(&mut self) {
        self.sd.common.reset();

        if let Some(read_only) = self.sd.sd.as_ref().map(|sd| sd.is_read_only()) {
            self.sd.apply_dldi_patch(MELON_DLDI, read_only);
        }
    }

    fn setup_direct_boot(&mut self, rom_name: &str, nds: &mut Nds) {
        self.sd.common.setup_direct_boot(nds.console_type);

        let Some(sd) = &mut self.sd.sd else { return };

        // add the ROM to the SD volume

        if !sd.inject_file(rom_name, &self.sd.common.rom) {
            return;
        }

        // setup argv command line

        let mut argv = [b"fat:/", rom_name.as_bytes()].concat();
        argv.truncate(511);
        argv.push(0);
        let len = argv.len() as u32;
        argv.resize(argv.len().next_multiple_of(4), 0);

        let header = &self.sd.common.header;
        let end = header.arm9_ram_address().wrapping_add(header.arm9_size());
        let base = end.wrapping_add(0xF) & !0xF;

        for (at, word) in (base..).step_by(4).zip(argv.as_chunks().0) {
            nds.arm9_write(at, u32::from_le_bytes(*word));
        }

        nds.arm9_write(0x02FF_FE70, 0x5F61_7267_u32);
        nds.arm9_write(0x02FF_FE74, base);
        nds.arm9_write(0x02FF_FE78, len);
    }

    fn rom_command_start(&mut self, host: &mut CartHost, cmd: [u8; 8]) {
        if self.command().is_none() || !matches!(cmd[0], CMD_SD_READ | CMD_SD_WRITE) {
            self.sd.common.rom_command_start(host, cmd);
            return;
        }

        self.sd.common.rom_cmd = cmd;
        self.sd.sector_addr = command_address(cmd);
        self.sd.sector_pos = 0;
        if cmd[0] == CMD_SD_READ {
            self.sd.read_sector(self.sd.sector_addr);
        }
    }

    fn rom_command_receive(&mut self) -> u32 {
        if self.command() != Some(CMD_SD_READ) {
            return self.sd.common.rom_command_receive();
        }

        let ret = self.sd.read_buffer();
        if self.sector_done() {
            self.next_sector();
            self.sd.read_sector(self.sd.sector_addr);
        }
        ret
    }

    fn rom_command_transmit(&mut self, val: u32) {
        if self.command() != Some(CMD_SD_WRITE) {
            return;
        }

        self.sd.write_buffer(val);
        if self.sector_done() {
            self.sd.write_sector(self.sd.sector_addr);
            self.next_sector();
        }
    }

    // TODO: delayed SD writing? like we have for SRAM
    fn rom_command_finish(&mut self, _host: &mut CartHost) {
        if self.command() == Some(CMD_SD_WRITE) && self.sd.sector_pos != 0 {
            debug!("incomplete SD write command?? len={}", self.sd.sector_pos);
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
    use crate::nds_header::read_u32_padded;

    fn cart_with_card() -> (CartHomebrew, SharedCard) {
        let sectors = (0..8).map(|i| [i; SECTOR_SIZE]).collect();
        let card = SharedCard::new(TestCard { sectors, ..Default::default() }.into());
        (CartHomebrew::new(common(0), Some(Box::new(card.clone()))), card)
    }

    #[test]
    fn sd_card_commands() {
        let mut nds = Nds::new_for_test();
        let mut host = CartHost::new(nds.test_ptr());
        let (mut cart, card) = cart_with_card();
        cart.setup_direct_boot("a.nds", &mut nds);
        assert_eq!(card.borrow().file.0, "a.nds");
        let argv = nds.arm9_read::<u32>(0x02FF_FE74);
        assert_eq!(argv, 0x0200_1000);
        assert_eq!(nds.arm9_read::<u32>(argv), u32::from_le_bytes(*b"fat:"));
        assert_eq!(nds.arm9_read::<u32>(0x02FF_FE78), 11);

        cart.rom_command_start(&mut host, [0xC0, 0, 0, 0, 2, 0, 0, 0]);
        let words: Vec<_> = (0..129).map(|_| cart.rom_command_receive()).collect();
        assert!(words[..128].iter().all(|word| *word == 0x0202_0202));
        assert_eq!(words[128], 0x0303_0303, "goes on with the next sector");

        cart.rom_command_start(&mut host, [0xC1, 0, 0, 0, 5, 0, 0, 0]);
        (0..128).for_each(|_| cart.rom_command_transmit(0xABAB_ABAB));
        assert_eq!(card.borrow().sectors[5], [0xAB; SECTOR_SIZE]);
        assert_eq!(card.borrow().sectors[6], [6; SECTOR_SIZE]);

        cart.rom_command_start(&mut host, [0xB7, 0, 0, 0x10, 0, 0, 0, 0]);
        let rom = read_u32_padded(&cart.common().rom, 0x1000);
        assert_eq!(cart.rom_command_receive(), rom, "not redirected");
    }

    /// The driver gets the addresses of the one it replaces.
    #[test]
    fn dldi_patching() {
        let (mut cart, _card) = cart_with_card();
        let driver = &mut cart.common_mut().rom[0x4100..];
        driver[..0x0C].copy_from_slice(&MELON_DLDI[..0x0C]);
        driver[0x0F] = 0x0F; // 32 KiB for it
        driver[0x40..0x44].copy_from_slice(&0x0204_0000_u32.to_le_bytes());

        cart.reset();
        let driver = &cart.common().rom[0x4100..];
        let word = |at| read_u32_padded(driver, at);
        assert_eq!(driver[0x10..0x23], MELON_DLDI[0x10..0x23]);
        assert_eq!((word(0x40), word(0x44)), (0x0204_0000, 0x0204_0224));
        assert_eq!((word(0x68), word(0x74)), (0x0204_0080, 0x0204_01E0));
        assert_eq!(word(0x60), u32::from_le_bytes(*b"MELN"));
    }
}
