//! `GPU3D.cpp`, `GPU3D.h`: the geometry engine and the 3D registers.
//!
//! ```text
//!   GXFIFO ports ─► cmd_fifo (256) ─► cmd_pipe (4) ─► execute_command
//!        │ full: cmd_stall_queue, CPU stops               │
//!        ▼                                                ▼
//!   vertices ─ clip matrix ─► temp_vertex_buffer ─ cull, clip ─► vertex/polygon RAM
//!                                                                │ swap at VBlank
//!                                                                ▼
//!                                           render_polygon_ram, render_* registers
//! ```
//!
//! Polygons refer to their vertices, and the engine to its polygons, by index
//! into the whole (both banks') RAM.

use std::marker::PhantomPinned;

use crate::{
    fifo::Fifo,
    logging::debug,
    mem::boxed_array,
    nds::{IRQ_GXFIFO, NdsPtr},
    savestate::Savestate,
};

// 3D engine notes
//
// vertex/polygon RAM is filled when a complete polygon is defined, after it's been culled and clipped
// 04000604 reads from bank used by renderer
// bank used by renderer is emptied at scanline ~192
// banks are swapped at scanline ~194
// TODO: needs more investigation. it's weird.
//
// clipping rules:
// * if a shared vertex in a strip is clipped, affected polygons are converted into single polygons
//   strip is resumed at the first eligible polygon
//
// clipping exhibits oddities on the real thing. bad precision? fancy algorithm? TODO: investigate.
//
// vertex color precision:
// * vertex colors are kept at 5-bit during clipping. makes for shitty results.
// * vertex colors are converted to 9-bit before drawing, as such:
//   if (x > 0) x = (x << 4) + 0xF
//   the added bias affects interpolation.
//
// depth buffer:
// Z-buffering mode: val = ((Z * 0x800 * 0x1000) / W) + 0x7FFEFF (nope, wrong. TODO update)
// W-buffering mode: val = W
//
// formula for clear depth: (GBAtek is wrong there)
// clearZ = (val * 0x200) + 0x1FF;
//
// alpha is 5-bit
//
// matrix push/pop on the position matrix are always applied to the vector matrix too, even in position-only mode
// store/restore too, probably (TODO: confirm)
// (the idea is that each position matrix has an associated vector matrix)
//
// TODO: check if translate works on the vector matrix? seems pointless
//
// viewport Y coordinates are upside-down
//
// several registers are latched upon VBlank, the renderer uses the latched registers
// latched registers include:
// DISP3DCNT
// alpha test ref value
// fog color, offset, density table
// toon table
// edge table
// clear attributes
//
// TODO: check how DISP_1DOT_DEPTH works and whether it's latched
//
// TODO: emulate GPU hanging
// * when calling BEGIN with an incomplete polygon defined
// * probably same with BOXTEST
// * when sending vertices immediately after a BOXTEST
//
// TODO: test results should probably not be presented immediately, even if we set the busy flag

// command execution notes
//
// timings given by GBAtek are for individual commands
// actual display lists have different timing characteristics
// * vertex pipeline: individual vertex commands are able to execute in parallel
//   with certain other commands
// * similarly, the normal command can execute in parallel with a subsequent vertex
// * polygon pipeline: each vertex which completes a polygon takes longer to run
//   and imposes rules on when further vertex commands can run
//   (one every 9-cycle time slot during polygon setup)
//   polygon setup time is 27 cycles for a triangle and 36 for a quad
//   except: only one time slot is taken if the polygon is rejected by culling/clipping
// * additionally, some commands (BEGIN, LIGHT_VECTOR, BOXTEST) stall the polygon pipeline

const fn cmd_num_params(cmd: u8) -> u32 {
    match cmd {
        0x10 | 0x12..=0x14 | 0x20..=0x22 | 0x24..=0x2B | 0x30..=0x33 => 1,
        0x40 | 0x50 | 0x60 | 0x72 => 1,
        0x16 | 0x18 => 16,
        0x17 | 0x19 => 12,
        0x1A => 9,
        0x1B | 0x1C | 0x70 => 3,
        0x23 | 0x71 => 2,
        0x34 => 32,
        _ => 0,
    }
}

static CMD_NUM_PARAMS: [u8; 256] = {
    let mut table = [0; 256];
    let mut cmd = 0;
    while cmd < 256 {
        table[cmd] = cmd_num_params(cmd as u8) as u8;
        cmd = cmd.wrapping_add(1);
    }
    table
};

/// Vertices in one bank of the vertex RAM.
pub const VERTEX_RAM_SIZE: u32 = 6144;
/// Polygons in one bank of the polygon RAM.
pub const POLYGON_RAM_SIZE: u32 = 2048;

const GXSTAT_TEST_BUSY: u32 = 1 << 0;
const GXSTAT_BOX_TEST: u32 = 1 << 1;
const GXSTAT_STACK_BUSY: u32 = 1 << 14;
const GXSTAT_STACK_ERROR: u32 = 1 << 15;
const GXSTAT_BUSY: u32 = 1 << 27;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vertex {
    pub position: [i32; 4],
    pub color: [i32; 3],
    pub tex_coords: [i16; 2],

    pub clipped: bool,

    // final vertex attributes.
    // allows them to be reused in polygon strips.
    pub final_position: [i32; 2],
    pub final_color: [i32; 3],

    /// hi-res position (4-bit fractional part)
    // TODO maybe: hi-res color? (that survives clipping)
    pub hires_position: [i32; 2],
}

impl Vertex {
    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var_array(&mut self.position);
        file.var_array(&mut self.color);
        file.var_array(&mut self.tex_coords);
        file.bool32(&mut self.clipped);
        file.var_array(&mut self.final_position);
        file.var_array(&mut self.final_color);
        file.var_array(&mut self.hires_position);
    }
}

/// For no vertex or polygon.
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Polygon {
    /// Indices into `vertex_ram`.
    pub vertices: [u32; 10],
    pub num_vertices: u32,

    pub final_z: [i32; 10],
    pub final_w: [i32; 10],
    pub w_buffer: bool,

    pub attr: u32,
    pub tex_param: u32,
    pub tex_palette: u32,

    pub degenerate: bool,

    pub facing_view: bool,
    pub translucent: bool,

    pub is_shadow_mask: bool,
    pub is_shadow: bool,

    /// 0=regular 1=line
    pub kind: u32,

    // vertex indices
    pub v_top: u32,
    pub v_bottom: u32,
    // Y coords
    pub y_top: i32,
    pub y_bottom: i32,
    // associated X coords
    pub x_top: i32,
    pub x_bottom: i32,

    pub sort_key: u32,
}

impl Default for Polygon {
    fn default() -> Self {
        Self {
            vertices: [NONE; 10],
            num_vertices: 0,
            final_z: [0; 10],
            final_w: [0; 10],
            w_buffer: false,
            attr: 0,
            tex_param: 0,
            tex_palette: 0,
            degenerate: false,
            facing_view: false,
            translucent: false,
            is_shadow_mask: false,
            is_shadow: false,
            kind: 0,
            v_top: 0,
            v_bottom: 0,
            y_top: 0,
            y_bottom: 0,
            x_top: 0,
            x_bottom: 0,
            sort_key: 0,
        }
    }
}

impl Polygon {
    fn do_savestate(&mut self, file: &mut Savestate, vertex_ram: &[Vertex]) {
        file.var_array(&mut self.vertices);
        file.var(&mut self.num_vertices);

        file.var_array(&mut self.final_z);
        file.var_array(&mut self.final_w);
        file.bool32(&mut self.w_buffer);

        file.var(&mut self.attr);
        file.var(&mut self.tex_param);
        file.var(&mut self.tex_palette);

        file.bool32(&mut self.facing_view);
        file.bool32(&mut self.translucent);

        file.bool32(&mut self.is_shadow_mask);
        file.bool32(&mut self.is_shadow);

        if file.is_at_least_version(4, 1) {
            file.var(&mut self.kind);
        } else {
            self.kind = 0;
        }

        file.var(&mut self.v_top);
        file.var(&mut self.v_bottom);
        file.var(&mut self.y_top);
        file.var(&mut self.y_bottom);
        file.var(&mut self.x_top);
        file.var(&mut self.x_bottom);

        file.var(&mut self.sort_key);

        if !file.saving() {
            self.degenerate = self.y_bottom > 192
                || self.vertices.iter().take(self.num_vertices as usize).any(|vertex| {
                    vertex_ram.get(*vertex as usize).is_none_or(|vtx| vtx.position[3] == 0)
                });
        }
    }
}

/// Row by row; the vectors are on the left: `v * m`.
pub type Matrix = [i32; 16];

const IDENTITY: Matrix = [0x1000, 0, 0, 0, 0, 0x1000, 0, 0, 0, 0, 0x1000, 0, 0, 0, 0, 0x1000];

const fn mul(a: i32, b: i32) -> i64 {
    (a as i64).wrapping_mul(b as i64)
}

/// Component `i` of `v * m`, with 24 fractional bits.
#[inline(always)]
const fn row_times_column(v: [i32; 4], m: &Matrix, i: usize) -> i64 {
    mul(v[0], m[i])
        .wrapping_add(mul(v[1], m[i | 4]))
        .wrapping_add(mul(v[2], m[i | 8]))
        .wrapping_add(mul(v[3], m[i | 12]))
}

const fn transform(v: [i32; 4], m: &Matrix) -> [i32; 4] {
    [
        (row_times_column(v, m, 0) >> 12) as i32,
        (row_times_column(v, m, 1) >> 12) as i32,
        (row_times_column(v, m, 2) >> 12) as i32,
        (row_times_column(v, m, 3) >> 12) as i32,
    ]
}

/// The 3x3 part only, in 32 bits.
const fn transform_normal(v: [i16; 3], m: &Matrix) -> [i32; 3] {
    const fn component(v: [i16; 3], m: &Matrix, i: usize) -> i32 {
        (v[0] as i32)
            .wrapping_mul(m[i])
            .wrapping_add((v[1] as i32).wrapping_mul(m[i | 4]))
            .wrapping_add((v[2] as i32).wrapping_mul(m[i | 8]))
    }
    [component(v, m, 0), component(v, m, 1), component(v, m, 2)]
}

fn matrix_load_4x4(m: &mut Matrix, s: &[i32; 32]) {
    m.copy_from_slice(&s[..16]);
}

const fn matrix_load_4x3(m: &mut Matrix, s: &[i32; 32]) {
    *m =
        [s[0], s[1], s[2], 0, s[3], s[4], s[5], 0, s[6], s[7], s[8], 0, s[9], s[10], s[11], 0x1000];
}

/// m = s*m
fn matrix_mult_4x4(m: &mut Matrix, s: &[i32; 32]) {
    let old = *m;
    for (row, s) in m.as_chunks_mut().0.iter_mut().zip(s.as_chunks::<4>().0) {
        *row = transform(*s, &old);
    }
}

/// m = s*m
const fn matrix_mult_4x3(m: &mut Matrix, s: &[i32; 32]) {
    let old = *m;
    let rows = m.as_chunks_mut().0;
    rows[0] = transform([s[0], s[1], s[2], 0], &old);
    rows[1] = transform([s[3], s[4], s[5], 0], &old);
    rows[2] = transform([s[6], s[7], s[8], 0], &old);
    rows[3] = transform([s[9], s[10], s[11], 0x1000], &old);
}

/// m = s*m
const fn matrix_mult_3x3(m: &mut Matrix, s: &[i32; 32]) {
    let old = *m;
    let rows = m.as_chunks_mut().0;
    rows[0] = transform([s[0], s[1], s[2], 0], &old);
    rows[1] = transform([s[3], s[4], s[5], 0], &old);
    rows[2] = transform([s[6], s[7], s[8], 0], &old);
}

fn matrix_scale(m: &mut Matrix, s: &[i32; 32]) {
    for (row, s) in m.as_chunks_mut::<4>().0.iter_mut().zip(&s[..3]) {
        *row = row.map(|val| (mul(*s, val) >> 12) as i32);
    }
}

fn matrix_translate(m: &mut Matrix, s: &[i32; 32]) {
    let moved = transform([s[0], s[1], s[2], 0], m);
    for (val, moved) in m[12..].iter_mut().zip(moved) {
        *val = val.wrapping_add(moved);
    }
}

/// Three signed 10-bit numbers.
const fn unpack_normal(param: u32) -> [i16; 3] {
    const fn unpack(val: u32) -> i16 {
        ((val << 6) as i16) >> 6
    }
    [unpack(param), unpack(param >> 10), unpack(param >> 20)]
}

/// The 5-bit components of a color.
const fn unpack_color(param: u32) -> [u8; 3] {
    [(param & 0x1F) as u8, ((param >> 5) & 0x1F) as u8, ((param >> 10) & 0x1F) as u8]
}

// ---- Clipping -------------------------------

fn clip_segment<const COMP: usize, const ATTRIBS: bool>(
    plane: i32,
    vin: &Vertex,
    vout: &Vertex,
) -> Vertex {
    let distance =
        |vtx: &Vertex| vtx.position[3].wrapping_sub(plane.wrapping_mul(vtx.position[COMP]));
    let factor_num = i64::from(distance(vin));
    let factor_den = distance(vin).wrapping_sub(distance(vout));

    // `(vout - vin) * num / den`
    let offset = |vin: i32, vout: i32| {
        i64::from(vout.wrapping_sub(vin))
            .wrapping_mul(factor_num)
            .checked_div(factor_den.into())
            .unwrap_or(0) as i32
    };

    let mut outbuf = Vertex { clipped: true, ..Vertex::default() };
    for i in 0..4 {
        if i != COMP {
            outbuf.position[i] =
                vin.position[i].wrapping_add(offset(vin.position[i], vout.position[i]));
        }
    }
    outbuf.position[COMP] = plane.wrapping_mul(outbuf.position[3]);

    if ATTRIBS {
        for (out, (vin, vout)) in outbuf.color.iter_mut().zip(vin.color.iter().zip(vout.color)) {
            *out = vin.wrapping_add(offset(*vin, vout));
        }
        for (out, (vin, vout)) in
            outbuf.tex_coords.iter_mut().zip(vin.tex_coords.iter().zip(vout.tex_coords))
        {
            *out = vin.wrapping_add(offset((*vin).into(), vout.into()) as i16);
        }
    }
    outbuf
}

/// Vertices being clipped. More than 10 can not come from a convex polygon.
struct ClipBuffer {
    vertices: [Vertex; 10],
    len: usize,
}

impl ClipBuffer {
    const fn push(&mut self, vtx: Vertex) {
        if self.len < 10 {
            self.vertices[self.len] = vtx;
            self.len = self.len.wrapping_add(1);
        }
    }
}

/// One side of [`clip_against_plane`]. `None` is a polygon beyond the far plane.
fn clip_against_side<const COMP: usize, const ATTRIBS: bool>(
    plane: i32,
    polygon_attr: u32,
    src: &[Vertex; 10],
    nverts: usize,
    clipstart: usize,
) -> Option<ClipBuffer> {
    let outside = |vtx: &Vertex| {
        if plane > 0 {
            vtx.position[COMP] > vtx.position[3]
        } else {
            vtx.position[COMP] < vtx.position[3].wrapping_neg()
        }
    };

    // the first `clipstart` vertices are known to be inside
    let mut dst = ClipBuffer { vertices: *src, len: clipstart };
    for i in clipstart..nverts {
        let vtx = &src[i];
        if !outside(vtx) {
            dst.push(*vtx);
            continue;
        }
        if plane > 0 && COMP == 2 && polygon_attr & (1 << 12) == 0 {
            return None;
        }
        let prev = i.checked_sub(1).unwrap_or(nverts.wrapping_sub(1));
        let next = i.wrapping_add(1);
        let next = if next >= nverts { 0 } else { next };
        for other in [prev, next] {
            if !outside(&src[other]) {
                dst.push(clip_segment::<COMP, ATTRIBS>(plane, vtx, &src[other]));
            }
        }
    }
    Some(dst)
}

fn clip_against_plane<const COMP: usize, const ATTRIBS: bool>(
    polygon_attr: u32,
    vertices: &mut [Vertex; 10],
    nverts: usize,
    clipstart: usize,
) -> usize {
    let clip = clip_against_side::<COMP, ATTRIBS>;
    let Some(dst) = clip(1, polygon_attr, vertices, nverts, clipstart)
        .and_then(|buf| clip(-1, polygon_attr, &buf.vertices, buf.len, clipstart))
    else {
        return 0;
    };
    *vertices = dst.vertices;

    // checkme
    for vtx in vertices.iter_mut().take(dst.len) {
        for color in &mut vtx.color {
            *color |= 0xFFF;
        }
    }
    dst.len
}

/// Returns the number of vertices after clipping.
fn clip_polygon<const ATTRIBS: bool>(
    polygon_attr: u32,
    vertices: &mut [Vertex; 10],
    nverts: usize,
    clipstart: usize,
) -> usize {
    // clip.
    // for each vertex:
    // if it's outside, check if the previous and next vertices are inside
    // if so, place a new vertex at the edge of the view volume

    // TODO: check for 1-dot polygons
    // TODO: the hardware seems to use a different algorithm. it reacts differently to vertices with W=0
    // some vertices that should get Y=-0x1000 get Y=0x1000 for some reason on hardware. it doesn't make sense.
    // clipping seems to process the Y plane before the X plane.

    // Z clipping
    let nverts = clip_against_plane::<2, ATTRIBS>(polygon_attr, vertices, nverts, clipstart);
    // Y clipping
    let nverts = clip_against_plane::<1, ATTRIBS>(polygon_attr, vertices, nverts, clipstart);
    // X clipping
    clip_against_plane::<0, ATTRIBS>(polygon_attr, vertices, nverts, clipstart)
}

pub struct Gpu3d {
    nds: NdsPtr,

    // the entries are the parameter, then the command from bit 32
    cmd_fifo: Fifo<u64, 256>,
    cmd_pipe: Fifo<u64, 4>,
    cmd_stall_queue: Fifo<u64, 64>,

    zero_dot_w_limit: u32,

    gx_stat: u32,

    exec_params: [u32; 32],
    exec_param_count: u32,

    cycle_count: i32,
    vertex_pipeline: i32,
    normal_pipeline: i32,
    polygon_pipeline: i32,
    vertex_slot_counter: i32,
    vertex_slots_free: u32,

    num_push_pop_commands: u32,
    num_test_commands: u32,

    matrix_mode: u32,

    proj_matrix: Matrix,
    pos_matrix: Matrix,
    vec_matrix: Matrix,
    tex_matrix: Matrix,

    clip_matrix: Matrix,
    clip_matrix_dirty: bool,

    /// x0, y0, x1, y1, width, height
    viewport: [u32; 6],

    proj_matrix_stack: Matrix,
    pos_matrix_stack: [Matrix; 32],
    vec_matrix_stack: [Matrix; 32],
    tex_matrix_stack: Matrix,
    proj_matrix_stack_pointer: i32,
    pos_matrix_stack_pointer: i32,
    tex_matrix_stack_pointer: i32,

    num_commands: u32,
    cur_command: u32,
    param_count: u32,
    total_params: u32,

    geometry_enabled: bool,
    rendering_enabled: bool,

    disp_cnt: u32,
    alpha_ref_val: u8,
    alpha_ref: u8,

    toon_table: [u16; 32],
    edge_table: [u16; 8],

    fog_color: u32,
    fog_offset: u32,
    fog_density_table: [u8; 32],

    clear_attr1: u32,
    clear_attr2: u32,

    // latched for the renderer
    pub render_disp_cnt: u32,
    pub render_alpha_ref: u8,
    pub render_toon_table: [u16; 32],
    pub render_edge_table: [u16; 8],
    pub render_fog_color: u32,
    pub render_fog_offset: u32,
    pub render_fog_shift: u32,
    pub render_fog_density_table: [u8; 34],
    pub render_clear_attr1: u32,
    pub render_clear_attr2: u32,

    /// not part of the hardware state, don't serialize
    pub render_frame_identical: bool,

    pub render_x_pos: u16,

    pub abort_frame: bool,

    pub timestamp: u64,

    polygon_mode: u32,
    cur_vertex: [i16; 3],
    vertex_color: [u8; 3],
    tex_coords: [i16; 2],
    raw_tex_coords: [i16; 2],
    normal: [i16; 3],

    light_direction: [[i16; 3]; 4],
    spec_recip: [i32; 4],
    light_color: [[u8; 3]; 4],
    mat_diffuse: [u8; 3],
    mat_ambient: [u8; 3],
    mat_specular: [u8; 3],
    mat_emission: [u8; 3],

    use_shininess_table: bool,
    shininess_table: [u8; 128],

    polygon_attr: u32,
    cur_polygon_attr: u32,

    tex_param: u32,
    tex_palette: u32,

    pos_test_result: [i32; 4],
    vec_test_result: [i16; 3],

    temp_vertex_buffer: [Vertex; 4],
    vertex_num: u32,
    vertex_num_in_poly: u32,
    num_consecutive_polygons: u32,
    /// Index into `polygon_ram`, or [`NONE`].
    last_strip_polygon: u32,
    num_opaque_polygons: u32,

    pub vertex_ram: Box<[Vertex; VERTEX_RAM_SIZE as usize * 2]>,
    pub polygon_ram: Box<[Polygon; POLYGON_RAM_SIZE as usize * 2]>,

    num_vertices: u32,
    num_polygons: u32,
    cur_ram_bank: u32,

    /// Indices into `polygon_ram`.
    pub render_polygon_ram: [u32; POLYGON_RAM_SIZE as usize],
    pub render_num_polygons: u32,

    flush_request: u32,
    flush_attributes: u32,

    /// Reached again through `nds` while it runs.
    _pin: PhantomPinned,
}

impl Gpu3d {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            cmd_fifo: Fifo::default(),
            cmd_pipe: Fifo::default(),
            cmd_stall_queue: Fifo::default(),
            zero_dot_w_limit: 0xFF_FFFF,
            gx_stat: 0,
            exec_params: [0; 32],
            exec_param_count: 0,
            cycle_count: 0,
            vertex_pipeline: 0,
            normal_pipeline: 0,
            polygon_pipeline: 0,
            vertex_slot_counter: 0,
            vertex_slots_free: 1,
            num_push_pop_commands: 0,
            num_test_commands: 0,
            matrix_mode: 0,
            proj_matrix: IDENTITY,
            pos_matrix: IDENTITY,
            vec_matrix: IDENTITY,
            tex_matrix: IDENTITY,
            clip_matrix: IDENTITY,
            clip_matrix_dirty: true,
            viewport: [0; 6],
            proj_matrix_stack: [0; 16],
            pos_matrix_stack: [[0; 16]; 32],
            vec_matrix_stack: [[0; 16]; 32],
            tex_matrix_stack: [0; 16],
            proj_matrix_stack_pointer: 0,
            pos_matrix_stack_pointer: 0,
            tex_matrix_stack_pointer: 0,
            num_commands: 0,
            cur_command: 0,
            param_count: 0,
            total_params: 0,
            geometry_enabled: false,
            rendering_enabled: false,
            disp_cnt: 0,
            alpha_ref_val: 0,
            alpha_ref: 0,
            toon_table: [0; 32],
            edge_table: [0; 8],
            // TODO: confirm initial polyid/color/fog values
            fog_color: 0,
            fog_offset: 0,
            fog_density_table: [0; 32],
            clear_attr1: 0x3F00_0000,
            clear_attr2: 0x0000_7FFF,
            render_disp_cnt: 0,
            render_alpha_ref: 0,
            render_toon_table: [0; 32],
            render_edge_table: [0; 8],
            render_fog_color: 0,
            render_fog_offset: 0,
            render_fog_shift: 0,
            render_fog_density_table: [0; 34],
            render_clear_attr1: 0x3F00_0000,
            render_clear_attr2: 0x0000_7FFF,
            render_frame_identical: false,
            render_x_pos: 0,
            abort_frame: false,
            timestamp: 0,
            polygon_mode: 0,
            cur_vertex: [0; 3],
            vertex_color: [0; 3],
            tex_coords: [0; 2],
            raw_tex_coords: [0; 2],
            normal: [0; 3],
            light_direction: [[0; 3]; 4],
            spec_recip: [0; 4],
            light_color: [[0; 3]; 4],
            mat_diffuse: [0; 3],
            mat_ambient: [0; 3],
            mat_specular: [0; 3],
            mat_emission: [0; 3],
            use_shininess_table: false,
            // Shininess table seems to be uninitialized garbage, at least on n3dsxl hw?
            // Also doesn't seem to be cleared properly unless the system is fully powered off?
            shininess_table: [0; 128],
            polygon_attr: 0,
            cur_polygon_attr: 0,
            tex_param: 0,
            tex_palette: 0,
            pos_test_result: [0; 4],
            vec_test_result: [0; 3],
            temp_vertex_buffer: [Vertex::default(); 4],
            vertex_num: 0,
            vertex_num_in_poly: 0,
            num_consecutive_polygons: 0,
            last_strip_polygon: NONE,
            num_opaque_polygons: 0,
            vertex_ram: boxed_array(Vertex::default()),
            polygon_ram: boxed_array(Polygon::default()),
            num_vertices: 0,
            num_polygons: 0,
            cur_ram_bank: 0,
            render_polygon_ram: [NONE; POLYGON_RAM_SIZE as usize],
            render_num_polygons: 0,
            flush_request: 0,
            flush_attributes: 0,
            _pin: PhantomPinned,
        }
    }

    const fn reset_rendering_state(&mut self) {
        self.render_num_polygons = 0;

        self.render_disp_cnt = 0;
        self.render_alpha_ref = 0;

        self.render_edge_table = [0; 8];
        self.render_toon_table = [0; 32];

        self.render_fog_color = 0;
        self.render_fog_offset = 0;
        self.render_fog_shift = 0;
        self.render_fog_density_table = [0; 34];

        self.render_clear_attr1 = 0x3F00_0000;
        self.render_clear_attr2 = 0x0000_7FFF;
    }

    /// The contents of the vertex and polygon RAM stay.
    pub fn reset(&mut self) {
        let fresh = Self::new(self.nds);
        let old = std::mem::replace(self, fresh);
        self.vertex_ram = old.vertex_ram;
        self.polygon_ram = old.polygon_ram;
        self.render_polygon_ram = old.render_polygon_ram;
        self.spec_recip = old.spec_recip;
        self.render_frame_identical = old.render_frame_identical;
        self.update_clip_matrix();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"GP3D");

        self.cmd_fifo.do_savestate(file);
        self.cmd_pipe.do_savestate(file);

        file.var(&mut self.num_commands);
        file.var(&mut self.cur_command);
        file.var(&mut self.param_count);
        file.var(&mut self.total_params);

        file.var(&mut self.num_push_pop_commands);
        file.var(&mut self.num_test_commands);

        file.var(&mut self.disp_cnt);
        file.var(&mut self.alpha_ref_val);
        file.var(&mut self.alpha_ref);

        file.var_array(&mut self.toon_table);
        file.var_array(&mut self.edge_table);

        file.var(&mut self.fog_color);
        file.var(&mut self.fog_offset);
        file.var_array(&mut self.fog_density_table);

        file.var(&mut self.clear_attr1);
        file.var(&mut self.clear_attr2);

        file.var(&mut self.render_disp_cnt);
        file.var(&mut self.render_alpha_ref);

        file.var_array(&mut self.render_toon_table);
        file.var_array(&mut self.render_edge_table);

        file.var(&mut self.render_fog_color);
        file.var(&mut self.render_fog_offset);
        file.var(&mut self.render_fog_shift);
        file.var_array(&mut self.render_fog_density_table);

        file.var(&mut self.render_clear_attr1);
        file.var(&mut self.render_clear_attr2);

        file.var(&mut self.render_x_pos);

        file.var(&mut self.zero_dot_w_limit);

        file.var(&mut self.gx_stat);

        file.var_array(&mut self.exec_params);
        file.var(&mut self.exec_param_count);
        file.var(&mut self.cycle_count);
        file.var(&mut self.timestamp);

        file.var(&mut self.matrix_mode);

        file.var_array(&mut self.proj_matrix);
        file.var_array(&mut self.pos_matrix);
        file.var_array(&mut self.vec_matrix);
        file.var_array(&mut self.tex_matrix);

        file.var_array(&mut self.proj_matrix_stack);
        file.var_array(&mut self.pos_matrix_stack);
        file.var_array(&mut self.vec_matrix_stack);
        file.var_array(&mut self.tex_matrix_stack);

        file.var(&mut self.proj_matrix_stack_pointer);
        file.var(&mut self.pos_matrix_stack_pointer);
        file.var(&mut self.tex_matrix_stack_pointer);

        file.var_array(&mut self.viewport);

        file.var_array(&mut self.pos_test_result);
        file.var_array(&mut self.vec_test_result);

        file.var(&mut self.vertex_num);
        file.var(&mut self.vertex_num_in_poly);
        file.var(&mut self.num_consecutive_polygons);

        for vtx in &mut self.temp_vertex_buffer {
            vtx.do_savestate(file);
        }

        file.var(&mut self.last_strip_polygon);

        file.var(&mut self.cur_ram_bank);
        file.var(&mut self.num_vertices);
        file.var(&mut self.num_polygons);
        file.var(&mut self.num_opaque_polygons);

        file.var(&mut self.flush_request);
        file.var(&mut self.flush_attributes);

        for vtx in self.vertex_ram.iter_mut() {
            vtx.do_savestate(file);
        }
        for poly in self.polygon_ram.iter_mut() {
            poly.do_savestate(file, &self.vertex_ram[..]);
        }

        self.cmd_stall_queue.do_savestate(file);

        file.var(&mut self.vertex_pipeline);
        file.var(&mut self.normal_pipeline);
        file.var(&mut self.polygon_pipeline);
        file.var(&mut self.vertex_slot_counter);
        file.var(&mut self.vertex_slots_free);

        if !file.saving() {
            self.clip_matrix_dirty = true;
            self.update_clip_matrix();
        }

        file.var(&mut self.render_num_polygons);
        file.var_array(&mut self.render_polygon_ram);

        file.var_array(&mut self.cur_vertex);
        file.var_array(&mut self.vertex_color);
        file.var_array(&mut self.tex_coords);
        file.var_array(&mut self.raw_tex_coords);
        file.var_array(&mut self.normal);

        file.var_array(&mut self.light_direction);
        file.var_array(&mut self.light_color);
        file.var_array(&mut self.mat_diffuse);
        file.var_array(&mut self.mat_ambient);
        file.var_array(&mut self.mat_specular);
        file.var_array(&mut self.mat_emission);

        file.bool32(&mut self.use_shininess_table);
        file.var_array(&mut self.shininess_table);

        file.bool32(&mut self.abort_frame);
        file.bool32(&mut self.geometry_enabled);
        file.bool32(&mut self.rendering_enabled);
        file.var(&mut self.polygon_mode);
        file.var(&mut self.polygon_attr);
        file.var(&mut self.cur_polygon_attr);
        file.var(&mut self.tex_param);
        file.var(&mut self.tex_palette);

        self.render_frame_identical = false;
    }

    pub const fn set_enabled(&mut self, geometry: bool, rendering: bool) {
        self.geometry_enabled = geometry;
        self.rendering_enabled = rendering;

        if !rendering {
            self.reset_rendering_state();
        }
    }

    fn update_clip_matrix(&mut self) {
        if !self.clip_matrix_dirty {
            return;
        }
        self.clip_matrix_dirty = false;

        for (row, pos) in
            self.clip_matrix.as_chunks_mut().0.iter_mut().zip(self.pos_matrix.as_chunks().0)
        {
            *row = transform(*pos, &self.proj_matrix);
        }
    }

    // ---- Timing ------------------------------

    const fn advance_vertex_pipeline(&mut self, num: i32) {
        self.cycle_count = self.cycle_count.wrapping_add(num);

        if self.vertex_pipeline > 0 {
            self.vertex_pipeline =
                if self.vertex_pipeline > num { self.vertex_pipeline.wrapping_sub(num) } else { 0 };
        }
    }

    const fn clear_polygon_pipeline(&mut self) {
        self.polygon_pipeline = 0;
        self.vertex_slot_counter = 0;
        self.vertex_slots_free = 1;
    }

    const fn add_cycles(&mut self, num: i32) {
        self.advance_vertex_pipeline(num);

        if self.polygon_pipeline > num {
            self.polygon_pipeline = self.polygon_pipeline.wrapping_sub(num);
            self.vertex_slot_counter = self.vertex_slot_counter.wrapping_add(num);
            while self.vertex_slot_counter > 9 {
                self.vertex_slot_counter = self.vertex_slot_counter.wrapping_sub(9);
                self.vertex_slots_free >>= 1;
            }
        } else if self.polygon_pipeline > 0 {
            self.clear_polygon_pipeline();
        }
    }

    const fn next_vertex_slot(&mut self) {
        let mut num = 10_i32.wrapping_sub(self.vertex_slot_counter);

        loop {
            self.advance_vertex_pipeline(num);

            if self.polygon_pipeline <= num {
                self.clear_polygon_pipeline();
                return;
            }
            self.polygon_pipeline = self.polygon_pipeline.wrapping_sub(num);
            self.vertex_slot_counter = 1;
            self.vertex_slots_free >>= 1;
            if self.vertex_slots_free & 0x1 != 0 {
                self.vertex_slots_free &= !0x1;
                return;
            }
            num = 9;
        }
    }

    const fn stall_polygon_pipeline(&mut self, delay: i32, nonstalldelay: i32) {
        if self.polygon_pipeline > 0 {
            self.cycle_count =
                self.cycle_count.wrapping_add(self.polygon_pipeline).wrapping_add(delay);

            // can be safely assumed those two will go to zero
            self.vertex_pipeline = 0;
            self.normal_pipeline = 0;

            self.clear_polygon_pipeline();
        } else if self.vertex_pipeline > nonstalldelay {
            self.add_cycles(self.vertex_pipeline.wrapping_sub(nonstalldelay).wrapping_add(1));
        } else {
            self.add_cycles(self.normal_pipeline.wrapping_add(1));
        }
    }

    /// vertex commands 0x24, 0x25, 0x26, 0x27, 0x28
    const fn vertex_pipeline_submit_cmd(&mut self) {
        if self.vertex_slots_free & 0x1 == 0 {
            self.next_vertex_slot();
        } else {
            self.add_cycles(1);
        }
        self.normal_pipeline = 0;
    }

    /// Runs once at most `pending` cycles of the last vertex are left.
    const fn vertex_pipeline_cmd_delayed(&mut self, pending: i32) {
        if self.vertex_pipeline > pending {
            self.add_cycles(self.vertex_pipeline.wrapping_sub(pending).wrapping_add(1));
        } else {
            self.add_cycles(self.normal_pipeline.wrapping_add(1));
        }
        self.normal_pipeline = 0;
    }

    /// commands 0x20, 0x30, 0x31, 0x72 that can run 6 cycles after a vertex
    const fn vertex_pipeline_cmd_delayed6(&mut self) {
        self.vertex_pipeline_cmd_delayed(2);
    }

    /// commands 0x29, 0x2A, 0x2B, 0x33, 0x34, 0x41, 0x60, 0x71 that can run 8 cycles after a vertex
    const fn vertex_pipeline_cmd_delayed8(&mut self) {
        self.vertex_pipeline_cmd_delayed(0);
    }

    /// all other commands can run 4 cycles after a vertex
    /// no need to do much here since that is the minimum
    const fn vertex_pipeline_cmd_delayed4(&mut self) {
        self.add_cycles(self.normal_pipeline.wrapping_add(1));
        self.normal_pipeline = 0;
    }

    // ---- Polygons ----------------------------

    /// Which way the polygon faces: positive is the back.
    fn facing(&self) -> i64 {
        // TODO: work out how it works on the real thing
        // the normalization part is a wild guess
        let [v0, v1, v2, _] = &self.temp_vertex_buffer;
        let a = |i: usize| v0.position[i].wrapping_sub(v1.position[i]);
        let b = |i: usize| v2.position[i].wrapping_sub(v1.position[i]);
        let cross = |i: usize, j: usize| mul(a(i), b(j)).wrapping_sub(mul(a(j), b(i)));

        let mut normal = [cross(1, 3), cross(3, 0), cross(0, 1)];
        while normal.iter().any(|val| (val >> 31) ^ (val >> 63) != 0) {
            normal = normal.map(|val| val >> 4);
        }
        let along = |i: usize, normal: i64| i64::from(v1.position[i]).wrapping_mul(normal);
        along(0, normal[0]).wrapping_add(along(1, normal[1])).wrapping_add(along(3, normal[2]))
    }

    fn submit_polygon(&mut self) {
        // unless the polygon makes it to the end
        let last_strip_polygon = std::mem::replace(&mut self.last_strip_polygon, NONE);

        let mut nverts = if self.polygon_mode & 0x1 != 0 { 4 } else { 3 };

        // submitting a polygon starts the polygon pipeline
        // noting that for now we are only reserving one vertex slot
        // further slots only get reserved if the polygon makes it through culling/clipping
        self.polygon_pipeline = 8;
        self.vertex_slot_counter = 1;
        self.vertex_slots_free = 0b11110;

        // culling
        let dot = self.facing();
        let facingview = dot <= 0;
        if (dot < 0 && self.cur_polygon_attr & (1 << 7) == 0)
            || (dot > 0 && self.cur_polygon_attr & (1 << 6) == 0)
        {
            return;
        }

        // for strips, check whether we can attach to the previous polygon
        // this requires two original vertices shared with the previous polygon, and that
        // the two polygons be of the same type
        let mut clippedvertices = [Vertex::default(); 10];
        let mut reusedvertices = [NONE; 2];
        let mut clipstart = 0;
        let mut lastpolyverts = 0;

        if self.polygon_mode >= 2
            && let Some(last) = self.polygon_ram.get(last_strip_polygon as usize)
        {
            let ids = if self.polygon_mode == 2 {
                lastpolyverts = 3;
                if self.num_consecutive_polygons & 1 != 0 { [2, 1] } else { [0, 2] }
            } else {
                lastpolyverts = 4;
                [3, 2]
            };

            let reused = ids.map(|id| last.vertices[id]);
            if last.num_vertices == lastpolyverts
                && reused.iter().all(|id| !self.vertex_ram[*id as usize].clipped)
            {
                reusedvertices = reused;
                clippedvertices[0] = self.vertex_ram[reused[0] as usize];
                clippedvertices[1] = self.vertex_ram[reused[1] as usize];
                clipstart = 2;
            }
        }

        clippedvertices[clipstart..nverts]
            .copy_from_slice(&self.temp_vertex_buffer[clipstart..nverts]);

        // detect lines, for the OpenGL renderer
        // TODO: for quads
        let [p0, p1, p2] = [0, 1, 2].map(|i: usize| clippedvertices[i].position);
        let kind = u32::from(nverts == 3 && (p0 == p1 || p0 == p2 || p1 == p2));

        // clipping
        nverts =
            clip_polygon::<true>(self.cur_polygon_attr, &mut clippedvertices, nverts, clipstart);
        if nverts == 0 {
            return;
        }

        // reject the polygon if it's not going to fit in polygon/vertex RAM
        if self.num_polygons >= POLYGON_RAM_SIZE
            || self.num_vertices.wrapping_add(nverts as u32) > VERTEX_RAM_SIZE
        {
            self.disp_cnt |= 1 << 13;
            return;
        }

        // compute screen coordinates
        for vtx in clippedvertices[..nverts].iter_mut().skip(clipstart) {
            self.viewport_transform(vtx);
        }
        let clippedvertices = &clippedvertices[..nverts];

        // zero-dot W check:
        // * if the polygon's vertices all have the same screen coordinates, it is considered to be zero-dot
        // * if all the vertices have a W greater than the threshold defined in register 0x04000610,
        //   the polygon is rejected, unless bit13 in the polygon attributes is set
        if self.cur_polygon_attr & (1 << 13) == 0
            && clippedvertices.iter().all(|vtx| {
                vtx.final_position == clippedvertices[0].final_position
                    && vtx.position[3].cast_unsigned() > self.zero_dot_w_limit
            })
        {
            return;
        }

        // build the actual polygon

        let strip = self.polygon_mode & 0x2 != 0;
        self.vertex_slot_counter = 1;
        (self.polygon_pipeline, self.vertex_slots_free) = match (nverts == 4, strip) {
            (true, true) => (35, 0b11100),
            (true, false) => (35, 0b11110),
            (false, true) => (26, 0b1000),
            (false, false) => (26, 0b1110),
        };

        let poly_index =
            self.cur_ram_bank.wrapping_mul(POLYGON_RAM_SIZE).wrapping_add(self.num_polygons);
        self.num_polygons = self.num_polygons.wrapping_add(1);

        let texfmt = (self.tex_param >> 26) & 0x7;
        let polyalpha = (self.cur_polygon_attr >> 16) & 0x1F;
        let is_shadow_mask = self.cur_polygon_attr & 0x3F00_0030 == 0x0000_0030;
        let mut poly = Polygon {
            num_vertices: nverts as u32,
            w_buffer: self.flush_attributes & 0x2 != 0,
            attr: self.cur_polygon_attr,
            tex_param: self.tex_param,
            tex_palette: self.tex_palette,
            facing_view: facingview,
            translucent: texfmt == 1 || texfmt == 6 || (polyalpha > 0 && polyalpha < 31),
            is_shadow_mask,
            is_shadow: self.cur_polygon_attr & 0x30 == 0x30 && !is_shadow_mask,
            kind,
            ..Polygon::default()
        };

        if !poly.translucent {
            self.num_opaque_polygons = self.num_opaque_polygons.wrapping_add(1);
        }

        if clipstart > 0 {
            if nverts as u32 == lastpolyverts {
                poly.vertices[..2].copy_from_slice(&reusedvertices);
            } else {
                for (slot, id) in poly.vertices.iter_mut().zip(reusedvertices) {
                    *slot = self.push_vertex(self.vertex_ram[id as usize]);
                }
            }
        }

        for (slot, vtx) in poly.vertices.iter_mut().zip(clippedvertices).skip(clipstart) {
            let final_color = vtx.color.map(|color| {
                let color = color >> 12;
                if color != 0 { (color << 4).wrapping_add(0xF) } else { 0 }
            });
            *slot = self.push_vertex(Vertex { final_color, ..*vtx });
        }

        self.set_polygon_bounds(&mut poly);

        self.polygon_ram[poly_index as usize] = poly;

        if self.polygon_mode >= 2 {
            self.last_strip_polygon = poly_index;
        }
    }

    /// Returns its index into `vertex_ram`.
    const fn push_vertex(&mut self, vtx: Vertex) -> u32 {
        let index = self.cur_ram_bank.wrapping_mul(VERTEX_RAM_SIZE).wrapping_add(self.num_vertices);
        self.vertex_ram[index as usize] = vtx;
        self.num_vertices = self.num_vertices.wrapping_add(1);
        index
    }

    fn viewport_transform(&self, vtx: &mut Vertex) {
        // W is truncated to 24 bits at this point
        // if this W is zero, the polygon isn't rendered
        vtx.position[3] &= 0x00FF_FFFF;

        // viewport transform
        // note: the DS performs these divisions using a 32-bit divider
        // thus, if W is greater than 0xFFFF, some precision is sacrificed
        // to make the numbers fit into the divider
        let w = vtx.position[3].cast_unsigned();
        if w == 0 {
            vtx.final_position = [0, 0];
            return;
        }

        let pos = [vtx.position[0], vtx.position[1].wrapping_neg()]
            .map(|pos| pos.cast_unsigned().wrapping_add(w));
        let (origins, sizes) =
            ([self.viewport[0], self.viewport[3]], [self.viewport[4], self.viewport[5]]);

        let shift = u32::from(w > 0xFFFF);
        let den = w.wrapping_shr(shift) << 1;
        let on_screen = |i: usize| {
            pos[i]
                .wrapping_shr(shift)
                .wrapping_mul(sizes[i])
                .checked_div(den)
                .unwrap_or(0)
                .wrapping_add(origins[i])
        };
        vtx.final_position =
            [(on_screen(0) & 0x1FF).cast_signed(), (on_screen(1) & 0xFF).cast_signed()];

        // hi-res positions
        // to consider: only do this when using the GL renderer? apply the aforementioned quirk to this?
        let hires = |i: usize| {
            let num = i64::from(pos[i]).wrapping_mul(sizes[i].into()) << 4;
            let pos = num.checked_div(i64::from(w) << 1).unwrap_or(0);
            pos.wrapping_add((origins[i] << 4).into()) as i32
        };
        vtx.hires_position = [hires(0) & 0x1FFF, hires(1) & 0xFFF];
    }

    /// determine bounds of the polygon
    /// also determine the W shift and normalize W
    /// normalization works both ways
    /// (ie two W's that span 12 bits or less will be brought to 16 bits)
    fn set_polygon_bounds(&self, poly: &mut Polygon) {
        (poly.y_top, poly.x_top) = (192, 256);
        let mut wsize = 0_u32;

        let nverts = poly.num_vertices as usize;
        for i in 0..nverts {
            let vtx = &self.vertex_ram[poly.vertices[i] as usize];
            let [x, y] = vtx.final_position;

            if y < poly.y_top {
                (poly.x_top, poly.y_top, poly.v_top) = (x, y, i as u32);
            }
            if y > poly.y_bottom || (y == poly.y_bottom && x > poly.x_bottom) {
                (poly.x_bottom, poly.y_bottom, poly.v_bottom) = (x, y, i as u32);
            }

            let w = vtx.position[3].cast_unsigned();
            if w == 0 {
                poly.degenerate = true;
            }
            while wsize < 32 && w.wrapping_shr(wsize) != 0 {
                wsize = wsize.wrapping_add(4);
            }
        }

        if poly.y_bottom > 192 {
            poly.degenerate = true;
        }

        poly.sort_key = ((poly.y_bottom << 8) | poly.y_top).cast_unsigned();
        if poly.translucent {
            poly.sort_key |= 0x1_0000;
        }

        for i in 0..nverts {
            let position = self.vertex_ram[poly.vertices[i] as usize].position;

            // W is normalized, such that all the polygon's W values fit within 16 bits
            // the viewport transform for X/Y/Z uses the original W values, but
            // when W-buffering is used, the normalized W is used
            // W normalization is applied to separate polygons, even within strips
            let (w, wshifted) = if wsize < 16 {
                let shift = 16_u32.wrapping_sub(wsize);
                let w = position[3].wrapping_shl(shift);
                (w, w.wrapping_shr(shift))
            } else {
                let shift = wsize.wrapping_sub(16);
                let w = position[3].wrapping_shr(shift);
                (w, w.wrapping_shl(shift))
            };

            let z = if poly.w_buffer {
                wshifted
            } else {
                let z = i64::from(position[2]).wrapping_mul(0x4000);
                z.checked_div(position[3].into())
                    .map_or(0x7F_FE00, |z| z.wrapping_add(0x3FFF).wrapping_mul(0x200) as i32)
            };

            // checkme (Z<0 shouldn't be possible, but Z>0xFFFFFF is possible)
            poly.final_z[i] = z.clamp(0, 0xFF_FFFF);
            poly.final_w[i] = w;
        }
    }

    /// With the number that counts in a strip's polygon after the first.
    fn finish_polygon(&mut self, vertex_num_in_poly: u32) {
        self.vertex_num_in_poly = vertex_num_in_poly;
        self.submit_polygon();
        self.num_consecutive_polygons = self.num_consecutive_polygons.wrapping_add(1);
    }

    /// `cur_vertex`, with W = 1.
    fn cur_vertex4(&self) -> [i32; 4] {
        let [x, y, z] = self.cur_vertex.map(i32::from);
        [x, y, z, 0x1000]
    }

    /// `v` transformed by the texture matrix's 3x2 part, added to the raw
    /// texture coordinates.
    fn generated_tex_coords(&self, [x, y, z, _]: [i32; 4], shift: u32) -> [i16; 2] {
        [0, 1].map(|i| {
            let val = row_times_column([x, y, z, 0], &self.tex_matrix, i).wrapping_shr(shift);
            (val as i16).wrapping_add(self.raw_tex_coords[i])
        })
    }

    fn submit_vertex(&mut self) {
        let vertex = self.cur_vertex4();

        self.update_clip_matrix();
        let vertextrans = Vertex {
            position: transform(vertex, &self.clip_matrix),
            // this probably shouldn't be.
            // the way color is handled during clipping needs investigation. TODO
            color: self.vertex_color.map(|color| (i32::from(color) << 12) | 0xFFF),
            tex_coords: if self.tex_param >> 30 == 3 {
                self.generated_tex_coords(vertex, 24)
            } else {
                self.tex_coords
            },
            ..Vertex::default()
        };
        self.temp_vertex_buffer[(self.vertex_num_in_poly & 0x3) as usize] = vertextrans;

        self.vertex_num = self.vertex_num.wrapping_add(1);
        self.vertex_num_in_poly = self.vertex_num_in_poly.wrapping_add(1);

        match (self.polygon_mode, self.vertex_num_in_poly) {
            (0, 3) | (1, 4) => self.finish_polygon(0), // triangle, quad
            (2, _) if self.num_consecutive_polygons & 1 != 0 => {
                // triangle strip
                self.temp_vertex_buffer.swap(0, 1);
                self.finish_polygon(2);
                self.temp_vertex_buffer[1] = self.temp_vertex_buffer[2];
            }
            (2, 3) => {
                self.finish_polygon(2);
                self.temp_vertex_buffer[0] = self.temp_vertex_buffer[1];
                self.temp_vertex_buffer[1] = self.temp_vertex_buffer[2];
            }
            (3, 4) => {
                // quad strip
                self.temp_vertex_buffer.swap(2, 3);
                self.finish_polygon(2);
                self.temp_vertex_buffer[0] = self.temp_vertex_buffer[3];
                self.temp_vertex_buffer[1] = self.temp_vertex_buffer[2];
            }
            _ => {}
        }

        self.vertex_pipeline = 7;
        self.add_cycles(3);
    }

    fn calculate_lighting(&mut self) {
        /// convert to signed 11 bit int
        const fn s11(val: i32) -> i32 {
            (val << 21) >> 21
        }

        if self.tex_param >> 30 == 2 {
            let [x, y, z] = self.normal.map(i32::from);
            self.tex_coords = self.generated_tex_coords([x, y, z, 0], 21);
        }

        // should be 1 bit sign 10 bits frac
        let normaltrans =
            transform_normal(self.normal, &self.vec_matrix).map(|val| (val << 9) >> 21);

        let mut c = 0_i32;
        let mut vtxbuff = self.mat_emission.map(|color| u32::from(color) << 14);
        for i in 0..4 {
            if self.cur_polygon_attr & 1_u32.wrapping_shl(i as u32) == 0 {
                continue;
            }
            let light_color = self.light_color[i].map(i32::from);

            // (credit to azusa for working out most of the details of the diff. algorithm, and essentially the entire spec. algorithm)

            // calculate dot product
            // bottom 9 bits are discarded after multiplying and before adding
            let dot = self.light_direction[i].iter().zip(normaltrans).fold(
                0_i32,
                |dot, (light, normal)| {
                    dot.wrapping_add(i32::from(*light).wrapping_mul(normal) >> 9)
                },
            );

            let mut shinelevel = 0;
            if dot > 0 {
                // -- diffuse lighting --

                // convert dot to signed 11 bit int
                // then we truncate the result of the multiplications to an unsigned 20 bits before adding to the vtx color
                let diffdot = s11(dot);
                for ((out, diffuse), light) in
                    vtxbuff.iter_mut().zip(self.mat_diffuse).zip(light_color)
                {
                    let color = i32::from(diffuse).wrapping_mul(light).wrapping_mul(diffdot);
                    *out = out.wrapping_add(color.cast_unsigned() & 0xF_FFFF);
                }

                // -- specular lighting --

                // reuse the dot product from diffuse lighting
                // convert to s11, then square it, and truncate to 10 bits
                let dot = s11(dot.wrapping_add(normaltrans[2]));
                let dot = (dot.wrapping_mul(dot) >> 10) & 0x3FF;

                // multiply dot and reciprocal, the subtract '1'
                shinelevel = (dot.wrapping_mul(self.spec_recip[i]) >> 8).wrapping_sub(1 << 9);

                // sign extend to convert to signed 14 bit integer
                // for some reason there seems to be a redundant check for <0?
                shinelevel =
                    if shinelevel < 0 { 0 } else { ((shinelevel << 18) >> 18).clamp(0, 0x1FF) };
            }

            // convert shinelevel to use for lookup in the shininess table if enabled.
            if self.use_shininess_table {
                shinelevel = i32::from(self.shininess_table[(shinelevel >> 2) as usize]) << 1;
            }

            // Note: ambient seems to be a plain bitshift
            for (j, out) in vtxbuff.iter_mut().enumerate() {
                let color = i32::from(self.mat_specular[j])
                    .wrapping_mul(shinelevel)
                    .wrapping_add(i32::from(self.mat_ambient[j]) << 9)
                    .wrapping_mul(light_color[j]);
                *out = out.wrapping_add_signed(color);
            }

            c = c.wrapping_add(1);
        }

        self.vertex_color = vtxbuff.map(|color| (color >> 14).min(31) as u8);

        self.normal_pipeline = 7;
        self.add_cycles(c.max(1));
    }

    // ---- Tests -------------------------------

    fn box_test(&mut self) {
        self.add_cycles(254);
        self.gx_stat &= !GXSTAT_BOX_TEST;

        // x0, y0, z0 and the sizes
        let param = |i: usize| {
            let val = self.exec_params[i >> 1];
            if i & 1 != 0 { (val >> 16) as i16 } else { val as i16 }
        };
        let [x0, y0, z0] = [param(0), param(1), param(2)];
        let [x1, y1, z1] =
            [x0.wrapping_add(param(3)), y0.wrapping_add(param(4)), z0.wrapping_add(param(5))];

        self.update_clip_matrix();
        let cube = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y1, z1],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
        ]
        .map(|[x, y, z]| Vertex {
            position: transform([x.into(), y.into(), z.into(), 0x1000], &self.clip_matrix),
            ..Vertex::default()
        });

        const FACES: [[usize; 4]; 6] = [
            [0, 1, 2, 3], // front face (-Z)
            [4, 5, 6, 7], // back face (+Z)
            [0, 3, 4, 5], // left face (-X)
            [1, 2, 7, 6], // right face (+X)
            [0, 1, 6, 5], // bottom face (-Y)
            [2, 3, 4, 7], // top face (+Y)
        ];
        let visible = FACES.iter().any(|corners| {
            let mut face = [Vertex::default(); 10];
            for (vtx, corner) in face.iter_mut().zip(corners) {
                *vtx = cube[*corner];
            }
            clip_polygon::<false>(self.cur_polygon_attr, &mut face, 4, 0) > 0
        });
        if visible {
            self.gx_stat |= GXSTAT_BOX_TEST;
        }
    }

    fn pos_test(&mut self) {
        self.update_clip_matrix();
        self.pos_test_result = transform(self.cur_vertex4(), &self.clip_matrix);

        self.add_cycles(5);
    }

    fn vec_test(&mut self, param: u32) {
        // TODO: maybe it overwrites the normal registers, too
        self.vec_test_result =
            transform_normal(unpack_normal(param), &self.vec_matrix).map(|val| {
                let val = (val >> 9) as i16;
                if val & 0x1000 != 0 { val | 0xF000_u16.cast_signed() } else { val }
            });

        self.add_cycles(4);
    }

    // ---- Command FIFO ------------------------

    fn cmd_fifo_write(&mut self, entry: u64) {
        if self.cmd_fifo.is_empty() && !self.cmd_pipe.is_full() {
            self.cmd_pipe.write(entry);
        } else {
            if self.cmd_fifo.is_full() {
                // store it to the stall queue. stall the system.
                // worst case is if a STMxx opcode causes this, which is why our stall queue
                // has 64 entries. this is less complicated than trying to make STMxx stall-able.

                self.cmd_stall_queue.write(entry);
                let mut nds = self.nds;
                nds.gxfifo_stall();
                return;
            }

            self.cmd_fifo.write(entry);
        }

        self.gx_stat |= GXSTAT_BUSY;

        match entry >> 32 {
            0x11 | 0x12 => {
                self.gx_stat |= GXSTAT_STACK_BUSY; // push/pop matrix
                self.num_push_pop_commands = self.num_push_pop_commands.wrapping_add(1);
            }
            0x70..=0x72 => {
                self.gx_stat |= GXSTAT_TEST_BUSY; // box/pos/vec test
                self.num_test_commands = self.num_test_commands.wrapping_add(1);
            }
            _ => {}
        }
    }

    fn cmd_fifo_read(&mut self) -> u64 {
        let ret = self.cmd_pipe.read();

        if self.cmd_pipe.level() <= 2 {
            for _ in 0..2 {
                if !self.cmd_fifo.is_empty() {
                    let entry = self.cmd_fifo.read();
                    self.cmd_pipe.write(entry);
                }
            }

            // empty stall queue if needed
            // cmd_fifo should not be full at this point.
            if !self.cmd_stall_queue.is_empty() {
                while !self.cmd_stall_queue.is_empty() && !self.cmd_fifo.is_full() {
                    let entry = self.cmd_stall_queue.read();
                    self.cmd_fifo_write(entry);
                }

                if self.cmd_stall_queue.is_empty() {
                    let mut nds = self.nds;
                    nds.gxfifo_unstall();
                }
            }

            self.check_fifo_dma();
            self.check_fifo_irq();
        }

        ret
    }

    /// Applies a matrix command to the current matrix: `op`, and the cycles
    /// it takes on the projection or position matrix, on the texture matrix,
    /// and on the vector matrix on top.
    fn matrix_command(&mut self, op: impl Fn(&mut Matrix), cycles: i32, tex: i32, vec: i32) {
        match self.matrix_mode {
            0 => op(&mut self.proj_matrix),
            3 => {
                op(&mut self.tex_matrix);
                return self.add_cycles(tex);
            }
            mode => {
                op(&mut self.pos_matrix);
                if mode == 2 {
                    op(&mut self.vec_matrix);
                    self.add_cycles(vec);
                }
            }
        }
        self.clip_matrix_dirty = true;
        self.add_cycles(cycles);
    }

    /// Copies the current matrix to its stack. `index` is for the position matrix.
    const fn store_matrix(&mut self, index: i32) {
        match self.matrix_mode {
            0 => self.proj_matrix_stack = self.proj_matrix,
            3 => self.tex_matrix_stack = self.tex_matrix,
            _ => {
                if index > 30 {
                    self.gx_stat |= GXSTAT_STACK_ERROR;
                }
                self.pos_matrix_stack[(index & 0x1F) as usize] = self.pos_matrix;
                self.vec_matrix_stack[(index & 0x1F) as usize] = self.vec_matrix;
            }
        }
        self.add_cycles(16);
    }

    /// The inverse of [`Self::store_matrix`].
    const fn restore_matrix(&mut self, index: i32) {
        match self.matrix_mode {
            0 => self.proj_matrix = self.proj_matrix_stack,
            3 => {
                self.tex_matrix = self.tex_matrix_stack;
                return self.add_cycles(17);
            }
            _ => {
                if index > 30 {
                    self.gx_stat |= GXSTAT_STACK_ERROR;
                }
                self.pos_matrix = self.pos_matrix_stack[(index & 0x1F) as usize];
                self.vec_matrix = self.vec_matrix_stack[(index & 0x1F) as usize];
            }
        }
        self.clip_matrix_dirty = true;
        self.add_cycles(35);
    }

    const fn push_matrix(&mut self) {
        let mut index = 0;
        let (pointer, mask) = match self.matrix_mode {
            0 => (&mut self.proj_matrix_stack_pointer, 0x1),
            3 => (&mut self.tex_matrix_stack_pointer, 0x1),
            _ => {
                index = self.pos_matrix_stack_pointer;
                (&mut self.pos_matrix_stack_pointer, 0x3F)
            }
        };
        if mask == 0x1 && *pointer > 0 {
            self.gx_stat |= GXSTAT_STACK_ERROR;
        }
        *pointer = pointer.wrapping_add(1) & mask;
        self.store_matrix(index);
    }

    const fn pop_matrix(&mut self, param: u32) {
        let pointer = match self.matrix_mode {
            0 => &mut self.proj_matrix_stack_pointer,
            3 => &mut self.tex_matrix_stack_pointer,
            _ => {
                let offset = (param << 26).cast_signed() >> 26;
                let index = self.pos_matrix_stack_pointer.wrapping_sub(offset) & 0x3F;
                self.pos_matrix_stack_pointer = index;
                return self.restore_matrix(index);
            }
        };
        if *pointer == 0 {
            self.gx_stat |= GXSTAT_STACK_ERROR;
        }
        *pointer = pointer.wrapping_sub(1) & 0x1;
        self.restore_matrix(0);
    }

    fn set_light_direction(&mut self, param: u32) {
        let l = (param >> 30) as usize;
        let dir = transform_normal(unpack_normal(param), &self.vec_matrix);
        // the order of operations here is very specific: discard bottom 12 bits -> negate -> then sign extend to convert to 11 bit signed int
        // except for when used to calculate the specular reciprocal; then it's: sign extend -> discard lsb -> negate.
        self.light_direction[l] = dir.map(|val| (((val >> 12).wrapping_neg() << 21) >> 21) as i16);
        let den = (1_i32 << 9).wrapping_sub((dir[2] << 9) >> 21);
        self.spec_recip[l] = (1_i32 << 18).checked_div(den).unwrap_or(0);
    }

    fn execute_command(&mut self) {
        let entry = self.cmd_fifo_read();
        let (cmd, param) = ((entry >> 32) as u8, entry as u32);

        // each FIFO entry takes 1 cycle to be processed
        // commands (presumably) run when all the needed parameters have been read
        // which is where we add the remaining cycles if any

        let params_required_count = u32::from(CMD_NUM_PARAMS[usize::from(cmd)]);
        if params_required_count <= 1 {
            // fast path for command which only have a single parameter
            return self.execute_single_param_command(cmd, param);
        }

        self.exec_params[(self.exec_param_count & 0x1F) as usize] = param;
        self.exec_param_count = self.exec_param_count.wrapping_add(1);

        if self.exec_param_count == 1 {
            // delay the first command entry as needed
            match cmd {
                // commands that stall the polygon pipeline
                0x23 => self.vertex_pipeline_submit_cmd(),
                0x34 | 0x71 => self.vertex_pipeline_cmd_delayed8(),
                0x70 => self.stall_polygon_pipeline(10 + 1, 0),
                _ => self.vertex_pipeline_cmd_delayed4(),
            }
        } else {
            self.add_cycles(1);

            if self.exec_param_count >= params_required_count {
                self.exec_param_count = 0;
                self.execute_multi_param_command(cmd);
            }
        }
    }

    fn execute_single_param_command(&mut self, cmd: u8, param: u32) {
        let (low, high) = (param as i16, (param >> 16) as i16);

        match cmd {
            0x10 => {
                // matrix mode
                self.vertex_pipeline_cmd_delayed4();
                self.matrix_mode = param & 0x3;
            }
            0x11 => {
                // push matrix
                self.vertex_pipeline_cmd_delayed4();
                self.num_push_pop_commands = self.num_push_pop_commands.wrapping_sub(1);
                self.push_matrix();
            }
            0x12 => {
                // pop matrix
                self.vertex_pipeline_cmd_delayed4();
                self.num_push_pop_commands = self.num_push_pop_commands.wrapping_sub(1);
                self.pop_matrix(param);
            }
            0x13 => {
                // store matrix
                self.vertex_pipeline_cmd_delayed4();
                self.store_matrix((param & 0x1F).cast_signed());
            }
            0x14 => {
                // restore matrix
                self.vertex_pipeline_cmd_delayed4();
                self.restore_matrix((param & 0x1F).cast_signed());
            }
            0x15 => {
                // identity
                self.vertex_pipeline_cmd_delayed4();
                self.matrix_command(|m| *m = IDENTITY, 18, 0, 0);
            }
            0x20 => {
                // vertex color
                self.vertex_pipeline_cmd_delayed6();
                self.vertex_color = unpack_color(param);
            }
            0x21 => {
                // normal
                self.vertex_pipeline_cmd_delayed4();
                self.normal = unpack_normal(param);
                self.calculate_lighting();
            }
            0x22 => {
                // texcoord
                self.vertex_pipeline_cmd_delayed4();
                self.raw_tex_coords = [low, high];
                self.tex_coords = if self.tex_param >> 30 == 1 {
                    let m = &self.tex_matrix;
                    [0, 1].map(|i| {
                        let val = i32::from(low)
                            .wrapping_mul(m[i])
                            .wrapping_add(i32::from(high).wrapping_mul(m[i | 4]))
                            .wrapping_add(m[i | 8])
                            .wrapping_add(m[i | 12]);
                        (val >> 12) as i16
                    })
                } else {
                    self.raw_tex_coords
                };
            }
            0x24..=0x28 => {
                self.vertex_pipeline_submit_cmd();
                let [x, y, z] = self.cur_vertex;
                self.cur_vertex = match cmd {
                    0x24 => unpack_normal(param).map(|val| val << 6), // 10-bit vertex
                    0x25 => [low, high, z],                           // vertex XY
                    0x26 => [low, y, high],                           // vertex XZ
                    0x27 => [x, low, high],                           // vertex YZ
                    _ => {
                        // 10-bit delta vertex
                        let [dx, dy, dz] = unpack_normal(param);
                        [x.wrapping_add(dx), y.wrapping_add(dy), z.wrapping_add(dz)]
                    }
                };
                self.submit_vertex();
            }
            0x29 => {
                // polygon attributes
                self.vertex_pipeline_cmd_delayed8();
                self.polygon_attr = param;
            }
            0x2A => {
                // texture param
                self.vertex_pipeline_cmd_delayed8();
                self.tex_param = param;
            }
            0x2B => {
                // texture palette
                self.vertex_pipeline_cmd_delayed8();
                self.tex_palette = param & 0x1FFF;
            }
            0x30 => {
                // diffuse/ambient material
                self.vertex_pipeline_cmd_delayed6();
                self.mat_diffuse = unpack_color(param);
                self.mat_ambient = unpack_color(param >> 16);
                if param & 0x8000 != 0 {
                    self.vertex_color = self.mat_diffuse;
                }
                self.add_cycles(3);
            }
            0x31 => {
                // specular/emission material
                self.vertex_pipeline_cmd_delayed6();
                self.mat_specular = unpack_color(param);
                self.mat_emission = unpack_color(param >> 16);
                self.use_shininess_table = param & 0x8000 != 0;
                self.add_cycles(3);
            }
            0x32 => {
                // light direction
                self.stall_polygon_pipeline(8 + 1, 2); // 0x32 can run 6 cycles after a vertex
                self.set_light_direction(param);
                self.add_cycles(5);
            }
            0x33 => {
                // light color
                self.vertex_pipeline_cmd_delayed8();
                self.light_color[(param >> 30) as usize] = unpack_color(param);
                self.add_cycles(1);
            }
            0x40 => {
                // begin polygons
                self.stall_polygon_pipeline(1, 0);
                // TODO: check if there was a polygon being defined but incomplete
                // such cases seem to freeze the GPU
                self.polygon_mode = param & 0x3;
                self.vertex_num = 0;
                self.vertex_num_in_poly = 0;
                self.num_consecutive_polygons = 0;
                self.last_strip_polygon = NONE;
                self.cur_polygon_attr = self.polygon_attr;
            }
            0x41 => {
                // end polygons
                self.vertex_pipeline_cmd_delayed8();
                // TODO: research this?
                // it doesn't seem to have any effect whatsoever, but
                // its timing characteristics are different from those of other
                // no-op commands
            }
            0x50 => {
                // flush
                self.vertex_pipeline_cmd_delayed4();
                self.flush_request = 1;
                self.flush_attributes = param & 0x3;
                self.cycle_count = 325;
                // probably safe to just reset all pipelines
                // but needs checked
                self.vertex_pipeline = 0;
                self.normal_pipeline = 0;
                self.clear_polygon_pipeline();
            }
            0x60 => {
                // viewport x1,y1,x2,y2
                self.vertex_pipeline_cmd_delayed8();
                // note: viewport Y coordinates are upside-down
                let [x0, y0, x1, y1] = param.to_le_bytes().map(u32::from);
                let [y0, y1] = [y0, y1].map(|y| 191_u32.wrapping_sub(y) & 0xFF);
                let width = x1.wrapping_sub(x0).wrapping_add(1) & 0x1FF;
                let height = y0.wrapping_sub(y1).wrapping_add(1) & 0xFF;
                self.viewport = [x0, y0, x1, y1, width, height];
            }
            0x72 => {
                // vec test
                self.vertex_pipeline_cmd_delayed6();
                self.num_test_commands = self.num_test_commands.wrapping_sub(1);
                self.vec_test(param);
            }
            _ => self.vertex_pipeline_cmd_delayed4(),
        }
    }

    fn execute_multi_param_command(&mut self, cmd: u8) {
        let params = self.exec_params.map(u32::cast_signed);
        let set_vertex = |this: &mut Self| {
            this.cur_vertex = [params[0] as i16, (params[0] >> 16) as i16, params[1] as i16];
        };

        match cmd {
            0x16 => self.matrix_command(|m| matrix_load_4x4(m, &params), 18, 10, 0),
            0x17 => self.matrix_command(|m| matrix_load_4x3(m, &params), 18, 7, 0),
            0x18 => self.matrix_command(|m| matrix_mult_4x4(m, &params), 35 - 16, 33 - 16, 30),
            0x19 => self.matrix_command(|m| matrix_mult_4x3(m, &params), 35 - 12, 33 - 12, 30),
            0x1A => self.matrix_command(|m| matrix_mult_3x3(m, &params), 35 - 9, 33 - 9, 30),
            0x1B => {
                // scale; does not apply to the vector matrix
                let mode = self.matrix_mode;
                if mode == 2 {
                    self.matrix_mode = 1;
                }
                self.matrix_command(|m| matrix_scale(m, &params), 35 - 3, 33 - 3, 0);
                self.matrix_mode = mode;
            }
            0x1C => self.matrix_command(|m| matrix_translate(m, &params), 35 - 3, 33 - 3, 30),
            0x23 => {
                // full vertex
                set_vertex(self);
                self.submit_vertex();
            }
            0x34 => {
                // shininess table
                for (dst, val) in
                    self.shininess_table.as_chunks_mut().0.iter_mut().zip(self.exec_params)
                {
                    *dst = val.to_le_bytes();
                }
            }
            0x71 => {
                // pos test
                self.num_test_commands = self.num_test_commands.wrapping_sub(2);
                set_vertex(self);
                self.pos_test();
            }
            0x70 => {
                // box test
                self.num_test_commands = self.num_test_commands.wrapping_sub(3);
                self.box_test();
            }
            _ => unreachable!("commands with several parameters"),
        }
    }

    #[must_use]
    pub const fn cycles_to_run_for(&self) -> i32 {
        if self.cycle_count < 0 { 0 } else { self.cycle_count }
    }

    fn finish_work(&mut self, cycles: i32) {
        self.add_cycles(cycles);
        self.normal_pipeline = self.normal_pipeline.wrapping_sub(self.normal_pipeline.min(cycles));

        self.cycle_count = 0;

        if self.vertex_pipeline == 0 && self.normal_pipeline == 0 && self.polygon_pipeline == 0 {
            self.gx_stat &= !GXSTAT_BUSY;
        }
    }

    const fn update_busy_flags(&mut self) {
        if self.num_push_pop_commands == 0 {
            self.gx_stat &= !GXSTAT_STACK_BUSY;
        }
        if self.num_test_commands == 0 {
            self.gx_stat &= !GXSTAT_TEST_BUSY;
        }
    }

    pub fn run(&mut self) {
        let now = self.nds.arm9_timestamp.wrapping_shr(self.nds.arm9_clock_shift);
        let cycles = now.wrapping_sub(self.timestamp) as i32;
        self.timestamp = now;

        if !self.geometry_enabled
            || self.flush_request != 0
            || (self.cmd_pipe.is_empty() && self.gx_stat & GXSTAT_BUSY == 0)
        {
            return;
        }

        self.cycle_count = self.cycle_count.wrapping_sub(cycles);

        while self.cycle_count <= 0 && !self.cmd_pipe.is_empty() {
            self.update_busy_flags();
            self.execute_command();
        }

        if self.cycle_count <= 0 && self.cmd_pipe.is_empty() {
            if self.gx_stat & GXSTAT_BUSY != 0 {
                self.finish_work(self.cycle_count.wrapping_neg());
            } else {
                self.cycle_count = 0;
            }

            self.update_busy_flags();
        }
    }

    pub fn check_fifo_irq(&mut self) {
        let irq = match self.gx_stat >> 30 {
            1 => self.cmd_fifo.level() < 128,
            2 => self.cmd_fifo.is_empty(),
            _ => false,
        };

        let mut nds = self.nds;
        if irq {
            nds.set_irq(0, IRQ_GXFIFO);
        } else {
            nds.clear_irq(0, IRQ_GXFIFO);
        }
    }

    pub fn check_fifo_dma(&mut self) {
        if self.cmd_fifo.level() < 128 {
            let mut nds = self.nds;
            nds.check_dmas(0, 0x07);
        }
    }

    // ---- Frames ------------------------------

    pub fn vblank(&mut self) {
        if !self.geometry_enabled {
            return;
        }

        if self.rendering_enabled {
            if self.flush_request != 0 {
                self.sort_polygons();
                self.render_num_polygons = self.num_polygons;
                self.render_frame_identical = false;
            } else {
                self.render_frame_identical = self.render_disp_cnt == self.disp_cnt
                    && self.render_alpha_ref == self.alpha_ref
                    && self.render_clear_attr1 == self.clear_attr1
                    && self.render_clear_attr2 == self.clear_attr2
                    && self.render_fog_color == self.fog_color
                    && self.render_fog_offset == self.fog_offset.wrapping_mul(0x200)
                    && self.render_edge_table == self.edge_table
                    && self.render_fog_density_table[1..33] == self.fog_density_table
                    && self.render_toon_table == self.toon_table;
            }

            self.render_disp_cnt = self.disp_cnt;
            self.render_alpha_ref = self.alpha_ref;

            self.render_edge_table = self.edge_table;
            self.render_toon_table = self.toon_table;

            self.render_fog_color = self.fog_color;
            self.render_fog_offset = self.fog_offset.wrapping_mul(0x200);
            self.render_fog_shift = (self.render_disp_cnt >> 8) & 0xF;
            self.render_fog_density_table[0] = self.fog_density_table[0];
            self.render_fog_density_table[1..33].copy_from_slice(&self.fog_density_table);
            self.render_fog_density_table[33] = self.fog_density_table[31];

            self.render_clear_attr1 = self.clear_attr1;
            self.render_clear_attr2 = self.clear_attr2;
        }

        if self.flush_request != 0 {
            self.cur_ram_bank = u32::from(self.cur_ram_bank == 0);

            self.num_vertices = 0;
            self.num_polygons = 0;
            self.num_opaque_polygons = 0;

            self.flush_request = 0;
        }
    }

    fn sort_polygons(&mut self) {
        // separate translucent polygons from opaque ones
        let first = self.cur_ram_bank.wrapping_mul(POLYGON_RAM_SIZE);
        let (mut opaque, mut translucent) = (0_usize, self.num_opaque_polygons as usize);
        for i in (first..).take(self.num_polygons as usize) {
            let slot = if self.polygon_ram[i as usize].translucent {
                &mut translucent
            } else {
                &mut opaque
            };
            self.render_polygon_ram[*slot] = i;
            *slot = slot.wrapping_add(1);
        }

        // apply Y-sorting

        // polygon sorting rules:
        // * opaque polygons come first
        // * polygons with lower bottom Y come first
        // * upon equal bottom Y, polygons with lower top Y come first
        // * upon equal bottom AND top Y, original ordering is used
        // the sort_key is calculated as to implement these rules
        let sorted = if self.flush_attributes & 0x1 != 0 {
            self.num_opaque_polygons
        } else {
            self.num_polygons
        };
        self.render_polygon_ram[..sorted as usize]
            .sort_by_key(|i| self.polygon_ram[*i as usize].sort_key);
    }

    pub const fn set_render_x_pos(&mut self, xpos: u16, mask: u16) {
        if self.rendering_enabled {
            self.render_x_pos = (self.render_x_pos & !mask) | (xpos & mask & 0x01FF);
        }
    }

    // ---- Registers ---------------------------

    pub fn write_to_gxfifo(&mut self, val: u32) {
        let params_of = |cmds: u32| u32::from(CMD_NUM_PARAMS[(cmds & 0xFF) as usize]);

        if self.num_commands == 0 {
            self.num_commands = 4;
            self.cur_command = val;
            self.param_count = 0;
            self.total_params = params_of(val);

            if self.total_params > 0 {
                return;
            }
        } else {
            self.param_count = self.param_count.wrapping_add(1);
        }

        loop {
            let cmd = self.cur_command & 0xFF;
            if cmd != 0 || (self.num_commands == 4 && self.cur_command == 0) {
                self.cmd_fifo_write((u64::from(cmd) << 32) | u64::from(val));
            }

            if self.param_count >= self.total_params {
                self.cur_command >>= 8;
                self.num_commands = self.num_commands.wrapping_sub(1);
                if self.num_commands == 0 {
                    break;
                }

                self.param_count = 0;
                self.total_params = params_of(self.cur_command);
            }
            if self.param_count < self.total_params {
                break;
            }
        }
    }

    /// The stack pointers as they are in GXSTAT.
    const fn stack_levels(&self) -> u32 {
        ((self.pos_matrix_stack_pointer & 0x1F) << 8 | (self.proj_matrix_stack_pointer & 0x1) << 13)
            .cast_unsigned()
    }

    /// The same for the FIFO.
    const fn fifo_level(&self) -> u32 {
        let level = self.cmd_fifo.level();
        let less_than_half = if level < 128 { 1 << 25 } else { 0 };
        let empty = if level == 0 { 1 << 26 } else { 0 };
        (level << 16) | less_than_half | empty
    }

    pub fn read8(&mut self, addr: u32) -> u8 {
        if let 0x0400_0600..=0x0400_0603 = addr {
            self.run();
        }
        match addr {
            0x0400_0600 => self.gx_stat as u8,
            0x0400_0601 => ((self.gx_stat | self.stack_levels()) >> 8) as u8,
            0x0400_0602 => self.cmd_fifo.level() as u8,
            0x0400_0603 => ((self.gx_stat | self.fifo_level()) >> 24) as u8,
            _ => {
                debug!("unknown GPU3D read8 {addr:08X}");
                0
            }
        }
    }

    pub fn read16(&mut self, addr: u32) -> u16 {
        match addr {
            0x0400_0060 => self.disp_cnt as u16,

            0x0400_0320 => 46, // TODO, eventually

            0x0400_0600 => {
                self.run();
                (self.gx_stat | self.stack_levels()) as u16
            }
            0x0400_0602 => {
                self.run();
                ((self.gx_stat | self.fifo_level()) >> 16) as u16
            }

            0x0400_0604 => self.num_polygons as u16,
            0x0400_0606 => self.num_vertices as u16,

            0x0400_0630 => self.vec_test_result[0].cast_unsigned(),
            0x0400_0632 => self.vec_test_result[1].cast_unsigned(),
            0x0400_0634 => self.vec_test_result[2].cast_unsigned(),
            _ => {
                debug!("unknown GPU3D read16 {addr:08X}");
                0
            }
        }
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        match addr {
            0x0400_0060 => self.disp_cnt,

            0x0400_0320 => 46, // TODO, eventually

            0x0400_0600 => {
                self.run();
                self.gx_stat | self.stack_levels() | self.fifo_level()
            }

            0x0400_0604 => self.num_polygons | (self.num_vertices << 16),

            0x0400_0620..=0x0400_062C => {
                self.pos_test_result[((addr & 0xC) >> 2) as usize].cast_unsigned()
            }
            0x0400_0640..=0x0400_067C => {
                self.update_clip_matrix();
                self.clip_matrix[((addr & 0x3C) >> 2) as usize].cast_unsigned()
            }
            0x0400_0680..=0x0400_06A0 => {
                /// The elements of the 3x3 part.
                const ELEMENTS: [u8; 9] = [0, 1, 2, 4, 5, 6, 8, 9, 10];
                let element = ELEMENTS[((addr & 0x3C) >> 2) as usize];
                self.vec_matrix[usize::from(element)].cast_unsigned()
            }
            _ => 0,
        }
    }

    /// Whether the engine `addr` belongs to ignores writes.
    const fn write_disabled(&self, addr: u32) -> bool {
        match addr {
            0x0400_0320..0x0400_0400 => !self.rendering_enabled,
            0x0400_0400..0x0400_0700 => !self.geometry_enabled,
            _ => false,
        }
    }

    const fn update_alpha_ref(&mut self) {
        self.alpha_ref = if self.disp_cnt & (1 << 2) != 0 { self.alpha_ref_val } else { 0 };
    }

    const fn write_disp_cnt(&mut self, val: u32) {
        // bits 12 and 13 acknowledge errors
        self.disp_cnt = (val & 0x4FFF) | (self.disp_cnt & 0x3000);
        self.disp_cnt &= !(val & 0x3000);
        self.update_alpha_ref();
    }

    const fn write_alpha_ref(&mut self, val: u8) {
        self.alpha_ref_val = val & 0x1F;
        self.update_alpha_ref();
    }

    /// GXSTAT, as far as `mask` has its bits.
    fn write_gx_stat(&mut self, val: u32, mask: u32) {
        if val & mask & GXSTAT_STACK_ERROR != 0 {
            self.gx_stat &= !GXSTAT_STACK_ERROR;
            self.proj_matrix_stack_pointer = 0;
            //pos_matrix_stack_pointer = 0;
            self.tex_matrix_stack_pointer = 0; // CHECKME
        }
        if mask >> 30 != 0 {
            self.gx_stat = (self.gx_stat & 0x3FFF_FFFF) | (val & 0xC000_0000);
            self.check_fifo_irq();
        }
    }

    const fn write_zero_dot_w_limit(&mut self, val: u32) {
        self.zero_dot_w_limit = (val & 0x7FFF).wrapping_mul(0x200).wrapping_add(0x1FF);
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        if self.write_disabled(addr) {
            return;
        }

        let set_byte = |table: &mut [u16], offset: u32| {
            let entry = &mut table[(offset >> 1) as usize];
            let mut bytes = entry.to_le_bytes();
            bytes[(addr & 1) as usize] = val;
            *entry = u16::from_le_bytes(bytes);
        };
        match addr {
            0x0400_0340 => self.write_alpha_ref(val),

            0x0400_0601 => self.write_gx_stat(u32::from(val) << 8, 0xFF00),
            0x0400_0603 => self.write_gx_stat(u32::from(val) << 24, 0xFF00_0000),

            0x0400_0330..0x0400_0340 => set_byte(&mut self.edge_table, addr & 0xF),
            0x0400_0360..0x0400_0380 => self.fog_density_table[(addr & 0x1F) as usize] = val & 0x7F,
            0x0400_0380..0x0400_03C0 => set_byte(&mut self.toon_table, addr & 0x3F),
            _ => debug!("unknown GPU3D write8 {addr:08X} {val:02X}"),
        }
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        const fn set_half(reg: &mut u32, val: u16, upper: bool) {
            *reg = if upper {
                (*reg & 0xFFFF) | ((val as u32) << 16)
            } else {
                (*reg & 0xFFFF_0000) | val as u32
            };
        }

        if self.write_disabled(addr) {
            return;
        }

        match addr {
            0x0400_0060 => self.write_disp_cnt(val.into()),

            0x0400_0340 => self.write_alpha_ref(val as u8),

            0x0400_0350 => set_half(&mut self.clear_attr1, val, false),
            0x0400_0352 => set_half(&mut self.clear_attr1, val, true),
            0x0400_0354 => set_half(&mut self.clear_attr2, val, false),
            0x0400_0356 => set_half(&mut self.clear_attr2, val, true),

            0x0400_0358 => set_half(&mut self.fog_color, val, false),
            0x0400_035A => set_half(&mut self.fog_color, val, true),
            0x0400_035C => self.fog_offset = u32::from(val & 0x7FFF),

            0x0400_0600 => self.write_gx_stat(val.into(), 0xFFFF),
            0x0400_0602 => self.write_gx_stat(u32::from(val) << 16, 0xFFFF_0000),

            0x0400_0610 => self.write_zero_dot_w_limit(val.into()),

            0x0400_0330..0x0400_0340 => self.edge_table[((addr & 0xF) >> 1) as usize] = val,
            0x0400_0360..0x0400_0380 => {
                let bytes = (val & 0x7F7F).to_le_bytes();
                self.fog_density_table[(addr & 0x1E) as usize..][..2].copy_from_slice(&bytes);
            }
            0x0400_0380..0x0400_03C0 => self.toon_table[((addr & 0x3F) >> 1) as usize] = val,
            _ => debug!("unknown GPU3D write16 {addr:08X} {val:04X}"),
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        if self.write_disabled(addr) {
            return;
        }

        match addr {
            0x0400_0060 => self.write_disp_cnt(val),

            0x0400_0340 => self.write_alpha_ref(val as u8),

            0x0400_0350 => self.clear_attr1 = val,
            0x0400_0354 => self.clear_attr2 = val,

            0x0400_0358 => self.fog_color = val,
            0x0400_035C => self.fog_offset = val & 0x7FFF,

            0x0400_0600 => self.write_gx_stat(val, u32::MAX),

            0x0400_0610 => self.write_zero_dot_w_limit(val),

            0x0400_0400..0x0400_0440 => self.write_to_gxfifo(val),
            0x0400_0440..0x0400_05CC => {
                self.cmd_fifo_write((u64::from((addr & 0x1FC) >> 2) << 32) | u64::from(val));
            }

            0x0400_0330..0x0400_0340 => {
                let entry = ((addr & 0xC) >> 1) as usize;
                self.edge_table[entry] = val as u16;
                self.edge_table[entry | 1] = (val >> 16) as u16;
            }
            0x0400_0360..0x0400_0380 => {
                let bytes = (val & 0x7F7F_7F7F).to_le_bytes();
                self.fog_density_table[(addr & 0x1C) as usize..][..4].copy_from_slice(&bytes);
            }
            0x0400_0380..0x0400_03C0 => {
                let entry = ((addr & 0x3C) >> 1) as usize;
                self.toon_table[entry] = val as u16;
                self.toon_table[entry | 1] = (val >> 16) as u16;
            }
            _ => debug!("unknown GPU3D write32 {addr:08X} {val:08X}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn engine() -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.gpu.gpu3d.set_enabled(true, true);
        nds
    }

    /// Writes to the command ports and lets the engine finish.
    fn send(nds: &mut Nds, cmds: &[(u32, &[u32])]) {
        for (cmd, params) in cmds {
            for param in *params {
                nds.gpu.gpu3d.write32(0x0400_0400 | (cmd << 2), *param);
                nds.arm9_timestamp = nds.arm9_timestamp.wrapping_add(2000);
                nds.gpu.gpu3d.run();
            }
        }
    }

    const fn xy(x: i32, y: i32) -> u32 {
        (x as u32 & 0xFFFF) | (y as u32) << 16
    }

    #[test]
    fn matrices() {
        let mut m = IDENTITY;
        let mut params = [0; 32];
        params[..3].copy_from_slice(&[0x2000, -0x1000, 0x800]);
        matrix_translate(&mut m, &params);
        assert_eq!(m[12..], [0x2000, -0x1000, 0x800, 0x1000]);
        matrix_scale(&mut m, &params);
        assert_eq!((m[0], m[5], m[10]), (0x2000, -0x1000, 0x800));
        assert_eq!(transform([0x1000, 0x1000, 0, 0x1000], &m), [0x4000, -0x2000, 0x800, 0x1000]);

        let mut product = m;
        params[..16].copy_from_slice(&IDENTITY);
        matrix_mult_4x4(&mut product, &params);
        assert_eq!(product, m);
        params[..12].copy_from_slice(&[0x1000, 0, 0, 0, 0x1000, 0, 0, 0, 0x1000, 0x1000, 0, 0]);
        matrix_mult_4x3(&mut product, &params);
        assert_eq!(product[12], 0x4000);
    }

    #[test]
    fn packed_commands_unpack() {
        let mut nds = engine();
        let gpu3d = &mut nds.gpu.gpu3d;
        // matrix mode 2, identity, push
        gpu3d.write32(0x0400_0400, 0x0011_1510);
        assert_eq!(gpu3d.cmd_pipe.level(), 0);
        gpu3d.write32(0x0400_0400, 2);
        assert_eq!(gpu3d.cmd_pipe.level(), 3);
        assert_ne!(gpu3d.gx_stat & GXSTAT_STACK_BUSY, 0);
        nds.arm9_timestamp = 1000;
        assert_eq!(nds.gpu.gpu3d.read32(0x0400_0600), 0x0600_0100, "idle, one pushed");
        assert_eq!(nds.gpu.gpu3d.matrix_mode, 2);
    }

    #[test]
    fn full_fifo_stalls_the_cpu() {
        let mut nds = engine();
        for _ in 0..4 + 256 {
            nds.gpu.gpu3d.write32(0x0400_0454, 0);
        }
        assert_eq!(nds.cpu_stop, 0);
        nds.gpu.gpu3d.write32(0x0400_0454, 0);
        assert_eq!(nds.cpu_stop, crate::nds::CPU_STOP_GXSTALL);
        assert_eq!(nds.gpu.gpu3d.read16(0x0400_0602) & 0x1FF, 256);
        nds.arm9_timestamp = 2000;
        nds.gpu.gpu3d.run();
        assert_eq!(nds.cpu_stop, 0);
    }

    #[test]
    fn triangles_are_transformed_clipped_and_culled() {
        let mut nds = engine();
        send(
            &mut nds,
            &[
                (0x60, &[0xBFFF_0000]), // whole screen
                (0x29, &[0x001F_00C0]),
                (0x20, &[0x7FFF]),
                (0x40, &[0]),
                (0x23, &[xy(0, 0x800), 0]),
                (0x23, &[xy(-0x800, -0x800), 0]),
                (0x23, &[xy(0x800, -0x800), 0]),
                // beyond the right edge
                (0x23, &[xy(0, 0x800), 0]),
                (0x23, &[xy(0, -0x800), 0]),
                (0x23, &[xy(0x2000, 0), 0]),
            ],
        );
        let gpu3d = &mut nds.gpu.gpu3d;
        assert_eq!(gpu3d.read32(0x0400_0604), 7 << 16 | 2);
        let poly = &gpu3d.polygon_ram[0];
        assert_eq!((poly.y_top, poly.y_bottom, poly.v_top), (48, 144, 0));
        assert!(!poly.translucent && !poly.degenerate && poly.facing_view);
        let screen = |i: usize| gpu3d.vertex_ram[i].final_position;
        assert_eq!([screen(0), screen(1), screen(2)], [[128, 48], [64, 144], [192, 144]]);
        assert_eq!(gpu3d.vertex_ram[0].final_color, [0x1FF; 3]);
        // between the two original ones of the second
        assert_eq!(screen(5), [256, 120]);
        assert_eq!(screen(6), [256, 72]);

        // the same without front faces
        send(
            &mut nds,
            &[
                (0x29, &[0x001F_0040]),
                (0x40, &[0]),
                (0x23, &[xy(0, 0x800), 0]),
                (0x23, &[xy(-0x800, -0x800), 0]),
                (0x23, &[xy(0x800, -0x800), 0]),
            ],
        );
        assert_eq!(nds.gpu.gpu3d.num_polygons, 2);
    }

    #[test]
    fn strips_share_vertices_and_swap_at_vblank() {
        let mut nds = engine();
        send(
            &mut nds,
            &[
                (0x60, &[0xBFFF_0000]),
                (0x29, &[0x001F_00C0]),
                (0x40, &[3]),
                (0x23, &[xy(-0x800, 0x800), 0]),
                (0x25, &[xy(-0x800, -0x800)]),
                (0x25, &[xy(0, 0x800)]),
                (0x25, &[xy(0, -0x800)]),
                (0x25, &[xy(0x800, 0x800)]),
                (0x25, &[xy(0x800, -0x800)]),
                (0x50, &[0]),
            ],
        );
        let gpu3d = &mut nds.gpu.gpu3d;
        assert_eq!(gpu3d.read32(0x0400_0604), 6 << 16 | 2);
        assert_eq!(gpu3d.polygon_ram[1].vertices[..4], [3, 2, 4, 5]);

        gpu3d.vblank();
        assert_eq!((gpu3d.render_num_polygons, gpu3d.num_polygons), (2, 0));
        assert_eq!((gpu3d.cur_ram_bank, gpu3d.flush_request), (1, 0));
    }

    #[test]
    fn tests_report_positions_and_boxes() {
        let mut nds = engine();
        let one = 0x1000;
        send(&mut nds, &[(0x71, &[xy(0x800, -0x800), 0x123]), (0x72, &[0x1FF])]);
        let gpu3d = &mut nds.gpu.gpu3d;
        let result = [0, 4, 8, 12].map(|i| gpu3d.read32(0x0400_0620 | i).cast_signed());
        assert_eq!(result, [0x800, -0x800, 0x123, one]);
        assert_eq!(gpu3d.read16(0x0400_0630), 0xFF8);

        for (x, visible) in [(0, true), (0x2000, false)] {
            send(&mut nds, &[(0x70, &[xy(x, 0), xy(0, 0x100), xy(0x100, 0x100)])]);
            let stat = nds.gpu.gpu3d.read8(0x0400_0600);
            assert_eq!(stat & 3, if visible { 2 } else { 0 });
        }
    }
}
