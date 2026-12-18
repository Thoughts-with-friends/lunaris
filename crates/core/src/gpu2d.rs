//! `GPU2D.cpp`: the registers of a 2D engine.
//!
//! notes on color conversion
//!
//! * BLDCNT special effects are applied on 18bit colors
//!   -> layers are converted to 18bit before being composited
//!   -> 'brightness up' effect does: x = x + (63-x)*factor
//! * colors are converted as follows: 18bit = 15bit * 2
//!   -> white comes out as 62,62,62 and not 63,63,63
//! * VRAM/FIFO display modes convert colors the same way
//! * 3D engine converts colors differently (18bit = 15bit * 2 + 1, except 0 = 0)
//! * 'screen disabled' white is 63,63,63
//! * \[Gericom\] bit15 is used as bottom green bit for palettes.
//!   applies to any BG/OBJ graphics except direct color
//!   does not apply to VRAM display or mainmem FIFO
//!
//! for VRAM display mode, VRAM must be mapped to LCDC
//!
//! FIFO display mode:
//! * the 'FIFO' is a circular buffer of 32 bytes (16 pixels)
//! * the buffer doesn't get empty, the display controller keeps reading from it
//!   -> if it isn't updated, the contents will be repeated every 16 pixels
//! * the write pointer is incremented when writing to the higher 16 bits of the FIFO register (0x04000068)
//! * the write pointer is reset upon VBlank
//! * FIFO DMA (mode 4) is triggered every 8 pixels. start bit is cleared upon VBlank.
//!
//! sprite blending rules
//! * destination must be selected as 2nd target
//! * sprite must be semitransparent or bitmap sprite
//! * blending is applied instead of the selected color effect, even if it is 'none'.
//! * for bitmap sprites: EVA = alpha+1, EVB = 16-EVA
//! * for bitmap sprites: alpha=0 is always transparent, even if blending doesn't apply
//!
//! 3D blending rules
//!
//! 3D/3D blending seems to follow these equations:
//!   dstColor = srcColor*srcAlpha + dstColor*(1-srcAlpha)
//!   dstAlpha = max(srcAlpha, dstAlpha)
//! blending isn't applied if dstAlpha is zero.
//!
//! 3D/2D blending rules
//! * if destination selected as 2nd target:
//!   blending is applied instead of the selected color effect, using full 5bit alpha from 3D layer
//!   this even if the selected color effect is 'none'.
//!   apparently this works even if BG0 isn't selected as 1st target
//! * if BG0 is selected as 1st target, destination not selected as 2nd target:
//!   brightness up/down effect is applied if selected. if blending is selected, it doesn't apply.
//! * 3D layer pixels with alpha=0 are always transparent.
//!
//! mosaic:
//! * mosaic grid starts at 0,0 regardless of the BG/sprite position
//! * when changing it midframe: new X setting is applied immediately, new Y setting is applied only
//!   after the end of the current mosaic row (when Y counter needs reloaded)
//! * for rotscaled sprites: coordinates that are inside the sprite are clamped to the sprite region
//!   after being transformed for mosaic
//!
//! TODO: master brightness, display capture and mainmem FIFO are separate circuitry, distinct from
//! the tile renderers.
//! for example these aren't affected by POWCNT GPU-disable bits.
//! to model the hardware more accurately, the relevant logic should be moved to GPU.cpp.

use crate::{logging::debug, nds::NdsPtr, savestate::Savestate};

/// The bits engine B has.
const DISP_CNT_MASK_B: u32 = 0xC0B1_FFF7;

/// Indices into [`Gpu2d::win_coords`] and, for the last two, also the order of
/// `win_cnt`.
pub const WIN_X1: usize = 0;
pub const WIN_X2: usize = 1;
pub const WIN_Y1: usize = 2;
pub const WIN_Y2: usize = 3;

pub struct Gpu2d {
    nds: NdsPtr,
    /// 0 = A, 1 = B
    pub num: u32,
    pub enabled: bool,

    pub disp_cnt: u32,
    pub disp_cnt_latch: [u32; 3],
    /// layer enable - enable delayed by 2 scanlines
    pub layer_enable: u8,
    /// OBJ enable (for OBJ rendering) - enable delayed by 1 scanline
    pub obj_enable: u8,
    /// forced blank - disable delayed by 2 scanlines
    pub forced_blank: u8,
    pub bg_cnt: [u16; 4],

    pub bg_x_pos: [u16; 4],
    pub bg_y_pos: [u16; 4],

    // of BG 2 and 3
    pub bg_x_ref: [i32; 2],
    pub bg_y_ref: [i32; 2],
    pub bg_x_ref_internal: [i32; 2],
    pub bg_y_ref_internal: [i32; 2],
    pub bg_x_ref_reload: [i32; 2],
    pub bg_y_ref_reload: [i32; 2],
    pub bg_rot_a: [i16; 2],
    pub bg_rot_b: [i16; 2],
    pub bg_rot_c: [i16; 2],
    pub bg_rot_d: [i16; 2],

    /// Windows 0 and 1, each X1, X2, Y1, Y2.
    pub win_coords: [[u8; 4]; 2],
    /// Window 0, window 1, outside, OBJ window.
    pub win_cnt: [u8; 4],
    /// Bit 0: within Y, bit 1: within X.
    pub win_active: [u8; 2],

    /// X and Y
    pub bg_mosaic_size: [u8; 2],
    pub obj_mosaic_size: [u8; 2],
    pub bg_mosaic_y: u8,
    pub bg_mosaic_y_max: u8,
    pub obj_mosaic_y: u8,
    pub bg_mosaic_latch: bool,
    pub obj_mosaic_latch: bool,
    pub bg_mosaic_line: u32,
    pub obj_mosaic_line: u32,

    pub blend_cnt: u16,
    pub blend_alpha: u16,
    pub eva: u8,
    pub evb: u8,
    pub evy: u8,
}

const fn with_byte(reg: u16, addr: u32, val: u8) -> u16 {
    let [lo, hi] = reg.to_le_bytes();
    u16::from_le_bytes(if addr & 1 == 0 { [val, hi] } else { [lo, val] })
}

const fn byte(reg: u16, addr: u32) -> u8 {
    reg.to_le_bytes()[(addr & 1) as usize]
}

impl Gpu2d {
    pub(crate) const fn new(num: u32, nds: NdsPtr) -> Self {
        Self {
            nds,
            num,
            enabled: false,
            disp_cnt: 0,
            disp_cnt_latch: [0; 3],
            layer_enable: 0,
            obj_enable: 0,
            forced_blank: 0,
            bg_cnt: [0; 4],
            bg_x_pos: [0; 4],
            bg_y_pos: [0; 4],
            bg_x_ref: [0; 2],
            bg_y_ref: [0; 2],
            bg_x_ref_internal: [0; 2],
            bg_y_ref_internal: [0; 2],
            bg_x_ref_reload: [0; 2],
            bg_y_ref_reload: [0; 2],
            bg_rot_a: [0; 2],
            bg_rot_b: [0; 2],
            bg_rot_c: [0; 2],
            bg_rot_d: [0; 2],
            win_coords: [[0; 4]; 2],
            win_cnt: [0; 4],
            win_active: [0; 2],
            bg_mosaic_size: [0; 2],
            obj_mosaic_size: [0; 2],
            bg_mosaic_y: 0,
            bg_mosaic_y_max: 0,
            obj_mosaic_y: 0,
            bg_mosaic_latch: true,
            obj_mosaic_latch: true,
            bg_mosaic_line: 0,
            obj_mosaic_line: 0,
            blend_cnt: 0,
            blend_alpha: 0,
            eva: 16,
            evb: 0,
            evy: 0,
        }
    }

    pub const fn reset(&mut self) {
        *self = Self::new(self.num, self.nds);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num != 0 { b"GP2B" } else { b"GP2A" });

        file.var(&mut self.disp_cnt);
        file.var(&mut self.disp_cnt_latch);
        file.var(&mut self.layer_enable);
        file.var(&mut self.obj_enable);
        file.var(&mut self.forced_blank);
        file.var(&mut self.bg_cnt);
        file.var(&mut self.bg_x_pos);
        file.var(&mut self.bg_y_pos);
        file.var(&mut self.bg_x_ref);
        file.var(&mut self.bg_y_ref);
        file.var(&mut self.bg_x_ref_internal);
        file.var(&mut self.bg_y_ref_internal);
        file.var(&mut self.bg_x_ref_reload);
        file.var(&mut self.bg_y_ref_reload);
        file.var(&mut self.bg_rot_a);
        file.var(&mut self.bg_rot_b);
        file.var(&mut self.bg_rot_c);
        file.var(&mut self.bg_rot_d);

        file.var(&mut self.win_coords);
        file.var(&mut self.win_cnt);

        file.var(&mut self.bg_mosaic_size);
        file.var(&mut self.obj_mosaic_size);
        file.var(&mut self.bg_mosaic_y);
        file.var(&mut self.bg_mosaic_y_max);
        file.var(&mut self.obj_mosaic_y);
        file.var_bool(&mut self.bg_mosaic_latch);
        file.var_bool(&mut self.obj_mosaic_latch);
        file.var(&mut self.bg_mosaic_line);
        file.var(&mut self.obj_mosaic_line);

        file.var(&mut self.blend_cnt);
        file.var(&mut self.blend_alpha);
        file.var(&mut self.eva);
        file.var(&mut self.evb);
        file.var(&mut self.evy);

        file.var(&mut self.win_active);
    }

    pub const fn set_enabled(&mut self, enable: bool) {
        self.enabled = enable;
    }

    pub fn read8(&self, addr: u32) -> u8 {
        let reg = addr & 0xFFF;
        match reg {
            0x000..=0x003 => self.disp_cnt.to_le_bytes()[reg as usize],
            0x008..=0x00F => byte(self.bg_cnt[((reg >> 1) & 0x3) as usize], reg),
            0x048..=0x04B => self.win_cnt[(reg & 0x3) as usize],
            0x050 | 0x051 => byte(self.blend_cnt, reg),
            0x052 | 0x053 => byte(self.blend_alpha, reg),
            // there are games accidentally trying to read those
            // those are write-only
            0x04C | 0x04D => 0,
            _ => {
                debug!("unknown GPU2D read8 {addr:08X}");
                0
            }
        }
    }

    pub fn read16(&self, addr: u32) -> u16 {
        let reg = addr & 0xFFF;
        match reg {
            0x000 => self.disp_cnt as u16,
            0x002 => (self.disp_cnt >> 16) as u16,
            0x008 | 0x00A | 0x00C | 0x00E => self.bg_cnt[((reg >> 1) & 0x3) as usize],
            0x048 => u16::from_le_bytes([self.win_cnt[0], self.win_cnt[1]]),
            0x04A => u16::from_le_bytes([self.win_cnt[2], self.win_cnt[3]]),
            0x050 => self.blend_cnt,
            0x052 => self.blend_alpha,
            // BLDY is write-only
            _ => {
                debug!("unknown GPU2D read16 {addr:08X}");
                0
            }
        }
    }

    pub fn read32(&self, addr: u32) -> u32 {
        if addr & 0xFFF == 0x000 {
            return self.disp_cnt;
        }
        u32::from(self.read16(addr)) | (u32::from(self.read16(addr.wrapping_add(2))) << 16)
    }

    const fn set_disp_cnt(&mut self, val: u32) {
        self.disp_cnt = if self.num != 0 { val & DISP_CNT_MASK_B } else { val };
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        let reg = addr & 0xFFF;
        match reg {
            0x000..=0x003 => {
                let mut bytes = self.disp_cnt.to_le_bytes();
                bytes[reg as usize] = val;
                self.set_disp_cnt(u32::from_le_bytes(bytes));
                return;
            }
            0x010 | 0x011 if self.num == 0 => {
                let (val, mask) =
                    if reg & 1 == 0 { (val.into(), 0x00FF) } else { (u16::from(val) << 8, 0xFF00) };
                self.nds.gpu.gpu3d.set_render_x_pos(val, mask);
            }
            _ => {}
        }

        if !self.enabled {
            return;
        }

        let bg = ((reg >> 2) & 0x3) as usize;
        match reg {
            0x008..=0x00F => {
                let cnt = &mut self.bg_cnt[((reg >> 1) & 0x3) as usize];
                *cnt = with_byte(*cnt, reg, val);
            }
            0x010..=0x01F if reg & 2 == 0 => {
                self.bg_x_pos[bg] = with_byte(self.bg_x_pos[bg], reg, val);
            }
            0x010..=0x01F => self.bg_y_pos[bg] = with_byte(self.bg_y_pos[bg], reg, val),

            // The first coordinate of each pair is in the upper byte.
            0x040..=0x047 => {
                let coord = ((reg >> 1) & 2) | ((reg & 1) ^ 1);
                self.win_coords[((reg >> 1) & 1) as usize][coord as usize] = val;
            }
            0x048..=0x04B => self.win_cnt[(reg & 0x3) as usize] = val,

            0x04C => self.bg_mosaic_size = [val & 0xF, val >> 4],
            0x04D => self.obj_mosaic_size = [val & 0xF, val >> 4],

            0x050 => self.blend_cnt = (self.blend_cnt & 0x3F00) | u16::from(val),
            0x051 => self.blend_cnt = with_byte(self.blend_cnt, 1, val),
            0x052 => {
                self.blend_alpha = (self.blend_alpha & 0x1F00) | u16::from(val & 0x1F);
                self.eva = (val & 0x1F).min(16);
            }
            0x053 => {
                self.blend_alpha = (self.blend_alpha & 0x001F) | (u16::from(val & 0x1F) << 8);
                self.evb = (val & 0x1F).min(16);
            }
            0x054 => self.evy = (val & 0x1F).min(16),
            _ => debug!("unknown GPU2D write8 {addr:08X} {val:02X}"),
        }
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        let reg = addr & 0xFFF;
        let wide = u32::from(val);
        match reg {
            0x000 => return self.set_disp_cnt((self.disp_cnt & 0xFFFF_0000) | wide),
            0x002 => return self.set_disp_cnt((self.disp_cnt & 0x0000_FFFF) | (wide << 16)),
            0x010 if self.num == 0 => self.nds.gpu.gpu3d.set_render_x_pos(val, 0xFFFF),
            _ => {}
        }

        if !self.enabled {
            return;
        }

        let [lo, hi] = val.to_le_bytes();
        let bg = ((reg >> 2) & 0x3) as usize;
        let rot = ((reg >> 4) & 0x1) as usize;
        match reg {
            0x008 | 0x00A | 0x00C | 0x00E => self.bg_cnt[((reg >> 1) & 0x3) as usize] = val,
            0x010 | 0x014 | 0x018 | 0x01C => self.bg_x_pos[bg] = val,
            0x012 | 0x016 | 0x01A | 0x01E => self.bg_y_pos[bg] = val,

            0x020 | 0x030 => self.bg_rot_a[rot] = val.cast_signed(),
            0x022 | 0x032 => self.bg_rot_b[rot] = val.cast_signed(),
            0x024 | 0x034 => self.bg_rot_c[rot] = val.cast_signed(),
            0x026 | 0x036 => self.bg_rot_d[rot] = val.cast_signed(),
            0x028 | 0x02A | 0x02C | 0x02E | 0x038 | 0x03A | 0x03C | 0x03E => {
                let old = if reg & 4 == 0 { self.bg_x_ref[rot] } else { self.bg_y_ref[rot] }
                    .cast_unsigned();
                let new = if reg & 2 == 0 {
                    (old & 0xFFFF_0000) | wide
                } else {
                    (old & 0x0000_FFFF) | (wide << 16)
                };
                // Only the upper half has the sign.
                self.set_ref(reg, if reg & 2 == 0 { new.cast_signed() } else { sign28(new) });
            }

            0x040 | 0x042 | 0x044 | 0x046 | 0x048 | 0x04A | 0x04C | 0x052 => {
                self.write8(addr, lo);
                self.write8(addr.wrapping_add(1), hi);
            }

            0x050 => self.blend_cnt = val & 0x3FFF,
            0x054 => self.evy = (lo & 0x1F).min(16),
            _ => {}
        }
    }

    const fn set_ref(&mut self, reg: u32, val: i32) {
        let rot = ((reg >> 4) & 0x1) as usize;
        if reg & 4 == 0 {
            self.bg_x_ref[rot] = val;
            self.bg_x_ref_reload[rot] = val;
        } else {
            self.bg_y_ref[rot] = val;
            self.bg_y_ref_reload[rot] = val;
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        let reg = addr & 0xFFF;
        match reg {
            0x000 => return self.set_disp_cnt(val),
            0x028 | 0x02C | 0x038 | 0x03C if self.enabled => {
                return self.set_ref(reg, sign28(val));
            }
            _ => {}
        }
        self.write16(addr, val as u16);
        self.write16(addr.wrapping_add(2), (val >> 16) as u16);
    }

    pub fn update_registers_pre_draw(&mut self, reset: bool) {
        if !self.enabled {
            return;
        }
        let vcount = u32::from(self.nds.gpu.vcount);

        // enabling BG/OBJ layers or disabling forced blank takes two scanlines to apply
        // however, disabling layers or enabling forced blank applies immediately
        let [latch0, latch1, _] = self.disp_cnt_latch;
        self.disp_cnt_latch = [self.disp_cnt, latch0, latch1];
        self.layer_enable = (((latch1 & self.disp_cnt) >> 8) & 0x1F) as u8;
        self.obj_enable = (((latch0 & self.disp_cnt) >> 12) & 0x1) as u8;
        self.forced_blank = (((latch1 | self.disp_cnt) >> 7) & 0x1) as u8;

        if self.bg_mosaic_latch {
            self.bg_mosaic_line = vcount;
        }

        for i in 0..2 {
            if self.bg_cnt[i | 2] & (1 << 6) == 0 || self.bg_mosaic_latch {
                self.bg_x_ref_internal[i] = self.bg_x_ref[i];
                self.bg_y_ref_internal[i] = self.bg_y_ref[i];
            }
        }

        if self.disp_cnt & (1 << 12) != 0 {
            // update OBJ mosaic counter
            if reset || self.obj_mosaic_y == self.obj_mosaic_size[1] {
                self.obj_mosaic_y = 0;
                self.obj_mosaic_latch = true;
            } else {
                self.obj_mosaic_y = self.obj_mosaic_y.wrapping_add(1) & 0xF;
                self.obj_mosaic_latch = false;
            }
        }

        if self.obj_mosaic_latch {
            self.obj_mosaic_line = if reset { 0 } else { vcount.wrapping_add(1) };
        }
    }

    pub fn update_registers_post_draw(&mut self, reset: bool) {
        if !self.enabled {
            return;
        }

        // for BG mosaic, the size in MOSAIC is copied to an internal register
        // on the other hand, OBJ mosaic directly checks against the size in MOSAIC
        // this makes the OBJ mosaic counter prone to overflowing if MOSAIC is modified midframe
        if reset || self.bg_mosaic_y == self.bg_mosaic_y_max {
            self.bg_mosaic_y_max = self.bg_mosaic_size[1];
            self.bg_mosaic_y = 0;
            self.bg_mosaic_latch = true;
        } else {
            self.bg_mosaic_y = self.bg_mosaic_y.wrapping_add(1) & 0xF;
            self.bg_mosaic_latch = false;
        }

        for i in 0..2 {
            // reference points for rotscale layers are only updated if the layer is enabled
            // TODO do they get updated if the layer isn't a rotscale layer?
            if self.layer_enable & 4_u8.wrapping_shl(i as u32) == 0 {
                continue;
            }
            if reset {
                self.bg_x_ref[i] = self.bg_x_ref_reload[i];
                self.bg_y_ref[i] = self.bg_y_ref_reload[i];
            } else {
                self.bg_x_ref[i] = self.bg_x_ref[i].wrapping_add(self.bg_rot_b[i].into());
                self.bg_y_ref[i] = self.bg_y_ref[i].wrapping_add(self.bg_rot_d[i].into());
            }
        }
    }

    pub const fn update_windows(&mut self, line: u16) {
        if !self.enabled {
            return;
        }

        // this seems to be done at the very beginning of each scanline
        // this also seems to be done always, even if windows are disabled
        let line = line as u8;
        let mut win = 0;
        while win < 2 {
            if line == self.win_coords[win][WIN_Y2] {
                self.win_active[win] &= !0x1;
            } else if line == self.win_coords[win][WIN_Y1] {
                self.win_active[win] |= 0x1;
            }
            win = win.wrapping_add(1);
        }
    }

    pub fn calculate_window_mask(&mut self, window_mask: &mut [u8; 256], obj_window: &[u8; 256]) {
        window_mask.fill(self.win_cnt[2]); // window outside

        if self.disp_cnt & (1 << 15) != 0 {
            // OBJ window
            for (mask, obj) in window_mask.iter_mut().zip(obj_window) {
                if *obj != 0 {
                    *mask = self.win_cnt[3];
                }
            }
        }

        // window 0 is above window 1
        for (win, enable) in [(1, 1 << 14), (0, 1 << 13)] {
            if self.disp_cnt & enable == 0 {
                continue;
            }
            let [x1, x2, ..] = self.win_coords[win];
            let cnt = self.win_cnt[win];
            let mut active = self.win_active[win];
            for (x, mask) in (0_u8..=255).zip(window_mask.iter_mut()) {
                if x == x2 {
                    active &= !0x2;
                } else if x == x1 {
                    active |= 0x2;
                }
                if active == 0x3 {
                    *mask = cnt;
                }
            }
            self.win_active[win] = active;
        }
    }
}

/// Extends the sign of a 28-bit reference point; the unused bits stay if it is
/// positive.
const fn sign28(val: u32) -> i32 {
    (if val & 0x0800_0000 != 0 { val | 0xF000_0000 } else { val }).cast_signed()
}

#[cfg(test)]
mod tests {
    use crate::nds::Nds;

    #[test]
    fn byte_writes_compose_the_wide_registers() {
        let mut nds = Nds::new_for_test();
        let gpu2d = &mut nds.gpu.gpu2d[1];
        gpu2d.enabled = true;
        gpu2d.write32(0x0400_1000, 0xFFFF_FFFF);
        assert_eq!(gpu2d.read32(0x0400_1000), super::DISP_CNT_MASK_B);
        gpu2d.write8(0x0400_100D, 0x12);
        gpu2d.write8(0x0400_100C, 0x34);
        assert_eq!(gpu2d.bg_cnt, [0, 0, 0x1234, 0]);
        gpu2d.write32(0x0400_1018, 0x0055_00AA);
        assert_eq!((gpu2d.bg_x_pos[2], gpu2d.bg_y_pos[2]), (0xAA, 0x55));
        gpu2d.write16(0x0400_103E, 0x0800);
        gpu2d.write16(0x0400_103C, 0x0001);
        assert_eq!(gpu2d.bg_y_ref, [0, 0xF800_0001_u32.cast_signed()]);
        gpu2d.write16(0x0400_1046, 0x1020);
        gpu2d.write16(0x0400_1042, 0x3040);
        assert_eq!(gpu2d.win_coords[1], [0x30, 0x40, 0x10, 0x20]);
        gpu2d.write16(0x0400_1052, 0x1F04);
        assert_eq!((gpu2d.eva, gpu2d.evb, gpu2d.blend_alpha), (4, 16, 0x1F04));
    }

    #[test]
    fn windows_overlap_by_priority() {
        let mut nds = Nds::new_for_test();
        let gpu2d = &mut nds.gpu.gpu2d[0];
        gpu2d.enabled = true;
        gpu2d.disp_cnt = 0x7 << 13;
        gpu2d.win_cnt = [10, 11, 12, 13];
        gpu2d.win_coords = [[20, 30, 5, 6], [10, 40, 5, 6]];
        gpu2d.update_windows(5);
        let mut obj_window = [0; 256];
        obj_window[38..44].fill(1);
        let mut mask = [0; 256];
        gpu2d.calculate_window_mask(&mut mask, &obj_window);
        assert_eq!(
            [9, 10, 20, 29, 30, 39, 40, 44].map(|x: usize| mask[x]),
            [12, 11, 10, 10, 11, 11, 13, 12]
        );
        gpu2d.update_windows(6);
        gpu2d.calculate_window_mask(&mut mask, &[0; 256]);
        assert_eq!(mask, [12; 256]);
    }
}
