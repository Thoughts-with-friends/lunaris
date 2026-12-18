//! `CartRetailNAND.cpp`: retail NDS cartridge with NAND backup
//! (`WarioWare` D.I.Y., Jam with the Band, …).
//!
//! ROM and save memory are part of the same chip, and both use the ROM comm
//! interface. SPI is not used.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType, EncMode, command_address, read_in_page},
    retail::CartRetail,
};
use crate::{logging::warn, nds_header::read_u32_padded, savestate::Savestate};

const WINDOW_SIZE: u32 = 0x2_0000;
const PAGE_SIZE: usize = 0x800;

const STATUS_WRITE_ENABLE: u8 = 1 << 4;
const STATUS_READY: u8 = 1 << 5;

/// TODO: check what the data is all about!
/// this was pulled from a Jam with the Band cart. may be different on other carts.
/// `WarioWare` DIY may have different data or not have this at all.
/// the ID data is also found in the response to command 94, and `JwtB` checks it.
/// `WarioWare` doesn't seem to care.
/// there is also more data here, but `JwtB` doesn't seem to care.
const ID_DATA: [u8; 0x10] = [
    0xEC, 0x00, 0x9E, 0xA1, 0x51, 0x65, 0x34, 0x35, 0x30, 0x35, 0x30, 0x31, 0x19, 0x19, 0x02, 0x0A,
];

/// The response to command 94.
///
/// TODO: check what the data really is. probably the NAND chip's ID.
/// also, might be different between different games or even between different carts.
/// this was taken from a Jam with the Band cart.
const CHIP_ID_DATA: [u8; 0x30] = {
    let mut data = [0; 0x30];
    data.split_at_mut(5).0.copy_from_slice(&[0xEC, 0xF1, 0, 0x95, 0x40]);
    data.split_at_mut(0x18).1.split_at_mut(0x10).0.copy_from_slice(&ID_DATA);
    data
};

pub struct CartRetailNand {
    retail: CartRetail,

    sram_base: u32,
    /// Where save memory is accessed, 0 for ROM mode.
    sram_window: u32,

    sram_write_buffer: [u8; PAGE_SIZE],
    sram_write_pos: u32,
    sram_write_len: u32,
}

impl CartRetailNand {
    #[must_use]
    pub fn new(common: CartCommon, save: Option<Vec<u8>>) -> Self {
        let mut cart = Self {
            retail: CartRetail::new(common, save),
            sram_base: 0,
            sram_window: 0,
            sram_write_buffer: [0; PAGE_SIZE],
            sram_write_pos: 0,
            sram_write_len: 0,
        };
        cart.build_sram_id();
        cart
    }

    /// the last 128K of the SRAM are read-only.
    /// most of it is FF, except for the NAND ID at the beginning
    /// of the last 0x800 bytes.
    fn build_sram_id(&mut self) {
        if let Some((_, protected)) = self.retail.sram.split_last_chunk_mut::<0x2_0000>() {
            protected.fill(0xFF);
            protected[0x1_F800..][..ID_DATA.len()].copy_from_slice(&ID_DATA);
        }
    }

    const fn is_sram(&self, addr: u32) -> bool {
        addr >= self.sram_base && addr < self.sram_base.wrapping_add(self.retail.sram_len())
    }

    const fn window_contains(&self, addr: u32) -> bool {
        self.is_sram(self.sram_window)
            && addr >= self.sram_window
            && addr < self.sram_window.wrapping_add(WINDOW_SIZE)
    }

    fn sram_read32(&mut self) -> u32 {
        let mask = self.retail.sram_len().wrapping_sub(1);
        let mut addr = self.retail.sram_addr.wrapping_sub(self.sram_base) & mask;
        let ret = read_in_page(&self.retail.sram, &mut addr);
        self.retail.sram_addr = self.sram_base.wrapping_add(addr);
        ret
    }

    fn commit_write(&mut self, host: &mut CartHost) {
        let sram = &mut self.retail.sram;
        let offset = self.retail.sram_addr.wrapping_sub(self.sram_base) as usize;
        // the last window is read-only
        let writable = sram.len().saturating_sub(WINDOW_SIZE as usize);
        if offset < writable {
            sram[offset..][..PAGE_SIZE].copy_from_slice(&self.sram_write_buffer);
            host.write_nds_save(sram, offset, PAGE_SIZE);
        }
    }
}

impl Cart for CartRetailNand {
    fn cart_type(&self) -> CartType {
        CartType::RetailNand
    }

    fn common(&self) -> &CartCommon {
        &self.retail.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.retail.common
    }

    fn reset(&mut self) {
        self.retail.reset();

        self.retail.sram_addr = 0;
        self.retail.sram_status = STATUS_READY;
        self.sram_window = 0;

        self.sram_base = u32::from(self.retail.common.header.nand_rw_start()) << 17;

        self.sram_write_buffer.fill(0);
    }

    fn do_savestate(&mut self, file: &mut Savestate, host: &mut CartHost) {
        self.retail.do_savestate(file, host);

        file.var(&mut self.sram_base);
        file.var(&mut self.sram_window);

        file.var(&mut self.sram_write_buffer);
        file.var(&mut self.sram_write_pos);
        self.sram_write_pos &= 0x7FC;
        file.var(&mut self.sram_write_len);

        if !file.saving() {
            self.build_sram_id();
        }
    }

    fn rom_command_start(&mut self, host: &mut CartHost, cmd: [u8; 8]) {
        let common = &mut self.retail.common;
        if common.reset_state {
            return;
        }
        if common.cmd_enc_mode != EncMode::Key2 {
            common.rom_command_start(host, cmd);
            return;
        }

        common.rom_cmd = cmd;
        let addr = command_address(cmd);

        match cmd[0] {
            // write data
            0x81 => {
                if self.retail.sram_status & STATUS_WRITE_ENABLE == 0
                    || !self.is_sram(self.sram_window)
                {
                    self.retail.sram_addr = 0;
                } else if self.window_contains(addr) && self.retail.sram_addr == 0 {
                    // the command is issued 4 times, each with the same address
                    // seems they use the one from the first command (CHECKME)
                    self.retail.sram_addr = addr;
                }
            }

            // commit write
            0x82 => {
                if self.retail.sram_addr != 0 && self.sram_write_len != 0 {
                    self.commit_write(host);
                    self.retail.sram_addr = 0;
                    self.sram_write_pos = 0;
                    self.sram_write_len = 0;
                }
                self.retail.sram_status &= !STATUS_WRITE_ENABLE;
            }

            // discard write buffer
            0x84 => {
                self.retail.sram_addr = 0;
                self.sram_write_pos = 0;
            }

            // write enable
            0x85 => {
                if self.sram_window != 0 {
                    self.retail.sram_status |= STATUS_WRITE_ENABLE;
                    self.sram_write_pos = 0;
                }
            }

            // revert to ROM read mode
            0x8B => self.sram_window = 0,

            // return ID data
            0x94 => common.rom_addr = 0,

            // set window for accessing SRAM
            0xB2 => {
                // window is 0x20000 bytes, address is aligned to that boundary
                // NAND remains stuck 'busy' forever if this is less than the starting SRAM address
                // TODO.
                let window = addr & 0xFFFE_0000;
                if !self.is_sram(window) {
                    warn!("NAND: !! BAD ADDR {window:08X}, not from {:08X}", self.sram_base);
                }
                self.sram_window = window;
            }

            // SRAM mode; regular ROM mode is below
            0xB7 if self.sram_window != 0 => {
                self.retail.sram_addr = if self.window_contains(addr) { addr } else { 0 };
            }

            _ => common.rom_command_start(host, cmd),
        }
    }

    fn rom_command_receive(&mut self) -> u32 {
        let common = &self.retail.common;
        if common.reset_state {
            return 0;
        }
        if common.cmd_enc_mode != EncMode::Key2 {
            return self.retail.common.rom_command_receive();
        }

        match common.rom_cmd[0] {
            // return ID data
            0x94 => {
                let at = common.rom_addr;
                if at >= CHIP_ID_DATA.len() as u32 {
                    return 0;
                }
                self.retail.common.rom_addr = at.wrapping_add(4);
                read_u32_padded(&CHIP_ID_DATA, at as usize)
            }

            0xB7 if self.sram_window != 0 => {
                if self.retail.sram_addr == 0 {
                    0xFFFF_FFFF
                } else {
                    self.sram_read32()
                }
            }
            // regular ROM mode
            0xB7 if self.is_sram(self.retail.common.rom_addr) => 0xFFFF_FFFF,

            // read NAND status
            // status bits
            // bit5: ready
            // bit4: write enable
            0xD6 => u32::from_le_bytes([self.retail.sram_status; 4]),

            _ => self.retail.common.rom_command_receive(),
        }
    }

    fn rom_command_transmit(&mut self, val: u32) {
        let common = &self.retail.common;
        if common.reset_state || common.cmd_enc_mode != EncMode::Key2 {
            return;
        }

        // write SRAM data
        if common.rom_cmd[0] == 0x81 && self.retail.sram_addr != 0 {
            let at = self.sram_write_pos as usize;
            self.sram_write_buffer[at..][..4].copy_from_slice(&val.to_le_bytes());

            // TODO verify what happens when writing more than 0x800 bytes (or less)
            self.sram_write_pos = self.sram_write_pos.wrapping_add(4) & 0x7FF;
            if self.sram_write_len < 0x800 {
                self.sram_write_len = self.sram_write_len.wrapping_add(4);
            }
        }
    }

    // NAND cartridges have no SPI interface
    fn spi_select(&mut self) {}
    fn spi_release(&mut self, _host: &mut CartHost) {}

    fn save_memory(&self) -> Option<&[u8]> {
        self.retail.save_memory()
    }

    fn set_save_memory(&mut self, save: &[u8], host: &mut CartHost) {
        self.retail.set_save_memory(save, host);
        self.build_sram_id();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::retail::tests::{common, logging_host},
        *,
    };

    const fn command(cmd: u8, addr: u32) -> [u8; 8] {
        let [a, b, c, d] = addr.to_be_bytes();
        [cmd, a, b, c, d, 0, 0, 0]
    }

    #[test]
    fn writes_pages_and_reads_them() {
        let (_nds, mut host, saves) = logging_host();
        let mut cart = CartRetailNand::new(common(8), None);
        cart.sram_base = 0;
        cart.reset();
        cart.sram_base = 0x100_0000;
        cart.common_mut().set_reset_state(false);
        cart.common_mut().setup_direct_boot(0);
        let addr = 0x102_0800;

        cart.rom_command_start(&mut host, command(0xB2, addr));
        cart.rom_command_start(&mut host, command(0x85, 0));
        cart.rom_command_start(&mut host, command(0xD6, 0));
        assert_eq!(cart.rom_command_receive(), 0x3030_3030);
        for _ in 0..4 {
            cart.rom_command_start(&mut host, command(0x81, addr));
            (0..0x80).for_each(|i| cart.rom_command_transmit(i));
        }
        cart.rom_command_start(&mut host, command(0x82, 0));
        assert_eq!(*saves.borrow(), [(0x2_0800, 0x800)]);
        assert_eq!(cart.retail.sram[0x2_0800..][..8], [0, 0, 0, 0, 1, 0, 0, 0]);

        cart.rom_command_start(&mut host, command(0xB7, addr | 4));
        assert_eq!([cart.rom_command_receive(), cart.rom_command_receive()], [1, 2]);

        cart.rom_command_start(&mut host, command(0x94, 0));
        assert_eq!(cart.rom_command_receive(), 0x9500_F1EC);
        cart.rom_command_start(&mut host, command(0x8B, 0));
        cart.rom_command_start(&mut host, command(0xB7, 0x8000));
        let rom = read_u32_padded(&cart.common().rom, 0x8000);
        assert_eq!(cart.rom_command_receive(), rom);
    }
}
