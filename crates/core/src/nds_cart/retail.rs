//! `CartRetail.cpp`: basic retail NDS cartridge (ROM + SRAM).
//!
//! The save memory answers SPI commands: a command byte, an address, then data
//! for as long as the chip is selected.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType},
};
use crate::{
    logging::{error, warn},
    savestate::Savestate,
};

/// By the save memory type of the ROM list.
const SRAM_LENGTHS: [usize; 11] = [
    0,
    512,
    8 << 10,
    64 << 10,
    128 << 10,
    256 << 10,
    512 << 10,
    1 << 20,
    8 << 20,
    16 << 20,
    64 << 20,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SramType {
    None,
    EepromTiny,
    Eeprom,
    Flash,
    Nand,
}

const STATUS_WRITE_ENABLE: u8 = 1 << 1;

pub struct CartRetail {
    pub(super) common: CartCommon,

    /// Its length is 0 or a power of two.
    pub(super) sram: Box<[u8]>,
    sram_type: SramType,

    sram_pos: u32,
    sram_cmd: u8,
    pub(super) sram_addr: u32,
    pub(super) sram_status: u8,

    sram_save_addr: u32,
    sram_save_len: u32,
}

impl CartRetail {
    #[must_use]
    pub fn new(common: CartCommon, save: Option<Vec<u8>>) -> Self {
        let save_type = common.rom_params.save_mem_type as usize;
        let save_type = if save_type < SRAM_LENGTHS.len() { save_type } else { 0 };

        // Copy in what we can, truncate the rest.
        let mut sram = save.unwrap_or_default();
        sram.resize(SRAM_LENGTHS[save_type], 0xFF);

        Self {
            common,
            sram: sram.into(),
            sram_type: match save_type {
                1 => SramType::EepromTiny,
                2..=4 => SramType::Eeprom,
                5..=7 => SramType::Flash,
                8..=10 => SramType::Nand,
                _ => SramType::None,
            },
            sram_pos: 0,
            sram_cmd: 0,
            sram_addr: 0,
            sram_status: 0,
            sram_save_addr: 0,
            sram_save_len: 0,
        }
    }

    pub(super) const fn sram_len(&self) -> u32 {
        self.sram.len() as u32
    }

    const fn mask(&self) -> u32 {
        self.sram_len().wrapping_sub(1)
    }

    const fn write_enabled(&self) -> bool {
        self.sram_status & STATUS_WRITE_ENABLE != 0
    }

    /// Takes the next byte of the address.
    const fn shift_address(&mut self, val: u8) {
        self.sram_addr = (self.sram_addr << 8) | val as u32;
    }

    const fn start_write_at(&mut self, addr: u32) {
        self.sram_save_addr = addr;
        self.sram_save_len = 0;
    }

    const fn next_address(&mut self) {
        self.sram_addr = self.sram_addr.wrapping_add(1);
    }

    fn read_next(&mut self) -> u8 {
        let val = self.sram[(self.sram_addr & self.mask()) as usize];
        self.next_address();
        val
    }

    fn write_next(&mut self, val: u8) {
        if self.write_enabled() {
            self.sram[(self.sram_addr & self.mask()) as usize] = val;
            self.sram_save_len = self.sram_save_len.wrapping_add(1);
        }
        self.next_address();
    }

    const fn write_status(&mut self, val: u8) {
        // TODO: WP bits should be nonvolatile!
        if self.sram_pos == 1 {
            self.sram_status = (self.sram_status & 0x01) | (val & 0x0C);
        }
    }

    fn unknown_command(&self) -> u8 {
        if self.sram_pos == 1 {
            warn!("unknown {:?} save command {:02X}", self.sram_type, self.sram_cmd);
        }
        0xFF
    }

    fn eeprom_tiny(&mut self, val: u8) -> u8 {
        let high = if self.sram_cmd & 0x08 != 0 { 0x100 } else { 0 };
        match self.sram_cmd {
            // write status register
            0x01 => self.write_status(val),
            // read status register
            0x05 => return self.sram_status | 0xF0,
            // write low, high
            0x02 | 0x0A => {
                if self.sram_pos < 2 {
                    self.sram_addr = val.into();
                    self.start_write_at(self.sram_addr | high);
                } else {
                    // TODO: implement WP bits!
                    // TODO: restrict writing to 16-byte page
                    let addr = self.sram_addr;
                    self.sram_addr = addr.wrapping_add(high);
                    self.write_next(val);
                    self.sram_addr = addr.wrapping_add(1);
                }
            }
            // read low, high
            0x03 | 0x0B => {
                if self.sram_pos < 2 {
                    self.sram_addr = val.into();
                } else {
                    let addr = self.sram_addr.wrapping_add(high) & 0x1FF;
                    self.next_address();
                    return self.sram[addr as usize];
                }
            }
            // read JEDEC ID
            0x9F => return 0xFF,
            _ => return self.unknown_command(),
        }
        0
    }

    fn eeprom(&mut self, val: u8) -> u8 {
        let address_size = if self.sram.len() > 0x1_0000 { 3 } else { 2 };
        match self.sram_cmd {
            // write status register
            0x01 => self.write_status(val),
            // read status register
            0x05 => return self.sram_status,
            // write
            0x02 => {
                if self.sram_pos <= address_size {
                    self.shift_address(val);
                    self.start_write_at(self.sram_addr);
                } else {
                    // TODO: implement WP bits
                    // TODO: restrict writing to page based on EEPROM size
                    // except for FRAM????
                    self.write_next(val);
                }
            }
            // read
            0x03 => {
                if self.sram_pos <= address_size {
                    self.shift_address(val);
                } else {
                    // TODO: size limit!!
                    return self.read_next();
                }
            }
            // read JEDEC ID
            // TODO: GBAtek implies it's not always all FF (FRAM)
            0x9F => return 0xFF,
            _ => return self.unknown_command(),
        }
        0
    }

    fn flash(&mut self, val: u8) -> u8 {
        // FLASH TODO: write support is done wrong!

        match self.sram_cmd {
            // read status register
            0x05 => return self.sram_status,
            // page program, page write
            0x02 | 0x0A => {
                if self.sram_pos <= 3 {
                    self.shift_address(val);
                    self.start_write_at(self.sram_addr);
                } else {
                    // CHECKME: should programming be &=~val ??
                    self.write_next(if self.sram_cmd == 0x02 { 0 } else { val });
                }
            }
            // read, fast read; the latter has a dummy byte
            0x03 | 0x0B => {
                if self.sram_pos <= 3 {
                    self.shift_address(val);
                } else if self.sram_cmd == 0x03 || self.sram_pos > 4 {
                    return self.read_next();
                }
            }
            // read JEDEC IC
            // GBAtek says it should be 0xFF. verify?
            0x9F => return 0xFF,
            // sector erase, page erase
            0xD8 | 0xDB => {
                if self.sram_pos <= 3 {
                    self.shift_address(val);
                    self.start_write_at(self.sram_addr);
                }
                if self.sram_pos == 3 && self.write_enabled() {
                    let size = if self.sram_cmd == 0xD8 { 0x1_0000 } else { 0x100 };
                    for _ in 0..size {
                        self.write_next(0);
                    }
                }
            }
            _ => return self.unknown_command(),
        }
        0
    }
}

impl Cart for CartRetail {
    fn cart_type(&self) -> CartType {
        CartType::Retail
    }

    fn common(&self) -> &CartCommon {
        &self.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.common
    }

    fn reset(&mut self) {
        self.common.reset();

        self.sram_pos = 0;
        self.sram_cmd = 0;
        self.sram_addr = 0;
        self.sram_status = 0;

        self.sram_save_addr = 0;
        self.sram_save_len = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate, host: &mut CartHost) {
        self.common.do_savestate(file);

        // we reload the SRAM contents.
        // it should be the same file, but the contents may change

        let mut len = self.sram_len();
        file.var(&mut len);
        if len != self.sram_len() {
            // melonDS loads it anyway, but the same ROM never has another length
            error!("savestate: SRAM LENGTH DIFFERENT. {} -> {len}", self.sram_len());
            file.error = true;
            return;
        }
        file.var_array(&mut self.sram);

        // SPI status shito

        file.var(&mut self.sram_pos);
        file.var(&mut self.sram_cmd);
        file.var(&mut self.sram_addr);
        file.var(&mut self.sram_status);

        file.var(&mut self.sram_save_addr);
        file.var(&mut self.sram_save_len);

        if !file.saving() && !file.error && !self.sram.is_empty() {
            host.write_nds_save(&self.sram, 0, self.sram.len());
        }
    }

    fn spi_select(&mut self) {
        self.sram_pos = 0;
    }

    fn spi_release(&mut self, host: &mut CartHost) {
        if self.write_enabled() && self.sram_save_len > 0 {
            let offset = self.sram_save_addr & self.mask();
            let len = self.sram_save_len & self.mask();
            host.write_nds_save(&self.sram, offset as usize, len as usize);

            self.sram_status &= !STATUS_WRITE_ENABLE;
            self.sram_save_addr = 0;
            self.sram_save_len = 0;
        }
    }

    // SRAM TODO: emulate write delays???
    fn spi_transmit_receive(&mut self, val: u8) -> u8 {
        if self.sram_type == SramType::None {
            return 0;
        }

        let mut ret = 0xFF;
        if self.sram_pos == 0 {
            // handle generic commands with no parameters
            match val {
                // write disable
                0x04 => {
                    self.sram_status &= !STATUS_WRITE_ENABLE;
                    return 0;
                }
                // write enable
                0x06 => {
                    self.sram_status |= STATUS_WRITE_ENABLE;
                    return 0;
                }
                _ => {
                    self.sram_cmd = val;
                    self.sram_addr = 0;
                }
            }
        } else {
            ret = match self.sram_type {
                SramType::EepromTiny => self.eeprom_tiny(val),
                SramType::Eeprom => self.eeprom(val),
                SramType::Flash => self.flash(val),
                SramType::None | SramType::Nand => 0xFF,
            };
        }

        self.sram_pos = self.sram_pos.wrapping_add(1);
        ret
    }

    fn save_memory(&self) -> Option<&[u8]> {
        (!self.sram.is_empty()).then_some(&*self.sram)
    }

    fn set_save_memory(&mut self, save: &[u8], host: &mut CartHost) {
        if self.sram.is_empty() {
            return;
        }
        let len = save.len().min(self.sram.len());
        self.sram[..len].copy_from_slice(&save[..len]);
        host.write_nds_save(&save[..len], 0, len);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::{nds::Nds, nds_header::NdsHeader, platform::Platform, rom_list::RomListEntry};

    pub fn common(save_mem_type: u32) -> CartCommon {
        let rom = super::super::tests::test_rom(b"ABCD");
        let params = RomListEntry { game_code: 0, rom_size: 0, save_mem_type };
        CartCommon::new(rom.clone().into(), NdsHeader::new(&rom), 0x1234, false, params)
    }

    type Saves = Rc<RefCell<Vec<(usize, usize)>>>;

    struct SaveLog(Saves);

    impl Platform for SaveLog {
        fn write_nds_save(&mut self, _save: &[u8], offset: usize, len: usize) {
            self.0.borrow_mut().push((offset, len));
        }
    }

    /// A console that logs the changes of the save memory.
    pub fn logging_host() -> (Box<Nds>, CartHost, Saves) {
        let saves = Saves::default();
        let mut nds = Nds::new(0, Box::new(SaveLog(saves.clone())));
        let host = CartHost::new(nds.test_ptr());
        (nds, host, saves)
    }

    fn transfer(cart: &mut CartRetail, host: &mut CartHost, bytes: &[u8]) -> Vec<u8> {
        cart.spi_select();
        let out = bytes.iter().map(|byte| cart.spi_transmit_receive(*byte)).collect();
        cart.spi_release(host);
        out
    }

    #[test]
    fn each_memory_type_stores_bytes() {
        let cases: [(u32, &[u8], &[u8], usize); 4] = [
            (1, &[0x0A, 0x10], &[0x0B, 0x10], 0x110),
            (3, &[0x02, 0x12, 0x34], &[0x03, 0x12, 0x34], 0x1234),
            (4, &[0x02, 0x01, 0x23, 0x45], &[0x03, 0x01, 0x23, 0x45], 0x1_2345),
            (5, &[0x0A, 0x01, 0x23, 0x45], &[0x0B, 0x01, 0x23, 0x45, 0], 0x1_2345),
        ];
        for (save_type, write, read, offset) in cases {
            let (_nds, mut host, saves) = logging_host();
            let mut cart = CartRetail::new(common(save_type), None);
            let write = [write, &[0xAA, 0xBB]].concat();

            transfer(&mut cart, &mut host, &write);
            assert_eq!(cart.sram[offset], 0xFF, "not enabled");
            assert!(saves.borrow().is_empty());

            transfer(&mut cart, &mut host, &[0x06]);
            transfer(&mut cart, &mut host, &write);
            assert_eq!(cart.sram[offset..][..3], [0xAA, 0xBB, 0xFF], "type {save_type}");
            assert_eq!(*saves.borrow(), [(offset, 2)]);

            let out = transfer(&mut cart, &mut host, &[read, &[0, 0]].concat());
            assert_eq!(out[read.len()..], [0xAA, 0xBB]);
        }
    }

    #[test]
    fn flash_erases() {
        let (_nds, mut host, saves) = logging_host();
        let mut cart = CartRetail::new(common(5), Some(vec![0x55; 0x2_0000]));
        assert_eq!(cart.sram[0x2_0000], 0xFF);
        transfer(&mut cart, &mut host, &[0x06]);
        transfer(&mut cart, &mut host, &[0xDB, 0, 1, 0]);
        assert!(cart.sram[0x100..0x200].iter().all(|byte| *byte == 0));
        assert_eq!((cart.sram[0xFF], cart.sram[0x200]), (0x55, 0x55));
        assert_eq!(*saves.borrow(), [(0x100, 0x100)]);
    }

    #[test]
    fn status_register() {
        let (_nds, mut host, _) = logging_host();
        let mut cart = CartRetail::new(common(2), None);
        transfer(&mut cart, &mut host, &[0x06]);
        assert_eq!(transfer(&mut cart, &mut host, &[0x05, 0]), [0xFF, 0x02]);
        transfer(&mut cart, &mut host, &[0x01, 0xFF]);
        assert_eq!(transfer(&mut cart, &mut host, &[0x05, 0]), [0xFF, 0x0C]);
    }
}
