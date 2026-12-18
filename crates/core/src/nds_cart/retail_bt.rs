//! `CartRetailBT.cpp`: NDS cartridge with Bluetooth transceiver (ie. Pokémon
//! Typing Adventure).
//!
//! The BT transceiver is connected to the SPI interface, and replaces regular
//! SRAM.

use super::{
    CartHost,
    common::{Cart, CartCommon, CartType},
    retail::CartRetail,
};
use crate::savestate::Savestate;

pub struct CartRetailBt {
    retail: CartRetail,
}

impl CartRetailBt {
    #[must_use]
    pub fn new(common: CartCommon, save: Option<Vec<u8>>) -> Self {
        Self { retail: CartRetail::new(common, save) }
    }
}

impl Cart for CartRetailBt {
    fn cart_type(&self) -> CartType {
        CartType::RetailBt
    }

    fn common(&self) -> &CartCommon {
        &self.retail.common
    }

    fn common_mut(&mut self) -> &mut CartCommon {
        &mut self.retail.common
    }

    fn reset(&mut self) {
        self.retail.reset();
    }

    fn do_savestate(&mut self, file: &mut Savestate, host: &mut CartHost) {
        self.retail.do_savestate(file, host);
    }

    fn spi_select(&mut self) {
        self.retail.spi_select();
    }

    fn spi_release(&mut self, host: &mut CartHost) {
        self.retail.spi_release(host);
    }

    fn spi_transmit_receive(&mut self, _val: u8) -> u8 {
        // TODO upstream: do something with it??
        0
    }

    fn save_memory(&self) -> Option<&[u8]> {
        self.retail.save_memory()
    }

    fn set_save_memory(&mut self, save: &[u8], host: &mut CartHost) {
        self.retail.set_save_memory(save, host);
    }
}
