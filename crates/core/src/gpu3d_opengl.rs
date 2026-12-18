//! `GPU3D_OpenGL.cpp`: the 3D scene as OpenGL triangles.
//!
//! ```text
//!   polygon RAM ─► vertices, batches ─► color, depth/stencil, attributes ─► edges, fog ─► `output`
//!   texture VRAM ─► Texcache ─┘
//! ```
//!
//! OpenGL 3.1 is enough: `texelFetch` needs 3.0 and uniform buffers 3.1.

use std::sync::Arc;

use glow::HasContext;

use crate::{
    gpu_opengl::Shared,
    gpu3d::{Gpu3d, Polygon, Vertex},
    gpu3d_texcache::{TexLoader, Texcache, texture_height, texture_width},
    mem::HeapMem,
    nds::NdsPtr,
    opengl_support::{
        GlObjects, Pod, RGBA, alloc_2d, bind_texture, bytes_of, color_mask, draw_to,
        update_uniforms, upload_rows,
    },
};

const RGBA8UI: [u32; 3] = [glow::RGBA8UI, glow::RGBA_INTEGER, glow::UNSIGNED_BYTE];
const R32UI: [u32; 3] = [glow::R32UI, glow::RED_INTEGER, glow::UNSIGNED_INT];

const MAX_POLYGONS: usize = 2048;

/// - XYZW: 4x16bit
/// - RGBA: 4x8bit
/// - ST: 2x16bit
/// - polygon data: 3x32bit (attributes, texture layer, texture size)
///
/// polygon attributes:
/// - bit4-7, 11, 14-15, 24-29: `POLYGON_ATTR`
/// - bit16-20: Z shift
/// - bit8: front-facing (?)
/// - bit9: W-buffering (?)
type GlVertex = [u32; 7];
const VERTEX_SIZE: i32 = size_of::<GlVertex>() as i32;

/// Polygons have up to 10 vertices and, for better splitting, one in the middle.
const VERTEX_BUFFER_SIZE: i32 = (MAX_POLYGONS * 11 * size_of::<GlVertex>()) as i32;
const INDEX_BUFFER_SIZE: i32 = (MAX_POLYGONS * 30 * size_of::<u16>()) as i32;

/// `uRenderMode`
const MODE_OPAQUE: i32 = 0;
const MODE_TRANSLUCENT: i32 = 1;
const MODE_SHADOW_MASK: i32 = 2;

/// `uConfig`, in std140 layout.
#[derive(Clone, Copy)]
#[repr(C)]
struct ShaderConfig {
    screen_size: [f32; 2],
    disp_cnt: u32,
    _pad0: u32,
    toon_colors: [[f32; 4]; 32],
    edge_colors: [[f32; 4]; 8],
    fog_color: [f32; 4],
    fog_density: [[f32; 4]; 34],
    fog_offset: u32,
    fog_shift: u32,
    _pad1: [u32; 2],
}
unsafe impl Pod for ShaderConfig {}

/// `GPU3D_TexcacheOpenGL.cpp`
///
/// The compute renderer's arrays come from `glTexStorage3D` in melonDS; the
/// mutable storage here samples the same.
pub(crate) struct TexcacheLoader(pub(crate) Arc<glow::Context>);

impl TexLoader for TexcacheLoader {
    type Handle = Option<glow::Texture>;

    fn generate(&mut self, width: u32, height: u32, layers: u32) -> Self::Handle {
        let gl = &self.0;
        let [internal_format, format, ty] = RGBA8UI;
        unsafe {
            let texture = gl.create_texture().ok();
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, texture);
            for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, name, glow::NEAREST as i32);
            }
            gl.tex_image_3d(
                glow::TEXTURE_2D_ARRAY,
                0,
                internal_format as i32,
                width as i32,
                height as i32,
                layers as i32,
                0,
                format,
                ty,
                glow::PixelUnpackData::Slice(None),
            );
            texture
        }
    }

    fn upload(
        &mut self,
        texture: Self::Handle,
        width: u32,
        height: u32,
        layer: u32,
        texels: &[u32],
    ) {
        let [_, format, ty] = RGBA8UI;
        unsafe {
            self.0.bind_texture(glow::TEXTURE_2D_ARRAY, texture);
            self.0.tex_sub_image_3d(
                glow::TEXTURE_2D_ARRAY,
                0,
                0,
                0,
                layer as i32,
                width as i32,
                height as i32,
                1,
                format,
                ty,
                glow::PixelUnpackData::Slice(Some(bytes_of(texels))),
            );
        }
    }

    fn delete(&mut self, texture: Self::Handle) {
        if let Some(texture) = texture {
            unsafe { self.0.delete_texture(texture) };
        }
    }
}

/// What a polygon is textured with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Texture {
    Cached(Option<glow::Texture>),
    // a display capture that is still in the GPU
    Capture128,
    Capture256,
}

/// What polygons drawn by one call have in common.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Batch {
    primitive: u32,
    render_key: u32,
    texture: Texture,
    /// Bits 0 and 1: repeat S and T, 2 and 3: mirrored.
    repeat: u32,
}

#[derive(Clone, Copy)]
struct RendererPolygon {
    batch: Batch,
    first_index: usize,
    num_indices: usize,
    attr: u32,
    translucent: bool,
    is_shadow: bool,
    is_shadow_mask: bool,
}

impl RendererPolygon {
    const fn id(&self) -> i32 {
        ((self.attr >> 24) & 0x3F) as i32
    }

    const fn need_opaque(&self) -> bool {
        self.attr & 0x001F_0000 == 0x001F_0000
    }
}

/// render key: depending on what we're drawing
///
/// opaque polygons:
/// - depthfunc
///   - alpha=0
///
/// regular translucent polygons:
/// - depthfunc
///   - depthwrite
///     - polyID
///       - need opaque
///
/// shadow mask polygons:
/// - depthfunc?????
///
/// shadow polygons:
/// - depthfunc
///   - depthwrite
///     - polyID
const fn render_key(polygon: &Polygon, tex_enable: bool) -> u32 {
    let attr = polygon.attr;
    let mut key = (attr >> 14) & 0x1; // bit14 - depth func
    if polygon.is_shadow_mask {
        key |= 0x30000;
    } else {
        key |= (attr & 0x3F00_0000) >> 16; // polygon ID
        if polygon.translucent {
            key |= if polygon.is_shadow { 0x20000 } else { 0x10000 };
            key |= (attr >> 10) & 0x2; // bit11 - depth write
            key |= (attr >> 13) & 0x4; // bit15 - fog
            if attr & 0x001F_0000 == 0x001F_0000 {
                key |= 0x4000; // need opaque
            }
        } else if attr & 0x001F_0000 == 0 {
            key |= 0x2;
        }
    }
    if tex_enable && (polygon.tex_param >> 26) & 0x7 != 0 {
        key |= 0x80000 | (((polygon.tex_param >> 16) & 0x3FF) << 20);
    }
    key
}

/// What all vertices of a polygon share.
#[derive(Clone, Copy)]
struct PolygonVertexData {
    attr: u32,
    alpha: u32,
    layer: u32,
    size: u32,
}

impl PolygonVertexData {
    fn vertex(
        &self,
        [x, y]: [u32; 2],
        mut z: u32,
        w: u32,
        [r, g, b]: [u32; 3],
        [s, t]: [u16; 2],
    ) -> GlVertex {
        // Z should always fit within 16 bits, so it's okay to do this
        let mut z_shift = 0_u32;
        while z > 0xFFFF {
            z >>= 1;
            z_shift = z_shift.wrapping_add(1);
        }
        [
            x | (y << 16),
            z | (w << 16),
            r | (g << 8) | (b << 16) | (self.alpha << 24),
            u32::from(s) | (u32::from(t) << 16),
            self.attr | (z_shift << 16),
            self.layer,
            self.size,
        ]
    }
}

fn clear_bitmap_texels(vram: &HeapMem, offset: usize) -> impl Iterator<Item = u32> {
    let bytes = vram.bytes()[offset..][..0x20000].as_chunks().0;
    bytes.iter().map(|bytes| u32::from(u16::from_le_bytes(*bytes)))
}

/// An RGB5 color as RGB6, where components other than 0 get an odd value.
pub(crate) fn rgb5_to_rgb6(color: u32) -> u32 {
    let component = |shift: u32| {
        let val = (color.wrapping_shr(shift) & 0x1F) << 1;
        val | u32::from(val != 0)
    };
    component(0) | (component(5) << 8) | (component(10) << 16)
}

/// The clear bitmap's colors (texture slot 2) as RGB6A5.
pub(crate) fn clear_bitmap_colors(vram: &HeapMem) -> Vec<u32> {
    clear_bitmap_texels(vram, 0x40000)
        .map(|color| {
            let alpha = if color & 0x8000 != 0 { 31 } else { 0 };
            rgb5_to_rgb6(color) | (alpha << 24)
        })
        .collect()
}

/// The clear bitmap's depths (texture slot 3), with the fog flag in bit 24.
pub(crate) fn clear_bitmap_depths(vram: &HeapMem) -> Vec<u32> {
    clear_bitmap_texels(vram, 0x60000)
        .map(|val| ((val & 0x7FFF) << 9) | 0x1FF | ((val & 0x8000) << 9))
        .collect()
}

fn rgb5_to_float(color: u32) -> [f32; 3] {
    [0, 5, 10].map(|shift| (color.wrapping_shr(shift) & 0x1F) as f32 / 31.0)
}

fn fog_color(gpu3d: &Gpu3d) -> [f32; 4] {
    let [r, g, b] = rgb5_to_float(gpu3d.render_fog_color);
    let [a, ..] = rgb5_to_float(gpu3d.render_fog_color >> 16);
    [r, g, b, a]
}

pub struct GlRenderer3d {
    nds: NdsPtr,
    objects: GlObjects,
    texcache: Texcache<TexcacheLoader>,
    /// A bit each for colors and depths.
    clear_bitmap_dirty: u8,

    polygons: Vec<RendererPolygon>,
    vertices: Vec<GlVertex>,
    indices: Vec<u16>,

    scale: i32,
    better_polygons: bool,
    /// The last picture cannot be shown again. (melonDS misses some of these.)
    redraw: bool,

    clear_shader: glow::Program,
    clear_bitmap_shader: glow::Program,
    /// For Z- and W-buffering.
    render_shaders: [glow::Program; 2],
    edge_shader: glow::Program,
    fog_shader: glow::Program,
    config_buffer: glow::Buffer,

    clear_vertex_array: glow::VertexArray,
    /// Colors, and depths with the fog flag.
    clear_bitmap: [glow::Texture; 2],

    vertex_buffer: glow::Buffer,
    vertex_array: glow::VertexArray,

    framebuffer: glow::Framebuffer,
    /// The finished picture.
    pub output: glow::Texture,
    depth_buffer: glow::Texture,
    /// - R: opaque polyID (for edgemarking)
    /// - G: edge flag
    /// - B: fog flag
    attr_buffer: glow::Texture,
}

impl GlRenderer3d {
    pub fn new(nds: NdsPtr, gl: Arc<glow::Context>) -> Result<Self, String> {
        const CLEAR_VERTICES: [f32; 12] =
            [-1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0];

        let texcache = Texcache::new(TexcacheLoader(Arc::clone(&gl)));
        let mut objects = GlObjects::new(Arc::clone(&gl));

        let clear_shader = objects.program(
            "ClearShaderPlain",
            [
                include_str!("opengl_shaders/3d_clear.vert"),
                include_str!("opengl_shaders/3d_clear.frag"),
            ],
            &["vPosition"],
            &["oColor", "oAttr"],
        )?;
        let clear_bitmap_shader = objects.program(
            "ClearShaderBitmap",
            [
                include_str!("opengl_shaders/3d_clear_bitmap.vert"),
                include_str!("opengl_shaders/3d_clear_bitmap.frag"),
            ],
            &["vPosition"],
            &["oColor", "oAttr"],
        )?;
        objects.set_samplers(clear_bitmap_shader, &["ClearBitmapColor", "ClearBitmapDepth"]);

        let mut render_shader = |name, defines| {
            let sources = [
                include_str!("opengl_shaders/3d_render.vert"),
                include_str!("opengl_shaders/3d_render.frag"),
            ]
            // after the #version line
            .map(|source| source.replacen('\n', defines, 1));
            let program = objects.program(
                name,
                [&sources[0], &sources[1]],
                &["vPosition", "vColor", "vTexcoord", "vPolygonAttr"],
                &["oColor", "oAttr"],
            )?;
            objects.bind_block(program, "uConfig", 0);
            let samplers = ["CurTexture", "Capture128Texture", "Capture256Texture"];
            objects.set_samplers(program, &samplers);
            Ok::<_, String>(program)
        };
        let render_shaders = [
            render_shader("RenderShaderZ", "\n")?,
            render_shader("RenderShaderW", "\n#define WBuffer\n")?,
        ];

        let mut final_pass_shader = |name, fragment| {
            let sources = [include_str!("opengl_shaders/3d_final_pass.vert"), fragment];
            let program = objects.program(name, sources, &["vPosition"], &["oColor"])?;
            objects.bind_block(program, "uConfig", 0);
            objects.set_samplers(program, &["DepthBuffer", "AttrBuffer"]);
            Ok::<_, String>(program)
        };
        let edge = include_str!("opengl_shaders/3d_final_pass_edge.frag");
        let edge_shader = final_pass_shader("FinalPassEdgeShader", edge)?;
        let fog = include_str!("opengl_shaders/3d_final_pass_fog.frag");
        let fog_shader = final_pass_shader("FinalPassFogShader", fog)?;

        let config_buffer = objects.uniform_buffer::<ShaderConfig>()?;

        objects.buffer(glow::ARRAY_BUFFER)?;
        let clear_vertex_array = objects.vertex_array()?;
        unsafe {
            let vertices = bytes_of(&CLEAR_VERTICES);
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertices, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0); // position
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        }

        // init textures for the clear bitmap
        let mut clear_texture = |format| {
            let texture = objects.texture(glow::TEXTURE_2D, glow::REPEAT)?;
            alloc_2d(&gl, texture, format, [256, 256]);
            Ok::<_, String>(texture)
        };
        let clear_bitmap = [clear_texture(RGBA8UI)?, clear_texture(R32UI)?];

        let vertex_buffer = objects.buffer(glow::ARRAY_BUFFER)?;
        let vertex_array = objects.vertex_array()?;
        unsafe {
            gl.buffer_data_size(glow::ARRAY_BUFFER, VERTEX_BUFFER_SIZE, glow::DYNAMIC_DRAW);
            for (location, size, ty, offset) in [
                (0, 4, glow::UNSIGNED_SHORT, 0), // position
                (1, 4, glow::UNSIGNED_BYTE, 8),  // color
                (2, 2, glow::SHORT, 12),         // texcoords
                (3, 3, glow::UNSIGNED_INT, 16),  // attrib
            ] {
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_i32(location, size, ty, VERTEX_SIZE, offset);
            }
        }
        // becomes part of the vertex array
        objects.buffer(glow::ELEMENT_ARRAY_BUFFER)?;
        unsafe {
            let target = glow::ELEMENT_ARRAY_BUFFER;
            gl.buffer_data_size(target, INDEX_BUFFER_SIZE, glow::DYNAMIC_DRAW);
            gl.bind_vertex_array(None);
        }

        Ok(Self {
            nds,
            texcache,
            clear_bitmap_dirty: 0x3,
            polygons: Vec::new(),
            vertices: Vec::new(),
            indices: Vec::new(),
            scale: 0,
            better_polygons: false,
            redraw: true,
            clear_shader,
            clear_bitmap_shader,
            render_shaders,
            edge_shader,
            fog_shader,
            config_buffer,
            clear_vertex_array,
            clear_bitmap,
            vertex_buffer,
            vertex_array,
            framebuffer: objects.framebuffer()?,
            output: objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?,
            depth_buffer: objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?,
            attr_buffer: objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?,
            objects,
        })
    }

    pub fn reset(&mut self) {
        self.texcache.reset();
        self.clear_bitmap_dirty = 0x3;
        self.redraw = true;
    }

    fn screen_size(&self) -> [i32; 2] {
        [256, 192].map(|size: i32| size.wrapping_mul(self.scale))
    }

    pub fn set_render_settings(&mut self, scale: i32, better_polygons: bool) {
        if scale == self.scale && better_polygons == self.better_polygons {
            return;
        }
        self.scale = scale;
        self.better_polygons = better_polygons;
        self.redraw = true;

        let gl = &self.objects.gl;
        let size = self.screen_size();
        alloc_2d(gl, self.output, RGBA, size);
        let depth = [glow::DEPTH24_STENCIL8, glow::DEPTH_STENCIL, glow::UNSIGNED_INT_24_8];
        alloc_2d(gl, self.depth_buffer, depth, size);
        alloc_2d(gl, self.attr_buffer, [glow::RGB, glow::RGB, glow::UNSIGNED_BYTE], size);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            for (attachment, texture) in [
                (glow::COLOR_ATTACHMENT0, self.output),
                (glow::DEPTH_STENCIL_ATTACHMENT, self.depth_buffer),
                (glow::COLOR_ATTACHMENT1, self.attr_buffer),
            ] {
                gl.framebuffer_texture(glow::FRAMEBUFFER, attachment, Some(texture), 0);
            }
            gl.draw_buffers(&[glow::COLOR_ATTACHMENT0, glow::COLOR_ATTACHMENT1]);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    // ---- Vertices ------------------------------

    fn make_vertex(
        &self,
        data: &PolygonVertexData,
        poly: &Polygon,
        i: usize,
        vtx: &Vertex,
    ) -> GlVertex {
        let position = if self.scale > 1 {
            vtx.hires_position.map(|pos| pos.wrapping_mul(self.scale) >> 4)
        } else {
            vtx.final_position
        };
        data.vertex(
            position.map(i32::cast_unsigned),
            poly.final_z[i].cast_unsigned(),
            poly.final_w[i].cast_unsigned(),
            vtx.final_color.map(|color| (color >> 1).cast_unsigned()),
            vtx.tex_coords.map(i16::cast_unsigned),
        )
    }

    /// The middle of a polygon, with attributes weighted by 1/W.
    fn center_vertex(
        &self,
        data: &PolygonVertexData,
        poly: &Polygon,
        vertices: &[&Vertex],
    ) -> GlVertex {
        let count = poly.num_vertices;
        let mut position = [0_u32; 2];
        let (mut z, mut w_recip) = (0.0_f32, 0.0_f32);
        let (mut color, mut st) = ([0.0_f32; 3], [0.0_f32; 2]);
        for (i, vtx) in vertices.iter().enumerate() {
            for (sum, pos) in position.iter_mut().zip(vtx.hires_position) {
                *sum = sum.wrapping_add_signed(pos);
            }

            let w = poly.final_w[i] as f32 * count as f32;
            w_recip += 1.0 / w;
            let z_here = poly.final_z[i] as f32;
            z += if poly.w_buffer { z_here / w } else { z_here };
            for (sum, color) in color.iter_mut().zip(vtx.final_color) {
                *sum += (color >> 1) as f32 / w;
            }
            for (sum, coord) in st.iter_mut().zip(vtx.tex_coords) {
                *sum += f32::from(coord) / w;
            }
        }

        let w = 1.0 / w_recip;
        z = if poly.w_buffer { z * w } else { z / count as f32 };
        let scale = self.scale.cast_unsigned();
        data.vertex(
            position.map(|sum| sum.checked_div(count).unwrap_or(0).wrapping_mul(scale) >> 4),
            z as u32,
            w as u32,
            color.map(|sum| (sum * w) as u32),
            st.map(|sum| (sum * w) as i32 as u16),
        )
    }

    /// Where the texture of a polygon is, with the layer as in
    /// `vPolygonAttr.y`.
    fn find_texture(
        &mut self,
        tex_param: u32,
        tex_palette: u32,
        captures: &[Option<u8>; 16],
    ) -> (Texture, u32) {
        let addr = tex_param & 0xFFFF;
        let (width, height) = (texture_width(tex_param), texture_height(tex_param));
        if (tex_param >> 26) & 0x7 == 7 && matches!(width, 128 | 256) {
            // if this is a direct color texture, and the width is 128 or 256
            // then it might be a display capture
            let start = addr << 3;
            let end = start.wrapping_add(height.wrapping_mul(width) << 1);
            let blocks = start >> 15..end.wrapping_add(0x7FFF) >> 15;
            let capture = blocks.filter_map(|block| captures[(block & 0xF) as usize]).next_back();
            if let Some(block) = capture.map(u32::from) {
                return if width == 128 {
                    (Texture::Capture128, block | (((addr >> 5) & 0x7F) << 20))
                } else {
                    (Texture::Capture256, (block >> 2) | (((addr >> 6) & 0xFF) << 20))
                };
            }
        }
        let (texture, layer) = self.texcache.get(tex_param, tex_palette, &self.nds.gpu);
        (Texture::Cached(texture), layer | 0xFFFF_0000)
    }

    fn build_polygons(&mut self, gpu3d: &Gpu3d, captures: &[Option<u8>; 16]) {
        const NO_TEXTURE: (Texture, u32) = (Texture::Cached(None), u32::MAX);

        self.polygons.clear();
        self.vertices.clear();
        self.indices.clear();

        let tex_enable = gpu3d.render_disp_cnt & (1 << 0) != 0;
        let mut last_tex = (0, 0);
        let mut texture = NO_TEXTURE;

        for index in &gpu3d.render_polygon_ram[..gpu3d.render_num_polygons as usize] {
            let poly = &gpu3d.polygon_ram[*index as usize];
            if poly.degenerate {
                continue;
            }

            let tex_param = poly.tex_param & !0xC00F_0000;
            if (tex_param, poly.tex_palette) != last_tex {
                last_tex = (tex_param, poly.tex_palette);
                texture = if tex_enable && (tex_param >> 26) & 0x7 != 0 {
                    self.find_texture(tex_param, poly.tex_palette, captures)
                } else {
                    NO_TEXTURE
                };
            }

            let data = PolygonVertexData {
                attr: (poly.attr & 0x1F00_C8F0)
                    | (u32::from(poly.facing_view) << 8)
                    | (u32::from(poly.w_buffer) << 9),
                alpha: (poly.attr >> 16) & 0x1F,
                layer: texture.1,
                size: texture_width(tex_param) | (texture_height(tex_param) << 16),
            };
            let first_index = self.indices.len();
            let primitive = self.add_primitives(gpu3d, poly, &data);
            self.polygons.push(RendererPolygon {
                batch: Batch {
                    primitive,
                    render_key: render_key(poly, tex_enable),
                    texture: texture.0,
                    repeat: (poly.tex_param >> 16) & 0xF,
                },
                first_index,
                num_indices: self.indices.len().wrapping_sub(first_index),
                attr: poly.attr,
                translucent: poly.translucent,
                is_shadow: poly.is_shadow,
                is_shadow_mask: poly.is_shadow_mask,
            });
        }
    }

    /// Splits a polygon; returns the kind of OpenGL primitive it became.
    fn add_primitives(&mut self, gpu3d: &Gpu3d, poly: &Polygon, data: &PolygonVertexData) -> u32 {
        let first = self.vertices.len() as u16;
        let count = poly.num_vertices as u16;
        let vertices: Vec<&Vertex> = poly.vertices[..poly.num_vertices as usize]
            .iter()
            .map(|index| &gpu3d.vertex_ram[*index as usize])
            .collect();

        if poly.kind == 1 {
            // line: the first two vertices in different places
            let mut last = None;
            for (i, vtx) in vertices.iter().enumerate() {
                if last == Some(vtx.final_position) {
                    continue;
                }
                let is_second = last.is_some();
                last = Some(vtx.final_position);
                self.indices.push(self.vertices.len() as u16);
                self.vertices.push(self.make_vertex(data, poly, i, vtx));
                if is_second {
                    break;
                }
            }
            return glow::LINES;
        }

        // attempt at 'better' splitting
        // this doesn't get rid of the error while splitting a bigger polygon into triangles
        // but we can attempt to reduce it
        let has_center = self.better_polygons && count > 3;
        if has_center {
            self.vertices.push(self.center_vertex(data, poly, &vertices));
        }
        for (i, vtx) in vertices.iter().enumerate() {
            self.vertices.push(self.make_vertex(data, poly, i, vtx));
        }
        // a fan around the first vertex
        let last = first.wrapping_add(count).wrapping_sub(u16::from(!has_center));
        for second in first.wrapping_add(1)..last {
            self.indices.extend([first, second, second.wrapping_add(1)]);
        }
        if has_center {
            self.indices.extend([first, last, first.wrapping_add(1)]);
        }
        glow::TRIANGLES
    }

    // ---- Drawing -------------------------------

    fn set_polygon_texture(&self, batch: &Batch) {
        let gl = &self.objects.gl;
        let wrap = |repeat, mirror| match (batch.repeat & repeat != 0, batch.repeat & mirror != 0) {
            (false, _) => glow::CLAMP_TO_EDGE,
            (true, false) => glow::REPEAT,
            (true, true) => glow::MIRRORED_REPEAT,
        };
        unsafe {
            match batch.texture {
                Texture::Cached(texture) => bind_texture(gl, 0, glow::TEXTURE_2D_ARRAY, texture),
                Texture::Capture128 => gl.active_texture(glow::TEXTURE1),
                Texture::Capture256 => gl.active_texture(glow::TEXTURE2),
            }
            let (s, t) = (wrap(1 << 0, 1 << 2) as i32, wrap(1 << 1, 1 << 3) as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, glow::TEXTURE_WRAP_S, s);
            gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, glow::TEXTURE_WRAP_T, t);
        }
    }

    /// Draws all of `polygons`, which have to be in one batch.
    fn draw_polygons(&self, polygons: &[RendererPolygon]) {
        let first = &polygons[0];
        self.set_polygon_texture(&first.batch);
        let count: usize = polygons.iter().map(|poly| poly.num_indices).sum();
        let offset = (first.first_index << 1) as i32;
        let primitive = first.batch.primitive;
        unsafe {
            let gl = &self.objects.gl;
            gl.draw_elements(primitive, count as i32, glow::UNSIGNED_SHORT, offset);
        }
    }

    /// How many of the polygons from the first on can be drawn at once.
    fn batch_len(polygons: &[RendererPolygon]) -> usize {
        let batch = polygons[0].batch;
        polygons.iter().take_while(|poly| poly.batch == batch).count()
    }

    fn set_depth_func(&self, poly: &RendererPolygon) {
        // TODO: proper 'equal' depth test!
        // (has margin of +-0x200 in Z-buffer mode, +-0xFF in W-buffer mode)
        // for now we're using GL_LEQUAL to make it work to some extent
        let equal = poly.attr & (1 << 14) != 0;
        unsafe { self.objects.gl.depth_func(if equal { glow::LEQUAL } else { glow::LESS }) };
    }

    fn set_stencil(&self, func: u32, reference: i32, func_mask: u32, op: [u32; 3], mask: u32) {
        let gl = &self.objects.gl;
        unsafe {
            gl.stencil_func(func, reference, func_mask);
            gl.stencil_op(op[0], op[1], op[2]);
            gl.stencil_mask(mask);
        }
    }

    fn render_scene(&self, shared: &Shared, gpu3d: &Gpu3d) {
        let gl = &self.objects.gl;
        let first_polygon = gpu3d.render_polygon_ram[0];
        let w_buffer = gpu3d.polygon_ram[first_polygon as usize].w_buffer;
        let shader = self.render_shaders[usize::from(w_buffer)];
        let disp_cnt = gpu3d.render_disp_cnt;
        let fog: u32 = if disp_cnt & (1 << 7) != 0 { 4 } else { 0 };

        // STENCIL BUFFER VALUES
        // 1111'1111 : background (clear plane)
        // 1111'1110 : shadow mask against background
        // 00pp'pppp : opaque polygon ID p
        // 01pp'pppp : translucent polygon ID p
        // 1___'____ : shadow mask

        // POLYGON ID BASED RENDERING RULES
        // opaque polygons: polygon ID ignored
        // translucent polygons: if dst is opaque
        //                       OR if dst is translucent and polygon ID is different
        // shadow polygons: if (dst is opaque AND dst opaque polygon ID is different)
        //                  OR (dst is translucent and dst translucent polygon ID is different)

        unsafe {
            gl.use_program(Some(shader));
            let mode = gl.get_uniform_location(shader, "uRenderMode");
            let set_mode = |value| gl.uniform_1_i32(mode.as_ref(), value);

            // pass 1: opaque pixels

            set_mode(MODE_OPAQUE);
            gl.line_width(1.0);
            color_mask(gl, 1, 3 | fog);
            gl.depth_mask(true);
            gl.bind_vertex_array(Some(self.vertex_array));
            bind_texture(gl, 1, glow::TEXTURE_2D_ARRAY, Some(shared.capture_128));
            bind_texture(gl, 2, glow::TEXTURE_2D_ARRAY, Some(shared.capture_256));

            let mut polygons = &self.polygons[..];
            while let Some(poly) = polygons.first() {
                let mut count = 1;
                if !poly.is_shadow_mask && !poly.translucent {
                    self.set_depth_func(poly);
                    let op = [glow::KEEP, glow::KEEP, glow::REPLACE];
                    self.set_stencil(glow::ALWAYS, poly.id(), 0xFF, op, 0xFF);

                    count = Self::batch_len(polygons);
                    self.draw_polygons(&polygons[..count]);
                }
                polygons = &polygons[count..];
            }

            // melonDS would mark opaque edges here, but has that disabled

            gl.blend_equation_separate(glow::FUNC_ADD, glow::MAX);
            if disp_cnt & (1 << 3) != 0 {
                let (src, dst) = (glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.blend_func_separate(src, dst, glow::ONE, glow::ONE);
            } else {
                gl.blend_func_separate(glow::ONE, glow::ZERO, glow::ONE, glow::ONE);
            }

            if self.polygons.iter().any(|poly| poly.translucent) {
                let clear_attr = gpu3d.render_clear_attr1;
                if clear_attr & 0x001F_0000 == 0 {
                    // pass 2: if needed, render translucent pixels that are against background pixels
                    // when background alpha is zero, those need to be rendered with blending disabled
                    let clear_id = ((clear_attr >> 24) & 0x3F) as i32;
                    self.render_translucent(fog, &set_mode, Some(clear_id));
                }

                // pass 3: translucent pixels
                self.render_translucent(fog, &set_mode, None);
            }

            if disp_cnt & 0x00A0 != 0 {
                self.render_edges_and_fog(gpu3d);
            }
        }
    }

    /// `clear_id`: for drawing only against the background, its polygon ID.
    fn render_translucent(&self, fog: u32, set_mode: &impl Fn(i32), clear_id: Option<i32>) {
        const PASS_REPLACE: [u32; 3] = [glow::KEEP, glow::KEEP, glow::REPLACE];
        const PASS_INVERT: [u32; 3] = [glow::KEEP, glow::KEEP, glow::INVERT];

        let gl = &self.objects.gl;
        let set_write = |blend, color: u32, attr: u32, depth| unsafe {
            if blend {
                gl.enable(glow::BLEND);
            } else {
                gl.disable(glow::BLEND);
            }
            color_mask(gl, 0, color);
            color_mask(gl, 1, attr);
            gl.depth_mask(depth);
        };
        // against the background, pixels are only blended after a shadow was
        // drawn, until blending is turned off for something else
        let mut blend = clear_id.is_none();

        let mut polygons = &self.polygons[..];
        while let Some(poly) = polygons.first() {
            let mut count = 1;
            if poly.is_shadow_mask {
                // draw actual shadow mask
                set_mode(MODE_SHADOW_MASK);
                set_write(false, 0, 0, false);
                blend = clear_id.is_none();
                if clear_id.is_some() {
                    // render where stencil is 0xFF
                    // set to 0xFE where this polygon z-fails
                    let op = [glow::KEEP, glow::INVERT, glow::KEEP];
                    self.set_stencil(glow::EQUAL, 0xFF, 0xFF, op, 0x01);
                } else {
                    // set stencil bit7 where the shadowmask z-fails
                    let op = [glow::KEEP, glow::REPLACE, glow::KEEP];
                    self.set_stencil(glow::ALWAYS, 0x80, 0x80, op, 0x80);
                    // clear shadow bits in stencil buffer
                    unsafe { gl.clear(glow::STENCIL_BUFFER_BIT) };
                }
                unsafe { gl.depth_func(glow::LESS) };

                count = Self::batch_len(polygons);
                self.draw_polygons(&polygons[..count]);
            } else if poly.translucent {
                let id = poly.id();
                self.set_depth_func(poly);

                if poly.need_opaque() {
                    set_mode(MODE_OPAQUE);
                    set_write(false, 0xF, 3 | fog, true);
                    blend = clear_id.is_none();
                    // set stencil to the polygon's ID
                    self.set_stencil(glow::ALWAYS, id, 0xFF, PASS_REPLACE, 0xFF);
                    self.draw_polygons(&polygons[..1]);
                } else if clear_id.is_some() || !poly.is_shadow {
                    count = Self::batch_len(polygons);
                }

                set_mode(MODE_TRANSLUCENT);
                match (clear_id, poly.is_shadow) {
                    (Some(clear_id), true) => {
                        // shadow against clear-plane will only pass if its polyID matches that of the clear plane
                        if id != clear_id {
                            polygons = &polygons[1..];
                            continue;
                        }
                        blend = true;
                        // draw where shadow mask has previously been rendered (stencil=0xFE)
                        // when passing, set it to (polyID | 0x40)
                        // TODO might break bit0 of polyID
                        let mask = !(0x40 | id).cast_unsigned(); // heheh
                        self.set_stencil(glow::EQUAL, 0xFE, 0xFF, PASS_INVERT, mask);
                    }
                    (Some(_), false) => {
                        // draw on either background (0xFF) or shadowmask (0xFE)
                        // when passing, set it to (polyID | 0x40)
                        let mask = !(0x40 | id).cast_unsigned(); // heheh
                        self.set_stencil(glow::EQUAL, 0xFF, 0xFE, PASS_INVERT, mask);
                    }
                    (None, true) => {
                        // render where polyID matches (ignoring other bits)
                        // clear bit7 where it passes
                        set_write(false, 0, 0, false);
                        let op = [glow::KEEP, glow::KEEP, glow::ZERO];
                        self.set_stencil(glow::EQUAL, id, 0x3F, op, 0x80);
                        self.draw_polygons(&polygons[..1]);

                        // render where bit7 is set (ie. shadow mask)
                        // set bit6 and replace polyID
                        self.set_stencil(glow::EQUAL, 0xC0 | id, 0x80, PASS_REPLACE, 0x7F);
                    }
                    (None, false) => {
                        // render where polyID and bit6 do not match
                        // set bit6 and set polyID
                        self.set_stencil(glow::NOTEQUAL, 0x40 | id, 0x7F, PASS_REPLACE, 0x7F);
                    }
                }

                let fog = if poly.attr & (1 << 15) != 0 { 0 } else { fog };
                set_write(blend, 0xF, fog, poly.attr & (1 << 11) != 0);
                self.draw_polygons(&polygons[..count]);
            }
            polygons = &polygons[count..];
        }
    }

    fn render_edges_and_fog(&self, gpu3d: &Gpu3d) {
        let gl = &self.objects.gl;
        self.set_stencil(glow::ALWAYS, 0, 0, [glow::KEEP; 3], 0);
        unsafe {
            color_mask(gl, 0, 0xF);
            color_mask(gl, 1, 0);

            gl.enable(glow::BLEND);
            gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);

            gl.depth_func(glow::ALWAYS);
            gl.depth_mask(false);

            bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.depth_buffer));
            bind_texture(gl, 1, glow::TEXTURE_2D, Some(self.attr_buffer));
            gl.bind_vertex_array(Some(self.clear_vertex_array));

            if gpu3d.render_disp_cnt & (1 << 5) != 0 {
                // edge marking
                // TODO: depth/polyid values at screen edges
                gl.use_program(Some(self.edge_shader));
                let (src, dst) = (glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.blend_func_separate(src, dst, glow::ZERO, glow::ONE);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
            }

            if gpu3d.render_disp_cnt & (1 << 7) != 0 {
                // fog
                gl.use_program(Some(self.fog_shader));
                let (src, dst) = (glow::CONSTANT_COLOR, glow::ONE_MINUS_SRC_ALPHA);
                if gpu3d.render_disp_cnt & (1 << 6) != 0 {
                    gl.blend_func_separate(glow::ZERO, glow::ONE, src, dst);
                } else {
                    gl.blend_func_separate(src, dst, src, dst);
                }
                let [r, g, b, a] = fog_color(gpu3d);
                gl.blend_color(r, g, b, a);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
            }
        }
    }

    fn update_clear_bitmap(&mut self, vram: &HeapMem) {
        let gl = &self.objects.gl;
        if self.clear_bitmap_dirty & (1 << 0) != 0 {
            let colors = clear_bitmap_colors(vram);
            upload_rows(gl, self.clear_bitmap[0], RGBA8UI, 256, 0..256, bytes_of(&colors));
        }
        if self.clear_bitmap_dirty & (1 << 1) != 0 {
            let depths = clear_bitmap_depths(vram);
            upload_rows(gl, self.clear_bitmap[1], R32UI, 256, 0..256, bytes_of(&depths));
        }
        self.clear_bitmap_dirty = 0;
    }

    fn update_config(&self, gpu3d: &Gpu3d) {
        let color = |color: u16| {
            let [r, g, b] = rgb5_to_float(color.into());
            [r, g, b, 0.0]
        };
        let config = ShaderConfig {
            screen_size: self.screen_size().map(|size| size as f32),
            disp_cnt: gpu3d.render_disp_cnt,
            _pad0: 0,
            toon_colors: gpu3d.render_toon_table.map(color),
            edge_colors: gpu3d.render_edge_table.map(color),
            fog_color: fog_color(gpu3d),
            fog_density: gpu3d
                .render_fog_density_table
                .map(|density| [f32::from(density) / 127.0, 0.0, 0.0, 0.0]),
            fog_offset: gpu3d.render_fog_offset,
            fog_shift: gpu3d.render_fog_shift,
            _pad1: [0; 2],
        };
        let gl = &self.objects.gl;
        update_uniforms(gl, self.config_buffer, 0, &[config]);
        unsafe { gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(self.config_buffer)) };
    }

    /// Fills all buffers with the clear plane.
    fn clear(&self, gpu3d: &Gpu3d) {
        let gl = &self.objects.gl;
        let (attr1, attr2) = (gpu3d.render_clear_attr1, gpu3d.render_clear_attr2);
        let poly_id = (attr1 >> 24) & 0x3F;
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::DEPTH_TEST);
            gl.enable(glow::STENCIL_TEST);

            gl.disable(glow::BLEND);
            color_mask(gl, 0, 0xF);
            color_mask(gl, 1, 0xF);
            gl.depth_mask(true);
            gl.depth_func(glow::ALWAYS);
            self.set_stencil(glow::ALWAYS, 0xFF, 0xFF, [glow::REPLACE; 3], 0xFF);

            // TODO: check whether 'clear polygon ID' affects translucent polyID
            // (for example when alpha is 1..30)
            let uniform = |program, name| gl.get_uniform_location(program, name);
            if gpu3d.render_disp_cnt & (1 << 14) != 0 {
                // clear bitmap
                let shader = self.clear_bitmap_shader;
                gl.use_program(Some(shader));
                let [x, y] =
                    [16, 24].map(|bit: u32| (attr2.wrapping_shr(bit) & 0xFF) as f32 / 256.0);
                gl.uniform_2_f32(uniform(shader, "uClearBitmapOffset").as_ref(), x, y);
                gl.uniform_1_u32(uniform(shader, "uOpaquePolyID").as_ref(), poly_id);

                bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.clear_bitmap[0]));
                bind_texture(gl, 1, glow::TEXTURE_2D, Some(self.clear_bitmap[1]));
            } else {
                // plain clear plane
                let shader = self.clear_shader;
                gl.use_program(Some(shader));
                let [r, g, b, a] = [0, 5, 10, 16].map(|bit: u32| attr1.wrapping_shr(bit) & 0x1F);
                gl.uniform_4_u32(uniform(shader, "uColor").as_ref(), r, g, b, a);
                let z = ((attr2 & 0x7FFF) << 9) | 0x1FF;
                gl.uniform_1_u32(uniform(shader, "uDepth").as_ref(), z);
                gl.uniform_1_u32(uniform(shader, "uOpaquePolyID").as_ref(), poly_id);
                gl.uniform_1_u32(uniform(shader, "uFogFlag").as_ref(), (attr1 >> 15) & 0x1);
            }

            gl.bind_vertex_array(Some(self.clear_vertex_array));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }

    pub fn render_frame(&mut self, shared: &Shared) {
        let mut nds = self.nds;
        let (textures_changed, clear_bitmap_dirty) = self.texcache.update(&mut nds.gpu);
        self.clear_bitmap_dirty |= clear_bitmap_dirty;

        let gpu = &nds.gpu;
        let gpu3d = &gpu.gpu3d;
        if !textures_changed && gpu3d.render_frame_identical && !self.redraw {
            return;
        }
        self.redraw = false;

        if gpu3d.render_disp_cnt & (1 << 14) != 0 {
            self.update_clear_bitmap(&gpu.vram_flat_texture);
        }

        // figure out which chunks of texture memory contain display captures
        self.build_polygons(gpu3d, &gpu.capture_info_texture());

        let gl = &self.objects.gl;
        draw_to(gl, self.framebuffer, self.screen_size());
        self.update_config(gpu3d);
        self.clear(gpu3d);

        if gpu3d.render_num_polygons != 0 {
            unsafe {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertex_buffer));
                let vertices = bytes_of(self.vertices.as_flattened());
                gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, vertices);

                // bind to access the index buffer
                gl.bind_vertex_array(Some(self.vertex_array));
                let indices = bytes_of(&self.indices);
                gl.buffer_sub_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, 0, indices);
            }
            self.render_scene(shared, gpu3d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_depths_are_shifted_into_16_bits() {
        let data = PolygonVertexData { attr: 0x80, alpha: 31, layer: 2, size: 0x8_0010 };
        let vertex = data.vertex([3, 4], 0xFF_FF80, 0x1000, [1, 2, 3], [0xFFF0, 5]);
        let want = [0x4_0003, 0x1000_FFFF, 0x1F03_0201, 0x5_FFF0, 0x8_0080, 2, 0x8_0010];
        assert_eq!(vertex, want);
    }

    #[test]
    fn render_keys_separate_what_is_drawn_differently() {
        let polygon = |attr, translucent| Polygon { attr, translucent, ..Polygon::default() };
        let opaque = polygon(0x051F_0000, false);
        assert_eq!(render_key(&opaque, true), 0x500);
        assert_eq!(render_key(&polygon(0x0500_0000, false), true), 0x502, "wireframe");
        let translucent = polygon(0x0510_C800, true);
        assert_eq!(render_key(&translucent, true), 0x10507);
        let textured = Polygon { tex_param: 1 << 26 | 3 << 16, ..opaque };
        assert_eq!(render_key(&textured, true), 0x38_0500);
        assert_eq!(render_key(&textured, false), 0x500);
    }
}
