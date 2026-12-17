//! `CartRetailIR.cpp`: NDS cartridge with IR transceiver (Pokémon games).
//!
//! The IR transceiver is connected to the SPI interface, with a passthrough
//! command for SRAM access.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType},
    retail::CartRetail,
};
use crate::savestate::Savestate;

pub struct CartRetailIr {
    retail: CartRetail,
    ir_cmd: u8,
    ir_pos: u32,
}

impl CartRetailIr {
    #[must_use]
    pub fn new(common: CartCommon, save: Option<Vec<u8>>) -> Self {
        Self { retail: CartRetail::new(common, save), ir_cmd: 0, ir_pos: 0 }
    }
}

impl Cart for CartRetailIr {
    fn cart_type(&self) -> CartType {
        CartType::RetailIr
    }

    fn common(&self) -> &CartCommon {
        &self.retail.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.retail.common
    }

    fn reset(&mut self) {
        self.retail.reset();
        self.ir_cmd = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate, host: &mut CartHost) {
        self.retail.do_savestate(file, host);
        file.var(&mut self.ir_cmd);
    }

    fn spi_select(&mut self) {
        self.retail.spi_select();
        self.ir_pos = 0;
    }

    fn spi_release(&mut self, host: &mut CartHost) {
        self.retail.spi_release(host);
    }

    fn spi_transmit_receive(&mut self, val: u8) -> u8 {
        let first = self.ir_pos == 0;
        self.ir_pos = self.ir_pos.wrapping_add(1);
        if first {
            self.ir_cmd = val;
            return 0;
        }

        // TODO: emulate actual IR comm

        match self.ir_cmd {
            0x00 => self.retail.spi_transmit_receive(val), // pass-through
            0x08 => 0xAA,                                  // ID
            _ => 0,                                        // melonDS returns an uninitialised value
        }
    }

    fn save_memory(&self) -> Option<&[u8]> {
        self.retail.save_memory()
    }

    fn set_save_memory(&mut self, save: &[u8], host: &mut CartHost) {
        self.retail.set_save_memory(save, host);
    }
}

#[cfg(test)]
mod tests {
    use super::{super::retail::tests::common, *};

    #[test]
    fn transceiver_is_before_the_save_memory() {
        let mut cart = CartRetailIr::new(common(5), Some(vec![0x12, 0x34]));
        let mut transfer = |bytes: &[u8]| {
            cart.spi_select();
            bytes.iter().map(|byte| cart.spi_transmit_receive(*byte)).collect::<Vec<_>>()
        };
        assert_eq!(transfer(&[0x08, 0]), [0, 0xAA]);
        assert_eq!(transfer(&[0, 0x03, 0, 0, 0, 0, 0]), [0, 0xFF, 0, 0, 0, 0x12, 0x34]);
    }
}
