//! `GBACartMotionPak.cpp`: accelerometers and a gyroscope in the GBA slot.

use super::{GbaCart, GbaCartType};
use crate::{
    platform::{MotionQuery, Platform},
    savestate::Savestate,
};

const GRAVITY_M_S2: f32 = 9.806_65;

/// `accel` in m/s², from -2.5 g to 2.5 g, on a scale of `steps`. melonDS adds
/// the half, a double, after dividing in single precision.
fn acceleration(accel: f32, steps: f64) -> i32 {
    ((f64::from(accel / (5.0 * GRAVITY_M_S2)) + 0.5) * steps) as i32
}

/// `rot` in rad/s.
fn rotation(rot: f32) -> u16 {
    const DEGREES_PER_RAD: f32 = (180.0 / std::f64::consts::PI) as f32;
    const COUNTS_PER_DEG_PER_SEC: f32 = 0.825;
    const CENTER: f32 = 1680.0;

    let counts = f64::from(rot * DEGREES_PER_RAD * COUNTS_PER_DEG_PER_SEC + CENTER) + 0.5;
    (counts as i32).clamp(0, 4095) as u16
}

/// DS Motion Pak (Homebrew).
#[derive(Default)]
pub struct CartMotionPakHomebrew {
    shift_val: u16,
}

impl GbaCart for CartMotionPakHomebrew {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::MotionPakHomebrew
    }

    fn reset(&mut self) {
        self.shift_val = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate, _platform: &mut dyn Platform) {
        file.section(b"GBCS");
        file.var(&mut self.shift_val);
    }

    fn rom_read(&self, _addr: u32) -> u16 {
        // CHECKME: Does this apply to the homebrew cart as well?
        0xFCFF
    }

    fn sram_read(&mut self, platform: &mut dyn Platform, addr: u32) -> u8 {
        let mut accel = |axis| {
            let val = acceleration(platform.addon_motion_query(axis), 4096.0);
            (val.clamp(0, 4095) as u16) << 4
        };

        // CHECKME: SRAM address mask
        let latch = match addr & 0xFFFF {
            2 => Some(accel(MotionQuery::AccelerationX)),
            4 => Some(accel(MotionQuery::AccelerationY)),
            6 => Some(accel(MotionQuery::AccelerationZ)),
            // CHECKME: This is a guess, compare with real hardware
            8 => Some(rotation(-platform.addon_motion_query(MotionQuery::RotationZ)) << 4),
            // Identify cart
            10 => Some(0xF00F),
            // Read/enable analog inputs
            //
            // These are not connected by defualt and require do-it-yourself cart
            // modification, so there is no reason to emulate them.
            12 | 14 | 16 | 18 => {
                self.shift_val = 0;
                None
            }
            // 0: Read next byte
            _ => None,
        };
        if let Some(val) = latch {
            self.shift_val = val;
            // CHECKME: First byte returned when reading acceleration/rotation
            return 0;
        }

        // Read high byte from the emulated shift register
        let val = (self.shift_val >> 8) as u8;
        self.shift_val <<= 8;
        val
    }
}

/// DS Motion Pack (Retail).
pub struct CartMotionPakRetail {
    value: u8,
    /// `0..=16`
    step: u8,
}

impl Default for CartMotionPakRetail {
    fn default() -> Self {
        Self { value: 0, step: 16 }
    }
}

impl GbaCart for CartMotionPakRetail {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::MotionPakRetail
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn do_savestate(&mut self, file: &mut Savestate, _platform: &mut dyn Platform) {
        file.section(b"GBCS");
        file.var(&mut self.value);
        file.var(&mut self.step);
    }

    fn rom_read(&self, _addr: u32) -> u16 {
        // A9-A8 is pulled low on a real Motion Pack.
        0xFCFF
    }

    fn sram_read(&mut self, platform: &mut dyn Platform, _addr: u32) -> u8 {
        let axis = match self.step {
            4 => Some(MotionQuery::AccelerationX),
            8 => Some(MotionQuery::AccelerationY),
            12 => Some(MotionQuery::AccelerationZ),
            // Synchronization - read 0b00
            16 => {
                self.step = 0;
                return 0;
            }
            _ => None,
        };
        if let Some(axis) = axis {
            let val = acceleration(platform.addon_motion_query(axis), 256.0);
            self.value = val.clamp(0, 254) as u8;
        } else if self.step == 0 {
            // Synchronization - read 0xFF
            self.value = 0xFF;
        }

        // Two bits at a time, the highest first
        let shift = (!self.step & 3) << 1;
        self.step = self.step.wrapping_add(1);
        self.value.wrapping_shr(shift.into()) & 0x03
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lies still, its Z axis pointing up.
    struct Still;

    impl Platform for Still {
        fn addon_motion_query(&mut self, query: MotionQuery) -> f32 {
            if query == MotionQuery::AccelerationZ { GRAVITY_M_S2 } else { 0.0 }
        }
    }

    #[test]
    fn homebrew_pak() {
        let mut pak = CartMotionPakHomebrew::default();
        let mut read = |reg| {
            let first = pak.sram_read(&mut Still, reg);
            (first, [0, 0].map(|_| pak.sram_read(&mut Still, 0)))
        };
        assert_eq!(read(10), (0, [0xF0, 0x0F]));
        assert_eq!(read(2), (0, [0x80, 0x00]));
        assert_eq!(read(6), (0, [0xB3, 0x30]));
        assert_eq!(read(8), (0, [0x69, 0x00]));
    }

    #[test]
    fn retail_pak() {
        let mut pak = CartMotionPakRetail::default();
        let mut byte = || {
            let bits = [(); 4].map(|()| pak.sram_read(&mut Still, 0));
            bits.iter().fold(0, |val: u8, bits| (val << 2) | bits)
        };
        // After the first 0b00, 0xFF and the axes; then again.
        assert_eq!([byte(), byte(), byte(), byte()], [0x3F, 0xE0, 0x20, 0x2C]);
        assert_eq!(byte(), 0xCF);
    }
}
