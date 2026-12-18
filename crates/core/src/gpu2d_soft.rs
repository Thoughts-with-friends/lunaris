//! `GPU2D_Soft.cpp`: draws a 2D engine's layers and sprites.
//!
//! The layers go into [`SoftRenderer2d::bgobj_line`], which keeps the two
//! topmost pixels for blending:
//!
//! ```text
//!   bits 0-17   color, 6 bits in each byte
//!   bits 24-31  01-08 = BG, 10 = sprite, 20 = backdrop, 40 | alpha = 3D,
//!               80 = semitransparent sprite, C0 | alpha = bitmap sprite
//! ```

use crate::{
    gpu_color_op::{color_blend4, color_blend5, color_brightness_down, color_brightness_up},
    gpu2d::Gpu2d,
    mem::MemRegion,
    nds::NdsPtr,
};

// attributes of the pixels in `obj_line`
const OBJ_STANDARD_PAL: u32 = 1 << 12;
const OBJ_DIRECT_COLOR: u32 = 1 << 15;
const OBJ_BG_PRIO_MASK: u32 = 0x3 << 16;
const OBJ_IS_OPAQUE: u32 = 1 << 18;
const OBJ_OPA_PRIO_MASK: u32 = OBJ_BG_PRIO_MASK | OBJ_IS_OPAQUE;
const OBJ_IS_SPRITE: u32 = 1 << 19;
const OBJ_MOSAIC: u32 = 1 << 20;

/// By mosaic size and X, how far X is from the start of its block.
static MOSAIC_TABLE: [[u8; 256]; 16] = {
    let mut table = [[0_u8; 256]; 16];
    let mut m = 0_usize;
    while m < 16 {
        let (mut x, mut offset) = (0_usize, 0_usize);
        while x < 256 {
            table[m][x] = offset as u8;
            offset = if offset == m { 0 } else { offset.wrapping_add(1) };
            x = x.wrapping_add(1);
        }
        m = m.wrapping_add(1);
    }
    table
};

pub struct SoftRenderer2d {
    nds: NdsPtr,
    /// Of the engine.
    num: usize,

    bgobj_line: [u32; 512],
    window_mask: [u8; 256],
    obj_line: [u32; 256],
    obj_window: [u8; 256],
    num_sprites: u32,
}

/// Where a BG's data is.
#[derive(Clone, Copy)]
struct BgSource {
    vram: MemRegion,
    tileset: u32,
    tilemap: u32,
    pal: Palette,
    /// The extended palettes of its slot, if enabled.
    ext_pal: Option<Palette>,
}

/// 256 colors (or 16 of these).
#[derive(Clone, Copy)]
struct Palette(*const u16);

impl Palette {
    /// The palette `offset` bytes into `region`.
    const fn at(region: MemRegion, offset: u32) -> Self {
        Self(unsafe { region.mem.add((offset & region.mask) as usize).cast() })
    }

    /// The palette `colors` further.
    const fn skip(self, colors: u32) -> Self {
        Self(unsafe { self.0.add(colors as usize) })
    }

    #[inline(always)]
    const fn color(self, index: u8) -> u16 {
        unsafe { self.0.add(index as usize).read_unaligned() }
    }
}

impl BgSource {
    /// The palette of an extended BG tile.
    #[inline(always)]
    const fn tile_palette(&self, tile: u32) -> Palette {
        match self.ext_pal {
            Some(pal) => pal.skip((tile >> 12) << 8),
            None => self.pal,
        }
    }
}

#[inline(always)]
const fn flip(offset: u32, flipped: bool) -> u32 {
    (if flipped { !offset } else { offset }) & 0x7
}

impl SoftRenderer2d {
    pub(crate) const fn new(num: usize, nds: NdsPtr) -> Self {
        Self {
            nds,
            num,
            bgobj_line: [0; 512],
            window_mask: [0; 256],
            obj_line: [0; 256],
            obj_window: [0; 256],
            num_sprites: 0,
        }
    }

    pub const fn reset(&mut self) {
        *self = Self::new(self.num, self.nds);
    }

    #[inline(always)]
    fn gpu2d(&self) -> &Gpu2d {
        &self.nds.gpu.gpu2d[self.num]
    }

    fn color_composite(gpu2d: &Gpu2d, window: u8, val1: u32, val2: u32) -> u32 {
        let blend_cnt = u32::from(gpu2d.blend_cnt);
        let flag1 = val1 >> 24;
        let flag2 = val2 >> 24;

        let target2 = if flag2 & 0x80 != 0 {
            0x1000
        } else if flag2 & 0x40 != 0 {
            0x0100
        } else {
            flag2 << 8
        };
        let is_target2 = blend_cnt & target2 != 0;
        let blend = || color_blend4(val1, val2, gpu2d.eva.into(), gpu2d.evb.into());

        if flag1 & 0x80 != 0 && is_target2 {
            // sprite blending
            if flag1 & 0x40 != 0 {
                let eva = flag1 & 0x1F;
                return color_blend4(val1, val2, eva, 16_u32.wrapping_sub(eva));
            }
            return blend();
        }
        if flag1 & 0x40 != 0 && is_target2 {
            // 3D layer blending
            return color_blend5(val1, val2);
        }

        let target1 = if flag1 & 0x80 != 0 {
            0x10
        } else if flag1 & 0x40 != 0 {
            0x01
        } else {
            flag1
        };
        if blend_cnt & target1 == 0 || window & 0x20 == 0 {
            return val1;
        }
        match (blend_cnt >> 6) & 0x3 {
            1 if is_target2 => blend(),
            2 => color_brightness_up(val1, gpu2d.evy.into(), 0x8),
            3 => color_brightness_down(val1, gpu2d.evy.into(), 0x7),
            _ => val1,
        }
    }

    /// `output_3d` is the 3D engine's output for this line.
    pub fn draw_scanline(&mut self, line: u32, output_3d: &[u32; 256], dst: &mut [u32; 256]) {
        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];

        if !gpu2d.enabled {
            // if this 2D unit is disabled in POWCNT, the output is a fixed color
            // (black for unit A, white for unit B)
            dst.fill(if self.num == 0 { 0xFF00_0000 } else { 0xFF3F_3F3F });
            return;
        }

        if gpu2d.forced_blank != 0 {
            dst.fill(0xFF3F_3F3F);
            return;
        }

        if self.num == 0 {
            let dirty = gpu.vram_dirty_abg.derive_state(&gpu.vram_map_abg.map, &mut gpu.vram_dirty);
            gpu.make_vram_flat_abg_coherent(&dirty);
            let dirty = gpu
                .vram_dirty_abg_ext_pal
                .derive_state(&gpu.vram_map_abg_ext_pal, &mut gpu.vram_dirty);
            gpu.make_vram_flat_abg_ext_pal_coherent(&dirty);
            let dirty = gpu
                .vram_dirty_aobj_ext_pal
                .derive_state(&gpu.vram_map_aobj_ext_pal, &mut gpu.vram_dirty);
            gpu.make_vram_flat_aobj_ext_pal_coherent(&dirty);
        } else {
            let dirty = gpu.vram_dirty_bbg.derive_state(&gpu.vram_map_bbg.map, &mut gpu.vram_dirty);
            gpu.make_vram_flat_bbg_coherent(&dirty);
            let dirty = gpu
                .vram_dirty_bbg_ext_pal
                .derive_state(&gpu.vram_map_bbg_ext_pal, &mut gpu.vram_dirty);
            gpu.make_vram_flat_bbg_ext_pal_coherent(&dirty);
            let dirty = gpu
                .vram_dirty_bobj_ext_pal
                .derive_state(&gpu.vram_map_bobj_ext_pal, &mut gpu.vram_dirty);
            gpu.make_vram_flat_bobj_ext_pal_coherent(&dirty);
        }

        // render BG layers and sprites
        self.draw_scanline_bgobj(line, output_3d, dst);
    }

    fn draw_scanline_bgobj(&mut self, line: u32, output_3d: &[u32; 256], dst: &mut [u32; 256]) {
        let mut nds = self.nds;

        let backdrop: u16 = nds.gpu.read_palette(if self.num != 0 { 0x400 } else { 0 });
        self.bgobj_line[..256].fill(color_18bit(backdrop) | 0x2000_0000);
        self.bgobj_line[256..].fill(0);

        let gpu2d = &mut nds.gpu.gpu2d[self.num];
        if gpu2d.disp_cnt & 0xE000 != 0 {
            gpu2d.calculate_window_mask(&mut self.window_mask, &self.obj_window);
        } else {
            self.window_mask.fill(0xFF);
        }

        self.apply_sprite_mosaic_x();

        // from the lowest priority to the highest, and from BG3 to BG0
        for prio in (0..4).rev() {
            for bg in (0..4).rev() {
                if gpu2d.bg_cnt[bg] & 0x3 == prio
                    && gpu2d.layer_enable & 1_u8.wrapping_shl(bg as u32) != 0
                {
                    self.draw_bg(line, bg, output_3d);
                }
            }
            if gpu2d.layer_enable & (1 << 4) != 0 && self.num_sprites != 0 {
                self.interleave_sprites(prio.into());
            }
        }

        // color special effects
        // can likely be optimized
        let (top, below) = self.bgobj_line.split_at(256);
        for ((dst, window), (val1, val2)) in
            dst.iter_mut().zip(&self.window_mask).zip(top.iter().zip(below))
        {
            *dst = Self::color_composite(gpu2d, *window, *val1, *val2);
        }
    }

    /// Draws a BG as what it is in the current mode.
    fn draw_bg(&mut self, line: u32, bg: usize, output_3d: &[u32; 256]) {
        let gpu2d = self.gpu2d();
        let mosaic = gpu2d.bg_cnt[bg] & (1 << 6) != 0 && gpu2d.bg_mosaic_size[0] > 0;
        let mode = gpu2d.disp_cnt & 0x7;

        match (bg, mode) {
            (0, _) if self.num == 0 && gpu2d.disp_cnt & 0x8 != 0 => self.draw_bg_3d(output_3d),
            (2, 6) => {
                if mosaic {
                    self.draw_bg_large::<true>();
                } else {
                    self.draw_bg_large::<false>();
                }
            }
            // mode 7 only has text-mode BG0 and BG1
            (_, 6) | (2 | 3, 7) => {}
            (3, 3..) | (2, 5) => {
                if mosaic {
                    self.draw_bg_extended::<true>(bg);
                } else {
                    self.draw_bg_extended::<false>(bg);
                }
            }
            (3, 1 | 2) | (2, 2 | 4) => {
                if mosaic {
                    self.draw_bg_affine::<true>(bg);
                } else {
                    self.draw_bg_affine::<false>(bg);
                }
            }
            _ => match (mosaic, gpu2d.bg_cnt[bg] & (1 << 7) != 0) {
                (false, false) => self.draw_bg_text::<false, false>(line, bg),
                (false, true) => self.draw_bg_text::<false, true>(line, bg),
                (true, false) => self.draw_bg_text::<true, false>(line, bg),
                (true, true) => self.draw_bg_text::<true, true>(line, bg),
            },
        }
    }

    #[inline(always)]
    fn draw_pixel(&mut self, x: usize, color: u16, flag: u32) {
        self.bgobj_line[x | 256] = self.bgobj_line[x];
        self.bgobj_line[x] = color_18bit(color) | flag;
    }

    fn draw_bg_3d(&mut self, output_3d: &[u32; 256]) {
        for (x, color) in output_3d.iter().enumerate() {
            if color >> 24 == 0 || self.window_mask[x] & 0x01 == 0 {
                continue;
            }
            self.bgobj_line[x | 256] = self.bgobj_line[x];
            self.bgobj_line[x] = color | 0x4000_0000;
        }
    }

    /// `slot` is that of the extended palettes.
    fn bg_source(&self, bg: usize, slot: usize) -> BgSource {
        let gpu = &self.nds.gpu;
        let gpu2d = self.gpu2d();
        let cnt = u32::from(gpu2d.bg_cnt[bg]);
        let (vram, ext_pal) = if self.num == 0 {
            (&gpu.vram_flat_abg, &gpu.vram_flat_abg_ext_pal)
        } else {
            (&gpu.vram_flat_bbg, &gpu.vram_flat_bbg_ext_pal)
        };
        // the base blocks of engine A
        let (tileset, tilemap) = if self.num == 0 {
            ((gpu2d.disp_cnt & 0x0700_0000) >> 8, (gpu2d.disp_cnt & 0x3800_0000) >> 11)
        } else {
            (0, 0)
        };
        BgSource {
            vram: vram.region(),
            tileset: tileset.wrapping_add((cnt & 0x003C) << 12),
            tilemap: tilemap.wrapping_add((cnt & 0x1F00) << 3),
            pal: Palette::at(gpu.palette.region(), if self.num != 0 { 0x400 } else { 0 }),
            ext_pal: (gpu2d.disp_cnt & (1 << 30) != 0)
                .then(|| Palette::at(ext_pal.region(), (slot as u32) << 13)),
        }
    }

    fn draw_bg_text<const MOSAIC: bool, const COLOR256: bool>(&mut self, line: u32, bg: usize) {
        let gpu2d = self.gpu2d();
        let cnt = u32::from(gpu2d.bg_cnt[bg]);
        let mosaic_table = &MOSAIC_TABLE[usize::from(gpu2d.bg_mosaic_size[0] & 0xF)];
        let flag = 0x0100_0000_u32.wrapping_shl(bg as u32);
        let window_bit = 1_u8.wrapping_shl(bg as u32);

        let mut xoff = gpu2d.bg_x_pos[bg];
        let yoff = u32::from(gpu2d.bg_y_pos[bg]).wrapping_add(if cnt & (1 << 6) != 0 {
            gpu2d.bg_mosaic_line
        } else {
            line
        });

        let wide_x_mask = if cnt & (1 << 14) != 0 { 0x100 } else { 0 };

        let slot = if bg < 2 && cnt & 0x2000 != 0 { bg | 2 } else { bg };
        let src = self.bg_source(bg, slot);

        // adjust Y position in tilemap
        let mut tilemap = src.tilemap;
        if cnt & (1 << 15) != 0 {
            tilemap = tilemap.wrapping_add((yoff & 0x1F8) << 3);
            if cnt & (1 << 14) != 0 {
                tilemap = tilemap.wrapping_add((yoff & 0x100) << 3);
            }
        } else {
            tilemap = tilemap.wrapping_add((yoff & 0xF8) << 3);
        }

        let load_tile = |xpos: u32| {
            let addr =
                tilemap.wrapping_add((xpos & 0xF8) >> 2).wrapping_add((xpos & wide_x_mask) << 3);
            let tile = u32::from(unsafe { src.vram.read::<u16>(addr) });
            let y = flip(yoff, tile & (1 << 11) != 0);
            let (pal, row) = if COLOR256 {
                (src.tile_palette(tile), ((tile & 0x03FF) << 6) | (y << 3))
            } else {
                (src.pal.skip((tile & 0xF000) >> 8), ((tile & 0x03FF) << 5) | (y << 2))
            };
            (tile, pal, src.tileset.wrapping_add(row))
        };

        // preload shit as needed
        let (mut tile, mut pal, mut pixels) = load_tile(xoff.into());
        let mut last_xpos = u32::from(xoff);

        for x in 0..256 {
            let xpos = if MOSAIC {
                u32::from(xoff).wrapping_sub(mosaic_table[x].into())
            } else {
                u32::from(xoff)
            };

            if if MOSAIC { xpos >> 3 != last_xpos >> 3 } else { xpos & 0x7 == 0 } {
                (tile, pal, pixels) = load_tile(xpos);
                last_xpos = xpos;
            }

            if self.window_mask[x] & window_bit != 0 {
                let tile_x = flip(xpos, tile & (1 << 10) != 0);
                let color = if COLOR256 {
                    unsafe { src.vram.read::<u8>(pixels.wrapping_add(tile_x)) }
                } else {
                    let two = unsafe { src.vram.read::<u8>(pixels.wrapping_add(tile_x >> 1)) };
                    if tile_x & 0x1 != 0 { two >> 4 } else { two & 0x0F }
                };
                if color != 0 {
                    self.draw_pixel(x, pal.color(color), flag);
                }
            }

            xoff = xoff.wrapping_add(1);
        }
    }

    /// Draws a rotscaled BG, whose color at a point `fetch` gives, if any.
    #[inline(always)]
    fn draw_rotscale<const MOSAIC: bool>(
        &mut self,
        bg: usize,
        fetch: impl Fn(u32, u32) -> Option<u16>,
    ) {
        let gpu2d = self.gpu2d();
        let mosaic_table = &MOSAIC_TABLE[usize::from(gpu2d.bg_mosaic_size[0] & 0xF)];
        let flag = 0x0100_0000_u32.wrapping_shl(bg as u32);
        let window_bit = 1_u8.wrapping_shl(bg as u32);

        let i = bg & 1;
        let rot_a = i32::from(gpu2d.bg_rot_a[i]);
        let rot_c = i32::from(gpu2d.bg_rot_c[i]);
        let mut rot_x = gpu2d.bg_x_ref_internal[i];
        let mut rot_y = gpu2d.bg_y_ref_internal[i];

        for x in 0..256 {
            if self.window_mask[x] & window_bit != 0 {
                let (mut final_x, mut final_y) = (rot_x, rot_y);
                if MOSAIC {
                    let offset = i32::from(mosaic_table[x]);
                    final_x = final_x.wrapping_sub(offset.wrapping_mul(rot_a));
                    final_y = final_y.wrapping_sub(offset.wrapping_mul(rot_c));
                }
                if let Some(color) = fetch(final_x.cast_unsigned(), final_y.cast_unsigned()) {
                    self.draw_pixel(x, color, flag);
                }
            }

            rot_x = rot_x.wrapping_add(rot_a);
            rot_y = rot_y.wrapping_add(rot_c);
        }
    }

    /// Of a BG made of 8x8 tiles: the mask for its coordinates, the shift for
    /// a map row and what coordinates must not have.
    const fn affine_size(cnt: u32) -> (u32, u32, u32) {
        let (coord_mask, y_shift) = match (cnt >> 14) & 0x3 {
            0 => (0x0_7800, 4),
            1 => (0x0_F800, 5),
            2 => (0x1_F800, 6),
            _ => (0x3_F800, 7),
        };
        let overflow_mask = if cnt & (1 << 13) != 0 { 0 } else { !(coord_mask | 0x7FF) };
        (coord_mask, y_shift, overflow_mask)
    }

    fn draw_bg_affine<const MOSAIC: bool>(&mut self, bg: usize) {
        let cnt = u32::from(self.gpu2d().bg_cnt[bg]);
        let src = self.bg_source(bg, bg);
        let (coord_mask, y_shift, overflow_mask) = Self::affine_size(cnt);

        self.draw_rotscale::<MOSAIC>(bg, |x, y| {
            if (x | y) & overflow_mask != 0 {
                return None;
            }
            let map_row = ((y & coord_mask) >> 11).wrapping_shl(y_shift);
            let addr = src.tilemap.wrapping_add(map_row).wrapping_add((x & coord_mask) >> 11);
            let tile = u32::from(unsafe { src.vram.read::<u8>(addr) });

            let pixel = (tile << 6) | (((y >> 8) & 0x7) << 3) | ((x >> 8) & 0x7);
            let color: u8 = unsafe { src.vram.read(src.tileset.wrapping_add(pixel)) };
            (color != 0).then(|| src.pal.color(color))
        });
    }

    fn draw_bg_extended<const MOSAIC: bool>(&mut self, bg: usize) {
        let cnt = u32::from(self.gpu2d().bg_cnt[bg]);
        let src = self.bg_source(bg, bg);

        if cnt & (1 << 7) != 0 {
            // bitmap modes
            let (x_mask, y_mask, y_shift) = match (cnt >> 14) & 0x3 {
                0 => (0x0_7FFF, 0x0_7FFF, 7),
                1 => (0x0_FFFF, 0x0_FFFF, 8),
                2 => (0x1_FFFF, 0x0_FFFF, 9),
                _ => (0x1_FFFF, 0x1_FFFF, 9),
            };
            let (base, direct) = ((cnt & 0x1F00) << 6, cnt & (1 << 2) != 0);
            self.draw_bitmap::<MOSAIC>(bg, &src, base, (x_mask, y_mask, y_shift), direct);
            return;
        }

        // mixed affine/text mode
        let (coord_mask, y_shift, overflow_mask) = Self::affine_size(cnt);

        self.draw_rotscale::<MOSAIC>(bg, |x, y| {
            if (x | y) & overflow_mask != 0 {
                return None;
            }
            let map_row = ((y & coord_mask) >> 11).wrapping_shl(y_shift);
            let map_addr = (map_row | ((x & coord_mask) >> 11)) << 1;
            let tile =
                u32::from(unsafe { src.vram.read::<u16>(src.tilemap.wrapping_add(map_addr)) });

            let tile_x = flip(x >> 8, tile & (1 << 10) != 0);
            let tile_y = flip(y >> 8, tile & (1 << 11) != 0);
            let pixel = ((tile & 0x03FF) << 6) | (tile_y << 3) | tile_x;
            let color: u8 = unsafe { src.vram.read(src.tileset.wrapping_add(pixel)) };
            (color != 0).then(|| src.tile_palette(tile).color(color))
        });
    }

    /// BG is always BG2
    fn draw_bg_large<const MOSAIC: bool>(&mut self) {
        let cnt = u32::from(self.gpu2d().bg_cnt[2]);
        let src = self.bg_source(2, 2);
        let size = match (cnt >> 14) & 0x3 {
            0 => (0x1_FFFF, 0x3_FFFF, 9),  // 512x1024
            1 => (0x3_FFFF, 0x1_FFFF, 10), // 1024x512
            2 => (0x1_FFFF, 0x0_FFFF, 9),  // 512x256
            _ => (0x1_FFFF, 0x1_FFFF, 9),  // 512x512
        };
        self.draw_bitmap::<MOSAIC>(2, &src, 0, size, false);
    }

    /// A bitmap BG at `base`, of direct colors or 256.
    fn draw_bitmap<const MOSAIC: bool>(
        &mut self,
        bg: usize,
        src: &BgSource,
        base: u32,
        (x_mask, y_mask, y_shift): (u32, u32, u32),
        direct: bool,
    ) {
        let wraps = self.gpu2d().bg_cnt[bg] & (1 << 13) != 0;
        let (of_x_mask, of_y_mask) = if wraps { (0, 0) } else { (!x_mask, !y_mask) };

        let offset = move |x: u32, y: u32| {
            (x & of_x_mask == 0 && y & of_y_mask == 0)
                .then(|| ((y & y_mask) >> 8).wrapping_shl(y_shift) | ((x & x_mask) >> 8))
        };
        if direct {
            self.draw_rotscale::<MOSAIC>(bg, |x, y| {
                let addr = base.wrapping_add(offset(x, y)? << 1);
                let color: u16 = unsafe { src.vram.read(addr) };
                (color & 0x8000 != 0).then_some(color & 0x7FFF)
            });
        } else {
            self.draw_rotscale::<MOSAIC>(bg, |x, y| {
                let color: u8 = unsafe { src.vram.read(base.wrapping_add(offset(x, y)?)) };
                (color != 0).then(|| src.pal.color(color))
            });
        }
    }

    // ---- Sprites -----------------------------

    /// apply X mosaic if needed
    /// X mosaic for sprites is applied after all sprites are rendered
    ///
    /// rules:
    /// pixels are processed from left to right
    /// current pixel value is latched if:
    /// - the X mosaic counter is 0
    /// - the current pixel doesn't receive sprite mosaic
    /// - the current pixel receives sprite mosaic and the previous one didn't, or vice versa
    /// - the current BG-relative priority value is lower than the previous one
    fn apply_sprite_mosaic_x(&mut self) {
        let width = self.gpu2d().obj_mosaic_size[0];
        if width == 0 {
            return;
        }

        let mut counter = 0_u8;
        let mut latch = 0;
        for pixel in &mut self.obj_line {
            if counter == 0
                || *pixel & OBJ_MOSAIC == 0
                || latch & OBJ_MOSAIC == 0
                || *pixel & OBJ_BG_PRIO_MASK < latch & OBJ_BG_PRIO_MASK
            {
                latch = *pixel;
            }
            *pixel = latch;
            counter = if counter == width { 0 } else { counter.wrapping_add(1) };
        }
    }

    fn interleave_sprites(&mut self, prio: u32) {
        let attr_mask = (prio << 16) | OBJ_IS_OPAQUE;
        let gpu = &self.nds.gpu;
        let pal = gpu.palette.region();
        let pal_base = if self.num != 0 { 0x600 } else { 0x200 };
        let ext_pal =
            if self.num == 0 { &gpu.vram_flat_aobj_ext_pal } else { &gpu.vram_flat_bobj_ext_pal }
                .region();

        for x in 0..256 {
            let pixel = self.obj_line[x];
            if pixel & OBJ_OPA_PRIO_MASK != attr_mask || self.window_mask[x] & 0x10 == 0 {
                continue;
            }

            let color = if pixel & OBJ_DIRECT_COLOR != 0 {
                (pixel & 0x7FFF) as u16
            } else if pixel & OBJ_STANDARD_PAL != 0 {
                unsafe { pal.read(pal_base | ((pixel & 0xFF) << 1)) }
            } else {
                unsafe { ext_pal.read((pixel & 0xFFF) << 1) }
            };

            self.draw_pixel(x, color, pixel & 0xFF00_0000);
        }
    }

    /// Prepares the sprites of `line`, one line ahead.
    pub fn draw_sprites(&mut self, line: u32) {
        /// Width and height by shape, then size.
        const SIZES: [(i32, i32); 16] = [
            (8, 8),
            (16, 8),
            (8, 16),
            (8, 8),
            (16, 16),
            (32, 8),
            (8, 32),
            (8, 8),
            (32, 32),
            (32, 16),
            (16, 32),
            (8, 8),
            (64, 64),
            (64, 32),
            (32, 64),
            (8, 8),
        ];

        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];

        // the OBJ buffers don't get updated at all if the 2D engine is disabled
        if !gpu2d.enabled {
            return;
        }
        let obj_enable = gpu2d.obj_enable != 0;
        let mosaic_line = gpu2d.obj_mosaic_line;

        if self.num == 0 {
            let dirty =
                gpu.vram_dirty_aobj.derive_state(&gpu.vram_map_aobj.map, &mut gpu.vram_dirty);
            gpu.make_vram_flat_aobj_coherent(&dirty);
        } else {
            let dirty =
                gpu.vram_dirty_bobj.derive_state(&gpu.vram_map_bobj.map, &mut gpu.vram_dirty);
            gpu.make_vram_flat_bobj_coherent(&dirty);
        }

        self.num_sprites = 0;
        self.obj_line.fill(0);
        self.obj_window.fill(0);

        if !obj_enable {
            return;
        }

        for num in 0..128 {
            let attrib = [0, 1, 2].map(|i| self.read_oam((num << 2) | i));

            let kind = (attrib[0] >> 8) & 0x3;
            if kind == 2 {
                continue; // disabled
            }

            let is_window = (attrib[0] >> 10) & 0x3 == 2;

            let (width, height) =
                SIZES[usize::from((attrib[0] >> 14) | ((attrib[1] & 0xC000) >> 12))];
            // double-size rotscale sprite
            let double = u32::from(kind == 3);
            let bound_width = width.wrapping_shl(double);
            let bound_height = height.wrapping_shl(double);

            // TODO checkme (128-tall sprite overflow thing)
            let top = u32::from(attrib[0] & 0xFF);
            let mut ypos = (line.wrapping_sub(top) & 0xFF).cast_signed();
            if ypos >= bound_height {
                continue;
            }

            let xpos = (i32::from(attrib[1]) << 23) >> 23;
            if xpos <= bound_width.wrapping_neg() {
                continue;
            }

            if attrib[0] & (1 << 12) != 0 && !is_window {
                // adjust Y position for sprite mosaic
                // (sprite mosaic does not apply to OBJ-window sprites)
                // a ypos greater than the sprite height means we underflowed, due to OBJMosaicLine being
                // latched before the sprite's top, so we clamp it to 0
                ypos = (mosaic_line.wrapping_sub(top) & 0xFF).cast_signed();
                if ypos >= bound_height {
                    ypos = 0;
                }
            }

            let (size, bound) = ((width, height), (bound_width, bound_height));
            match (kind & 1 != 0, is_window) {
                (true, true) => self.draw_sprite_rotscale::<true>(attrib, bound, size, xpos, ypos),
                (true, false) => {
                    self.draw_sprite_rotscale::<false>(attrib, bound, size, xpos, ypos);
                }
                (false, true) => self.draw_sprite_normal::<true>(attrib, size, xpos, ypos),
                (false, false) => self.draw_sprite_normal::<false>(attrib, size, xpos, ypos),
            }

            self.num_sprites = self.num_sprites.wrapping_add(1);
        }
    }

    /// The `index`th halfword of this engine's OAM.
    #[inline(always)]
    fn read_oam(&self, index: u32) -> u16 {
        self.nds.gpu.read_oam((index << 1) | if self.num != 0 { 0x400 } else { 0 })
    }

    fn obj_vram(&self) -> MemRegion {
        let gpu = &self.nds.gpu;
        if self.num == 0 { &gpu.vram_flat_aobj } else { &gpu.vram_flat_bobj }.region()
    }

    /// `None` is transparent.
    #[inline(always)]
    fn draw_sprite_pixel<const WINDOW: bool>(
        &mut self,
        color: Option<u16>,
        pixel_attr: u32,
        xpos: usize,
    ) {
        if WINDOW {
            if color.is_some() {
                self.obj_window[xpos] = 1;
            }
            return;
        }

        let old = &mut self.obj_line[xpos];
        let old_opaque = *old & OBJ_IS_OPAQUE != 0;
        if let Some(color) = color {
            if !old_opaque || pixel_attr & OBJ_BG_PRIO_MASK < *old & OBJ_BG_PRIO_MASK {
                *old = u32::from(color) | pixel_attr;
            }
        } else if !old_opaque {
            *old &= !(OBJ_MOSAIC | OBJ_BG_PRIO_MASK);
            *old |= pixel_attr & (OBJ_IS_SPRITE | OBJ_MOSAIC | OBJ_BG_PRIO_MASK);
        }
    }

    /// The attributes all of a sprite's pixels have, whatever its colors are.
    const fn sprite_attr<const WINDOW: bool>([attr0, _, attr2]: [u16; 3]) -> u32 {
        let attr = ((attr2 as u32 & 0x0C00) << 6) | OBJ_IS_SPRITE | OBJ_IS_OPAQUE;
        // apply Y mosaic
        if attr0 & (1 << 12) != 0 && !WINDOW { attr | OBJ_MOSAIC } else { attr }
    }

    /// The same for what depends on the color mode of a tiled sprite.
    const fn tile_sprite_attr<const WINDOW: bool>(
        [attr0, _, attr2]: [u16; 3],
        ext_pal: bool,
    ) -> u32 {
        let semitransparent = !WINDOW && (attr0 >> 10) & 0x3 == 1;
        let flag = if semitransparent { 0x8000_0000 } else { 0x1000_0000 };
        let pal = attr2 as u32 & 0xF000;
        if WINDOW {
            flag
        } else if attr0 & (1 << 13) == 0 {
            flag | OBJ_STANDARD_PAL | (pal >> 8) // 16-color
        } else if ext_pal {
            flag | (pal >> 4)
        } else {
            flag | OBJ_STANDARD_PAL
        }
    }

    /// Address and row stride of a bitmap sprite, with its attributes, unless
    /// it is invisible.
    fn bitmap_sprite(&self, attr2: u16, width: u32) -> Option<(u32, u32, u32)> {
        let alpha = u32::from(attr2 >> 12);
        if alpha == 0 {
            return None;
        }
        let attr = 0xC000_0000 | (alpha.wrapping_add(1) << 24);

        let tile = u32::from(attr2 & 0x03FF);
        let disp_cnt = self.gpu2d().disp_cnt;
        let (addr, stride) = match (disp_cnt & 0x40 != 0, disp_cnt & 0x20 != 0) {
            // 'reserved', draws nothing
            (true, true) => return None,
            (true, false) => {
                (tile.wrapping_shl(7_u32.wrapping_add((disp_cnt >> 22) & 0x1)), width << 1)
            }
            (false, true) => (((tile & 0x01F) << 4) | ((tile & 0x3E0) << 7), 256 * 2),
            (false, false) => (((tile & 0x00F) << 4) | ((tile & 0x3F0) << 7), 128 * 2),
        };
        Some((addr, stride, attr))
    }

    /// Address and row stride of a tiled sprite.
    fn tile_sprite(&self, [attr0, _, attr2]: [u16; 3], width: u32) -> (u32, u32) {
        let tile = u32::from(attr2 & 0x03FF);
        let disp_cnt = self.gpu2d().disp_cnt;
        let (tile, stride) = if disp_cnt & (1 << 4) != 0 {
            let double = u32::from(attr0 & 0x2000 != 0);
            (tile.wrapping_shl((disp_cnt >> 20) & 0x3), (width >> 3).wrapping_shl(double))
        } else {
            (tile, 0x20)
        };
        (tile << 5, stride << 5)
    }

    /// The first pixel of the sprite to draw, its place on screen and the end.
    fn visible_part(xpos: i32, width: i32) -> (i32, usize, i32) {
        let end = width.min(256_i32.wrapping_sub(xpos));
        if xpos >= 0 { (0, xpos as usize, end) } else { (xpos.wrapping_neg(), 0, width) }
    }

    fn draw_sprite_rotscale<const WINDOW: bool>(
        &mut self,
        attrib: [u16; 3],
        (bound_width, bound_height): (i32, i32),
        (width, height): (i32, i32),
        xpos: i32,
        ypos: i32,
    ) {
        let params = u32::from((attrib[1] >> 9) & 0x1F) << 4;
        let [rot_a, rot_b, rot_c, rot_d] =
            [3, 7, 11, 15].map(|i| i32::from(self.read_oam(params | i).cast_signed()));

        let mut pixel_attr = Self::sprite_attr::<WINDOW>(attrib);
        let vram = self.obj_vram();

        let (xoff, xpos, end) = Self::visible_part(xpos, bound_width);

        let dx = xoff.wrapping_sub(bound_width >> 1);
        let dy = ypos.wrapping_sub(bound_height >> 1);
        let start = |x: i32, y: i32, size: i32| {
            dx.wrapping_mul(x).wrapping_add(dy.wrapping_mul(y)).wrapping_add(size << 7)
        };
        let mut rot_x = start(rot_a, rot_b, width).cast_unsigned();
        let mut rot_y = start(rot_c, rot_d, height).cast_unsigned();

        let (rot_a, rot_c) = (rot_a.cast_unsigned(), rot_c.cast_unsigned());
        let (width, height) = (width.cast_unsigned(), height.cast_unsigned());

        let mut draw = |this: &mut Self, attr: u32, fetch: &dyn Fn(u32, u32) -> Option<u16>| {
            for (xpos, _) in (xpos..).zip(xoff..end) {
                if rot_x < width << 8 && rot_y < height << 8 {
                    this.draw_sprite_pixel::<WINDOW>(fetch(rot_x, rot_y), attr, xpos);
                }
                rot_x = rot_x.wrapping_add(rot_a);
                rot_y = rot_y.wrapping_add(rot_c);
            }
        };

        if !WINDOW && (attrib[0] >> 10) & 0x3 == 3 {
            let Some((base, stride, attr)) = self.bitmap_sprite(attrib[2], width) else {
                return;
            };
            draw(self, pixel_attr | attr, &|x, y| {
                let offset = (y >> 8).wrapping_mul(stride).wrapping_add((x >> 8) << 1);
                let color: u16 = unsafe { vram.read(base.wrapping_add(offset)) };
                (color & 0x8000 != 0).then_some(color)
            });
            return;
        }

        let (base, stride) = self.tile_sprite(attrib, width);
        pixel_attr |=
            Self::tile_sprite_attr::<WINDOW>(attrib, self.gpu2d().disp_cnt & (1 << 31) != 0);

        if attrib[0] & (1 << 13) != 0 {
            // 256-color
            draw(self, pixel_attr, &|x, y| {
                let row = (y >> 11).wrapping_mul(stride).wrapping_add((y & 0x700) >> 5);
                let offset = row.wrapping_add((x >> 11) << 6).wrapping_add((x & 0x700) >> 8);
                let color: u8 = unsafe { vram.read(base.wrapping_add(offset)) };
                (color != 0).then(|| color.into())
            });
        } else {
            draw(self, pixel_attr, &|x, y| {
                let row = (y >> 11).wrapping_mul(stride).wrapping_add((y & 0x700) >> 6);
                let offset = row.wrapping_add((x >> 11) << 5).wrapping_add((x & 0x700) >> 9);
                let two: u8 = unsafe { vram.read(base.wrapping_add(offset)) };
                let color = if x & 0x100 != 0 { two >> 4 } else { two & 0x0F };
                (color != 0).then(|| color.into())
            });
        }
    }

    fn draw_sprite_normal<const WINDOW: bool>(
        &mut self,
        attrib: [u16; 3],
        (width, height): (i32, i32),
        xpos: i32,
        ypos: i32,
    ) {
        let mut pixel_attr = Self::sprite_attr::<WINDOW>(attrib);
        let vram = self.obj_vram();
        let x_flip = attrib[1] & (1 << 12) != 0;
        let y_flip = attrib[1] & (1 << 13) != 0;

        let y = if y_flip { height.wrapping_sub(1).wrapping_sub(ypos) } else { ypos };
        let y = y.cast_unsigned();

        let (xoff, xpos, end) = Self::visible_part(xpos, width);
        let width = width.cast_unsigned();
        // X within the sprite's graphics
        let columns = (xoff.cast_unsigned()..end.cast_unsigned())
            .map(|x| if x_flip { width.wrapping_sub(1).wrapping_sub(x) } else { x });

        if !WINDOW && (attrib[0] >> 10) & 0x3 == 3 {
            let Some((base, stride, attr)) = self.bitmap_sprite(attrib[2], width) else {
                return;
            };
            let row = base.wrapping_add(y.wrapping_mul(stride));
            for (xpos, x) in (xpos..).zip(columns) {
                let color: u16 = unsafe { vram.read(row.wrapping_add(x << 1)) };
                let color = (color & 0x8000 != 0).then_some(color);
                self.draw_sprite_pixel::<WINDOW>(color, pixel_attr | attr, xpos);
            }
            return;
        }

        let (base, stride) = self.tile_sprite(attrib, width);
        let row = base.wrapping_add((y >> 3).wrapping_mul(stride));
        pixel_attr |=
            Self::tile_sprite_attr::<WINDOW>(attrib, self.gpu2d().disp_cnt & (1 << 31) != 0);

        if attrib[0] & (1 << 13) != 0 {
            // 256-color
            let row = row.wrapping_add((y & 0x7) << 3);
            for (xpos, x) in (xpos..).zip(columns) {
                let offset = ((x >> 3) << 6) | (x & 0x7);
                let color: u8 = unsafe { vram.read(row.wrapping_add(offset)) };
                let color = (color != 0).then(|| color.into());
                self.draw_sprite_pixel::<WINDOW>(color, pixel_attr, xpos);
            }
        } else {
            let row = row.wrapping_add((y & 0x7) << 2);
            for (xpos, x) in (xpos..).zip(columns) {
                let offset = ((x >> 3) << 5) | ((x & 0x7) >> 1);
                let two: u8 = unsafe { vram.read(row.wrapping_add(offset)) };
                let color = if x & 0x1 != 0 { two >> 4 } else { two & 0x0F };
                let color = (color != 0).then(|| color.into());
                self.draw_sprite_pixel::<WINDOW>(color, pixel_attr, xpos);
            }
        }
    }
}

/// A palette color with 6 bits per component, one in each byte.
#[inline(always)]
const fn color_18bit(color: u16) -> u32 {
    let color = color as u32;
    let r = (color & 0x001F) << 1;
    let g = ((color & 0x03E0) >> 4) | ((color & 0x8000) >> 15);
    let b = (color & 0x7C00) >> 9;
    r | (g << 8) | (b << 16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    struct Screen {
        nds: Box<Nds>,
        rend: SoftRenderer2d,
    }

    impl Screen {
        fn new(disp_cnt: u32) -> Self {
            let mut nds = Nds::new_for_test();
            let ptr = nds.test_ptr();
            nds.gpu.gpu2d[0].enabled = true;
            nds.gpu.gpu2d[0].disp_cnt = disp_cnt;
            nds.gpu.gpu2d[0].layer_enable = 0x1F;
            nds.gpu.gpu2d[0].obj_enable = 1;
            nds.gpu.map_vram(0, 0x81); // A: ABG
            nds.gpu.map_vram(1, 0x82); // B: AOBJ
            for color in 0..0x400 {
                nds.gpu.write_palette(color << 1, color as u16);
            }
            Self { nds, rend: SoftRenderer2d::new(0, ptr) }
        }

        /// The topmost pixels' raw values and the final ones.
        fn draw(&mut self, line: u32) -> ([u32; 256], [u32; 256]) {
            let mut dst = [0; 256];
            self.rend.draw_sprites(line);
            self.rend.draw_scanline(line, &[0; 256], &mut dst);
            (*self.rend.bgobj_line.first_chunk().expect("512 long"), dst)
        }
    }

    const fn rgb(color: u16) -> u32 {
        color_18bit(color)
    }

    #[test]
    fn text_bg_flips_and_scrolls() {
        let mut screen = Screen::new(0x100); // mode 0, BG0
        let gpu = &mut screen.nds.gpu;
        gpu.gpu2d[0].layer_enable = 1;
        gpu.gpu2d[0].bg_cnt[0] = 1 << 2; // tiles at 4000
        gpu.arm9_write_vram(0x0600_4020, 0x8765_4321_u32); // tile 1, row 0
        gpu.arm9_write_vram(0x0600_0000, 0x3001_u16);
        gpu.arm9_write_vram(0x0600_0002, 0x2401_u16); // X flipped
        gpu.gpu2d[0].bg_x_pos[0] = 2;

        let (pixels, _) = screen.draw(0);
        let bg = |color: u16| rgb(color) | 0x0100_0000;
        let backdrop = rgb(0) | 0x2000_0000;
        assert_eq!(pixels[0..6], [0x33, 0x34, 0x35, 0x36, 0x37, 0x38].map(bg));
        assert_eq!(pixels[6..14], [0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21].map(bg));
        assert_eq!(pixels[14], backdrop);
    }

    #[test]
    fn affine_bg_scales_and_ends() {
        let mut screen = Screen::new(0x2); // BG2 and 3 affine
        let gpu = &mut screen.nds.gpu;
        gpu.gpu2d[0].layer_enable = 4;
        gpu.gpu2d[0].bg_cnt[2] = 1 << 2;
        gpu.gpu2d[0].bg_rot_a[0] = 0x80; // twice as wide
        gpu.arm9_write_vram(0x0600_4040, 0x0403_0201_u32);
        gpu.arm9_write_vram(0x0600_0000, 0x0101_u16);

        let (pixels, _) = screen.draw(0);
        let bg = |color: u16| rgb(color) | 0x0400_0000;
        assert_eq!(pixels[0..4], [1, 1, 2, 2].map(bg));
        assert_eq!(pixels[16..20], [1, 1, 2, 2].map(bg));
        assert_eq!(pixels[8] >> 24, 0x20);

        // beyond the 128 pixels, unless it wraps
        screen.nds.gpu.gpu2d[0].bg_x_ref_internal[0] = 128 << 8;
        assert_eq!(screen.draw(0).0[0] >> 24, 0x20);
        screen.nds.gpu.gpu2d[0].bg_cnt[2] |= 1 << 13;
        assert_eq!(screen.draw(0).0[0], bg(1));
    }

    #[test]
    fn sprites_flip_clip_and_blend() {
        let mut screen = Screen::new(0x1010); // 1D tiles, OBJ on
        let gpu = &mut screen.nds.gpu;
        gpu.arm9_write_vram(0x0640_0020, 0x8765_4321_u32);
        // the others off
        for num in 1..128 {
            gpu.write_oam(num << 3, 0x0200_u16);
        }
        gpu.write_oam(0, 0x0405_u16); // 8x8 at Y 5, semitransparent
        gpu.write_oam(2, 0x11FD_u16); // X -3, flipped
        gpu.write_oam(4, 0x2001_u16);
        let gpu2d = &mut gpu.gpu2d[0];
        gpu2d.blend_cnt = 0x2000; // over the backdrop
        (gpu2d.eva, gpu2d.evb) = (8, 8);

        let (pixels, dst) = screen.draw(5);
        let obj = |color: u16| rgb(0x120 | color);
        assert_eq!(pixels[..5], [5, 4, 3, 2, 1].map(|color| obj(color) | 0x8000_0000));
        assert_eq!(pixels[5] >> 24, 0x20);
        assert_eq!(dst[0] & 0xFF, 5, "half of 10");
        assert_eq!(screen.draw(4).0[0] >> 24, 0x20);
        assert_eq!(screen.rend.num_sprites, 0);
    }

    #[test]
    fn rotscale_sprite_is_centered() {
        let mut screen = Screen::new(0x1010);
        let gpu = &mut screen.nds.gpu;
        for num in 0..128 {
            gpu.write_oam(num << 3, 0x0200_u16);
        }
        for addr in (0x0640_0000..0x0640_0020).step_by(4) {
            gpu.arm9_write_vram(addr, 0x1111_1111_u32);
        }
        gpu.write_oam(0, 0x0300_u16); // double size, parameters 0
        gpu.write_oam(2, 100_u16);
        gpu.write_oam(4, 0_u16);
        for (param, val) in [0x100_u16, 0, 0, 0x100].into_iter().enumerate() {
            gpu.write_oam(((param as u32) << 3) | 6, val);
        }
        let drawn = |screen: &mut Screen, line| {
            let (pixels, _) = screen.draw(line);
            let mut xs = (0..256).filter(|x| pixels[*x] >> 24 == 0x10);
            (xs.next(), xs.next_back())
        };
        assert_eq!(drawn(&mut screen, 3), (None, None));
        assert_eq!(drawn(&mut screen, 4), (Some(104), Some(111)));
        assert_eq!(drawn(&mut screen, 11), (Some(104), Some(111)));
        assert_eq!(drawn(&mut screen, 12), (None, None));
    }
}
