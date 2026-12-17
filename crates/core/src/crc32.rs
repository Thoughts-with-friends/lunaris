//! `CRC32.cpp`: the usual CRC-32, so the work is left to `crc32fast`.

use crc32fast::Hasher;

/// CRC-32 of `data`, continuing from `start` (0 for a new checksum).
#[must_use]
pub fn crc32(data: &[u8], start: u32) -> u32 {
    let mut hasher = Hasher::new_with_initial(start);
    hasher.update(data);
    hasher.finalize()
}

/// CRC-32 of `len` zero bytes; melonDS's `CRC32(nullptr, len, start)`.
#[must_use]
pub fn crc32_zeros(len: usize, start: u32) -> u32 {
    const ZEROS: [u8; 4096] = [0; 4096];
    let mut hasher = Hasher::new_with_initial(start);
    let mut left = len;
    while left != 0 {
        let part = left.min(ZEROS.len());
        hasher.update(&ZEROS[..part]);
        left = left.wrapping_sub(part);
    }
    hasher.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_value() {
        assert_eq!(crc32(b"123456789", 0), 0xCBF4_3926);
    }

    #[test]
    fn continues_from_a_previous_checksum() {
        assert_eq!(crc32(b"6789", crc32(b"12345", 0)), 0xCBF4_3926);
    }

    #[test]
    fn zeros_match_a_zero_block() {
        assert_eq!(crc32_zeros(10_000, 7), crc32(&[0; 10_000], 7));
    }
}
