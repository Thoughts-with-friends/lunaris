//! `GPU_ColorOp.h`: the color effects, on 6-bit components, one in each byte.

/// Clamps the components of a blend result; `g` and `b` may have a seventh bit.
#[inline(always)]
const fn pack(r: u32, g: u32, b: u32) -> u32 {
    let r = if r > 0x00_003F { 0x00_003F } else { r };
    let g = if g > 0x00_3F00 { 0x00_3F00 } else { g };
    let b = if b > 0x3F_0000 { 0x3F_0000 } else { b };
    r | g | b | 0xFF00_0000
}

/// One component of `(val1 * eva + val2 * evb + half) >> shift`.
#[inline(always)]
const fn mix(val1: u32, val2: u32, mask: u32, eva: u32, evb: u32, half: u32, shift: u32) -> u32 {
    (val1 & mask)
        .wrapping_mul(eva)
        .wrapping_add((val2 & mask).wrapping_mul(evb))
        .wrapping_add(half)
        .wrapping_shr(shift)
}

#[inline(always)]
#[must_use]
pub const fn color_blend4(val1: u32, val2: u32, eva: u32, evb: u32) -> u32 {
    pack(
        mix(val1, val2, 0x00_003F, eva, evb, 0x00_0008, 4),
        mix(val1, val2, 0x00_3F00, eva, evb, 0x00_0800, 4) & 0x00_7F00,
        mix(val1, val2, 0x3F_0000, eva, evb, 0x08_0000, 4) & 0x7F_0000,
    )
}

/// Blends with the 5-bit alpha of `val1`.
#[inline(always)]
#[must_use]
pub const fn color_blend5(val1: u32, val2: u32) -> u32 {
    let eva = ((val1 >> 24) & 0x1F).wrapping_add(1);
    let evb = 32_u32.wrapping_sub(eva);
    if eva == 32 {
        return val1;
    }
    pack(
        mix(val1, val2, 0x00_003F, eva, evb, 0x00_0010, 5),
        mix(val1, val2, 0x00_3F00, eva, evb, 0x00_1000, 5) & 0x00_7F00,
        mix(val1, val2, 0x3F_0000, eva, evb, 0x10_0000, 5) & 0x7F_0000,
    )
}

#[inline(always)]
const fn scale(val: u32, factor: u32, bias: u32) -> u32 {
    val.wrapping_mul(factor).wrapping_add(bias) >> 4
}

#[inline(always)]
#[must_use]
pub const fn color_brightness_up(val: u32, factor: u32, bias: u32) -> u32 {
    let rb = val & 0x3F_003F;
    let g = val & 0x00_3F00;
    let up_rb = scale(0x3F_003F_u32.wrapping_sub(rb), factor, bias.wrapping_mul(0x01_0001));
    let up_g = scale(0x00_3F00_u32.wrapping_sub(g), factor, bias << 8);
    rb.wrapping_add(up_rb & 0x3F_003F) | g.wrapping_add(up_g & 0x00_3F00) | 0xFF00_0000
}

#[inline(always)]
#[must_use]
pub const fn color_brightness_down(val: u32, factor: u32, bias: u32) -> u32 {
    let rb = val & 0x3F_003F;
    let g = val & 0x00_3F00;
    let down_rb = scale(rb, factor, bias.wrapping_mul(0x01_0001));
    let down_g = scale(g, factor, bias << 8);
    rb.wrapping_sub(down_rb & 0x3F_003F) | g.wrapping_sub(down_g & 0x00_3F00) | 0xFF00_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_per_component() {
        assert_eq!(color_blend4(0x3F_0A20, 0x3F_0A00, 16, 16), 0xFF3F_1420);
        assert_eq!(color_blend4(0x10_2030, 0x00_0000, 8, 0), 0xFF08_1018);
        assert_eq!(color_blend5(0x1F12_3456, 0x3F_3F3F), 0x1F12_3456, "opaque");
        assert_eq!(color_blend5(0x0F20_2020, 0), 0xFF10_1010);
        assert_eq!(color_brightness_up(0x00_1F3F, 16, 0), 0xFF3F_3F3F);
        assert_eq!(color_brightness_up(0x00_1F3F, 8, 8), 0xFF20_2F3F);
        assert_eq!(color_brightness_down(0x3F_1F01, 16, 0), 0xFF00_0000);
        assert_eq!(color_brightness_down(0x3F_2000, 8, 7), 0xFF20_1000);
    }
}
