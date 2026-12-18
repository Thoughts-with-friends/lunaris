//! `GPU_OpenGL.cpp`: the renderer that leaves its pictures in OpenGL textures.
//!
//! ```text
//!   GlRenderer3d or
//!   ComputeRenderer3d ──► 3D picture ─┬─► GlRenderer2d (A, B) ──► final pass ──► output (top, bottom)
//!        ▲                       │           ▲      │
//!        └── display captures ◄──┴───────────┼──────┘
//!                  │                         │
//!                  └─────────────────────────┘ also used as textures, BG and OBJ;
//!                    written back to VRAM only when the console reads them there
//! ```
//!
//! # Context
//!
//! Everything here is drawn in the context of the front end, which has to be
//! current whenever the console runs, and when the renderer is dropped. What it
//! finds changed afterwards: the bound program, buffers, vertex array, textures
//! and samplers' units, framebuffers, the viewport, masks and tests.
//! [`GlRenderer::unbind`] leaves the default framebuffer and the default masks.

use std::{num::NonZeroU32, sync::Arc};

use glow::HasContext;

use crate::{
    gpu::{DIRTY_SHIFT, Renderer, RendererSettings},
    gpu2d_opengl::GlRenderer2d,
    gpu3d_compute::ComputeRenderer3d,
    gpu3d_opengl::GlRenderer3d,
    logging::error,
    nds::{Nds, NdsPtr},
    opengl_support::{
        GlObjects, Pod, RGB5_A1, RGBA, alloc_2d, alloc_array, attach_layers, attach_texture,
        bind_texture, bytes_of, color_mask, disable_tests_and_blending, draw_to, update_uniforms,
    },
};

/// How far the picture can be scaled.
pub const MAX_SCALE: i32 = 16;

const LINES: u32 = 192;

// uniform buffer bindings
const FINAL_PASS_CONFIG: u32 = 30;
const CAPTURE_CONFIG: u32 = 31;

#[derive(Clone, Copy)]
#[repr(C)]
struct FinalPassConfig {
    screen_swap: [u32; LINES as usize],
    scale_factor: u32,
    aux_layer: u32,
    /// Of engines A and B, as the next two.
    disp_mode: [u32; 2],
    bright_mode: [u32; 2],
    bright_factor: [u32; 2],
    aux_color_factor: f32,
    _pad: [u32; 3],
}
unsafe impl Pod for FinalPassConfig {}

impl FinalPassConfig {
    const NEW: Self = Self {
        screen_swap: [0; LINES as usize],
        scale_factor: 0,
        aux_layer: 0,
        disp_mode: [0; 2],
        bright_mode: [0; 2],
        bright_factor: [0; 2],
        aux_color_factor: 0.0,
        _pad: [0; 3],
    };
}

#[derive(Clone, Copy)]
#[repr(C)]
struct CaptureConfig {
    inv_capture_size: [f32; 2],
    src_a_layer: u32,
    src_b_layer: u32,
    src_b_offset: u32,
    dst_mode: u32,
    blend_factors: [u32; 2],
    src_a_offset: [f32; LINES as usize],
    src_b_color_factor: f32,
    _pad: [u32; 3],
}
unsafe impl Pod for CaptureConfig {}

impl CaptureConfig {
    const NEW: Self = Self {
        inv_capture_size: [0.0; 2],
        src_a_layer: 0,
        src_b_layer: 0,
        src_b_offset: 0,
        dst_mode: 0,
        blend_factors: [0; 2],
        src_a_offset: [0.0; LINES as usize],
        src_b_color_factor: 0.0,
        _pad: [0; 3],
    };
}

/// What the parts of the renderer know of each other.
pub struct Shared {
    /// The finished 3D picture.
    pub output_3d: glow::Texture,
    /// The finished pictures of engines A and B.
    output_2d: [glow::Texture; 2],
    /// Captures of 128x128, a layer per block.
    pub capture_128: glow::Texture,
    /// The larger ones, a layer per bank.
    pub capture_256: glow::Texture,
    /// A register changed that takes effect after the 2D engines.
    pub need_partial_render: bool,
    rect_vertices: glow::VertexArray,
}

impl Shared {
    /// Covers the viewport, with positions of 0 to 1.
    pub fn draw_rect(&self, gl: &glow::Context) {
        unsafe {
            gl.bind_vertex_array(Some(self.rect_vertices));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }
}

/// The registers the lines collected so far were set up with.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Registers {
    /// Of engines A and B, as the next one.
    disp_cnt: [u32; 2],
    master_brightness: [u16; 2],
    capture_cnt: u32,
}

impl Registers {
    const fn disp_mode_a(&self) -> u32 {
        (self.disp_cnt[0] >> 16) & 0x3
    }

    /// The bank for VRAM display and capture.
    const fn vram_bank(&self) -> u32 {
        (self.disp_cnt[0] >> 18) & 0x3
    }
}

/// `Rend3D`: the regular renderer, or the compute one (`IsCompute`).
enum Renderer3d {
    Gl(Box<GlRenderer3d>),
    Compute(Box<ComputeRenderer3d>),
}

impl Renderer3d {
    const fn output(&self) -> glow::Texture {
        match self {
            Self::Gl(rend) => rend.output,
            Self::Compute(rend) => rend.output,
        }
    }

    fn reset(&mut self) {
        match self {
            Self::Gl(rend) => rend.reset(),
            Self::Compute(rend) => rend.reset(),
        }
    }

    fn set_render_settings(&mut self, scale: i32, settings: &RendererSettings) {
        match self {
            Self::Gl(rend) => rend.set_render_settings(scale, settings.better_polygons),
            Self::Compute(rend) => rend.set_render_settings(scale, settings.hires_coordinates),
        }
    }

    fn render_frame(&mut self, shared: &Shared) {
        match self {
            Self::Gl(rend) => rend.render_frame(shared),
            Self::Compute(rend) => rend.render_frame(shared),
        }
    }
}

pub struct GlRenderer {
    nds: NdsPtr,
    rend_2d: [GlRenderer2d; 2],
    rend_3d: Renderer3d,
    shared: Shared,

    objects: GlObjects,
    scale: i32,

    final_pass_config: FinalPassConfig,
    final_pass_shader: glow::Program,
    final_pass_buffer: glow::Buffer,
    final_pass_vertices: glow::VertexArray,
    /// The finished screens, top and bottom as layers.
    output: [(glow::Framebuffer, glow::Texture); 2],
    back_buffer: usize,

    /// aux input (VRAM and mainmem FIFO)
    aux_texture: glow::Texture,
    aux_vram: Box<[u16; 256 * 256]>,
    aux_fifo: Box<[u16; 256 * LINES as usize]>,
    aux_vram_used: bool,
    aux_fifo_used: bool,
    /// The capture to use instead of `aux_vram`, as bank << 2 | first block.
    aux_vram_capture: Option<u32>,

    capture_config: CaptureConfig,
    capture_shader: glow::Program,
    capture_buffer: glow::Buffer,
    capture_vertex_buffer: glow::Buffer,
    capture_vertices: glow::VertexArray,
    capture_256_framebuffers: [glow::Framebuffer; 4],
    capture_128_framebuffers: [glow::Framebuffer; 16],
    /// texture/fb for display capture VRAM input
    capture_vram: (glow::Framebuffer, glow::Texture),

    downscale_shader: glow::Program,
    downscale_input_layer: Option<glow::UniformLocation>,
    sync_framebuffer: glow::Framebuffer,

    registers: Registers,
    /// The first lines not drawn yet to the output and the capture.
    last_line: u32,
    last_capture_line: u32,
}

impl GlRenderer {
    /// # Errors
    ///
    /// If the context cannot do what is needed, with its message.
    /// With `compute`, the 3D scene comes from compute shaders, which need
    /// OpenGL 4.3.
    pub fn new(nds: &mut Nds, gl: &Arc<glow::Context>, compute: bool) -> Result<Self, String> {
        let nds = nds.gpu.nds();
        let mut objects = GlObjects::new(Arc::clone(gl));

        let final_pass_shader = objects.program(
            "2DFinalPassShader",
            [
                include_str!("opengl_shaders/final_pass.vert"),
                include_str!("opengl_shaders/final_pass.frag"),
            ],
            &["vPosition"],
            &["oTopColor", "oBottomColor"],
        )?;
        let samplers = ["MainInputTexA", "MainInputTexB", "AuxInputTex"];
        objects.set_samplers(final_pass_shader, &samplers);
        objects.bind_block(final_pass_shader, "ubFinalPassConfig", FINAL_PASS_CONFIG);

        let capture_shader = objects.program(
            "2DCaptureShader",
            [
                include_str!("opengl_shaders/capture.vert"),
                include_str!("opengl_shaders/capture.frag"),
            ],
            &["vPosition", "vTexcoord"],
            &["oColor"],
        )?;
        objects.set_samplers(capture_shader, &["InputTexA", "InputTexB"]);
        objects.bind_block(capture_shader, "ubCaptureConfig", CAPTURE_CONFIG);

        let downscale_shader = objects.program(
            "2DCaptureDownscaleShader",
            [
                include_str!("opengl_shaders/capture_downscale.vert"),
                include_str!("opengl_shaders/capture_downscale.frag"),
            ],
            &["vPosition"],
            &["oColor"],
        )?;
        objects.set_samplers(downscale_shader, &["InputTex"]);
        let downscale_input_layer =
            unsafe { gl.get_uniform_location(downscale_shader, "uInputLayer") };

        // two triangles for a rectangle
        let mut rectangle = |vertices: [f32; 12]| {
            objects.buffer(glow::ARRAY_BUFFER)?;
            let array = objects.vertex_array()?;
            unsafe {
                let vertices = bytes_of(&vertices);
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertices, glow::STATIC_DRAW);
                gl.enable_vertex_attrib_array(0); // position
                gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            }
            Ok::<_, String>(array)
        };
        let rect_vertices =
            rectangle([0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0])?;
        let final_pass_vertices =
            rectangle([-1.0, 1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0])?;

        // capture vertex data: 2x position, 2x texcoord
        let capture_vertex_buffer = objects.buffer(glow::ARRAY_BUFFER)?;
        let capture_vertices = objects.vertex_array()?;
        unsafe {
            gl.buffer_data_size(glow::ARRAY_BUFFER, 2 * 6 * 8, glow::STREAM_DRAW);
            for (location, offset) in [(0, 0), (1, 4)] {
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_i32(location, 2, glow::SHORT, 8, offset);
            }
        }

        let aux_texture = objects.texture(glow::TEXTURE_2D_ARRAY, glow::REPEAT)?;
        alloc_array(gl, aux_texture, RGB5_A1, [256, 256, 2]);
        let sync_texture = objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?;
        alloc_2d(gl, sync_texture, RGB5_A1, [256, 256]);
        let sync_framebuffer = objects.framebuffer()?;
        attach_texture(gl, sync_framebuffer, sync_texture);

        // sized by the scale
        let mut output = || {
            let texture = objects.texture(glow::TEXTURE_2D_ARRAY, glow::CLAMP_TO_EDGE)?;
            Ok::<_, String>((objects.framebuffer()?, texture))
        };
        let output = [output()?, output()?];
        let capture_256 = objects.texture(glow::TEXTURE_2D_ARRAY, glow::REPEAT)?;
        let capture_128 = objects.texture(glow::TEXTURE_2D_ARRAY, glow::REPEAT)?;
        let vram = objects.texture(glow::TEXTURE_2D_ARRAY, glow::REPEAT)?;
        let capture_vram = (objects.framebuffer()?, vram);
        let capture_256_framebuffers = objects.framebuffers()?;
        let capture_128_framebuffers = objects.framebuffers()?;

        let rend_2d_a = GlRenderer2d::new(0, nds, Arc::clone(gl), None)?;
        let rend_2d_b = GlRenderer2d::new(1, nds, Arc::clone(gl), Some(&rend_2d_a))?;
        let rend_3d = if compute {
            Renderer3d::Compute(Box::new(ComputeRenderer3d::new(nds, Arc::clone(gl))?))
        } else {
            Renderer3d::Gl(Box::new(GlRenderer3d::new(nds, Arc::clone(gl))?))
        };

        let ret = Self {
            nds,
            shared: Shared {
                output_3d: rend_3d.output(),
                output_2d: [rend_2d_a.output, rend_2d_b.output],
                capture_128,
                capture_256,
                need_partial_render: false,
                rect_vertices,
            },
            rend_2d: [rend_2d_a, rend_2d_b],
            rend_3d,
            scale: 0,
            final_pass_config: FinalPassConfig::NEW,
            final_pass_shader,
            final_pass_buffer: objects.uniform_buffer::<FinalPassConfig>()?,
            final_pass_vertices,
            output,
            back_buffer: 0,
            aux_texture,
            aux_vram: crate::mem::boxed_array(0),
            aux_fifo: crate::mem::boxed_array(0),
            aux_vram_used: false,
            aux_fifo_used: false,
            aux_vram_capture: None,
            capture_config: CaptureConfig::NEW,
            capture_shader,
            capture_buffer: objects.uniform_buffer::<CaptureConfig>()?,
            capture_vertex_buffer,
            capture_vertices,
            capture_256_framebuffers,
            capture_128_framebuffers,
            capture_vram,
            downscale_shader,
            downscale_input_layer,
            sync_framebuffer,
            registers: Registers::default(),
            last_line: 0,
            last_capture_line: 0,
            objects,
        };
        Self::unbind(gl);
        Ok(ret)
    }

    /// Leaves the context as another user of it would expect to find it.
    pub fn unbind(gl: &glow::Context) {
        disable_tests_and_blending(gl);
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.stencil_mask(u32::MAX);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    fn set_scale(&mut self, scale: i32) {
        if scale == self.scale {
            return;
        }
        self.scale = scale;

        let gl = &self.objects.gl;
        let [w256, w192, w128] = [256, 192, 128].map(|size: i32| size.wrapping_mul(scale));
        let Shared { capture_256, capture_128, .. } = self.shared;

        alloc_array(gl, capture_256, RGBA, [w256, w256, 4]);
        for (layer, framebuffer) in (0..).zip(self.capture_256_framebuffers) {
            attach_layers(gl, framebuffer, capture_256, layer..layer.wrapping_add(1));
        }
        alloc_array(gl, capture_128, RGBA, [w128, w128, 16]);
        for (layer, framebuffer) in (0..).zip(self.capture_128_framebuffers) {
            attach_layers(gl, framebuffer, capture_128, layer..layer.wrapping_add(1));
        }

        let (framebuffer, texture) = self.capture_vram;
        alloc_array(gl, texture, RGBA, [w256, w256, 1]);
        attach_layers(gl, framebuffer, texture, 0..1);

        for (framebuffer, texture) in self.output {
            alloc_array(gl, texture, RGBA, [w256, w192, 2]);
            attach_layers(gl, framebuffer, texture, 0..2);
            unsafe {
                color_mask(gl, 0, 0xF);
                color_mask(gl, 1, 0xF);
                gl.disable(glow::SCISSOR_TEST);
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
        unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
    }

    /// Collects what the output and the capture need of VRAM and FIFO.
    fn read_aux_input(&mut self, line: u32) {
        let gpu = &self.nds.gpu;
        let cnt = self.registers.capture_cnt;
        let mode = self.registers.disp_mode_a();
        let captures_b = gpu.capture_enable && (cnt >> 29) & 0x3 != 0;
        let b_is_fifo = cnt & (1 << 25) != 0;
        let row = line << 8;

        if mode == 2 || (captures_b && !b_is_fifo) {
            self.aux_vram_used = true;

            let offset = if mode == 2 { 0 } else { ((cnt >> 26) & 0x3) << 14 };
            let offset = (row.wrapping_add(offset) & 0xFFFF) as usize;
            let dst = &mut self.aux_vram[offset..][..256];

            let bank = self.registers.vram_bank();
            if gpu.vram_map_lcdc & 1_u32.wrapping_shl(bank) != 0 {
                let bytes = &gpu.vram[bank as usize].bytes()[offset << 1..];
                for (dst, bytes) in dst.iter_mut().zip(bytes.as_chunks().0) {
                    *dst = u16::from_le_bytes(*bytes);
                }
            } else {
                dst.fill(0);
            }
        }

        if mode == 3 || (captures_b && b_is_fifo) {
            self.aux_fifo_used = true;
            self.aux_fifo[row as usize..][..256].copy_from_slice(&gpu.disp_fifo_buffer);
        }
    }

    fn upload_aux_input(&self, layer: i32, height: i32, texels: &[u16]) {
        let [_, format, ty] = RGB5_A1;
        let pixels = glow::PixelUnpackData::Slice(Some(bytes_of(texels)));
        unsafe {
            let target = glow::TEXTURE_2D_ARRAY;
            let gl = &self.objects.gl;
            gl.tex_sub_image_3d(target, 0, 0, 0, layer, 256, height, 1, format, ty, pixels);
        }
    }

    /// Draws the output up to line `end`.
    fn render_screen(&mut self, end: u32) {
        let first = self.last_line;
        if first >= end {
            return;
        }
        let nds = self.nds;
        let gpu = &nds.gpu;
        let gl = Arc::clone(&self.objects.gl);

        disable_tests_and_blending(&gl);
        color_mask(&gl, 0, 0xF);
        color_mask(&gl, 1, 0xF);
        let width = self.scale.wrapping_mul(256);
        let (framebuffer, _) = self.output[self.back_buffer];
        draw_to(&gl, framebuffer, [width, self.scale.wrapping_mul(LINES as i32)]);
        // TODO: adjust incoming vertices instead of doing this?
        let [y0, y1] = [first, end].map(|line| line.cast_signed().wrapping_mul(self.scale));
        unsafe {
            gl.depth_mask(false);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, y0, width, y1.wrapping_sub(y0));
        }

        let Registers { disp_cnt, master_brightness, .. } = self.registers;
        let mode = self.registers.disp_mode_a();

        let bank = self.registers.vram_bank();
        self.aux_vram_capture = (self.aux_vram_used
            && gpu.vram_map_lcdc & 1_u32.wrapping_shl(bank) != 0)
            .then(|| gpu.capture_block_lcdc(bank << 17))
            .flatten();

        if gpu.screens_enabled {
            let config = &mut self.final_pass_config;
            config.scale_factor = self.scale.cast_unsigned();
            config.disp_mode = [mode, (disp_cnt[1] >> 16) & 0x1];
            config.bright_mode = master_brightness.map(|reg| (reg >> 14).into());
            config.bright_factor = master_brightness.map(|reg| u32::from(reg & 0x1F).min(16));

            bind_texture(&gl, 0, glow::TEXTURE_2D, Some(self.shared.output_2d[0]));
            bind_texture(&gl, 1, glow::TEXTURE_2D, Some(self.shared.output_2d[1]));

            bind_texture(&gl, 2, glow::TEXTURE_2D_ARRAY, Some(self.aux_texture));
            if self.aux_vram_used && self.aux_vram_capture.is_none() {
                self.upload_aux_input(0, 256, &self.aux_vram[..]);
            }
            if self.aux_fifo_used {
                self.upload_aux_input(1, LINES as i32, &self.aux_fifo[..]);
            }
            let config = &mut self.final_pass_config;
            match self.aux_vram_capture {
                Some(block) if mode == 2 => {
                    let texture = Some(self.shared.capture_256);
                    bind_texture(&gl, 2, glow::TEXTURE_2D_ARRAY, texture);
                    config.aux_layer = block >> 2;
                    config.aux_color_factor = 63.75;
                }
                _ => {
                    config.aux_layer = mode & 1;
                    config.aux_color_factor = 62.0;
                }
            }
            update_uniforms(&gl, self.final_pass_buffer, 0, &[self.final_pass_config]);

            unsafe {
                gl.use_program(Some(self.final_pass_shader));
                let buffer = Some(self.final_pass_buffer);
                gl.bind_buffer_base(glow::UNIFORM_BUFFER, FINAL_PASS_CONFIG, buffer);
                gl.bind_vertex_array(Some(self.final_pass_vertices));
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
            }
        } else {
            unsafe {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }

        unsafe { gl.disable(glow::SCISSOR_TEST) };
        self.last_line = end;
    }

    /// Copies lines of a capture aside; they are about to be overwritten.
    fn copy_captured_vram(&self, bank: u32, first: i32, end: i32) {
        let gl = &self.objects.gl;
        let (framebuffer, _) = self.capture_vram;
        unsafe {
            let source = self.capture_256_framebuffers[bank as usize];
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(source));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            let width = self.scale.wrapping_mul(256);
            // the second part is after a wraparound
            for (y0, y1) in [(first, end.min(256)), (0, end.wrapping_sub(256))] {
                if y0 >= y1 {
                    continue;
                }
                let [y0, y1] = [y0, y1].map(|y| y.wrapping_mul(self.scale));
                let (mask, filter) = (glow::COLOR_BUFFER_BIT, glow::NEAREST);
                gl.blit_framebuffer(0, y0, width, y1, 0, y0, width, y1, mask, filter);
            }
        }
    }

    /// Captures the lines up to `end`.
    fn do_capture(&mut self, end: u32) {
        let first = self.last_capture_line;
        self.last_capture_line = end;

        let cnt = self.registers.capture_cnt;
        let field = |shift, mask| cnt.wrapping_shr(shift) & mask;
        let src_a = field(24, 0x1);
        let src_b = field(25, 0x1);
        let src_b_block = self.registers.vram_bank();
        let src_b_offset = if self.registers.disp_mode_a() == 2 { 0 } else { field(26, 0x3) };
        let dst_block = field(16, 0x3);
        let dst_offset = field(18, 0x3);
        let dst_mode = field(29, 0x3);
        let [eva, evb] = [0, 8].map(|shift| field(shift, 0x1F).min(16));

        // determine the region we're going to capture to
        let is_small = field(20, 0x3) == 0;
        let (width, height) = if is_small { (128, 128) } else { (256, field(20, 0x3) << 6) };
        let end = end.min(height);
        if first >= end {
            return;
        }
        let (first, end) = (first.cast_signed(), end.cast_signed());

        let input_a = if src_a == 1 { self.shared.output_3d } else { self.shared.output_2d[0] };

        let uses_b = dst_mode == 1 || (dst_mode >= 2 && evb > 0);
        let mut input_b = self.aux_texture;
        let mut layer_b = src_b;
        let mut factor_b = 248.0;
        // (melonDS does not check that the source is VRAM)
        if uses_b && src_b == 0 && self.aux_vram_capture.is_some() {
            // hi-res VRAM
            if dst_block == src_b_block {
                // we are reading from the same block we are capturing to
                // on hardware, it would read the old VRAM contents, then write new stuff
                // but we can't do that with OpenGL
                // so we need to blit it to a temporary framebuffer
                let offset = (src_b_offset << 6).cast_signed();
                if dst_offset != src_b_offset {
                    error!(
                        "GPU_OpenGL: MISMATCHED VRAM OFFSETS ON SAME BANK!!! \
                         bank={dst_block} src={src_b_offset} dst={dst_offset}"
                    );
                }
                let (first, end) = (offset.wrapping_add(first), offset.wrapping_add(end));
                self.copy_captured_vram(src_b_block, first, end);
                input_b = self.capture_vram.1;
                layer_b = 0;
            } else {
                // if it's a different bank, we can just use it as-is
                input_b = self.shared.capture_256;
                layer_b = src_b_block;
            }
            factor_b = 255.0;
        }

        self.capture_config = CaptureConfig {
            inv_capture_size: [width, height].map(|size: u32| 1.0 / size as f32),
            src_a_layer: src_a,
            src_b_layer: layer_b,
            src_b_offset: if src_b == 0 { src_b_offset << 6 } else { 0 },
            dst_mode,
            blend_factors: [eva, evb],
            src_b_color_factor: factor_b,
            ..self.capture_config
        };

        let gl = &self.objects.gl;
        let (framebuffer, buffer_size) = if is_small {
            let block = (dst_block << 2) | dst_offset;
            (self.capture_128_framebuffers[block as usize], 128)
        } else {
            (self.capture_256_framebuffers[dst_block as usize], 256)
        };
        draw_to(gl, framebuffer, [self.scale.wrapping_mul(buffer_size); 2]);
        update_uniforms(gl, self.capture_buffer, 0, &[self.capture_config]);
        color_mask(gl, 0, 0xF);

        bind_texture(gl, 0, glow::TEXTURE_2D, Some(input_a));
        unsafe {
            let clamp = glow::CLAMP_TO_BORDER as i32;
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, clamp);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, clamp);
        }
        bind_texture(gl, 1, glow::TEXTURE_2D_ARRAY, Some(input_b));

        let offset = if is_small { 0 } else { (dst_offset << 6).cast_signed() };
        let vertices = capture_vertices(width as u16, first..end, offset, buffer_size);
        unsafe {
            gl.use_program(Some(self.capture_shader));
            let buffer = Some(self.capture_buffer);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, CAPTURE_CONFIG, buffer);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.capture_vertex_buffer));
            let bytes = bytes_of(vertices.as_flattened());
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes);
            gl.bind_vertex_array(Some(self.capture_vertices));
            gl.draw_arrays(glow::TRIANGLES, 0, vertices.len() as i32);
        }
    }

    /// downscale a hi-res capture buffer to 1x IR, and convert to RGBA5551
    /// we need to do this with a shader so we can accurately downscale color components
    fn downscale_capture(&self, texture: glow::Texture, size: i32, layer: u32) {
        let gl = &self.objects.gl;
        disable_tests_and_blending(gl);
        color_mask(gl, 0, 0xF);
        draw_to(gl, self.sync_framebuffer, [size; 2]);
        bind_texture(gl, 0, glow::TEXTURE_2D_ARRAY, Some(texture));
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::DITHER);
            gl.use_program(Some(self.downscale_shader));
            gl.uniform_1_i32(self.downscale_input_layer.as_ref(), layer.cast_signed());
            self.shared.draw_rect(gl);
            gl.enable(glow::DITHER);
        }
    }

    /// Reads a screen, 0 = top, at the scale of the renderer as 32-bit BGRA.
    #[must_use]
    pub fn read_screen(&self, screen: u32) -> Vec<u32> {
        let gl = &self.objects.gl;
        let [width, height] =
            [256, LINES].map(|size| size.wrapping_mul(self.scale.cast_unsigned()));
        let mut bytes = vec![0; (width.wrapping_mul(height) << 2) as usize];
        let (framebuffer, _) = self.output[self.back_buffer ^ 1];
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(framebuffer));
            gl.read_buffer(glow::COLOR_ATTACHMENT0 | (screen & 1));
            gl.read_pixels(
                0,
                0,
                width.cast_signed(),
                height.cast_signed(),
                glow::BGRA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut bytes)),
            );
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        }
        bytes.as_chunks().0.iter().map(|bytes| u32::from_le_bytes(*bytes)).collect()
    }
}

/// X, Y, S, T for capturing `lines` to a buffer of a height, from `offset` on.
/// What does not fit wraps around.
fn capture_vertices(
    width: u16,
    lines: std::ops::Range<i32>,
    offset: i32,
    height: i32,
) -> Vec<[u16; 4]> {
    let split = height.wrapping_sub(offset).clamp(lines.start, lines.end);
    let mut vertices = Vec::new();
    for (part, offset) in
        [(lines.start..split, offset), (split..lines.end, offset.wrapping_sub(height))]
    {
        if part.is_empty() {
            continue;
        }
        let top = (part.start.wrapping_add(offset) as u16, part.start as u16);
        let bottom = (part.end.wrapping_add(offset) as u16, part.end as u16);
        for (x, (y, t)) in
            [(0, bottom), (width, top), (width, bottom), (0, bottom), (0, top), (width, top)]
        {
            vertices.push([x, y, x, t]);
        }
    }
    vertices
}

impl Renderer for GlRenderer {
    fn init(&mut self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.final_pass_config = FinalPassConfig::NEW;
        self.capture_config = CaptureConfig::NEW;

        self.aux_vram_used = false;
        self.aux_fifo_used = false;
        self.aux_vram_capture = None;

        self.registers = Registers::default();
        self.shared.need_partial_render = false;
        self.last_line = 0;
        self.last_capture_line = 0;

        for rend in &mut self.rend_2d {
            rend.reset();
        }
        self.rend_3d.reset();
    }

    fn stop(&mut self) {}

    fn post_savestate(&mut self) {
        self.reset();
    }

    fn set_render_settings(&mut self, settings: &RendererSettings) {
        let scale = settings.scale_factor.clamp(1, MAX_SCALE);
        self.set_scale(scale);
        for rend in &mut self.rend_2d {
            rend.set_scale(scale);
        }
        self.rend_3d.set_render_settings(scale, settings);
    }

    fn draw_scanline(&mut self, line: u32) {
        let nds = self.nds;
        let gpu = &nds.gpu;
        let old = self.registers;
        let registers = Registers {
            disp_cnt: [gpu.gpu2d[0].disp_cnt, gpu.gpu2d[1].disp_cnt],
            master_brightness: gpu.master_brightness,
            capture_cnt: gpu.capture_cnt,
        };

        let need_capture =
            gpu.capture_enable && (old.capture_cnt ^ registers.capture_cnt) & 0x7FFF_FFFF != 0;
        let need_render = need_capture
            || (old.disp_cnt[0] ^ registers.disp_cnt[0]) & 0xF_0000 != 0
            || (old.disp_cnt[1] ^ registers.disp_cnt[1]) & 0x1_0000 != 0
            || old.master_brightness != registers.master_brightness;

        self.shared.need_partial_render = need_render;
        for rend in &mut self.rend_2d {
            rend.draw_scanline(line, &self.shared);
        }
        if need_render {
            self.render_screen(line);
        }
        if need_capture {
            self.do_capture(line);
        }

        self.registers = registers;

        self.final_pass_config.screen_swap[line as usize] = gpu.screen_swap.into();

        let x_pos = i32::from(gpu.gpu3d.render_x_pos & 0x1FF);
        let x_pos = x_pos.wrapping_sub((x_pos & 0x100) << 1);
        let a_is_3d = registers.capture_cnt & (1 << 24) != 0;
        let offset = if a_is_3d { x_pos as f32 / 256.0 } else { 0.0 };
        self.capture_config.src_a_offset[line as usize] = offset;

        self.read_aux_input(line);
    }

    fn draw_sprites(&mut self, line: u32) {
        for rend in &mut self.rend_2d {
            rend.draw_sprites(line);
        }
    }

    fn start_3d_rendering(&mut self) {
        self.rend_3d.render_frame(&self.shared);
    }

    fn finish_3d_rendering(&mut self) {}
    fn restart_3d_rendering(&mut self) {}

    fn vblank(&mut self) {
        for rend in &mut self.rend_2d {
            rend.vblank(&self.shared);
        }
        self.render_screen(LINES);
        if self.nds.gpu.capture_enable {
            self.do_capture(LINES);
        }

        self.last_line = 0;
        self.last_capture_line = 0;
    }

    fn vblank_end(&mut self) {
        self.aux_vram_used = false;
        self.aux_fifo_used = false;
    }

    fn alloc_capture(&mut self, _bank: u32, _start: u32, _len: u32) {
        for rend in &mut self.rend_2d {
            rend.invalidate_captures();
        }
    }

    fn sync_vram_capture(&mut self, bank: u32, start: u32, len: u32, complete: bool) {
        if !complete {
            error!("GPU_OpenGL: !!! READING VRAM AS IT IS BEING CAPTURED TO");
        }

        // the 64-line blocks that make up the capture; small ones have half as many bytes a line
        let (width, height, blocks) = if len == 0 {
            let layer = (bank << 2) | start;
            self.downscale_capture(self.shared.capture_128, 128, layer);
            (128, 128, start..start.wrapping_add(1))
        } else {
            self.downscale_capture(self.shared.capture_256, 256, bank);
            (256, 64, start..start.wrapping_add(len))
        };

        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let vram = gpu.vram[bank as usize].bytes_mut();
        let dirty = &mut gpu.vram_dirty[bank as usize];
        let gl = &self.objects.gl;
        let [_, format, ty] = RGB5_A1;
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.sync_framebuffer));
            gl.read_buffer(glow::COLOR_ATTACHMENT0);
            for block in blocks.map(|block| block & 0x3) {
                let y = if len == 0 { 0 } else { (block << 6).cast_signed() };
                let bytes = &mut vram[(block << 15) as usize..][..0x8000];
                let pixels = glow::PixelPackData::Slice(Some(bytes));
                gl.read_pixels(0, y, width, height, format, ty, pixels);
                dirty.set_range((block << 15) >> DIRTY_SHIFT, 64);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    fn framebuffers(&self) -> Option<[&[u32]; 2]> {
        None
    }

    fn needs_shader_compile(&self) -> bool {
        match &self.rend_3d {
            Renderer3d::Gl(_) => false,
            Renderer3d::Compute(rend) => rend.needs_shader_compile(),
        }
    }

    fn shader_compile_step(&mut self) -> (u32, u32) {
        match &mut self.rend_3d {
            Renderer3d::Gl(_) => (0, 0),
            Renderer3d::Compute(rend) => rend.shader_compile_step(),
        }
    }

    fn gl_framebuffer(&self) -> Option<(NonZeroU32, i32)> {
        // since we use an array texture, we only need one
        let (_, texture) = self.output[self.back_buffer ^ 1];
        Some((texture.0, self.scale))
    }

    fn read_gl_framebuffer(&self, screen: u32) -> Vec<u32> {
        self.read_screen(screen)
    }

    fn swap_buffers(&mut self) {
        self.back_buffer ^= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_wrap_around_at_the_end_of_their_bank() {
        let vertices = capture_vertices(256, 0..64, 64, 256);
        assert_eq!(vertices.len(), 6);
        assert_eq!(vertices[..3], [[0, 128, 0, 64], [256, 64, 256, 0], [256, 128, 256, 64]]);

        let vertices = capture_vertices(256, 0..128, 192, 256);
        assert_eq!(vertices.len(), 12);
        assert_eq!(vertices[..2], [[0, 256, 0, 64], [256, 192, 256, 0]]);
        assert_eq!(vertices[6..8], [[0, 64, 0, 128], [256, 0, 256, 64]]);

        // all of it behind the end
        let vertices = capture_vertices(256, 70..128, 192, 256);
        assert_eq!(vertices.len(), 6);
        assert_eq!(vertices[..2], [[0, 64, 0, 128], [256, 6, 256, 70]]);
    }
}
