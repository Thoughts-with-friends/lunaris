//! The Slot-2 (GBA slot) bus as a device on it sees it, and the cartridge that
//! puts a device there.
//!
//! ```text
//!  melon_core: CPU access 0800_0000h..0A01_0000h (EXMEMCNT bit 7 owns it)
//!    │  16 bits at a time below 0A00_0000h, 8 bits above
//!    v
//!  SlotCart<D>: GbaCart ──> Arc<Mutex<D>>, D: Slot2Device   e.g. FpgaSlot
//!    run(): tick(cycles) every scanline                       ^
//!           `true` raises IF bit 13 on the ARM9               └── a debugger
//! ```
//!
//! GBATEK "DS Memory Maps" / "GBA Cart Expansion" (`08000000h..09FFFFFFh`
//! ROM, `0A000000h..0A00FFFFh` SRAM) and "DS Interrupts" (bit 13: GBA-slot).
//! The device is not part of a savestate.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use melon_core::{
    gba_cart::{GbaCart, GbaCartType},
    platform::Platform,
};

/// First address decoded to the Slot-2 device.
pub const SLOT2_START: u32 = 0x0800_0000;
/// One past the last decoded address (end of the 64 KiB GBA SRAM window).
pub const SLOT2_END: u32 = 0x0A01_0000;

/// Access width of one bus transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
}

impl Width {
    /// Byte enables (`bus_be`) of an access at `addr`, as the HDL side sees
    /// them on its 32-bit data bus.
    pub const fn byte_enable(self, addr: u32) -> u8 {
        match self {
            Self::Byte => 1 << (addr & 3),
            Self::Half => 0b11 << (addr & 2),
            Self::Word => 0b1111,
        }
    }
}

/// Hardware attached to the Slot-2 bus.
///
/// `addr` is the full CPU address; `value` is right-aligned (a halfword
/// read returns its 16 bits in the low half).
pub trait Slot2Device: Send {
    fn read(&mut self, addr: u32, width: Width) -> u32;
    fn write(&mut self, addr: u32, value: u32, width: Width);
    /// Advances the device by `cycles` ARM7-clock (33.51 MHz) cycles.
    /// Returns whether its interrupt line rose.
    fn tick(&mut self, cycles: u32) -> bool;
}

/// A device shared between its cartridge and a front end.
pub struct Shared<D>(Arc<Mutex<D>>);

impl<D> Clone for Shared<D> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<D: Slot2Device + 'static> Shared<D> {
    pub fn new(device: D) -> Self {
        Self(Arc::new(Mutex::new(device)))
    }

    pub fn lock(&self) -> MutexGuard<'_, D> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cartridge to put into [`melon_core::nds::Nds::set_gba_cart`].
    pub fn cart(&self) -> Box<dyn GbaCart> {
        Box::new(SlotCart(self.clone()))
    }
}

struct SlotCart<D>(Shared<D>);

impl<D: Slot2Device + 'static> GbaCart for SlotCart<D> {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::Custom
    }

    fn rom_read(&self, addr: u32) -> u16 {
        self.0.lock().read(addr, Width::Half) as u16
    }

    fn rom_write(&mut self, _platform: &mut dyn Platform, addr: u32, val: u16) {
        self.0.lock().write(addr, val.into(), Width::Half);
    }

    fn sram_read(&mut self, _platform: &mut dyn Platform, addr: u32) -> u8 {
        self.0.lock().read(addr, Width::Byte) as u8
    }

    fn sram_write(&mut self, _platform: &mut dyn Platform, addr: u32, val: u8) {
        self.0.lock().write(addr, val.into(), Width::Byte);
    }

    fn run(&mut self, cycles: u32) -> bool {
        self.0.lock().tick(cycles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_enables_follow_the_address() {
        assert_eq!(Width::Byte.byte_enable(0x0800_0003), 0b1000);
        assert_eq!(Width::Half.byte_enable(0x0800_0002), 0b1100);
        assert_eq!(Width::Word.byte_enable(0x0800_0002), 0b1111);
    }
}
