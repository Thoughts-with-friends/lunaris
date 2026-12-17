//! `GPU_Soft.cpp`: the software renderer, writing whole scanlines to RAM.
//!
//! ```text
//!   SoftRenderer3d ──output 3D──► SoftRenderer2d (A) ──► output_2d[0] ─► brightness ─► framebuffer
//!        │                        SoftRenderer2d (B) ──► output_2d[1] ─► brightness ─►     "
//!        └────────────────────────────┴──► display capture ──► VRAM
//! ```

use crate::{
    gpu::{DIRTY_SHIFT, Renderer, RendererSettings},
    gpu_color_op::{color_brightness_down, color_brightness_up},
    gpu2d_soft::SoftRenderer2d,
    gpu3d_soft::SoftRenderer3d,
    mem::boxed_array,
    nds::NdsPtr,
};

type Frame = Box<[u32; 256 * 192]>;

pub struct SoftRenderer {
    nds: NdsPtr,
    /// Two of each top and bottom.
    framebuffer: [[Frame; 2]; 2],
    back_buffer: usize,

    output_2d: [[u32; 256]; 2],

    rend_2d: [SoftRenderer2d; 2],
    rend_3d: SoftRenderer3d,
}

impl SoftRenderer {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        let screens = || [boxed_array(0), boxed_array(0)];
        Self {
            nds,
            framebuffer: [screens(), screens()],
            back_buffer: 0,
            output_2d: [[0; 256]; 2],
            rend_2d: [SoftRenderer2d::new(0, nds), SoftRenderer2d::new(1, nds)],
            rend_3d: SoftRenderer3d::new(nds),
        }
    }

    fn clear_framebuffers(&mut self) {
        for frame in self.framebuffer.iter_mut().flatten() {
            frame.fill(0);
        }
    }

    fn draw_scanline_a(&self, line: usize, dst: &mut [u32; 256]) {
        let gpu = &self.nds.gpu;
        let disp_cnt = gpu.gpu2d[0].disp_cnt;
        match (disp_cnt >> 16) & 0x3 {
            0 => return dst.fill(0x3F_3F3F), // screen off
            1 => *dst = self.output_2d[0],   // regular display
            2 => {
                // VRAM display
                let bank = ((disp_cnt >> 18) & 0x3) as usize;
                if gpu.vram_map_lcdc & 1_u32.wrapping_shl(bank as u32) != 0 {
                    let pixels = &gpu.vram[bank].bytes()[line << 9..];
                    for (dst, color) in dst.iter_mut().zip(pixels.as_chunks().0) {
                        *dst = direct_color(u16::from_le_bytes(*color));
                    }
                } else {
                    dst.fill(0);
                }
            }
            _ => {
                // FIFO display
                for (dst, color) in dst.iter_mut().zip(gpu.disp_fifo_buffer) {
                    *dst = direct_color(color);
                }
            }
        }
        apply_master_brightness(gpu.master_brightness[0], dst);
    }

    fn draw_scanline_b(&self, dst: &mut [u32; 256]) {
        let gpu = &self.nds.gpu;
        if gpu.gpu2d[1].disp_cnt & (1 << 16) == 0 {
            return dst.fill(0xFF3F_3F3F); // screen off
        }
        *dst = self.output_2d[1];
        apply_master_brightness(gpu.master_brightness[1], dst);
    }

    fn do_capture(&mut self, line: u32, output_3d: &[u32; 256]) {
        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let cnt = gpu.capture_cnt;

        let (width, height) = match (cnt >> 20) & 0x3 {
            0 => (128, 128),
            size => (256, size << 6),
        };
        if line >= height {
            return;
        }

        let dst_bank = ((cnt >> 16) & 0x3) as usize;
        if gpu.vram_map_lcdc & 1_u32.wrapping_shl(dst_bank as u32) == 0 {
            return;
        }
        let dst_addr = (((cnt >> 18) & 0x3) << 14).wrapping_add(line.wrapping_mul(width)) & 0xFFFF;

        let src_a = if cnt & (1 << 24) != 0 { output_3d } else { &self.output_2d[0] };

        // of the same bank, possibly
        let mut src_b = [0; 256];
        let has_b = if cnt & (1 << 25) != 0 {
            src_b = gpu.disp_fifo_buffer;
            true
        } else {
            let disp_cnt = gpu.gpu2d[0].disp_cnt;
            let bank = ((disp_cnt >> 18) & 0x3) as usize;
            let mapped = gpu.vram_map_lcdc & 1_u32.wrapping_shl(bank as u32) != 0;
            if mapped {
                let mut offset = line << 8;
                if (disp_cnt >> 16) & 0x3 != 2 {
                    offset = offset.wrapping_add(((cnt >> 26) & 0x3) << 14);
                }
                let pixels = &gpu.vram[bank].bytes()[((offset & 0xFFFF) << 1) as usize..];
                for (color, bytes) in src_b.iter_mut().zip(pixels.as_chunks().0) {
                    *color = u16::from_le_bytes(*bytes);
                }
            }
            mapped
        };

        // melonDS does not wrap this
        gpu.vram_dirty[dst_bank].set((dst_addr << 1) >> DIRTY_SHIFT);

        let bytes = &mut gpu.vram[dst_bank].bytes_mut()[(dst_addr << 1) as usize..];
        let dst = bytes.as_chunks_mut().0.iter_mut().take(width as usize);
        let mode = (cnt >> 29) & 0x3;
        // checkme
        let eva = if mode == 0 { 16 } else { (cnt & 0x1F).min(16) };
        let evb = if has_b { ((cnt >> 8) & 0x1F).min(16) } else { 0 };
        for ((dst, a), b) in dst.zip(src_a).zip(src_b) {
            *dst = match mode {
                0 => capture_color(*a), // source A
                1 => b,                 // source B
                _ => capture_blend(capture_color(*a), b, eva, evb),
            }
            .to_le_bytes();
        }
    }
}

/// A 15-bit color with 6 bits per component; 0 stays 0.
const fn direct_color(color: u16) -> u32 {
    let color = color as u32;
    ((color & 0x001F) << 1) | ((color & 0x03E0) << 4) | ((color & 0x7C00) << 7)
}

/// The inverse, with bit 15 for a nonzero alpha.
const fn capture_color(val: u32) -> u16 {
    let alpha = if val >> 24 != 0 { 0x8000 } else { 0 };
    (((val >> 1) & 0x1F) | ((val >> 4) & 0x3E0) | ((val >> 7) & 0x7C00) | alpha) as u16
}

fn capture_blend(a: u16, b: u16, eva: u32, evb: u32) -> u16 {
    let alpha_a = u32::from(a >> 15);
    let alpha_b = u32::from(b >> 15);
    let (weight_a, weight_b) = (alpha_a.wrapping_mul(eva), alpha_b.wrapping_mul(evb));
    let mix = |shift: u32| {
        let a = u32::from(a.wrapping_shr(shift) & 0x1F).wrapping_mul(weight_a);
        let b = u32::from(b.wrapping_shr(shift) & 0x1F).wrapping_mul(weight_b);
        (a.wrapping_add(b).wrapping_add(8) >> 4).min(0x1F).wrapping_shl(shift)
    };
    let alpha = u32::from(weight_a | weight_b != 0);
    (mix(0) | mix(5) | mix(10) | (alpha << 15)) as u16
}

fn apply_master_brightness(reg: u16, dst: &mut [u32; 256]) {
    let factor = u32::from(reg & 0x1F).min(16);
    match reg >> 14 {
        1 => {
            for color in dst {
                *color = color_brightness_up(*color, factor, 0x0);
            }
        }
        2 => {
            for color in dst {
                *color = color_brightness_down(*color, factor, 0xF);
            }
        }
        _ => {}
    }
}

/// convert to 32-bit BGRA
/// note: 32-bit RGBA would be more straightforward, but
/// BGRA seems to be more compatible (Direct2D soft, cairo...)
fn expand_color(dst: &mut [u32; 256]) {
    for color in dst {
        let r = (*color << 18) & 0xFC_0000;
        let g = (*color << 2) & 0x00_FC00;
        let b = (*color >> 14) & 0x00_00FC;
        let bgr = r | g | b;
        *color = bgr | ((bgr & 0xC0_C0C0) >> 6) | 0xFF00_0000;
    }
}

impl Renderer for SoftRenderer {
    fn init(&mut self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.clear_framebuffers();
        for rend in &mut self.rend_2d {
            rend.reset();
        }
        self.rend_3d.reset();
    }

    fn stop(&mut self) {
        self.clear_framebuffers();
    }

    fn pre_savestate(&mut self) {
        if self.rend_3d.is_threaded() {
            self.rend_3d.setup_render_thread();
        }
    }

    fn post_savestate(&mut self) {
        if self.rend_3d.is_threaded() {
            self.rend_3d.enable_render_thread();
        }
    }

    fn set_render_settings(&mut self, settings: &RendererSettings) {
        self.rend_3d.set_threaded(settings.threaded);
    }

    fn draw_scanline(&mut self, line: u32) {
        let nds = self.nds;
        let (mut dst_a, mut dst_b) = ([0; 256], [0; 256]);

        // the position used for drawing operations is based on VCOUNT
        let vcount = u32::from(nds.gpu.vcount);
        if vcount < 192 {
            // retrieve 3D output
            let output_3d = *self.rend_3d.get_line(vcount);

            // draw BG/OBJ layers
            for (rend, output) in self.rend_2d.iter_mut().zip(&mut self.output_2d) {
                rend.draw_scanline(vcount, &output_3d, output);
            }

            // draw the final screen output
            self.draw_scanline_a(vcount as usize, &mut dst_a);
            self.draw_scanline_b(&mut dst_b);

            // perform display capture if enabled
            if nds.gpu.capture_enable {
                self.do_capture(vcount, &output_3d);
            }
        } else {
            // if scanlines outside VCOUNT range 0..191 were to be visible, fill them white
            // this may happen if VCOUNT is written to during active display
            // the actual hardware behavior depends on the screen model, and suggests that
            // no video signal is output for such scanlines
            dst_a.fill(0x3F_3F3F);
            dst_b.fill(0x3F_3F3F);
        }

        if nds.gpu.screens_enabled {
            // expand the color from 6-bit to 8-bit
            expand_color(&mut dst_a);
            expand_color(&mut dst_b);
        } else {
            // if the screens are disabled: fill the framebuffer black
            dst_a.fill(0xFF00_0000);
            dst_b.fill(0xFF00_0000);
        }

        let a_is_top = nds.gpu.screen_swap;
        let frames = &mut self.framebuffer[self.back_buffer];
        let offset = (line << 8) as usize;
        for (screen, dst) in [(usize::from(!a_is_top), dst_a), (usize::from(a_is_top), dst_b)] {
            frames[screen][offset..][..256].copy_from_slice(&dst);
        }
    }

    fn draw_sprites(&mut self, line: u32) {
        for rend in &mut self.rend_2d {
            rend.draw_sprites(line);
        }
    }

    fn start_3d_rendering(&mut self) {
        self.rend_3d.render_frame();
    }

    fn finish_3d_rendering(&mut self) {
        self.rend_3d.finish_rendering();
    }

    fn restart_3d_rendering(&mut self) {
        self.rend_3d.restart_frame();
    }

    // captures go straight to VRAM
    fn alloc_capture(&mut self, _bank: u32, _start: u32, _len: u32) {}
    fn sync_vram_capture(&mut self, _bank: u32, _start: u32, _len: u32, _complete: bool) {}

    fn framebuffers(&self) -> Option<[&[u32]; 2]> {
        let [top, bottom] = &self.framebuffer[self.back_buffer ^ 1];
        Some([&top[..], &bottom[..]])
    }

    fn swap_buffers(&mut self) {
        self.back_buffer ^= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    #[test]
    fn capture_blends_and_clamps() {
        assert_eq!(capture_color(0x1F3E_2010), 0x8000 | 0x1F << 10 | 0x10 << 5 | 8);
        assert_eq!(capture_blend(0x801F, 0x801F, 16, 16), 0x801F);
        assert_eq!(capture_blend(0x8010, 0x0010, 8, 8), 0x8008, "B is transparent");
        assert_eq!(capture_blend(0x8010, 0x0010, 0, 8), 0);
    }

    #[test]
    fn vram_display_and_capture() {
        let mut nds = Nds::new_for_test();
        let mut rend = SoftRenderer::new(nds.test_ptr());
        let gpu = &mut nds.gpu;
        gpu.screens_enabled = true;
        gpu.screen_swap = true;
        gpu.map_vram(1, 0x80);
        gpu.map_vram(2, 0x80);
        gpu.arm9_write_vram(0x0682_0202, 0x7FFF_u16); // line 1, X 1
        gpu.arm9_write_vram(0x0682_0204, 0x801F_u16);
        gpu.gpu2d[0].disp_cnt = 0x6_0000; // VRAM B
        gpu.vcount = 1;
        // source B, 256x64, to bank C + 8000
        gpu.capture_cnt = 1 << 31 | 1 << 29 | 1 << 20 | 1 << 18 | 2 << 16;
        gpu.capture_enable = true;
        rend.draw_scanline(1);
        rend.swap_buffers();

        let [top, bottom] = rend.framebuffers().expect("in RAM");
        assert_eq!(top[256..260], [0xFF00_0000, 0xFFFB_FBFB, 0xFFFB_0000, 0xFF00_0000]);
        assert_eq!(bottom[256], 0xFFFF_FFFF, "off");
        assert_eq!(nds.gpu.arm9_read_vram::<u32>(0x0684_8202), 0x801F_7FFF);
    }
}
