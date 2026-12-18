//! Compares the sound and the devices on the SPI bus with melonDS's, see
//! `bus_script`.

use crate::bus_script::{BusScript, INTERPOLATIONS, Rng, compare};

const SAMPLES: u32 = 0x0200_0000;
const CAPTURE: u32 = 0x0210_0000;

/// Restarts a channel with something else.
///
/// It is switched off first: melonDS does not get far when a sound becomes
/// shorter while playing.
fn channel(script: &mut BusScript, rng: &mut Rng, num: u32) {
    let base = 0x0400_0400 | (num << 4);
    script.write32_7(base, 0);

    let (loop_pos, length) = (rng.below(0x100), rng.below(0x200));
    script.write32_7(base | 0x4, SAMPLES | (rng.next() & 0xFFFC));
    if rng.one_in(2) {
        script.write16_7(base | 0x8, 0xF000 | rng.next());
        script.write16_7(base | 0xA, loop_pos);
        script.write16_7(base | 0xC, length);
        script.write16_7(base | 0xE, 0);
    } else {
        script.write32_7(base | 0x8, 0xF800 | (rng.next() & 0x7FF) | (loop_pos << 16));
        script.write32_7(base | 0xC, length);
    }
    let cnt = rng.next() | 0x8000_0000;
    if rng.one_in(2) {
        script.write8_7(base, cnt);
        script.write8_7(base | 1, cnt >> 8);
        script.write16_7(base | 2, cnt >> 16);
    } else {
        script.write32_7(base, cnt);
    }
}

fn capture(script: &mut BusScript, rng: &mut Rng, num: u32) {
    script.write8_7(0x0400_0508 | num, 0);
    script.write32_7(0x0400_0510 | (num << 3), CAPTURE | (num << 12) | (rng.next() & 0xFC));
    script.write32_7(0x0400_0514 | (num << 3), rng.below(0x100));
    script.write8_7(0x0400_0508 | num, 0x80 | (rng.next() & 0xC));
}

fn sound_script(index: u32) -> BusScript {
    let mut script = BusScript::default();
    let rng = &mut Rng::new(index);
    for offset in (0..0x1_1000).step_by(4) {
        script.write32(SAMPLES | offset, rng.next());
    }
    script.set_interpolation(INTERPOLATIONS[index.wrapping_rem(5) as usize]);
    script.write16_7(0x0400_0304, 1);
    script.write16_7(0x0400_0504, 0x200);
    script.write16_7(0x0400_0500, 0x807F);

    for frame in 0..8 {
        for num in 0..16 {
            if rng.one_in(if frame == 0 { 2 } else { 6 }) {
                channel(&mut script, rng, num);
            }
        }
        for num in 0..2 {
            if rng.one_in(2) {
                capture(&mut script, rng, num);
            }
        }
        if rng.one_in(2) {
            // quieter, so that not everything is clipped
            script.write16_7(0x0400_0500, (rng.next() & 0xBF1F) | 0x8000);
        }
        if rng.one_in(6) {
            script.write16_7(0x0400_0504, rng.next());
        }
        if rng.one_in(10) {
            script.write16_7(0x0400_0304, rng.next());
        }
        script.audio_frame();
        for offset in (0..0x120).step_by(4) {
            script.read32_7(0x0400_0400 | offset);
        }
        for offset in (0..0x2000).step_by(0x24) {
            script.read32_7(CAPTURE | offset);
        }
    }
    script.audio_frame();
    script
}

#[test]
fn sound_matches_melonds_reference() {
    compare("spu", 80, include_str!("reference/spu.txt"), sound_script);
}

fn spi_script(index: u32) -> BusScript {
    let mut script = BusScript::default();
    let rng = &mut Rng::new(index);
    for _ in 0..6 {
        let device = rng.below(4);
        let cnt = 0x8000 | (device << 8) | rng.below(4) | (rng.below(2) << 14);
        let command = match device {
            1 => rng.pick(&[0x03, 0x03, 0x0A, 0x05, 0x06, 0x04, 0x9F, 0x77]),
            0 if rng.one_in(2) => rng.below(7) | 1, // not the power switch
            _ => rng.next() | 0x80,
        };
        script.write16_7(0x0400_01C0, cnt | 0x0800);
        script.write8_7(0x0400_01C2, command);
        for _ in 0..rng.below(10) {
            script.audio_frame();
            script.read32_7(0x0400_01C0);
            script.read32_7(0x0400_0214);
            let byte = if device == 1 { rng.next() & 3 } else { rng.next() };
            if rng.one_in(6) {
                script.write16_7(0x0400_01C0, cnt); // the last byte
            }
            if rng.one_in(2) {
                script.write16_7(0x0400_01C2, byte);
            } else {
                script.write8_7(0x0400_01C2, byte);
            }
        }
        script.audio_frame();
        script.read32_7(0x0400_01C0);
        script.write16_7(0x0400_01C0, 0);
    }
    script.audio_frame();
    script
}

#[test]
fn spi_matches_melonds_reference() {
    compare("spi", 16, include_str!("reference/spi.txt"), spi_script);
}
