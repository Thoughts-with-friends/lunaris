//! `GPU3D_Compute.cpp`: the 3D scene rasterised by compute shaders, the way the
//! software renderer does it, in tiles.
//!
//! ```text
//!   polygon RAM ─► Y spans (CPU) ─► X spans ─► bins ─► work lists ─► rasterise ─► depth/blend ─► final pass ─► `output`
//! ```
//!
//! Needs OpenGL 4.3. The shaders are melonDS's `GPU3D_Compute_shaders.h`, one
//! file per string, concatenated as there.
//!
//! Deviations, each to avoid an overflow melonDS has:
//! - the span and index buffers grow when a scene needs more than melonDS's
//!   guesses (it writes past them), and the scene stops at 256 variants
//!   (melonDS asserts);
//! - shaders not compiled yet when a frame is due are compiled then (melonDS
//!   asserts), and a scene is not drawn while one failed;
//! - capture blocks are looked up modulo 16 (melonDS reads past its table);
//! - the picture is drawn again after a reset or new settings, as in the
//!   regular OpenGL renderer;
//! - the output texture has mutable storage, so it keeps its name across
//!   scale changes.

use std::sync::Arc;

use glow::HasContext;

use crate::{
    gpu_opengl::Shared,
    gpu3d::{Gpu3d, Polygon, Vertex},
    gpu3d_opengl::{TexcacheLoader, clear_bitmap_colors, clear_bitmap_depths, rgb5_to_rgb6},
    gpu3d_texcache::{Texcache, texture_height, texture_width},
    logging::error,
    nds::NdsPtr,
    opengl_support::{
        GlObjects, Pod, RGBA8, alloc_2d, bind_texture, bytes_of, compute_program, upload_rows,
    },
};

const R32UI: [u32; 3] = [glow::R32UI, glow::RED_INTEGER, glow::UNSIGNED_INT];

// ---- Shaders --------------------------------------------------------------------------------

macro_rules! shader {
    ($($file:literal),*) => {
        concat!($(include_str!(concat!("compute_shaders/", $file, ".glsl"))),*)
    };
}

const COMMON: &str = shader!("common");
const INTERP_SPANS: &str =
    shader!("polygon_buffer", "x_span_setup_buffer", "y_span_setup_buffer", "interp_spans");
const CLEAR_INDIRECT_WORK_COUNT: &str = shader!("binning_buffer", "clear_indirect_work_count");
const CLEAR_COARSE_BIN_MASK: &str = shader!("binning_buffer", "clear_coarse_bin_mask");
const BIN_COMBINED: &str = shader!(
    "polygon_buffer",
    "binning_buffer",
    "x_span_setup_buffer",
    "work_desc_buffer",
    "bin_combined"
);
const CALC_OFFSETS: &str = shader!("binning_buffer", "calc_offsets");
const SORT_WORK: &str = shader!("polygon_buffer", "binning_buffer", "work_desc_buffer", "sort_work");
const RASTERISE: &str = shader!(
    "polygon_buffer",
    "work_desc_buffer",
    "x_span_setup_buffer",
    "binning_buffer",
    "tilebuffers",
    "rasterise"
);
const DEPTH_BLEND: &str =
    shader!("polygon_buffer", "tilebuffers", "result_buffer", "binning_buffer", "depth_blend");
const FINAL_PASS: &str = shader!("result_buffer", "final_pass");

/// The programs, in the order `ShaderCompileStep` builds them; the ones in
/// pairs take Z-buffering first, then W-buffering.
const SHADERS: [(&str, &[&str]); 33] = [
    (INTERP_SPANS, &["InterpSpans", "ZBuffer"]),
    (INTERP_SPANS, &["InterpSpans", "WBuffer"]),
    (BIN_COMBINED, &["BinCombined"]),
    (DEPTH_BLEND, &["DepthBlend", "ZBuffer"]),
    (DEPTH_BLEND, &["DepthBlend", "WBuffer"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "NoTexture"]),
    (RASTERISE, &["Rasterise", "WBuffer", "NoTexture"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "NoTexture", "Toon"]),
    (RASTERISE, &["Rasterise", "WBuffer", "NoTexture", "Toon"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "NoTexture", "Highlight"]),
    (RASTERISE, &["Rasterise", "WBuffer", "NoTexture", "Highlight"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "UseTexture", "Decal"]),
    (RASTERISE, &["Rasterise", "WBuffer", "UseTexture", "Decal"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "UseTexture", "Modulate"]),
    (RASTERISE, &["Rasterise", "WBuffer", "UseTexture", "Modulate"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "UseTexture", "Toon"]),
    (RASTERISE, &["Rasterise", "WBuffer", "UseTexture", "Toon"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "UseTexture", "Highlight"]),
    (RASTERISE, &["Rasterise", "WBuffer", "UseTexture", "Highlight"]),
    (RASTERISE, &["Rasterise", "ZBuffer", "ShadowMask"]),
    (RASTERISE, &["Rasterise", "WBuffer", "ShadowMask"]),
    (CLEAR_COARSE_BIN_MASK, &["ClearCoarseBinMask"]),
    (CLEAR_INDIRECT_WORK_COUNT, &["ClearIndirectWorkCount"]),
    (CALC_OFFSETS, &["CalculateWorkOffsets"]),
    (SORT_WORK, &["SortWork"]),
    (FINAL_PASS, &["FinalPass"]),
    (FINAL_PASS, &["FinalPass", "EdgeMarking"]),
    (FINAL_PASS, &["FinalPass", "Fog"]),
    (FINAL_PASS, &["FinalPass", "EdgeMarking", "Fog"]),
    (FINAL_PASS, &["FinalPass", "AntiAliasing"]),
    (FINAL_PASS, &["FinalPass", "AntiAliasing", "EdgeMarking"]),
    (FINAL_PASS, &["FinalPass", "AntiAliasing", "Fog"]),
    (FINAL_PASS, &["FinalPass", "AntiAliasing", "EdgeMarking", "Fog"]),
];

// indices into `SHADERS`
const INTERP_X_SPANS: usize = 0;
const BIN_COMBINED_SHADER: usize = 2;
const DEPTH_BLEND_SHADER: usize = 3;
const RASTERISE_NO_TEXTURE: usize = 5;
const RASTERISE_NO_TEXTURE_TOON: usize = 7;
const RASTERISE_NO_TEXTURE_HIGHLIGHT: usize = 9;
const RASTERISE_USE_TEXTURE_DECAL: usize = 11;
const RASTERISE_USE_TEXTURE_MODULATE: usize = 13;
const RASTERISE_USE_TEXTURE_TOON: usize = 15;
const RASTERISE_USE_TEXTURE_HIGHLIGHT: usize = 17;
const RASTERISE_SHADOW_MASK: usize = 19;
const CLEAR_COARSE_BIN_MASK_SHADER: usize = 21;
const CLEAR_INDIRECT_WORK_COUNT_SHADER: usize = 22;
const CALCULATE_WORK_LIST_OFFSET: usize = 23;
const SORT_WORK_SHADER: usize = 24;
const FINAL_PASS_SHADER: usize = 25;

// ---- Buffers --------------------------------------------------------------------------------

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
struct SpanSetupY {
    // Attributes
    z0: i32,
    z1: i32,
    w0: i32,
    w1: i32,
    color_r0: i32,
    color_g0: i32,
    color_b0: i32,
    color_r1: i32,
    color_g1: i32,
    color_b1: i32,
    texcoord_u0: i32,
    texcoord_v0: i32,
    texcoord_u1: i32,
    texcoord_v1: i32,

    // Interpolator
    i0: i32,
    i1: i32,
    linear: u32,
    i_recip: i32,
    w0n: i32,
    w0d: i32,
    w1d: i32,

    // Slope
    increment: i32,

    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    x_min: i32,
    x_max: i32,
    dx_initial: i32,

    x_cov_incr: i32,
    is_dummy: u32,
}
unsafe impl Pod for SpanSetupY {}

/// `SpanSetupX`: only written by the shaders.
const SPAN_SETUP_X_SIZE: usize = 24 * 4;

/// `SetupIndices`: polygon, left and right Y span, line.
type SetupIndices = [u16; 4];

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
struct RenderPolygon {
    first_x_span: u32,
    y_top: i32,
    y_bot: i32,

    x_min: i32,
    x_max: i32,
    x_min_y: i32,
    x_max_y: i32,

    variant: u32,
    attr: u32,

    texture_layer: f32,
}
unsafe impl Pod for RenderPolygon {}

const COARSE_TILE_COUNT_X: i32 = 8;
const BIN_STRIDE: i32 = 2048 >> 5;
const COARSE_BIN_STRIDE: i32 = BIN_STRIDE >> 5;

const MAX_VARIANTS: usize = 256;

const UNIFORM_IDX_CUR_VARIANT: u32 = 0;
const UNIFORM_IDX_TEXTURE_SIZE: u32 = 1;
const UNIFORM_IDX_TEX_IS_CAPTURE: u32 = 2;
const UNIFORM_IDX_CAPTURE_Y_OFFSET: u32 = 3;

/// `BinResultHeader`: `VariantWorkCount[MaxVariants*4]`,
/// `SortedWorkOffset[MaxVariants]`, `SortWorkWorkCount[4]`.
const VARIANT_WORK_COUNT_OFFSET: usize = 0;
const SORT_WORK_WORK_COUNT_OFFSET: usize = (MAX_VARIANTS * 4 + MAX_VARIANTS) * 4;
const BIN_RESULT_HEADER_SIZE: usize = SORT_WORK_WORK_COUNT_OFFSET + 4 * 4;

/// melonDS's sizes; the buffers grow past them when a scene needs it.
const MAX_Y_SPAN_SETUPS: usize = 6144 * 2;
const MAX_POLYGONS: usize = 2048;

/// `MetaUniform`, in std140 layout.
#[derive(Clone, Copy)]
#[repr(C)]
struct MetaUniform {
    num_polygons: u32,
    num_variants: u32,

    alpha_ref: u32,
    disp_cnt: u32,

    /// r = toon, g = fog density, b = edge color
    toon_table: [[u32; 4]; 34],

    clear_color: u32,
    clear_depth: u32,
    clear_attr: u32,

    fog_offset: u32,
    fog_shift: u32,
    fog_color: u32,

    clear_bitmap_offset: [f32; 2],
}
unsafe impl Pod for MetaUniform {}

// ---- Variants -------------------------------------------------------------------------------

/// What a variant is textured with: `Variant::Texture`, where melonDS uses the
/// names -1 and -2 for the two kinds of captures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VariantTexture {
    None,
    Cached(Option<glow::Texture>),
    Capture128,
    Capture256,
}

impl VariantTexture {
    const fn is_capture(self) -> bool {
        matches!(self, Self::Capture128 | Self::Capture256)
    }
}

/// What the polygons rasterised by one dispatch have in common.
#[derive(Clone, Copy, Debug)]
struct Variant {
    texture: VariantTexture,
    /// Index into the samplers, `None` for no sampler.
    sampler: Option<usize>,
    width: u32,
    height: u32,
    blend_mode: u32,
    /// -1 when not a capture (melonDS leaves it unset without a texture).
    capture_y_offset: i32,
}

impl PartialEq for Variant {
    fn eq(&self, other: &Self) -> bool {
        self.texture == other.texture
            && self.sampler == other.sampler
            && self.blend_mode == other.blend_mode
            && self.capture_y_offset == other.capture_y_offset
    }
}

/// Starting at 4.5x the tile size doubles every time the scale does; returns
/// the tile size, `CoarseTileCountY` and `ClearCoarseBinMaskLocalSize`.
fn tile_config(scale: i32) -> (i32, i32, i32) {
    let tile_scale = scale.wrapping_mul(2).checked_div(9).unwrap_or(0) as u8;
    // GetMSBit: the highest bit set, as a value
    let tile_scale = if tile_scale == 0 { 0 } else { 0x80_u8.wrapping_shr(tile_scale.leading_zeros()) };
    let mut tile_scale = tile_scale.wrapping_shl(1);
    tile_scale = tile_scale.wrapping_add(u8::from(tile_scale == 0));

    let tile_size = i32::from(tile_scale).wrapping_mul(8).min(32);
    let coarse_tile_count_y = if tile_size < 32 { 4 } else { 6 };
    let local_size = if tile_size < 32 { 64 } else { 48 };
    (tile_size, coarse_tile_count_y, local_size)
}

fn setup_attrs(span: &mut SpanSetupY, vertex_ram: &[Vertex], poly: &Polygon, from: usize, to: usize) {
    let vertex = |i: usize| &vertex_ram[poly.vertices[i] as usize];
    let (v_from, v_to) = (vertex(from), vertex(to));
    span.z0 = poly.final_z[from];
    span.w0 = poly.final_w[from];
    span.z1 = poly.final_z[to];
    span.w1 = poly.final_w[to];
    [span.color_r0, span.color_g0, span.color_b0] = v_from.final_color;
    [span.color_r1, span.color_g1, span.color_b1] = v_to.final_color;
    [span.texcoord_u0, span.texcoord_v0] = v_from.tex_coords.map(i32::from);
    [span.texcoord_u1, span.texcoord_v1] = v_to.tex_coords.map(i32::from);
}

fn setup_y_span_dummy(
    rp: &mut RenderPolygon,
    vertex_ram: &[Vertex],
    poly: &Polygon,
    vertex: usize,
    side: bool,
    positions: &[[i32; 2]; 10],
) -> SpanSetupY {
    let mut span = SpanSetupY::default();
    let mut x0 = positions[vertex][0];
    if side {
        span.dx_initial = -0x40000;
        x0 = x0.wrapping_sub(1);
    } else {
        span.dx_initial = 0;
    }

    span.x0 = x0;
    span.x1 = x0;
    span.x_min = x0;
    span.x_max = x0;
    span.y0 = positions[vertex][1];
    span.y1 = span.y0;

    if span.x_min < rp.x_min {
        rp.x_min = span.x_min;
        rp.x_min_y = span.y0;
    }
    if span.x_max > rp.x_max {
        rp.x_max = span.x_max;
        rp.x_max_y = span.y0;
    }

    span.increment = 0;

    span.i0 = 0;
    span.i1 = 0;
    span.i_recip = 0;
    span.linear = 1;

    span.x_cov_incr = 0;

    span.is_dummy = 1;

    setup_attrs(&mut span, vertex_ram, poly, vertex, vertex);
    span
}

fn setup_y_span(
    rp: &mut RenderPolygon,
    vertex_ram: &[Vertex],
    poly: &Polygon,
    (from, to): (usize, usize),
    side: bool,
    positions: &[[i32; 2]; 10],
) -> SpanSetupY {
    let mut span = SpanSetupY {
        x0: positions[from][0],
        x1: positions[to][0],
        y0: positions[from][1],
        y1: positions[to][1],
        ..SpanSetupY::default()
    };

    setup_attrs(&mut span, vertex_ram, poly, from, to);

    let (min_xy, max_xy);
    let mut negative = false;
    if span.x1 > span.x0 {
        span.x_min = span.x0;
        span.x_max = span.x1.wrapping_sub(1);

        min_xy = span.y0;
        max_xy = span.y1;
    } else if span.x1 < span.x0 {
        span.x_min = span.x1;
        span.x_max = span.x0.wrapping_sub(1);
        negative = true;

        min_xy = span.y1;
        max_xy = span.y0;
    } else {
        span.x_min = span.x0;
        if side {
            span.x_min = span.x_min.wrapping_sub(1);
        }
        span.x_max = span.x_min;

        // doesn't matter for completely vertical slope
        min_xy = span.y0;
        max_xy = span.y0;
    }

    if span.x_min < rp.x_min {
        rp.x_min = span.x_min;
        rp.x_min_y = min_xy;
    }
    if span.x_max > rp.x_max {
        rp.x_max = span.x_max;
        rp.x_max_y = max_xy;
    }

    span.is_dummy = 0;

    let xlen = span.x_max.wrapping_add(1).wrapping_sub(span.x_min);
    let ylen = span.y1.wrapping_sub(span.y0);

    // slope increment has a 18-bit fractional part
    // note: for some reason, x/y isn't calculated directly,
    // instead, 1/y is calculated and then multiplied by x
    // TODO: this is still not perfect (see for example x=169 y=33)
    if ylen == 0 {
        span.increment = 0;
    } else if ylen == xlen {
        span.increment = 0x40000;
    } else {
        let yrecip = (1_i32 << 18).checked_div(ylen).unwrap_or(0);
        span.increment = span.x1.wrapping_sub(span.x0).wrapping_mul(yrecip);
        if span.increment < 0 {
            span.increment = span.increment.wrapping_neg();
        }
    }

    let x_major = span.increment > 0x40000;

    span.dx_initial = if side {
        // right
        if x_major {
            if negative { 0x20000 + 0x40000 } else { span.increment.wrapping_sub(0x20000) }
        } else if span.increment != 0 {
            if negative { 0x40000 } else { 0 }
        } else {
            -0x40000
        }
    } else {
        // left
        if x_major {
            if negative { span.increment.wrapping_sub(0x20000).wrapping_add(0x40000) } else { 0x20000 }
        } else if span.increment != 0 {
            if negative { 0x40000 } else { 0 }
        } else {
            0
        }
    };

    if x_major {
        if side {
            span.i0 = span.x0.wrapping_sub(1);
            span.i1 = span.x1.wrapping_sub(1);
        } else {
            span.i0 = span.x0;
            span.i1 = span.x1;
        }

        // used for calculating AA coverage
        span.x_cov_incr = ylen.wrapping_shl(10).checked_div(xlen).unwrap_or(0);
    } else {
        span.i0 = span.y0;
        span.i1 = span.y1;
    }

    span.i_recip = if span.i0 == span.i1 {
        0
    } else {
        (1_i32 << 30).checked_div(span.i1.wrapping_sub(span.i0)).unwrap_or(0)
    };

    span.linear =
        u32::from(span.w0 == span.w1 && span.w0 & 0x7E == 0 && span.w1 & 0x7E == 0);

    if span.w0 & 0x1 != 0 && span.w1 & 0x1 == 0 {
        span.w0n = span.w0.wrapping_sub(1) >> 1;
        span.w0d = span.w0.wrapping_add(1) >> 1;
        span.w1d = span.w1 >> 1;
    } else {
        span.w0n = span.w0 >> 1;
        span.w0d = span.w0 >> 1;
        span.w1d = span.w1 >> 1;
    }
    span
}

/// The next vertex along an edge, going up or down the vertex list.
const fn step_vertex(v: u32, nverts: u32, up: bool) -> u32 {
    if up {
        let next = v.wrapping_add(1);
        if next >= nverts { 0 } else { next }
    } else if v == 0 {
        nverts.wrapping_sub(1)
    } else {
        v.wrapping_sub(1)
    }
}

pub struct ComputeRenderer3d {
    nds: NdsPtr,
    objects: GlObjects,
    texcache: Texcache<TexcacheLoader>,

    /// See [`SHADERS`]; rebuilt for each scale.
    programs: [Option<glow::Program>; 33],
    shader_step: usize,

    y_span_indices_texture_memory: glow::Buffer,
    y_span_indices_texture: glow::Texture,
    y_span_setup_memory: glow::Buffer,
    x_span_setup_memory: glow::Buffer,
    bin_result_memory: glow::Buffer,
    render_polygon_memory: glow::Buffer,
    work_desc_memory: glow::Buffer,
    /// Color, depth, attributes.
    tile_memory: [glow::Buffer; 3],
    final_tile_memory: glow::Buffer,
    meta_uniform_memory: glow::Buffer,
    /// Entries room was made for in the span buffers.
    y_span_setup_capacity: usize,
    y_span_indices_capacity: usize,

    y_span_indices: Vec<SetupIndices>,
    y_span_setups: Vec<SpanSetupY>,
    render_polygons: Vec<RenderPolygon>,

    /// Wrap S clamp/repeat/mirror + 3 * wrap T.
    samplers: [glow::Sampler; 9],

    clear_bitmap_tex: [glow::Texture; 2],
    clear_bitmap_dirty: u8,

    /// The finished picture.
    pub output: glow::Texture,

    screen_width: i32,
    screen_height: i32,
    tiles_per_line: i32,
    tile_lines: i32,
    /// -1 before the first settings.
    scale: i32,
    max_work_tiles: i32,
    hires_coordinates: bool,
    tile_size: i32,
    coarse_tile_count_y: i32,
    coarse_tile_area: i32,
    coarse_tile_w: i32,
    coarse_tile_h: i32,
    clear_coarse_bin_mask_local_size: i32,
    redraw: bool,
}

impl ComputeRenderer3d {
    pub fn new(nds: NdsPtr, gl: Arc<glow::Context>) -> Result<Self, String> {
        let texcache = Texcache::new(TexcacheLoader(Arc::clone(&gl)));
        let mut objects = GlObjects::new(Arc::clone(&gl));

        let ssbo = glow::SHADER_STORAGE_BUFFER;
        let y_span_setup_memory = objects.buffer(ssbo)?;
        let y_span_setup_size = size_of::<SpanSetupY>().wrapping_mul(MAX_Y_SPAN_SETUPS);
        unsafe { gl.buffer_data_size(ssbo, y_span_setup_size as i32, glow::DYNAMIC_DRAW) };

        let render_polygon_memory = objects.buffer(ssbo)?;
        let render_polygon_size = size_of::<RenderPolygon>().wrapping_mul(MAX_POLYGONS);
        unsafe { gl.buffer_data_size(ssbo, render_polygon_size as i32, glow::DYNAMIC_DRAW) };

        let x_span_setup_memory = objects.buffer(ssbo)?;
        let bin_result_memory = objects.buffer(ssbo)?;
        let final_tile_memory = objects.buffer(ssbo)?;
        let y_span_indices_texture_memory = objects.buffer(glow::TEXTURE_BUFFER)?;
        let tile_memory = [objects.buffer(ssbo)?, objects.buffer(ssbo)?, objects.buffer(ssbo)?];
        let work_desc_memory = objects.buffer(ssbo)?;

        let y_span_indices_texture = objects.bare_texture()?;

        let meta_uniform_memory = objects.uniform_buffer::<MetaUniform>()?;

        let wrap = [glow::CLAMP_TO_EDGE, glow::REPEAT, glow::MIRRORED_REPEAT];
        let mut samplers = Vec::with_capacity(9);
        for wrap_t in wrap {
            for wrap_s in wrap {
                samplers.push(objects.sampler(wrap_s, wrap_t)?);
            }
        }
        let samplers = samplers.try_into().map_err(|_| String::new())?;

        // init textures for the clear bitmap
        let mut clear_texture = || {
            let texture = objects.texture(glow::TEXTURE_2D, glow::REPEAT)?;
            alloc_2d(&gl, texture, R32UI, [256, 256]);
            Ok::<_, String>(texture)
        };
        let clear_bitmap_tex = [clear_texture()?, clear_texture()?];

        let output = objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?;

        Ok(Self {
            nds,
            objects,
            texcache,
            programs: [None; 33],
            shader_step: 0,
            y_span_indices_texture_memory,
            y_span_indices_texture,
            y_span_setup_memory,
            x_span_setup_memory,
            bin_result_memory,
            render_polygon_memory,
            work_desc_memory,
            tile_memory,
            final_tile_memory,
            meta_uniform_memory,
            y_span_setup_capacity: MAX_Y_SPAN_SETUPS,
            y_span_indices_capacity: 0,
            y_span_indices: Vec::new(),
            y_span_setups: Vec::with_capacity(MAX_Y_SPAN_SETUPS),
            render_polygons: Vec::with_capacity(MAX_POLYGONS),
            samplers,
            clear_bitmap_tex,
            clear_bitmap_dirty: 0x3,
            output,
            screen_width: 0,
            screen_height: 0,
            tiles_per_line: 0,
            tile_lines: 0,
            scale: -1,
            max_work_tiles: 0,
            hires_coordinates: false,
            tile_size: 0,
            coarse_tile_count_y: 0,
            coarse_tile_area: 0,
            coarse_tile_w: 0,
            coarse_tile_h: 0,
            clear_coarse_bin_mask_local_size: 0,
            redraw: true,
        })
    }

    pub const fn needs_shader_compile(&self) -> bool {
        self.shader_step != SHADERS.len()
    }

    fn compile_shader(&self, (source, defines): (&str, &[&str])) -> Option<glow::Program> {
        let mut shader_name = String::new();
        let mut shader_source = String::from("#version 430 core\n");
        for define in defines {
            shader_source.push_str(&format!("#define {define}\n"));
            shader_name.push_str(&format!("{define},"));
        }
        shader_source.push_str(&format!(
            "#define ScreenWidth {}\n#define ScreenHeight {}\n#define MaxWorkTiles {}\n\
             #define TileSize {}\nconst int CoarseTileCountY = {};\n#define CoarseTileArea {}\n\
             #define ClearCoarseBinMaskLocalSize {}",
            self.screen_width,
            self.screen_height,
            self.max_work_tiles,
            self.tile_size,
            self.coarse_tile_count_y,
            self.coarse_tile_area,
            self.clear_coarse_bin_mask_local_size,
        ));
        shader_source.push_str(COMMON);
        shader_source.push_str(source);

        compute_program(&self.objects.gl, &shader_name, &shader_source).ok()
    }

    /// Builds the next program; returns its number and how many there are.
    pub fn shader_compile_step(&mut self) -> (u32, u32) {
        let current = self.shader_step;
        if let Some(&shader) = SHADERS.get(current) {
            self.shader_step = current.wrapping_add(1);
            let program = self.compile_shader(shader);
            if let Some(old) = std::mem::replace(&mut self.programs[current], program) {
                unsafe { self.objects.gl.delete_program(old) };
            }
        }
        (current as u32, SHADERS.len() as u32)
    }

    fn delete_shaders(&mut self) {
        for program in self.programs.iter_mut().filter_map(Option::take) {
            unsafe { self.objects.gl.delete_program(program) };
        }
    }

    pub fn reset(&mut self) {
        self.texcache.reset();
        self.clear_bitmap_dirty = 0x3;
        self.redraw = true;
    }

    pub fn set_render_settings(&mut self, scale: i32, high_resolution_coordinates: bool) {
        if self.scale != -1 {
            self.delete_shaders();
        }

        self.shader_step = 0;
        self.redraw = true;

        self.scale = scale;
        self.screen_width = 256_i32.wrapping_mul(scale);
        self.screen_height = 192_i32.wrapping_mul(scale);

        let (tile_size, coarse_tile_count_y, local_size) = tile_config(scale);
        self.tile_size = tile_size;
        self.coarse_tile_count_y = coarse_tile_count_y;
        self.clear_coarse_bin_mask_local_size = local_size;
        self.coarse_tile_area = COARSE_TILE_COUNT_X.wrapping_mul(coarse_tile_count_y);
        self.coarse_tile_w = COARSE_TILE_COUNT_X.wrapping_mul(tile_size);
        self.coarse_tile_h = coarse_tile_count_y.wrapping_mul(tile_size);

        self.tiles_per_line = self.screen_width.checked_div(tile_size).unwrap_or(0);
        self.tile_lines = self.screen_height.checked_div(tile_size).unwrap_or(0);

        self.hires_coordinates = high_resolution_coordinates;

        let tiles = self.tiles_per_line.wrapping_mul(self.tile_lines);
        self.max_work_tiles = tiles.wrapping_mul(16);

        let gl = &self.objects.gl;
        let ssbo = glow::SHADER_STORAGE_BUFFER;
        let alloc = |buffer: glow::Buffer, size: i32| unsafe {
            gl.bind_buffer(ssbo, Some(buffer));
            gl.buffer_data_size(ssbo, size, glow::DYNAMIC_DRAW);
        };
        let tile_bytes = 4_i32.wrapping_mul(tile_size).wrapping_mul(tile_size);
        for buffer in self.tile_memory {
            alloc(buffer, tile_bytes.wrapping_mul(self.max_work_tiles));
        }

        let pixels = self.screen_width.wrapping_mul(self.screen_height);
        alloc(self.final_tile_memory, (4 * 3 * 2_i32).wrapping_mul(pixels));

        let bin_result_size = (BIN_RESULT_HEADER_SIZE as i32)
            .wrapping_add(tiles.wrapping_mul(COARSE_BIN_STRIDE).wrapping_mul(4)) // BinnedMaskCoarse
            .wrapping_add(tiles.wrapping_mul(BIN_STRIDE).wrapping_mul(4)) // BinnedMask
            .wrapping_add(tiles.wrapping_mul(BIN_STRIDE).wrapping_mul(4)); // WorkOffsets
        alloc(self.bin_result_memory, bin_result_size);

        alloc(self.work_desc_memory, self.max_work_tiles.wrapping_mul(2 * 4 * 2));

        alloc_2d(gl, self.output, RGBA8, [self.screen_width, self.screen_height]);

        // eh those are pretty bad guesses
        // though real hw shouldn't be eable to render all 2048 polygons on every line either
        let max_y_span_indices = (64 * 2048_usize).wrapping_mul(scale.max(1) as usize);
        self.alloc_y_span_indices(max_y_span_indices);

        let gl = &self.objects.gl;
        unsafe {
            gl.bind_texture(glow::TEXTURE_BUFFER, Some(self.y_span_indices_texture));
            let memory = Some(self.y_span_indices_texture_memory);
            gl.tex_buffer(glow::TEXTURE_BUFFER, glow::RGBA16UI, memory);
        }
    }

    /// Makes room for this many setup indices, and their X spans.
    fn alloc_y_span_indices(&mut self, count: usize) {
        let gl = &self.objects.gl;
        unsafe {
            let target = glow::TEXTURE_BUFFER;
            gl.bind_buffer(target, Some(self.y_span_indices_texture_memory));
            let size = count.wrapping_mul(size_of::<SetupIndices>());
            gl.buffer_data_size(target, size as i32, glow::DYNAMIC_DRAW);

            let target = glow::SHADER_STORAGE_BUFFER;
            gl.bind_buffer(target, Some(self.x_span_setup_memory));
            let size = count.wrapping_mul(SPAN_SETUP_X_SIZE);
            gl.buffer_data_size(target, size as i32, glow::DYNAMIC_DRAW);
        }
        self.y_span_indices_capacity = count;
    }

    fn update_clear_bitmap(&mut self) {
        let gpu = &self.nds.gpu;
        let gl = &self.objects.gl;
        if self.clear_bitmap_dirty & (1 << 0) != 0 {
            let colors = clear_bitmap_colors(&gpu.vram_flat_texture);
            upload_rows(gl, self.clear_bitmap_tex[0], R32UI, 256, 0..256, bytes_of(&colors));
        }
        if self.clear_bitmap_dirty & (1 << 1) != 0 {
            let depths = clear_bitmap_depths(&gpu.vram_flat_texture);
            upload_rows(gl, self.clear_bitmap_tex[1], R32UI, 256, 0..256, bytes_of(&depths));
        }
        self.clear_bitmap_dirty = 0;
    }

    /// Sets up the Y spans of the scene; returns its variants.
    fn build_polygons(&mut self) -> Vec<Variant> {
        let nds = self.nds;
        let gpu = &nds.gpu;
        let gpu3d = &gpu.gpu3d;

        self.y_span_setups.clear();
        self.y_span_indices.clear();
        self.render_polygons.clear();

        // figure out which chunks of texture memory contain display captures
        let captureinfo = gpu.capture_info_texture();

        /*
            Some games really like to spam small textures, often
            to store the data like PPU tiles. E.g. Shantae
            or some Mega Man game. Fortunately they are usually kind
            enough to not vary the texture size all too often (usually
            they just use 8x8 or 16x for everything).

            This is the reason we have this whole mess where textures of
            the same size are put into array textures. This allows
            to increase the batch size.
            Less variance between each Variant hah!
        */
        let mut variants: Vec<Variant> = Vec::with_capacity(MAX_VARIANTS);
        let (mut prev_variant, mut prev_tex_layer) = (0_u32, 0_u32);
        let mut cap_last_variant = [0_u32; 16];

        let enable_texture_maps = gpu3d.render_disp_cnt & (1 << 0) != 0;
        let vertex_ram = &gpu3d.vertex_ram[..];
        let polygons = &gpu3d.render_polygon_ram[..gpu3d.render_num_polygons as usize];

        for (i, &index) in polygons.iter().enumerate() {
            let polygon = &gpu3d.polygon_ram[index as usize];

            let nverts = polygon.num_vertices;
            let vtop = polygon.v_top;

            let (mut cur_vl, mut cur_vr) = (vtop, vtop);

            let mut rp = RenderPolygon {
                first_x_span: self.y_span_indices.len() as u32,
                attr: polygon.attr,
                ..RenderPolygon::default()
            };

            let mut found_variant = false;
            if i > 0 {
                // if the whole texture attribute matches
                // the texture layer will also match
                let prev_polygon = &gpu3d.polygon_ram[polygons[i.wrapping_sub(1)] as usize];
                found_variant = prev_polygon.tex_param == polygon.tex_param
                    && prev_polygon.tex_palette == polygon.tex_palette
                    && (prev_polygon.attr & 0x30) == (polygon.attr & 0x30)
                    && prev_polygon.is_shadow_mask == polygon.is_shadow_mask;
            }

            if !found_variant {
                let mut variant = Variant {
                    texture: VariantTexture::None,
                    sampler: None,
                    width: 0,
                    height: 0,
                    blend_mode: if polygon.is_shadow_mask { 4 } else { (polygon.attr >> 4) & 0x3 },
                    capture_y_offset: -1,
                };
                let mut texture_last_variant: Option<&mut u32> = None;
                // we always need to look up the texture to get the layer of the array texture
                let textype = (polygon.tex_param >> 26) & 0x7;
                if enable_texture_maps && textype != 0 {
                    let texaddr = polygon.tex_param & 0xFFFF;
                    let texwidth = texture_width(polygon.tex_param);
                    let texheight = texture_height(polygon.tex_param);
                    let mut capblock = None;
                    if textype == 7 && (texwidth == 128 || texwidth == 256) {
                        // if this is a direct color texture, and the width is 128 or 256
                        // then it might be a display capture
                        let startaddr = texaddr << 3;
                        let endaddr =
                            startaddr.wrapping_add(texheight.wrapping_mul(texwidth).wrapping_mul(2));

                        for b in startaddr >> 15..endaddr.wrapping_add(0x7FFF) >> 15 {
                            if let Some(blk) = captureinfo[(b & 0xF) as usize] {
                                capblock = Some(blk);
                            }
                        }
                    }

                    let last = if let Some(capblock) = capblock {
                        if texwidth == 128 {
                            variant.texture = VariantTexture::Capture128;
                            variant.capture_y_offset = ((texaddr >> 5) & 0x7F) as i32;
                            prev_tex_layer = capblock.into();
                        } else {
                            variant.texture = VariantTexture::Capture256;
                            variant.capture_y_offset = ((texaddr >> 6) & 0xFF) as i32;
                            prev_tex_layer = (capblock >> 2).into();
                        }
                        &mut cap_last_variant[usize::from(capblock & 0xF)]
                    } else {
                        let (texture, layer, last) = self.texcache.get_with_variant(
                            polygon.tex_param,
                            polygon.tex_palette,
                            gpu,
                        );
                        variant.texture = VariantTexture::Cached(texture);
                        prev_tex_layer = layer;
                        variant.capture_y_offset = -1;
                        last
                    };

                    let bit = |n: u32| (polygon.tex_param >> n) & 1 != 0;
                    let (wrap_s, wrap_t, mirror_s, mirror_t) = (bit(16), bit(17), bit(18), bit(19));
                    let mode = |wrap: bool, mirror: bool| match (wrap, mirror) {
                        (false, _) => 0_usize,
                        (true, false) => 1,
                        (true, true) => 2,
                    };
                    variant.sampler = Some(mode(wrap_s, mirror_s).wrapping_add(mode(wrap_t, mirror_t).wrapping_mul(3)));

                    if let Some(&known) = variants.get(*last as usize)
                        && known == variant
                    {
                        found_variant = true;
                        prev_variant = *last;
                    }
                    texture_last_variant = Some(last);
                }

                if !found_variant {
                    if let Some(j) = variants.iter().rposition(|known| *known == variant) {
                        prev_variant = j as u32;
                    } else if variants.len() < MAX_VARIANTS {
                        prev_variant = variants.len() as u32;
                        variant.width = texture_width(polygon.tex_param);
                        variant.height = texture_height(polygon.tex_param);
                        variants.push(variant);
                    } else {
                        error!("compute renderer: more than {MAX_VARIANTS} variants in a scene");
                        break;
                    }

                    if let Some(last) = texture_last_variant {
                        *last = prev_variant;
                    }
                }
            }
            rp.variant = prev_variant;
            rp.texture_layer = prev_tex_layer as f32;

            let facing = polygon.facing_view;
            let mut next_vl = step_vertex(cur_vl, nverts, facing);
            let mut next_vr = step_vertex(cur_vr, nverts, !facing);

            let mut scaled_positions = [[0_i32; 2]; 10];
            let (mut ytop, mut ybot) = (self.screen_height, 0);
            let used = scaled_positions.iter_mut().zip(&polygon.vertices).take(nverts as usize);
            for (position, &vertex) in used {
                let vertex = &gpu3d.vertex_ram[vertex as usize];
                *position = if self.hires_coordinates {
                    vertex.hires_position.map(|pos| pos.wrapping_mul(self.scale) >> 4)
                } else {
                    vertex.final_position.map(|pos| pos.wrapping_mul(self.scale))
                };
                ytop = ytop.min(position[1]);
                ybot = ybot.max(position[1]);
            }
            rp.y_top = ytop;
            rp.y_bot = ybot;
            rp.x_min = self.screen_width;
            rp.x_max = 0;

            let poly_idx = i as u16;
            if ybot == ytop {
                let (mut vtop, mut vbot) = (0, 0);

                rp.y_bot = rp.y_bot.wrapping_add(1);

                for j in [1, nverts.wrapping_sub(1).min(9)] {
                    let x = |v: u32| scaled_positions[v as usize][0];
                    if x(j) < x(vtop) {
                        vtop = j;
                    }
                    if x(j) > x(vbot) {
                        vbot = j;
                    }
                }

                let cur_span_l = self.y_span_setups.len() as u16;
                let span = setup_y_span_dummy(
                    &mut rp,
                    vertex_ram,
                    polygon,
                    vtop as usize,
                    false,
                    &scaled_positions,
                );
                self.y_span_setups.push(span);
                let cur_span_r = self.y_span_setups.len() as u16;
                let span =
                    setup_y_span_dummy(&mut rp, vertex_ram, polygon, vbot as usize, true, &scaled_positions);
                self.y_span_setups.push(span);

                self.y_span_indices.push([poly_idx, cur_span_l, cur_span_r, ytop as u16]);
            } else {
                let edge = |from: u32, to: u32| (from as usize, to as usize);
                let mut cur_span_l = self.y_span_setups.len() as u16;
                let span = setup_y_span(
                    &mut rp,
                    vertex_ram,
                    polygon,
                    edge(cur_vl, next_vl),
                    false,
                    &scaled_positions,
                );
                self.y_span_setups.push(span);
                let mut cur_span_r = self.y_span_setups.len() as u16;
                let span = setup_y_span(
                    &mut rp,
                    vertex_ram,
                    polygon,
                    edge(cur_vr, next_vr),
                    true,
                    &scaled_positions,
                );
                self.y_span_setups.push(span);

                let y_of = |v: u32| scaled_positions[v as usize][1];
                for y in ytop..ybot {
                    if y >= y_of(next_vl) && cur_vl != polygon.v_bottom {
                        while y >= y_of(next_vl) && cur_vl != polygon.v_bottom {
                            cur_vl = next_vl;
                            next_vl = step_vertex(cur_vl, nverts, facing);
                        }

                        cur_span_l = self.y_span_setups.len() as u16;
                        let span = setup_y_span(
                            &mut rp,
                            vertex_ram,
                            polygon,
                            edge(cur_vl, next_vl),
                            false,
                            &scaled_positions,
                        );
                        self.y_span_setups.push(span);
                    }
                    if y >= y_of(next_vr) && cur_vr != polygon.v_bottom {
                        while y >= y_of(next_vr) && cur_vr != polygon.v_bottom {
                            cur_vr = next_vr;
                            next_vr = step_vertex(cur_vr, nverts, !facing);
                        }

                        cur_span_r = self.y_span_setups.len() as u16;
                        let span = setup_y_span(
                            &mut rp,
                            vertex_ram,
                            polygon,
                            edge(cur_vr, next_vr),
                            true,
                            &scaled_positions,
                        );
                        self.y_span_setups.push(span);
                    }

                    self.y_span_indices.push([poly_idx, cur_span_l, cur_span_r, y as u16]);
                }
            }

            self.render_polygons.push(rp);
        }
        variants
    }

    /// Writes the Y spans, setup indices and polygons to the GPU.
    fn upload_polygons(&mut self) {
        if self.y_span_setups.len() > self.y_span_setup_capacity {
            self.y_span_setup_capacity = self.y_span_setups.len().next_power_of_two();
            let size = self.y_span_setup_capacity.wrapping_mul(size_of::<SpanSetupY>());
            unsafe {
                let gl = &self.objects.gl;
                gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(self.y_span_setup_memory));
                gl.buffer_data_size(glow::SHADER_STORAGE_BUFFER, size as i32, glow::DYNAMIC_DRAW);
            }
        }
        if self.y_span_indices.len() > self.y_span_indices_capacity {
            self.alloc_y_span_indices(self.y_span_indices.len().next_power_of_two());
        }
        if self.render_polygons.len() > MAX_POLYGONS {
            // cannot happen: polygon RAM holds 2048
            self.render_polygons.truncate(MAX_POLYGONS);
        }

        let gl = &self.objects.gl;
        unsafe {
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(self.y_span_setup_memory));
            let spans = bytes_of(&self.y_span_setups);
            gl.buffer_sub_data_u8_slice(glow::SHADER_STORAGE_BUFFER, 0, spans);

            gl.bind_buffer(glow::TEXTURE_BUFFER, Some(self.y_span_indices_texture_memory));
            let indices = bytes_of(self.y_span_indices.as_flattened());
            gl.buffer_sub_data_u8_slice(glow::TEXTURE_BUFFER, 0, indices);

            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(self.render_polygon_memory));
            let polygons = bytes_of(&self.render_polygons);
            gl.buffer_sub_data_u8_slice(glow::SHADER_STORAGE_BUFFER, 0, polygons);
            // we haven't accessed image data yet, so we don't need to invalidate anything
        }
    }

    fn meta_uniform(&self, gpu3d: &Gpu3d, num_variants: usize) -> MetaUniform {
        let rgb6 = |color: u32| rgb5_to_rgb6(color);
        let mut toon_table = [[0_u32; 4]; 34];
        for (entry, &color) in toon_table.iter_mut().zip(&gpu3d.render_toon_table) {
            entry[0] = rgb6(color.into());
        }
        for (entry, &density) in toon_table.iter_mut().zip(&gpu3d.render_fog_density_table) {
            entry[1] = density.into();
        }
        for (entry, &color) in toon_table.iter_mut().zip(&gpu3d.render_edge_table) {
            entry[2] = rgb6(color.into());
        }

        let attr1 = gpu3d.render_clear_attr1;
        let attr2 = gpu3d.render_clear_attr2;
        let [xoff, yoff] = [16, 24].map(|bit: u32| (attr2.wrapping_shr(bit) & 0xFF) as f32 / 256.0);
        let fog = gpu3d.render_fog_color;
        MetaUniform {
            num_polygons: self.render_polygons.len() as u32,
            num_variants: num_variants as u32,
            alpha_ref: gpu3d.render_alpha_ref.into(),
            disp_cnt: gpu3d.render_disp_cnt,
            toon_table,
            clear_color: rgb6(attr1) | (((attr1 >> 16) & 0x1F) << 24),
            clear_depth: ((attr2 & 0x7FFF) << 9) | 0x1FF,
            clear_attr: attr1 & 0x3F00_8000,
            fog_offset: gpu3d.render_fog_offset,
            fog_shift: gpu3d.render_fog_shift,
            fog_color: rgb6(fog) | (((fog >> 16) & 0x1F) << 24),
            clear_bitmap_offset: [xoff, yoff],
        }
    }

    pub fn render_frame(&mut self, shared: &Shared) {
        while self.needs_shader_compile() {
            self.shader_compile_step();
        }
        let mut nds = self.nds;
        let (textures_changed, clr_bitmap_dirty) = self.texcache.update(&mut nds.gpu);
        let gpu3d = &nds.gpu.gpu3d;
        if !textures_changed && gpu3d.render_frame_identical && !self.redraw {
            return;
        }
        let Some(programs) = self.programs.iter().copied().collect::<Option<Vec<_>>>() else {
            return; // a shader failed, which was logged
        };
        self.redraw = false;

        // if we're using a clear bitmap, set that up
        self.clear_bitmap_dirty |= clr_bitmap_dirty;
        if gpu3d.render_disp_cnt & (1 << 14) != 0 {
            self.update_clear_bitmap();
        }

        let variants = self.build_polygons();
        let num_y_spans = self.y_span_setups.len();
        let num_setup_indices = self.y_span_indices.len() as u32;
        let num_polygons = self.render_polygons.len() as u32;
        if num_y_spans > 0 {
            self.upload_polygons();
        }

        let gl = &self.objects.gl;
        let ssbo = glow::SHADER_STORAGE_BUFFER;
        let barrier = glow::SHADER_STORAGE_BARRIER_BIT | glow::COMMAND_BARRIER_BIT;
        unsafe {
            // bind everything
            gl.bind_buffer_base(ssbo, 0, Some(self.render_polygon_memory));

            gl.bind_buffer_base(ssbo, 1, Some(self.x_span_setup_memory));
            gl.bind_buffer_base(ssbo, 2, Some(self.y_span_setup_memory));

            gl.bind_buffer_base(ssbo, 5, Some(self.final_tile_memory));
            gl.bind_buffer_base(ssbo, 6, Some(self.bin_result_memory));
            gl.bind_buffer_base(ssbo, 7, Some(self.work_desc_memory));

            let meta = self.meta_uniform(gpu3d, variants.len());
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(self.meta_uniform_memory));
            let meta = bytes_of(std::slice::from_ref(&meta));
            gl.buffer_sub_data_u8_slice(glow::UNIFORM_BUFFER, 0, meta);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(self.meta_uniform_memory));

            gl.use_program(Some(programs[CLEAR_COARSE_BIN_MASK_SHADER]));
            let tiles = self.tiles_per_line.wrapping_mul(self.tile_lines);
            let groups = tiles.checked_div(self.clear_coarse_bin_mask_local_size).unwrap_or(0);
            gl.dispatch_compute(groups as u32, 1, 1);
        }

        let mut wbuffer = 0;
        if num_y_spans > 0 {
            let first = gpu3d.render_polygon_ram[0] as usize;
            wbuffer = usize::from(gpu3d.polygon_ram[first].w_buffer);
            let num_variants = variants.len() as u32;
            unsafe {
                gl.use_program(Some(programs[CLEAR_INDIRECT_WORK_COUNT_SHADER]));
                gl.dispatch_compute(num_variants.div_ceil(32), 1, 1);

                // calculate x-spans
                let texture = Some(self.y_span_indices_texture);
                let access = glow::READ_ONLY;
                gl.bind_image_texture(0, texture, 0, false, 0, access, glow::RGBA16UI);
                gl.use_program(Some(programs[INTERP_X_SPANS.wrapping_add(wbuffer)]));
                gl.dispatch_compute(num_setup_indices.div_ceil(32), 1, 1);
                gl.memory_barrier(barrier);

                // bin polygons
                gl.use_program(Some(programs[BIN_COMBINED_SHADER]));
                let x = self.screen_width.checked_div(self.coarse_tile_w).unwrap_or(0);
                let y = self.screen_height.checked_div(self.coarse_tile_h).unwrap_or(0);
                gl.dispatch_compute(num_polygons.div_ceil(32), x as u32, y as u32);
                gl.memory_barrier(barrier);

                // calculate list offsets
                gl.use_program(Some(programs[CALCULATE_WORK_LIST_OFFSET]));
                gl.dispatch_compute(num_variants.div_ceil(32), 1, 1);
                gl.memory_barrier(barrier);

                // sort shader work
                gl.use_program(Some(programs[SORT_WORK_SHADER]));
                gl.bind_buffer(glow::DISPATCH_INDIRECT_BUFFER, Some(self.bin_result_memory));
                gl.dispatch_compute_indirect(SORT_WORK_WORK_COUNT_OFFSET as i32);
                gl.memory_barrier(barrier);

                bind_texture(gl, 1, glow::TEXTURE_2D_ARRAY, Some(shared.capture_128));
                bind_texture(gl, 2, glow::TEXTURE_2D_ARRAY, Some(shared.capture_256));

                gl.active_texture(glow::TEXTURE0);

                for (i, buffer) in (2..).zip(self.tile_memory) {
                    gl.bind_buffer_base(ssbo, i, Some(buffer));
                }
            }

            // rasterise
            self.rasterise(&programs, &variants, wbuffer);
        }
        unsafe {
            gl.memory_barrier(glow::SHADER_STORAGE_BARRIER_BIT);

            gl.bind_sampler(0, None);
            gl.bind_sampler(1, None);
            bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.clear_bitmap_tex[0]));
            bind_texture(gl, 1, glow::TEXTURE_2D, Some(self.clear_bitmap_tex[1]));

            // compose final image
            gl.use_program(Some(programs[DEPTH_BLEND_SHADER.wrapping_add(wbuffer)]));
            let x = self.screen_width.checked_div(self.tile_size).unwrap_or(0);
            let y = self.screen_height.checked_div(self.tile_size).unwrap_or(0);
            gl.dispatch_compute(x as u32, y as u32, 1);
            gl.memory_barrier(glow::SHADER_STORAGE_BARRIER_BIT);

            let output = Some(self.output);
            gl.bind_image_texture(0, output, 0, false, 0, glow::WRITE_ONLY, glow::RGBA8);
            let mut final_pass_shader = 0;
            let disp_cnt = gpu3d.render_disp_cnt;
            if disp_cnt & (1 << 4) != 0 {
                final_pass_shader |= 0x4;
            }
            if disp_cnt & (1 << 7) != 0 {
                final_pass_shader |= 0x2;
            }
            if disp_cnt & (1 << 5) != 0 {
                final_pass_shader |= 0x1;
            }

            gl.use_program(Some(programs[FINAL_PASS_SHADER.wrapping_add(final_pass_shader)]));
            let x = self.screen_width.checked_div(32).unwrap_or(0);
            gl.dispatch_compute(x as u32, self.screen_height as u32, 1);
            gl.memory_barrier(glow::SHADER_IMAGE_ACCESS_BARRIER_BIT);

            gl.bind_sampler(0, None);
            gl.bind_sampler(1, None);
            gl.bind_sampler(2, None);
        }
    }

    /// One indirect dispatch per variant.
    fn rasterise(&self, programs: &[glow::Program], variants: &[Variant], wbuffer: usize) {
        let gl = &self.objects.gl;
        let highlight_mode = self.nds.gpu.gpu3d.render_disp_cnt & (1 << 1) != 0;

        let shaders_no_texture = [
            RASTERISE_NO_TEXTURE,
            RASTERISE_NO_TEXTURE,
            if highlight_mode { RASTERISE_NO_TEXTURE_HIGHLIGHT } else { RASTERISE_NO_TEXTURE_TOON },
            RASTERISE_NO_TEXTURE,
            RASTERISE_SHADOW_MASK,
        ];
        let shaders_use_texture = [
            RASTERISE_USE_TEXTURE_MODULATE,
            RASTERISE_USE_TEXTURE_DECAL,
            if highlight_mode { RASTERISE_USE_TEXTURE_HIGHLIGHT } else { RASTERISE_USE_TEXTURE_TOON },
            RASTERISE_USE_TEXTURE_DECAL,
            RASTERISE_SHADOW_MASK,
        ];

        let location = |index| glow::NativeUniformLocation(index);
        let mut prev_shader = None;
        let mut prev_texture = VariantTexture::None;
        let mut prev_sampler = None;
        for (i, variant) in (0_u32..).zip(variants) {
            let blend_mode = variant.blend_mode as usize;
            let shader = if variant.texture == VariantTexture::None {
                shaders_no_texture[blend_mode]
            } else {
                let mut texunit = 0;
                let mut unitchange = false;
                if variant.texture != prev_texture {
                    let iscap = variant.texture.is_capture();
                    let previscap = prev_texture.is_capture();
                    if iscap {
                        unitchange = true;
                        texunit = if variant.texture == VariantTexture::Capture128 { 1 } else { 2 };
                    } else if previscap {
                        unitchange = true;
                    }

                    if let (0, VariantTexture::Cached(texture)) = (texunit, variant.texture) {
                        unsafe { gl.bind_texture(glow::TEXTURE_2D_ARRAY, texture) };
                    }
                    prev_texture = variant.texture;
                }
                if variant.sampler != prev_sampler || unitchange {
                    let sampler = variant.sampler.map(|index| self.samplers[index]);
                    unsafe { gl.bind_sampler(texunit, sampler) };
                    prev_sampler = variant.sampler;
                }
                shaders_use_texture[blend_mode]
            };
            let shader = programs[shader.wrapping_add(wbuffer)];
            unsafe {
                if prev_shader != Some(shader) {
                    gl.use_program(Some(shader));
                    prev_shader = Some(shader);
                }

                gl.uniform_1_u32(Some(&location(UNIFORM_IDX_CUR_VARIANT)), i);
                let [w, h] = [variant.width, variant.height].map(|size| 1.0 / size as f32);
                gl.uniform_2_f32(Some(&location(UNIFORM_IDX_TEXTURE_SIZE)), w, h);
                let is_capture = location(UNIFORM_IDX_TEX_IS_CAPTURE);
                if variant.capture_y_offset == -1 {
                    gl.uniform_1_i32(Some(&is_capture), 0);
                } else {
                    gl.uniform_1_i32(Some(&is_capture), if variant.width == 128 { 1 } else { 2 });
                    let offset = variant.capture_y_offset as f32 / variant.height as f32;
                    gl.uniform_1_f32(Some(&location(UNIFORM_IDX_CAPTURE_Y_OFFSET)), offset);
                }
                gl.bind_buffer(glow::DISPATCH_INDIRECT_BUFFER, Some(self.bin_result_memory));
                let offset = VARIANT_WORK_COUNT_OFFSET.wrapping_add((i as usize).wrapping_mul(4 * 4));
                gl.dispatch_compute_indirect(offset as i32);
            }
        }
    }
}

impl Drop for ComputeRenderer3d {
    fn drop(&mut self) {
        self.texcache.reset();
        self.delete_shaders();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_shaders() {
        assert_eq!(size_of::<SpanSetupY>(), 31 * 4);
        assert_eq!(size_of::<RenderPolygon>(), 10 * 4);
        // std140: 4 words, the uvec4 table, 6 words, then the vec2 at 584
        assert_eq!(size_of::<MetaUniform>(), 592);
        assert_eq!(std::mem::offset_of!(MetaUniform, clear_bitmap_offset), 584);
        assert_eq!(SORT_WORK_WORK_COUNT_OFFSET, 5120);
    }

    #[test]
    fn tiles_grow_with_the_scale() {
        assert_eq!(tile_config(1), (8, 4, 64));
        assert_eq!(tile_config(4), (8, 4, 64));
        assert_eq!(tile_config(5), (16, 4, 64));
        assert_eq!(tile_config(8), (16, 4, 64));
        assert_eq!(tile_config(9), (32, 6, 48));
        assert_eq!(tile_config(16), (32, 6, 48));
    }

    #[test]
    fn vertices_step_around_the_polygon() {
        assert_eq!(step_vertex(3, 4, true), 0);
        assert_eq!(step_vertex(0, 4, false), 3);
        assert_eq!(step_vertex(1, 4, true), 2);
        assert_eq!(step_vertex(2, 4, false), 1);
    }

    #[test]
    fn slopes_follow_melonds() {
        let vertex_ram = vec![Vertex::default(); 2];
        let poly = Polygon { vertices: [0, 1, 0, 0, 0, 0, 0, 0, 0, 0], ..Polygon::default() };
        let mut positions = [[0; 2]; 10];
        let mut rp = RenderPolygon { x_min: 256, ..RenderPolygon::default() };

        // 45 degrees, left side
        positions[1] = [10, 10];
        let span = setup_y_span(&mut rp, &vertex_ram, &poly, (0, 1), false, &positions);
        assert_eq!((span.x_min, span.x_max, span.increment, span.dx_initial), (0, 9, 0x40000, 0));
        assert_eq!((span.i0, span.i1, span.i_recip), (0, 10, 107_374_182));
        assert_eq!((rp.x_min, rp.x_max, rp.x_max_y), (0, 9, 10));

        // x-major, right side, going left
        positions[0] = [40, 0];
        positions[1] = [0, 10];
        let span = setup_y_span(&mut rp, &vertex_ram, &poly, (0, 1), true, &positions);
        let increment = 40 * 26214;
        assert_eq!(span.increment, increment);
        assert_eq!(span.dx_initial, 0x20000 + 0x40000);
        assert_eq!((span.i0, span.i1), (39, -1));
        assert_eq!(span.x_cov_incr, 256);

        // vertical, right side
        positions[0] = [5, 0];
        positions[1] = [5, 8];
        let span = setup_y_span(&mut rp, &vertex_ram, &poly, (0, 1), true, &positions);
        assert_eq!((span.x_min, span.x_max, span.increment, span.dx_initial), (4, 4, 0, -0x40000));
        assert_eq!(span.linear, 1);
    }
}
