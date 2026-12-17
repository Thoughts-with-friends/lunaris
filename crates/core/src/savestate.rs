//! `Savestate.cpp`
//!
//! ```text
//! header:          "MELN", major u16, minor u16, length u32, reserved u32
//! section header:  magic [4], length u32 (header included), reserved u64
//! ```
//!
//! A different major version is incompatible; a different minor one may need
//! adjustments.

use std::slice;

use crate::logging::{error, warn};

pub const SAVESTATE_MAJOR: u16 = 14;
pub const SAVESTATE_MINOR: u16 = 0;

const MAGIC: [u8; 4] = *b"MELN";
const HEADER_SIZE: usize = 0x10;

/// Plain data a savestate copies byte for byte.
///
/// # Safety
/// No padding, and every bit pattern is a value.
pub unsafe trait Pod: Copy {}

macro_rules! pod {
    ($($t:ty),*) => { $(unsafe impl Pod for $t {})* };
}
pod!(u8, i8, u16, i16, u32, i32, u64, i64);
unsafe impl<T: Pod, const N: usize> Pod for [T; N] {}

/// One stream for both directions: every `var*` call writes the variable when
/// saving and overwrites it when loading, so a component describes its state
/// once.
pub struct Savestate {
    pub error: bool,
    saving: bool,
    cur_section: Option<usize>,
    buffer: Vec<u8>,
    offset: usize,
}

impl Savestate {
    /// A state to save into.
    #[must_use]
    pub fn new_saving() -> Self {
        let mut file =
            Self { error: false, saving: true, cur_section: None, buffer: Vec::new(), offset: 0 };
        file.var(&mut { MAGIC });
        file.var(&mut { SAVESTATE_MAJOR });
        file.var(&mut { SAVESTATE_MINOR });
        file.var(&mut [0_u32; 2]); // the length, filled in at the end; reserved
        file
    }

    /// A state to load from; [`Self::error`] is set if it is not a valid one.
    #[must_use]
    pub fn new_loading(buffer: Vec<u8>) -> Self {
        let mut file = Self { error: false, saving: false, cur_section: None, buffer, offset: 0 };
        let (mut magic, mut major, mut minor, mut rest) = ([0_u8; 4], 0_u16, 0_u16, [0_u32; 2]);
        file.var(&mut magic);
        file.var(&mut major);
        file.var(&mut minor);
        file.var(&mut rest);

        if magic != MAGIC {
            error!("savestate: expected magic number {MAGIC:02X?}, got {magic:02X?}");
            file.error = true;
        } else if major != SAVESTATE_MAJOR {
            error!("savestate: bad version major {major}, expecting {SAVESTATE_MAJOR}");
            file.error = true;
        } else if minor > SAVESTATE_MINOR {
            error!("savestate: state from the future, {minor} > {SAVESTATE_MINOR}");
            file.error = true;
        } else if rest[0] as usize != file.buffer.len() {
            error!("savestate: expected a length of {}, got {}", file.buffer.len(), rest[0]);
            file.error = true;
        }
        file
    }

    #[must_use]
    pub const fn saving(&self) -> bool {
        self.saving
    }

    /// Starts a section, or seeks to it when loading.
    pub fn section(&mut self, magic: &[u8; 4]) {
        if self.error {
            return;
        }
        if self.saving {
            self.close_current_section();
            self.cur_section = Some(self.offset);
            self.var(&mut { *magic });
            self.var(&mut [0_u32; 3]); // the length, filled in on close; reserved
        } else if let Some(offset) = self.find_section(magic) {
            self.offset = offset;
        } else {
            error!("savestate: section {} not found. blarg", String::from_utf8_lossy(magic));
            self.error = true;
        }
    }

    pub fn var<T: Pod>(&mut self, var: &mut T) {
        self.var_array(slice::from_mut(var));
    }

    pub fn var_bool(&mut self, var: &mut bool) {
        let mut val = u8::from(*var);
        self.var(&mut val);
        *var = val != 0;
    }

    /// A bool stored as 32 bits, for compatibility.
    pub fn bool32(&mut self, var: &mut bool) {
        let mut val = u32::from(*var);
        self.var(&mut val);
        *var = val != 0;
    }

    pub fn var_array<T: Pod>(&mut self, data: &mut [T]) {
        if self.error {
            return;
        }
        let len = size_of_val(data);
        // SAFETY: `Pod` has no padding and accepts any bytes.
        let bytes = unsafe { slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), len) };
        let end = self.offset.saturating_add(len);
        if self.saving {
            self.buffer.extend_from_slice(bytes);
        } else if let Some(src) = self.buffer.get(self.offset..end) {
            bytes.copy_from_slice(src);
        } else {
            warn!("savestate: {len}-byte read would exceed the {}-byte state", self.buffer.len());
            self.error = true;
            return;
        }
        self.offset = end;
    }

    /// Closes the last section and returns the finished state.
    #[must_use]
    pub fn finish(mut self) -> Option<Vec<u8>> {
        if self.error || !self.saving {
            return None;
        }
        self.close_current_section();
        let len = self.buffer.len() as u32;
        self.buffer[8..12].copy_from_slice(&len.to_le_bytes());
        Some(self.buffer)
    }

    #[must_use]
    pub fn is_at_least_version(&self, major: u16, minor: u16) -> bool {
        let word = |at: usize| {
            self.buffer[at..].first_chunk::<2>().map_or(0, |bytes| u16::from_le_bytes(*bytes))
        };
        (word(4), word(6)) >= (major, minor)
    }

    fn close_current_section(&mut self) {
        if let Some(start) = self.cur_section.take() {
            let len = self.offset.wrapping_sub(start) as u32;
            let at = start.wrapping_add(4);
            self.buffer[at..][..4].copy_from_slice(&len.to_le_bytes());
        }
    }

    /// Offset of the section's contents. The search always starts from the
    /// top, so sections may be read in any order.
    fn find_section(&self, magic: &[u8; 4]) -> Option<usize> {
        let mut offset = HEADER_SIZE;
        loop {
            let header = self.buffer.get(offset..)?.first_chunk::<8>()?;
            if header.starts_with(magic) {
                return offset.checked_add(16);
            }
            let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            if len == 0 {
                return None; // corrupt; melonDS would look here forever
            }
            offset = offset.checked_add(len as usize)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut file = Savestate::new_saving();
        file.section(b"AAAA");
        file.var(&mut 0x1234_5678_u32);
        file.section(b"BBBB");
        file.var_bool(&mut true);
        file.bool32(&mut true);
        file.var_array(&mut [1_u16, 2, 3]);
        file.finish().expect("no error")
    }

    #[test]
    fn layout() {
        let state = sample();
        assert_eq!(state[..4], MAGIC);
        assert_eq!(state[4..8], [14, 0, 0, 0]);
        assert_eq!(state[8..12], (state.len() as u32).to_le_bytes());
        assert_eq!(state[0x10..0x18], *b"AAAA\x14\0\0\0");
    }

    #[test]
    fn sections_load_in_any_order() {
        let mut file = Savestate::new_loading(sample());
        let (mut a, mut b, mut c, mut d) = (0_u32, false, false, [0_u16; 3]);
        file.section(b"BBBB");
        file.var_bool(&mut b);
        file.bool32(&mut c);
        file.var_array(&mut d);
        file.section(b"AAAA");
        file.var(&mut a);
        assert!(!file.error);
        assert_eq!((a, b, c, d), (0x1234_5678, true, true, [1, 2, 3]));
        assert!(file.is_at_least_version(14, 0) && !file.is_at_least_version(14, 1));
    }

    #[test]
    fn rejects_bad_states() {
        let mut wrong_magic = sample();
        wrong_magic[0] = b'X';
        assert!(Savestate::new_loading(wrong_magic).error);
        let mut truncated = sample();
        truncated.pop();
        assert!(Savestate::new_loading(truncated).error);
        assert!(Savestate::new_loading(vec![]).error);

        let mut file = Savestate::new_loading(sample());
        file.section(b"CCCC");
        assert!(file.error);
    }
}
