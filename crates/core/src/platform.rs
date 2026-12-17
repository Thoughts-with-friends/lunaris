//! `Platform.h`: what the core asks of the frontend. Logging goes through
//! `logging.rs` instead.

use crate::spi_firmware::Firmware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Unspecified, not necessarily an error.
    Unknown,
    /// An external call to `Nds::stop`.
    External,
    /// It tried to enter GBA mode, which melonDS does not support.
    GbaModeNotSupported,
    /// An error in the emulated console.
    BadExceptionRegion,
    /// The console shut itself down normally.
    PowerOff,
}

/// The frontend's callbacks; every method defaults to doing nothing.
#[allow(unused_variables)]
pub trait Platform {
    /// No more frames should be requested.
    fn signal_stop(&mut self, reason: StopReason) {}

    /// The console changed its clock.
    fn write_date_time(&mut self, date_time: DateTime) {}

    /// The console changed its firmware, at `offset` or after it.
    fn write_firmware(&mut self, firmware: &Firmware, offset: usize) {}

    /// The cartridge changed `len` bytes of its save memory from `offset` on.
    fn write_nds_save(&mut self, save: &[u8], offset: usize, len: usize) {}

    fn mic_start(&mut self) {}
    fn mic_stop(&mut self) {}

    /// Fills `data` from its start, returning the number of samples there were.
    fn mic_read_input(&mut self, data: &mut [i16]) -> usize {
        0
    }
}

/// A platform that ignores everything.
pub struct NullPlatform;

impl Platform for NullPlatform {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}
