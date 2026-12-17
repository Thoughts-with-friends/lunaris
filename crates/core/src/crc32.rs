//! `CRC32.cpp`

const POLYNOMIAL: u32 = 0xEDB8_8320; // 0x04C11DB7 reflected

static TABLE: [u32; 256] = table();

const fn table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0_usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0_u32;
        while bit < 8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { POLYNOMIAL } else { 0 };
            bit = bit.wrapping_add(1);
        }
        table[i] = crc;
        i = i.wrapping_add(1);
    }
    table
}

fn step(crc: u32, byte: u8) -> u32 {
    (crc >> 8) ^ TABLE[((crc & 0xFF) ^ u32::from(byte)) as usize]
}

/// CRC-32 of `data`, continuing from `start` (0 for a new checksum).
#[must_use]
pub fn crc32(data: &[u8], start: u32) -> u32 {
    !data.iter().fold(!start, |crc, &b| step(crc, b))
}

/// CRC-32 of `len` zero bytes; melonDS's `CRC32(nullptr, len, start)`.
#[must_use]
pub fn crc32_zeros(len: usize, start: u32) -> u32 {
    !(0..len).fold(!start, |crc, _| step(crc, 0))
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
        assert_eq!(crc32_zeros(100, 7), crc32(&[0; 100], 7));
    }
}
