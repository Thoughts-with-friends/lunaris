//! `common_types.h` and `bit.h`: sign extension and bit reversal.

/// `SignExtend<bit_count>(value)` on a 64-bit value: bits above `bit_count`
/// become copies of bit `bit_count - 1`.
#[must_use]
pub const fn sign_extend64(value: u64, bit_count: u32) -> u64 {
    let mask = 1_u64.wrapping_shl(bit_count).wrapping_sub(1);
    let sign_bit = (value.wrapping_shr(bit_count.wrapping_sub(1)) & 1) != 0;
    if bit_count >= 64 {
        return value;
    }
    if sign_bit { value | !mask } else { value & mask }
}

/// [`sign_extend64`] on a 32-bit value.
#[must_use]
pub const fn sign_extend32(value: u32, bit_count: u32) -> u32 {
    if bit_count >= 32 {
        return value;
    }
    let mask = 1_u32.wrapping_shl(bit_count).wrapping_sub(1);
    let sign_bit = (value.wrapping_shr(bit_count.wrapping_sub(1)) & 1) != 0;
    if sign_bit { value | !mask } else { value & mask }
}

/// [`sign_extend64`] on a 16-bit value.
#[must_use]
pub const fn sign_extend16(value: u16, bit_count: u32) -> u16 {
    if bit_count >= 16 {
        return value;
    }
    let mask = 1_u16.wrapping_shl(bit_count).wrapping_sub(1);
    let sign_bit = (value.wrapping_shr(bit_count.wrapping_sub(1)) & 1) != 0;
    if sign_bit { value | !mask } else { value & mask }
}

/// `BitReverse`
#[must_use]
pub const fn bit_reverse(value: u16) -> u16 {
    value.reverse_bits()
}

/// `std20::log2p1`: the number of bits `x` needs.
#[must_use]
pub const fn log2p1(x: u64) -> u64 {
    (u64::BITS as u64).wrapping_sub(x.leading_zeros() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_extension_copies_the_top_bit() {
        assert_eq!(sign_extend64(0x80_0000_0000, 40), 0xFFFF_FF80_0000_0000);
        assert_eq!(sign_extend64(0x7F_FFFF_FFFF, 40), 0x7F_FFFF_FFFF);
        assert_eq!(sign_extend64(0x17F_FFFF_FFFF, 40), 0x7F_FFFF_FFFF, "bits above go");
        assert_eq!(sign_extend32(0x8, 4), 0xFFFF_FFF8);
        assert_eq!(sign_extend16(0x40, 7), 0xFFC0);
        assert_eq!(sign_extend16(0x3F, 7), 0x3F);
        assert_eq!(log2p1(0), 0);
        assert_eq!(log2p1(1), 1);
        assert_eq!(log2p1(0x80), 8);
        assert_eq!(bit_reverse(0x0001), 0x8000);
    }
}
