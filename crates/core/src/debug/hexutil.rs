// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `debug/hexutil.h`: the GDB protocol's hex digits. Multi-byte values are
//! little-endian, byte by byte.

/// A digit's value. melonDS traps on anything else; here it is its fallback
/// value, 0xCC, as a client's garbage should not bring the emulator down.
#[must_use]
pub const fn hex2nyb(v: u8) -> u8 {
    match v {
        b'0'..=b'9' => v.wrapping_sub(b'0'),
        b'A'..=b'F' => v.wrapping_sub(b'A').wrapping_add(0xA),
        b'a'..=b'f' => v.wrapping_sub(b'a').wrapping_add(0xA),
        _ => 0xCC,
    }
}

#[must_use]
pub const fn nyb2hex(v: u8) -> u8 {
    let v = v & 0xF;
    if v >= 0xA { v.wrapping_sub(0xA).wrapping_add(b'a') } else { v.wrapping_add(b'0') }
}

/// The byte at `i`, or 0 past the end, as melonDS's zeroed buffers give.
#[inline]
fn at(src: &[u8], i: usize) -> u8 {
    src.get(i).copied().unwrap_or(0)
}

pub fn hexfmt8(dst: &mut Vec<u8>, v: u8) {
    dst.push(nyb2hex(v >> 4));
    dst.push(nyb2hex(v));
}

#[must_use]
pub fn unhex8(src: &[u8]) -> u8 {
    hex2nyb(at(src, 0)).wrapping_shl(4) | hex2nyb(at(src, 1))
}

pub fn hexfmt16(dst: &mut Vec<u8>, v: u16) {
    hexfmt8(dst, v as u8);
    hexfmt8(dst, (v >> 8) as u8);
}

#[must_use]
pub fn unhex16(src: &[u8]) -> u16 {
    u16::from(unhex8(src)) | u16::from(unhex8(src.get(2..).unwrap_or_default())) << 8
}

pub fn hexfmt32(dst: &mut Vec<u8>, v: u32) {
    for b in v.to_le_bytes() {
        hexfmt8(dst, b);
    }
}

#[must_use]
pub fn unhex32(src: &[u8]) -> u32 {
    let mut v = 0;
    for i in 0..4_usize {
        let byte = unhex8(src.get(i.wrapping_mul(2)..).unwrap_or_default());
        v |= u32::from(byte).wrapping_shl(i.wrapping_mul(8) as u32);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_round_trip() {
        for v in 0..16 {
            assert_eq!(hex2nyb(nyb2hex(v)), v);
        }
        assert_eq!(hex2nyb(b'F'), 0xF);
        assert_eq!(hex2nyb(b'g'), 0xCC);
    }

    #[test]
    fn words_are_little_endian() {
        let mut s = Vec::new();
        hexfmt32(&mut s, 0x1234_ABCD);
        assert_eq!(s, b"cdab3412");
        assert_eq!(unhex32(&s), 0x1234_ABCD);

        s.clear();
        hexfmt16(&mut s, 0xBEEF);
        assert_eq!(s, b"efbe");
        assert_eq!(unhex16(&s), 0xBEEF);
        assert_eq!(unhex8(b"7f"), 0x7F);
    }

    #[test]
    fn short_input_reads_as_zero_bytes() {
        // a zero byte is no digit either
        assert_eq!(unhex8(b"1"), 0x10 | 0xCC);
    }
}
