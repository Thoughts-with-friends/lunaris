//! The IO registers, the `ARM9IORead8`... family of `NDS.cpp`.
//!
//! TODO(port): none of them yet; they arrive with the components behind them.

use crate::{logging::debug, mem::BusWord, nds::Nds};

impl Nds {
    pub(crate) fn arm9_io_read<T: BusWord>(&mut self, addr: u32) -> T {
        debug!("TODO(port): ARM9 IO read {addr:08X}");
        T::from_u32(0)
    }

    pub(crate) fn arm9_io_write<T: BusWord>(&mut self, addr: u32, val: T) {
        debug!("TODO(port): ARM9 IO write {addr:08X} {:X}", val.into());
    }

    pub(crate) fn arm7_io_read<T: BusWord>(&mut self, addr: u32) -> T {
        debug!("TODO(port): ARM7 IO read {addr:08X}");
        T::from_u32(0)
    }

    pub(crate) fn arm7_io_write<T: BusWord>(&mut self, addr: u32, val: T) {
        debug!("TODO(port): ARM7 IO write {addr:08X} {:X}", val.into());
    }
}
