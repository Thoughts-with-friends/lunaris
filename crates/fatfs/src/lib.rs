//! Port of `FatFs` R0.14b by `ChaN`, as melonDS configures it: FAT12, FAT16 and
//! FAT32 volumes with sectors of 512 bytes, and long file names in UTF-8 with
//! short ones in code page 932.
//!
//! Each volume is an object of its own here, so paths have no drive number:
//! [`FatFs::mount`] a [`Disk`], then open [`File`]s and [`Dir`]s of it. A file
//! only belongs to the volume it was opened on, and has to be
//! [closed](FatFs::close) for its last changes to reach the disk.

mod cp932;
mod dir;
mod entry;
mod file;
mod format;
mod name;
#[cfg(test)]
mod reference_tests;
mod unicode;
mod volume;

use std::fmt;

pub use dir::{Dir, FileInfo};
pub use file::{
    FA_CREATE_ALWAYS, FA_CREATE_NEW, FA_OPEN_ALWAYS, FA_OPEN_APPEND, FA_READ, FA_WRITE, File,
};
pub use format::{FM_ANY, FM_FAT, FM_FAT32, FM_SFD, FormatOptions, format};
pub use volume::FatFs;

/// Read only.
pub const AM_RDO: u8 = 0x01;
/// Hidden.
pub const AM_HID: u8 = 0x02;
/// System.
pub const AM_SYS: u8 = 0x04;
/// Volume label.
const AM_VOL: u8 = 0x08;
/// Directory.
pub const AM_DIR: u8 = 0x10;
/// Archive.
pub const AM_ARC: u8 = 0x20;
/// Long file name entry.
const AM_LFN: u8 = 0x0F;
/// Defined bits.
const AM_MASK: u8 = 0x3F;

pub const SECTOR_SIZE: usize = 512;
/// log2 of [`SECTOR_SIZE`]
const SECTOR_SHIFT: u32 = 9;

/// What a volume is on (`diskio.h`).
pub trait Disk {
    /// Fills `data` from `sector` on, returning whether that worked.
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool;
    /// Writes whole sectors, returning whether that worked.
    fn write(&mut self, sector: u32, data: &[u8]) -> bool;
    fn sector_count(&self) -> u32;
    fn is_write_protected(&self) -> bool {
        false
    }
    /// Now, as [`fat_time`] gives it.
    fn time(&self) -> u32;
}

impl<D: Disk + ?Sized> Disk for &mut D {
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool {
        (**self).read(sector, data)
    }

    fn write(&mut self, sector: u32, data: &[u8]) -> bool {
        (**self).write(sector, data)
    }

    fn sector_count(&self) -> u32 {
        (**self).sector_count()
    }

    fn is_write_protected(&self) -> bool {
        (**self).is_write_protected()
    }

    fn time(&self) -> u32 {
        (**self).time()
    }
}

/// Packs a date, with its month and day from 1 on, and a time like FAT does.
#[must_use]
pub const fn fat_time(year: u32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> u32 {
    (year.wrapping_sub(1980) << 25)
        | (month << 21)
        | (day << 16)
        | (hour << 11)
        | (minute << 5)
        | (second >> 1)
}

/// `FRESULT`, except for what cannot happen here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The disk failed to read or write.
    Disk,
    /// The filesystem contradicts itself.
    Internal,
    NoFile,
    NoPath,
    InvalidName,
    /// Prohibited access, or the directory is full.
    Denied,
    Exists,
    WriteProtected,
    /// There is no valid FAT volume.
    NoFilesystem,
    /// No volume like that fits on the disk.
    FormatAborted,
    InvalidParameter,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disk => "disk error",
            Self::Internal => "damaged filesystem",
            Self::NoFile => "no such file",
            Self::NoPath => "no such path",
            Self::InvalidName => "invalid name",
            Self::Denied => "access denied or directory full",
            Self::Exists => "already exists",
            Self::WriteProtected => "write protected",
            Self::NoFilesystem => "no FAT volume",
            Self::FormatAborted => "cannot create such a volume",
            Self::InvalidParameter => "invalid parameter",
        })
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// The result of a disk access.
const fn disk_result(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::Disk) }
}

fn ld_word(data: &[u8], at: usize) -> u16 {
    data[at..].first_chunk().map_or(0, |bytes| u16::from_le_bytes(*bytes))
}

fn ld_dword(data: &[u8], at: usize) -> u32 {
    data[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
}

fn st_word(data: &mut [u8], at: usize, val: u16) {
    data[at..][..2].copy_from_slice(&val.to_le_bytes());
}

fn st_dword(data: &mut [u8], at: usize, val: u32) {
    data[at..][..4].copy_from_slice(&val.to_le_bytes());
}
