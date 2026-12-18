//! `GPU2D_OpenGL.cpp`: the layers of a 2D engine, composited by shaders.
//!
//! ```text
//!   BG VRAM, palettes ──► a texture per BG layer (1x) ────────┐
//!   OBJ VRAM, palettes ─► sprite texture (1x) ─► OBJ layer ───┼─► compositor ─► `output`
//!                         3D picture, display captures ───────┘
//! ```
//!
//! Lines are only drawn when a register or VRAM that matters changed, or at
//! VBlank: the registers that commonly change per line are collected in
//! [`Scanline`]s meanwhile.

use std::sync::Arc;

use glow::HasContext;

use crate::{
    bitfield::BitField,
    gpu_opengl::Shared,
    logging::error,
    nds::NdsPtr,
    opengl_support::{
        GlObjects, Pod, R8UI, RGB5_A1, RGBA, alloc_2d, alloc_array, attach_layers, attach_texture,
        bind_texture, bytes_of, color_mask, disable_tests_and_blending, draw_to, update_uniforms, upload_rows,
    },
};

const LINES: i32 = 192;
/// BG palettes: the standard one and 4 slots of 16.
const BG_PALETTES: i32 = 1 + 4 * 16;
const OBJ_PALETTES: i32 = 1 + 16;
const PALETTE_SIZE: usize = 256 * 2;

/// Width, height and how many layers can be of that size at once.
const BG_SIZES: [(i32, i32, u32); 8] = [
    (128, 128, 2),
    (256, 256, 4),
    (256, 512, 4),
    (512, 256, 4),
    (512, 512, 4),
    (512, 1024, 1),
    (1024, 512, 1),
    (1024, 1024, 2),
];

/// base index for a BG layer within the BG texture arrays
/// based on BG type and size
const BG_BASE_INDEX: [[usize; 4]; 4] = [
    [2, 10, 6, 14],   // text mode
    [0, 4, 16, 20],   // rotscale
    [0, 4, 12, 16],   // bitmap
    [18, 19, 12, 16], // large bitmap
];

// uniform buffer bindings
const LAYER_CONFIG: u32 = 20;
const SPRITE_CONFIG: u32 = 21;
const SCANLINE_CONFIG: u32 = 22;
const COMPOSITOR_CONFIG: u32 = 23;
const SPRITE_SCANLINE_CONFIG: u32 = 24;

// ---- Uniforms, in std140 layout ---------------

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct BgConfig {
    size: [u32; 2],
    /// 0/1: text with 16/256 colors, 2: affine, 3: extended affine, 4/5: bitmap
    /// with 256/direct colors, 6: 3D, 7/8: display capture 128/256 wide
    kind: u32,
    pal_offset: u32,
    tile_offset: u32,
    map_offset: u32,
    clamp: u32,
    _pad: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct LayerConfig {
    vram_mask: u32,
    _pad: [u32; 3],
    bg: [BgConfig; 4],
}
unsafe impl Pod for LayerConfig {}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Sprite {
    position: [i32; 2],
    flip: [u32; 2],
    size: [i32; 2],
    bound_size: [i32; 2],
    obj_mode: u32,
    /// 0/1: 16/256 colors, 2: bitmap, 3/4: display capture 128/256 wide
    kind: u32,
    pal_offset: u32,
    tile_offset: u32,
    tile_stride: u32,
    rotscale: u32,
    bg_prio: u32,
    mosaic: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct SpriteConfig {
    vram_mask: u32,
    _pad: [u32; 3],
    rotscale: [[i32; 4]; 32],
    oam: [Sprite; 128],
}
unsafe impl Pod for SpriteConfig {}

impl Default for SpriteConfig {
    fn default() -> Self {
        Self {
            vram_mask: 0,
            _pad: [0; 3],
            rotscale: [[0; 4]; 32],
            oam: [Sprite::default(); 128],
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Scanline {
    /// X and Y
    bg_offset: [[i32; 4]; 4],
    bg_rotscale: [[i32; 4]; 2],
    back_color: u32,
    win_regs: u32,
    win_mask: u32,
    _pad: u32,
    win_pos: [i32; 4],
    bg_mosaic_enable: [u32; 4],
    mosaic_size: [i32; 4],
}
unsafe impl Pod for Scanline {}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct CompositorConfig {
    bg_prio: [i32; 4],
    enable_obj: u32,
    enable_3d: u32,
    blend_cnt: u32,
    blend_effect: u32,
    blend_coef: [u32; 4],
}
unsafe impl Pod for CompositorConfig {}

// ---- Registers --------------------------------

/// The registers the lines collected so far were set up with.
#[derive(Clone, Copy, Default)]
struct Registers {
    enabled: bool,
    disp_cnt: u32,
    layer_enable: u8,
    forced_blank: u8,
    bg_cnt: [u16; 4],
    blend_cnt: u16,
    blend_coef: [u8; 3],
}

impl Registers {
    /// The BG layers to be rendered again and whether the composition changes.
    fn diff(&self, new: &Self) -> (u32, bool) {
        let disp_cnt = self.disp_cnt ^ new.disp_cnt;

        let mut layers = 0;
        for (mask, affected) in [(0x8, 0x1), (0x7, 0xC), (0x7F00_0000, 0xF)] {
            if disp_cnt & mask != 0 {
                layers |= affected;
            }
        }

        let mut composition = disp_cnt & 0x0000_E008 != 0
            || (self.layer_enable ^ new.layer_enable) & 0x1F != 0
            || self.enabled != new.enabled
            || self.forced_blank != new.forced_blank
            || self.blend_cnt != new.blend_cnt
            || self.blend_coef != new.blend_coef;

        for (layer, (old, new)) in (0_u32..).zip(self.bg_cnt.iter().zip(new.bg_cnt)) {
            let diff = old ^ new;
            let mask = if layer < 2 { 0xFFBC } else { 0xDFBC };
            if diff & mask != 0 {
                layers |= 1_u32.wrapping_shl(layer);
            }
            composition |= diff & !mask != 0;
        }
        (layers, composition)
    }
}

/// Part of BG VRAM a layer shows.
#[derive(Clone, Copy)]
struct Range {
    start: u32,
    size: u32,
}

impl Range {
    fn is_dirty(self, dirty: &BitField<16>) -> bool {
        // melonDS's own granularity here; counts from 0x80000 on cover everything
        let (start, count) = ((self.start >> 9) & 0x3FF, (self.size >> 9).min(1024));
        let inside = count.min(1024_u32.wrapping_sub(start));
        dirty.check_range(start, inside) || dirty.check_range(0, count.wrapping_sub(inside))
    }
}

/// The programs and the texture both engines use.
#[derive(Clone)]
struct Shaders {
    layer_pre: glow::Program,
    sprite_pre: glow::Program,
    sprite: glow::Program,
    compositor: glow::Program,
    /// X coordinates for the 16 mosaic sizes.
    mosaic_texture: glow::Texture,

    cur_bg: Option<glow::UniformLocation>,
    render_transparent: Option<glow::UniformLocation>,
    compositor_scale: Option<glow::UniformLocation>,
}

impl Shaders {
    fn new(objects: &mut GlObjects) -> Result<Self, String> {
        let layer_pre = objects.program(
            "2DLayerPreShader",
            [
                include_str!("opengl_shaders/2d_layer_pre.vert"),
                include_str!("opengl_shaders/2d_layer_pre.frag"),
            ],
            &["vPosition"],
            &["oColor"],
        )?;
        objects.set_samplers(layer_pre, &["VRAMTex", "PalTex"]);
        objects.bind_block(layer_pre, "ubBGConfig", LAYER_CONFIG);

        let sprite_pre = objects.program(
            "2DSpritePreShader",
            [
                include_str!("opengl_shaders/2d_sprite_pre.vert"),
                include_str!("opengl_shaders/2d_sprite_pre.frag"),
            ],
            &["vPosition", "vSpriteIndex"],
            &["oColor"],
        )?;
        objects.set_samplers(sprite_pre, &["VRAMTex", "PalTex"]);
        objects.bind_block(sprite_pre, "ubSpriteConfig", SPRITE_CONFIG);

        let sprite = objects.program(
            "2DSpriteShader",
            [
                include_str!("opengl_shaders/2d_sprite.vert"),
                include_str!("opengl_shaders/2d_sprite.frag"),
            ],
            &["vPosition", "vTexcoord", "vSpriteIndex"],
            &["oColor", "oFlags"],
        )?;
        objects.set_samplers(sprite, &["SpriteTex", "Capture128Tex", "Capture256Tex"]);
        objects.bind_block(sprite, "ubSpriteConfig", SPRITE_CONFIG);
        objects.bind_block(sprite, "ubSpriteScanlineConfig", SPRITE_SCANLINE_CONFIG);

        let compositor = objects.program(
            "2DCompositorShader",
            [
                include_str!("opengl_shaders/2d_compositor.vert"),
                include_str!("opengl_shaders/2d_compositor.frag"),
            ],
            &["vPosition"],
            &["oColor"],
        )?;
        objects.set_samplers(
            compositor,
            &[
                "BGLayerTex[0]",
                "BGLayerTex[1]",
                "BGLayerTex[2]",
                "BGLayerTex[3]",
                "OBJLayerTex",
                "Capture128Tex",
                "Capture256Tex",
                "MosaicTex",
            ],
        );
        objects.bind_block(compositor, "ubBGConfig", LAYER_CONFIG);
        objects.bind_block(compositor, "ubScanlineConfig", SCANLINE_CONFIG);
        objects.bind_block(compositor, "ubCompositorConfig", COMPOSITOR_CONFIG);

        // generate mosaic lookup texture
        let mosaic_texture = objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?;
        let mosaic: Vec<u8> =
            (0_u8..16).flat_map(|size| (0..=size).cycle().take(256)).collect();
        let format = [glow::R8I, glow::RED_INTEGER, glow::BYTE];
        alloc_2d(&objects.gl, mosaic_texture, format, [256, 16]);
        upload_rows(&objects.gl, mosaic_texture, format, 256, 0..16, &mosaic);

        let uniform = |program, name| unsafe { objects.gl.get_uniform_location(program, name) };
        Ok(Self {
            cur_bg: uniform(layer_pre, "uCurBG"),
            render_transparent: uniform(sprite, "uRenderTransparent"),
            compositor_scale: uniform(compositor, "uScaleFactor"),
            layer_pre,
            sprite_pre,
            sprite,
            compositor,
            mosaic_texture,
        })
    }
}

pub struct GlRenderer2d {
    nds: NdsPtr,
    /// 0 = A, 1 = B
    num: usize,
    objects: GlObjects,
    shaders: Shaders,

    scale: i32,

    // BG layers
    layer_config: LayerConfig,
    layer_config_buffer: glow::Buffer,
    layer_config_dirty: bool,
    bg_vram_texture: glow::Texture,
    bg_pal_texture: glow::Texture,
    /// Those of all [`BG_SIZES`].
    all_bg_layers: Vec<(glow::Framebuffer, glow::Texture)>,
    /// Those in use.
    bg_layers: [Option<(glow::Framebuffer, glow::Texture)>; 4],
    /// Tiles and map, or bitmap.
    bg_vram_ranges: [[Option<Range>; 2]; 4],

    // sprites
    sprite_config: Box<SpriteConfig>,
    sprite_config_buffer: glow::Buffer,
    sprite_config_dirty: bool,
    /// Of [`SpriteConfig::oam`].
    num_sprites: usize,
    sprite_use_mosaic: bool,
    sprite_dirty: bool,
    sprite_disp_cnt: u32,
    sprite_mosaic_lines: [i32; LINES as usize],
    sprite_scanline_buffer: glow::Buffer,
    oam: [u16; 512],
    obj_vram_texture: glow::Texture,
    obj_pal_texture: glow::Texture,
    sprite_texture: glow::Texture,
    sprite_framebuffer: glow::Framebuffer,
    /// X, Y, sprite.
    sprite_pre_vertices: (glow::Buffer, glow::VertexArray),
    /// X, Y, S, T, sprite.
    sprite_vertices: (glow::Buffer, glow::VertexArray),
    /// The upscaled sprites: colors and flags.
    obj_layer_texture: glow::Texture,
    obj_depth_texture: glow::Texture,
    obj_layer_framebuffer: glow::Framebuffer,

    // composition
    scanlines: Box<[Scanline; LINES as usize]>,
    scanline_buffer: glow::Buffer,
    compositor_buffer: glow::Buffer,
    output_framebuffer: glow::Framebuffer,
    /// The finished picture.
    pub output: glow::Texture,

    registers: Registers,
    /// The first line not drawn yet, also for the sprites.
    last_line: i32,
    last_sprite_line: i32,
}

/// 1 bit or none.
fn bit<T: Into<u32>>(val: T, bit: u32) -> bool {
    val.into().wrapping_shr(bit) & 1 != 0
}

const fn dirty_rows<const WORDS: usize>(dirty: &BitField<WORDS>, first: usize) -> usize {
    let mut end = first;
    while end < WORDS && dirty.data[end] != 0 {
        end = end.wrapping_add(1);
    }
    end.wrapping_sub(first)
}

/// Updates the dirty parts of a VRAM texture, 1024 bytes a row; returns whether
/// there were any.
fn upload_vram<const WORDS: usize>(
    gl: &glow::Context,
    texture: glow::Texture,
    vram: &[u8],
    dirty: &BitField<WORDS>,
) -> bool {
    let mut word = 0_usize;
    while word < WORDS {
        // a word is 64 * 512 bytes, thus 32 rows
        let count = dirty_rows(dirty, word);
        if count != 0 {
            let end = word.wrapping_add(count);
            let rows = (word << 5) as i32..(end << 5) as i32;
            upload_rows(gl, texture, R8UI, 1024, rows, &vram[word << 15..end << 15]);
        }
        word = word.wrapping_add(count).wrapping_add(1);
    }
    dirty.any()
}

/// Two triangles for a rectangle, as (right, bottom).
const CORNERS: [(bool, bool); 6] =
    [(false, true), (true, false), (true, true), (false, true), (false, false), (true, false)];

/// Whether a sprite is on lines `start..end`, with Y as it is and with
/// negative Y being 128..=255.
fn sprite_visible(y: i32, height: i32, lines: &std::ops::Range<i32>) -> [bool; 2] {
    [y, y & 0xFF].map(|y| y.wrapping_add(height) > lines.start && y < lines.end)
}

impl GlRenderer2d {
    /// `other` shares its shaders.
    pub fn new(
        num: usize,
        nds: NdsPtr,
        gl: Arc<glow::Context>,
        other: Option<&Self>,
    ) -> Result<Self, String> {
        let mut objects = GlObjects::new(Arc::clone(&gl));
        let shaders = match other {
            Some(other) => other.shaders.clone(),
            None => Shaders::new(&mut objects)?,
        };

        let mut vertices = |count: i32, attributes: &[(i32, i32)], size: i32| {
            let buffer = objects.buffer(glow::ARRAY_BUFFER)?;
            let array = objects.vertex_array()?;
            let stride = size << 1;
            unsafe {
                let size = count.wrapping_mul(stride);
                gl.buffer_data_size(glow::ARRAY_BUFFER, size, glow::STREAM_DRAW);
                for (location, (size, offset)) in (0_u32..).zip(attributes) {
                    let offset = offset << 1;
                    gl.enable_vertex_attrib_array(location);
                    gl.vertex_attrib_pointer_i32(location, *size, glow::SHORT, stride, offset);
                }
            }
            Ok::<_, String>((buffer, array))
        };
        let sprite_pre_vertices = vertices(6 * 128, &[(2, 0), (1, 2)], 3)?;
        let sprite_vertices = vertices(6 * 256, &[(2, 0), (2, 2), (1, 4)], 5)?;

        // generate textures to hold raw BG and OBJ VRAM and palettes
        let mut texture = |format, size| {
            let texture = objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?;
            alloc_2d(&gl, texture, format, size);
            Ok::<_, String>(texture)
        };
        let (bg_height, obj_height) = if num == 0 { (512, 256) } else { (128, 128) };
        let bg_vram_texture = texture(R8UI, [1024, bg_height])?;
        let obj_vram_texture = texture(R8UI, [1024, obj_height])?;
        let bg_pal_texture = texture(RGB5_A1, [256, BG_PALETTES])?;
        let obj_pal_texture = texture(RGB5_A1, [256, OBJ_PALETTES])?;

        // generate textures to hold pre-rendered BG layers and sprites
        let mut target = |size| {
            let texture = objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?;
            alloc_2d(&gl, texture, RGBA, size);
            let framebuffer = objects.framebuffer()?;
            attach_texture(&gl, framebuffer, texture);
            Ok::<_, String>((framebuffer, texture))
        };
        let mut all_bg_layers = Vec::new();
        for (width, height, count) in BG_SIZES {
            for _ in 0..count {
                all_bg_layers.push(target([width, height])?);
            }
        }
        let (sprite_framebuffer, sprite_texture) = target([1024, 512])?;

        let mut ret = Self {
            nds,
            num,
            shaders,
            scale: 0,
            layer_config: LayerConfig::default(),
            layer_config_buffer: objects.uniform_buffer::<LayerConfig>()?,
            layer_config_dirty: true,
            bg_vram_texture,
            bg_pal_texture,
            all_bg_layers,
            bg_layers: [None; 4],
            bg_vram_ranges: [[None; 2]; 4],
            sprite_config: Box::default(),
            sprite_config_buffer: objects.uniform_buffer::<SpriteConfig>()?,
            sprite_config_dirty: true,
            num_sprites: 0,
            sprite_use_mosaic: false,
            sprite_dirty: true,
            sprite_disp_cnt: 0,
            sprite_mosaic_lines: [0; LINES as usize],
            sprite_scanline_buffer: objects.uniform_buffer::<[i32; LINES as usize]>()?,
            oam: [0; 512],
            obj_vram_texture,
            obj_pal_texture,
            sprite_texture,
            sprite_framebuffer,
            sprite_pre_vertices,
            sprite_vertices,
            // sized by the scale
            obj_layer_texture: objects.texture(glow::TEXTURE_2D_ARRAY, glow::CLAMP_TO_EDGE)?,
            obj_depth_texture: objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?,
            obj_layer_framebuffer: objects.framebuffer()?,
            scanlines: Box::new([Scanline::default(); LINES as usize]),
            scanline_buffer: objects.uniform_buffer::<[Scanline; LINES as usize]>()?,
            compositor_buffer: objects.uniform_buffer::<CompositorConfig>()?,
            output_framebuffer: objects.framebuffer()?,
            output: objects.texture(glow::TEXTURE_2D, glow::CLAMP_TO_EDGE)?,
            registers: Registers::default(),
            last_line: 0,
            last_sprite_line: 0,
            objects,
        };
        ret.reset();
        Ok(ret)
    }

    pub fn reset(&mut self) {
        self.bg_layers = [None; 4];

        let (bg_mask, obj_mask) = if self.num == 0 { (511, 255) } else { (127, 127) };
        self.layer_config = LayerConfig { vram_mask: bg_mask, ..LayerConfig::default() };
        *self.sprite_config = SpriteConfig { vram_mask: obj_mask, ..SpriteConfig::default() };
        self.scanlines.fill(Scanline::default());
        self.sprite_mosaic_lines.fill(0);

        self.last_line = 0;
        self.registers = Registers::default();
        self.bg_vram_ranges = [[None; 2]; 4];
        self.layer_config_dirty = true;

        self.last_sprite_line = 0;
        self.oam.fill(0);
        self.num_sprites = 0;
        self.sprite_use_mosaic = false;

        self.sprite_disp_cnt = 0;
        self.sprite_config_dirty = true;
        self.sprite_dirty = true;
    }

    /// A display capture appeared or vanished somewhere in VRAM.
    pub const fn invalidate_captures(&mut self) {
        self.layer_config_dirty = true;
        self.sprite_config_dirty = true;
    }

    fn screen_size(&self) -> [i32; 2] {
        [256, LINES].map(|size| size.wrapping_mul(self.scale))
    }

    pub fn set_scale(&mut self, scale: i32) {
        if scale == self.scale {
            return;
        }
        self.scale = scale;

        let gl = &self.objects.gl;
        let [width, height] = self.screen_size();
        unsafe {
            gl.use_program(Some(self.shaders.compositor));
            gl.uniform_1_i32(self.shaders.compositor_scale.as_ref(), scale);
        }

        alloc_array(gl, self.obj_layer_texture, RGBA, [width, height, 2]);
        let depth = [glow::DEPTH_COMPONENT16, glow::DEPTH_COMPONENT, glow::UNSIGNED_SHORT];
        alloc_2d(gl, self.obj_depth_texture, depth, [width, height]);
        attach_layers(gl, self.obj_layer_framebuffer, self.obj_layer_texture, 0..2);
        unsafe {
            let depth = Some(self.obj_depth_texture);
            gl.framebuffer_texture(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, depth, 0);
        }

        alloc_2d(gl, self.output, RGBA, [width, height]);
        attach_texture(gl, self.output_framebuffer, self.output);
    }

    fn is_screen_on(&self) -> bool {
        let gpu = &self.nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];
        if !gpu.screens_enabled || !gpu2d.enabled || gpu2d.forced_blank != 0 {
            return false;
        }

        let bright = gpu.master_brightness[self.num];
        if matches!(bright >> 14, 1 | 2) && bright & 0x1F >= 16 {
            return false;
        }

        let layers = u16::from(gpu2d.layer_enable | 0x20);
        let effect = (gpu2d.blend_cnt >> 6) & 0x3;
        let blend_layers = gpu2d.blend_cnt & layers & 0x3F;
        if effect >= 2
            && blend_layers == layers
            && gpu2d.evy >= 16
            && gpu2d.disp_cnt & 0xE000 == 0
        {
            return false;
        }

        (gpu2d.disp_cnt >> 16) & 0x3 == 1 || (self.num == 0 && gpu.capture_enable)
    }

    /// Brings the flat copies of the VRAM up to date; returns what changed in BG
    /// VRAM and in the extended palettes.
    fn update_flat_vram(&self) -> (BitField<16>, BitField<1>) {
        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let dirty = &mut gpu.vram_dirty;
        if self.num == 0 {
            let bg = gpu.vram_dirty_abg.derive_state(&gpu.vram_map_abg.map, dirty);
            gpu.make_vram_flat_abg_coherent(&bg);

            let dirty = &mut gpu.vram_dirty;
            let pal = gpu.vram_dirty_abg_ext_pal.derive_state(&gpu.vram_map_abg_ext_pal, dirty);
            gpu.make_vram_flat_abg_ext_pal_coherent(&pal);
            let dirty = &mut gpu.vram_dirty;
            let obj = gpu.vram_dirty_aobj_ext_pal.derive_state(&gpu.vram_map_aobj_ext_pal, dirty);
            gpu.make_vram_flat_aobj_ext_pal_coherent(&obj);
            (bg, pal)
        } else {
            let half: BitField<4> =
                gpu.vram_dirty_bbg.derive_state(&gpu.vram_map_bbg.map, dirty);
            gpu.make_vram_flat_bbg_coherent(&half);
            // engine B's 128K, repeated
            let bg = BitField { data: std::array::from_fn(|i| half.data[i & 0x3]) };

            let dirty = &mut gpu.vram_dirty;
            let pal = gpu.vram_dirty_bbg_ext_pal.derive_state(&gpu.vram_map_bbg_ext_pal, dirty);
            gpu.make_vram_flat_bbg_ext_pal_coherent(&pal);
            let dirty = &mut gpu.vram_dirty;
            let obj = gpu.vram_dirty_bobj_ext_pal.derive_state(&gpu.vram_map_bobj_ext_pal, dirty);
            gpu.make_vram_flat_bobj_ext_pal_coherent(&obj);
            (bg, pal)
        }
    }

    /// The layers affected by changed VRAM and palettes, a bit each.
    fn layers_with_dirty_vram(&self, bg: &BitField<16>, ext_pal: &BitField<1>, pal: bool) -> u32 {
        let mut layers = 0;
        // to consider: only check the tileset range that is actually used
        // (would require parsing the tilemap)
        for (layer, ranges) in self.bg_vram_ranges.iter().enumerate() {
            let cfg = &self.layer_config.bg[layer];
            let pal_dirty = if matches!(cfg.kind, 1 | 3) && cfg.pal_offset > 0 {
                ext_pal.check_range(cfg.pal_offset.wrapping_sub(1), 16)
            } else {
                cfg.kind <= 4 && pal
            };
            if pal_dirty || ranges.iter().flatten().any(|range| range.is_dirty(bg)) {
                layers |= 1_u32.wrapping_shl(layer as u32);
            }
        }
        layers
    }

    pub fn draw_scanline(&mut self, line: u32, shared: &Shared) {
        let mut nds = self.nds;
        let gl = Arc::clone(&self.objects.gl);
        let gpu2d = &nds.gpu.gpu2d[self.num];
        let pal_mask = 1_u32.wrapping_shl((self.num << 1) as u32);
        let line = line as i32;

        // check if any 'critical' registers were modified
        let registers = Registers {
            enabled: gpu2d.enabled,
            disp_cnt: gpu2d.disp_cnt,
            layer_enable: gpu2d.layer_enable,
            forced_blank: gpu2d.forced_blank,
            bg_cnt: gpu2d.bg_cnt,
            blend_cnt: gpu2d.blend_cnt,
            blend_coef: [gpu2d.eva, gpu2d.evb, gpu2d.evy],
        };
        let (mut layer_pre_dirty, mut comp_dirty) = self.registers.diff(&registers);

        // check if VRAM was modified, and flatten it as needed
        let (bg_dirty, ext_pal_dirty) =
            if self.is_screen_on() { self.update_flat_vram() } else { Default::default() };
        let pal_dirty = nds.gpu.palette_dirty & pal_mask != 0;

        // for each layer, check if the VRAM and palettes involved are dirty
        layer_pre_dirty |= self.layers_with_dirty_vram(&bg_dirty, &ext_pal_dirty, pal_dirty);

        comp_dirty |= layer_pre_dirty != 0 || shared.need_partial_render;

        // if needed, render sprites
        if (comp_dirty || self.sprite_dirty) && line > 0 {
            self.render_obj_layer(line, shared);
        }

        // if needed, composite the previous screen section
        if comp_dirty && line > 0 {
            self.render_screen(line, shared);
            self.last_line = line;
        }

        // update registers
        self.registers = registers;

        if layer_pre_dirty != 0 || self.layer_config_dirty {
            self.update_layer_config();
        }

        self.update_scanline(line);

        // update VRAM and palettes
        let gpu = &mut nds.gpu;
        let (vram, ext_pal, pal_offset) = if self.num == 0 {
            (&gpu.vram_flat_abg, &gpu.vram_flat_abg_ext_pal, 0)
        } else {
            (&gpu.vram_flat_bbg, &gpu.vram_flat_bbg_ext_pal, 0x400)
        };
        // TODO: only do it for active layers?
        // this would require keeping track of the dirty state for areas not included in any layer
        if self.num == 0 {
            upload_vram(&gl, self.bg_vram_texture, vram.bytes(), &bg_dirty);
        } else {
            let dirty = BitField::<4> { data: std::array::from_fn(|i| bg_dirty.data[i]) };
            upload_vram(&gl, self.bg_vram_texture, vram.bytes(), &dirty);
        }

        if pal_dirty || ext_pal_dirty.any() {
            let palettes =
                [&gpu.palette.bytes()[pal_offset..][..PALETTE_SIZE], ext_pal.bytes()].concat();
            upload_rows(&gl, self.bg_pal_texture, RGB5_A1, 256, 0..BG_PALETTES, &palettes);
        }
        gpu.palette_dirty &= !pal_mask;

        if layer_pre_dirty != 0 {
            self.prerender_layers(layer_pre_dirty, shared);
        }

        if self.sprite_dirty {
            // OAM and VRAM have already been updated prior
            // palette needs to be updated here though

            // TODO make this only do it over the required subsection?
            self.update_oam();

            let gpu = &nds.gpu;
            let (ext_pal, pal_offset) = if self.num == 0 {
                (&gpu.vram_flat_aobj_ext_pal, 0x200)
            } else {
                (&gpu.vram_flat_bobj_ext_pal, 0x600)
            };
            let palettes =
                [&gpu.palette.bytes()[pal_offset..][..PALETTE_SIZE], ext_pal.bytes()].concat();
            upload_rows(&gl, self.obj_pal_texture, RGB5_A1, 256, 0..OBJ_PALETTES, &palettes);

            self.prerender_sprites();

            self.last_sprite_line = line;
        }

        self.layer_config_dirty = false;
        self.sprite_dirty = false;
    }

    pub fn vblank(&mut self, shared: &Shared) {
        self.render_obj_layer(LINES, shared);
        self.render_screen(LINES, shared);

        self.last_sprite_line = 0;
        self.last_line = 0;
    }

    // ---- BG layers -----------------------------

    fn update_scanline(&mut self, line: i32) {
        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let render_x_pos = i32::from(gpu.gpu3d.render_x_pos & 0x1FF);
        let pal_offset = if self.num == 0 { 0 } else { 0x400 };
        let back_color = unsafe { gpu.palette.region().read::<u16>(pal_offset) };
        let gpu2d = &mut gpu.gpu2d[self.num];
        let disp_cnt = gpu2d.disp_cnt;
        let cfg = &mut self.scanlines[line as usize];

        // update BG layer coordinates
        // Y coordinates are adjusted to account for vertical mosaic
        // horizontal mosaic will be done during compositing
        let bg_mode = disp_cnt & 0x7;
        let rotscale = [false, false, matches!(bg_mode, 2 | 4..=6), matches!(bg_mode, 1..=5)];
        for (layer, rotscale) in rotscale.into_iter().enumerate() {
            let mosaic = gpu2d.bg_cnt[layer] & (1 << 6) != 0;
            cfg.bg_mosaic_enable[layer] = u32::from(mosaic && gpu2d.bg_mosaic_size[0] > 0);
            let offset = &mut cfg.bg_offset[layer];
            if layer == 0 && disp_cnt & (1 << 3) != 0 {
                // 3D layer
                offset[0] = render_x_pos.wrapping_sub((render_x_pos & 0x100) << 1);
                offset[1] = line;
                cfg.bg_mosaic_enable[0] = 0;
            } else if rotscale {
                let i = layer & 1;
                offset[0] = gpu2d.bg_x_ref_internal[i];
                offset[1] = gpu2d.bg_y_ref_internal[i];
                cfg.bg_rotscale[i] =
                    [gpu2d.bg_rot_a[i], gpu2d.bg_rot_b[i], gpu2d.bg_rot_c[i], gpu2d.bg_rot_d[i]]
                        .map(i32::from);
            } else {
                // text layer
                let y = if mosaic { gpu2d.bg_mosaic_line.cast_signed() } else { line };
                offset[0] = gpu2d.bg_x_pos[layer].into();
                offset[1] = i32::from(gpu2d.bg_y_pos[layer]).wrapping_add(y);
            }
        }

        cfg.back_color = back_color.into();

        // mosaic
        let ([bg_x, bg_y], [obj_x, obj_y]) = (gpu2d.bg_mosaic_size, gpu2d.obj_mosaic_size);
        cfg.mosaic_size = [bg_x, bg_y, obj_x, obj_y].map(i32::from);

        // windows
        let [win0, win1, outside, obj] = gpu2d.win_cnt;
        let reg = |enable, val| if disp_cnt & enable != 0 { val } else { 0xFF };
        cfg.win_regs = u32::from_le_bytes([
            reg(0xE000, outside),
            reg(1 << 15, obj),
            reg(1 << 14, win1),
            reg(1 << 13, win0),
        ]);

        cfg.win_mask = 0;
        cfg.win_pos = [256; 4];
        for (i, (active, coords)) in
            gpu2d.win_active.iter_mut().zip(gpu2d.win_coords).enumerate()
        {
            let enable = if i == 0 { 1 << 13 } else { 1 << 14 };
            if disp_cnt & enable == 0 || *active & 0x1 == 0 {
                continue;
            }
            let (x0, x1) = (coords[0], coords[1]);
            let mut mask = u32::from(*active == 0x3);
            if x0 <= x1 {
                mask |= 1 << 1;
                *active &= !0x2;
            } else {
                mask |= 1 << 2;
                *active |= 0x2;
            }
            let pos = &mut cfg.win_pos[i << 1..][..2];
            pos.copy_from_slice(&[x0.min(x1), x0.max(x1)].map(i32::from));
            cfg.win_mask |= if i == 0 { mask } else { mask << 3 };
        }
    }

    /// The last capture in a range of VRAM, as bank << 2 | first block.
    fn find_capture(captures: &[Option<u8>], start: u32, size: u32) -> Option<u32> {
        let mask = captures.len().wrapping_sub(1);
        let end = start.wrapping_add(size).wrapping_add(0x3FFF) >> 14;
        (start >> 14..end).filter_map(|page| captures[page as usize & mask]).next_back().map(u32::from)
    }

    fn update_layer_config(&mut self) {
        const BITMAP_SIZES: [[u32; 2]; 4] = [[128, 128], [256, 256], [512, 256], [512, 512]];

        let nds = self.nds;
        let gpu = &nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];
        let disp_cnt = gpu2d.disp_cnt;

        // determine which parts of VRAM were used for captures
        let captures = gpu.capture_info_bg(self.num as u32);

        let (tile_base, map_base) = if self.num == 0 {
            (((disp_cnt >> 24) & 0x7) << 16, ((disp_cnt >> 27) & 0x7) << 16)
        } else {
            (0, 0)
        };

        // 0: none, 1: text, 2: affine, 3: extended, 4: large
        let kinds = match disp_cnt & 0x7 {
            0 => [1, 1, 1, 1],
            1 => [1, 1, 1, 2],
            2 => [1, 1, 2, 2],
            3 => [1, 1, 1, 3],
            4 => [1, 1, 2, 3],
            5 => [1, 1, 3, 3],
            6 => [0, 0, 4, 0],
            _ => [1, 1, 0, 0],
        };

        for (layer, kind) in kinds.into_iter().enumerate().filter(|(_, kind)| *kind != 0) {
            let bg_cnt = u32::from(gpu2d.bg_cnt[layer]);
            let size = (bg_cnt >> 14) as usize;
            // of the BG layer textures
            let use_texture = |kind: usize, i: usize| {
                Some(self.all_bg_layers[BG_BASE_INDEX[kind][size].wrapping_add(i)])
            };
            let ext_palette = || {
                if disp_cnt & (1 << 30) == 0 {
                    return 0;
                }
                let slot = if layer < 2 && bg_cnt & (1 << 13) != 0 { layer | 2 } else { layer };
                ((slot << 4) | 1) as u32
            };
            let wraps = bg_cnt & (1 << 13) != 0;

            let cfg = &mut self.layer_config.bg[layer];
            cfg.tile_offset = tile_base.wrapping_add(((bg_cnt >> 2) & 0xF) << 14);
            cfg.map_offset = map_base.wrapping_add(((bg_cnt >> 8) & 0x1F) << 11);
            cfg.pal_offset = 0;
            cfg.clamp = u32::from(kind != 1 && !wraps);

            let tiles = |size| Some(Range { start: cfg.tile_offset, size });
            let map = |size| Some(Range { start: cfg.map_offset, size });

            let (ranges, texture) = if layer == 0 && disp_cnt & (1 << 3) != 0 {
                // 3D layer
                cfg.size = [256, 192];
                cfg.kind = 6;
                cfg.clamp = 1;
                ([None; 2], self.bg_layers[layer])
            } else if kind == 1 {
                // text layer
                let ranges = [
                    tiles(if bg_cnt & (1 << 7) != 0 { 0x10000 } else { 0x8000 }),
                    map([0x800, 0x1000, 0x1000, 0x2000][size]),
                ];
                cfg.size = [[256, 256], [512, 256], [256, 512], [512, 512]][size];
                cfg.kind = (bg_cnt >> 7) & 1; // 256-color
                if cfg.kind == 1 {
                    cfg.pal_offset = ext_palette();
                }
                (ranges, use_texture(0, layer))
            } else if kind == 2 || (kind == 3 && bg_cnt & (1 << 7) == 0) {
                // affine layer, with 1 or 2 bytes per map entry
                let map_size = [0x100, 0x400, 0x1000, 0x4000][size];
                let ranges = if kind == 2 {
                    [tiles(0x4000), map(map_size)]
                } else {
                    [tiles(0x10000), map(map_size << 1)]
                };
                cfg.size = [128_u32.wrapping_shl(size as u32); 2];
                cfg.kind = kind;
                if kind == 3 {
                    // this layer type is always 256-color
                    cfg.pal_offset = ext_palette();
                }
                (ranges, use_texture(1, layer & 1))
            } else if kind == 3 {
                // bitmap modes
                let map_offset = ((bg_cnt >> 8) & 0x1F) << 14;
                let map_size = [0x4000, 0x10000, 0x20000, 0x40000][size];
                cfg.size = BITMAP_SIZES[size];
                cfg.tile_offset = 0;
                cfg.map_offset = map_offset;
                cfg.kind = 4;
                if bg_cnt & (1 << 2) != 0 {
                    // if this is a direct color bitmap, and the width is 128 or 256
                    // then it might be a display capture
                    let capture = (size < 2)
                        .then(|| Self::find_capture(&captures, map_offset, map_size << 1))
                        .flatten();
                    (cfg.kind, cfg.tile_offset, cfg.map_offset) = match capture {
                        None => (5, 0, map_offset),
                        Some(block) if size == 0 => (7, block, (map_offset >> 8) & 0x7F),
                        Some(block) => (8, block >> 2, (map_offset >> 9) & 0xFF),
                    };
                }
                let range = Range { start: map_offset, size: map_size };
                ([None, Some(range)], use_texture(2, layer & 1))
            } else {
                // large layer
                cfg.size = [[512, 1024], [1024, 512], [512, 256], [512, 512]][size];
                cfg.kind = 4;
                cfg.tile_offset = 0;
                cfg.map_offset = 0;
                let size = [0x80000, 0x80000, 0x20000, 0x40000][size];
                ([None, Some(Range { start: 0, size })], use_texture(3, 0))
            };
            self.bg_vram_ranges[layer] = ranges;
            self.bg_layers[layer] = texture;
        }

        let config = [self.layer_config];
        update_uniforms(&self.objects.gl, self.layer_config_buffer, 0, &config);
    }

    /// Draws BG layers with the new settings to their textures.
    fn prerender_layers(&self, layers: u32, shared: &Shared) {
        let gl = &self.objects.gl;
        disable_tests_and_blending(gl);
        color_mask(gl, 0, 0xF);
        unsafe {
            gl.use_program(Some(self.shaders.layer_pre));
            gl.depth_mask(false);
            let buffer = Some(self.layer_config_buffer);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, LAYER_CONFIG, buffer);
            bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.bg_vram_texture));
            bind_texture(gl, 1, glow::TEXTURE_2D, Some(self.bg_pal_texture));
        }

        for (layer, cfg) in (0_u32..).zip(&self.layer_config.bg) {
            if !bit(layers, layer) || cfg.kind >= 6 {
                continue;
            }
            if let Some((framebuffer, _)) = self.bg_layers[layer as usize] {
                draw_to(gl, framebuffer, cfg.size.map(u32::cast_signed));
                let location = self.shaders.cur_bg.as_ref();
                unsafe { gl.uniform_1_i32(location, layer.cast_signed()) };
                shared.draw_rect(gl);
            }
        }
    }

    // ---- Sprites -------------------------------

    fn update_oam(&mut self) {
        const SIZES: [[i32; 2]; 12] = [
            [8, 8],
            [16, 16],
            [32, 32],
            [64, 64],
            [16, 8],
            [32, 8],
            [32, 16],
            [64, 32],
            [8, 16],
            [8, 32],
            [16, 32],
            [32, 64],
        ];

        let gpu = &self.nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];
        let disp_cnt = gpu2d.disp_cnt;
        let cfg = &mut *self.sprite_config;
        let lines = 0..LINES;

        // determine which parts of VRAM were used for captures
        let captures = gpu.capture_info_obj(self.num as u32);

        for (rotscale, entries) in cfg.rotscale.iter_mut().zip(self.oam.as_chunks::<16>().0) {
            *rotscale = [3, 7, 11, 15].map(|i: usize| entries[i].cast_signed().into());
        }

        self.num_sprites = 0;
        self.sprite_use_mosaic = false;
        for attrib in self.oam.as_chunks::<4>().0 {
            let [attr0, attr1, attr2, _] = attrib.map(u32::from);
            let rotscale = attr0 & (1 << 8) != 0;
            let double_size = attr0 & (1 << 9) != 0;
            if double_size && !rotscale {
                continue; // sprite disabled
            }

            // note on sprite position:
            // X > 255 is interpreted as negative (-256..-1)
            // Y > 127 is interpreted as both positive (128..255) and negative (-128..-1)
            let x = (attr1 << 23).cast_signed() >> 23;
            let y = (attr0 << 24).cast_signed() >> 24;

            let shape = attr0 >> 14;
            let size = match shape {
                3 => [8, 8],
                _ => SIZES[((shape << 2) | (attr1 >> 14)) as usize],
            };
            // double-size rotscale sprite
            let bound_size = if double_size { size.map(|size| size << 1) } else { size };

            if x <= bound_size[0].wrapping_neg()
                || sprite_visible(y, bound_size[1], &lines) == [false; 2]
            {
                continue;
            }

            let mode = (attr0 >> 10) & 0x3;
            if mode == 3 && (disp_cnt & 0x60 == 0x60 || attr2 >> 12 == 0) {
                continue;
            }

            let Some(sprite) = cfg.oam.get_mut(self.num_sprites) else {
                error!("GPU2D_OpenGL: SPRITE BUFFER IS FULL!!!!!");
                break;
            };
            self.num_sprites = self.num_sprites.wrapping_add(1);

            // add this sprite to the OAM array
            *sprite = Sprite {
                position: [x, y],
                flip: if rotscale { [0; 2] } else { [(attr1 >> 12) & 1, (attr1 >> 13) & 1] },
                size,
                bound_size,
                obj_mode: mode,
                rotscale: if rotscale { (attr1 >> 9) & 0x1F } else { u32::MAX },
                bg_prio: (attr2 >> 10) & 0x3,
                mosaic: u32::from(attr0 & (1 << 12) != 0 && mode != 2),
                ..Sprite::default()
            };

            let tile = attr2 & 0x3FF;
            let width = size[0].cast_unsigned();
            if mode == 3 {
                // bitmap sprite
                sprite.kind = 2;
                sprite.pal_offset = (attr2 >> 12).wrapping_add(1); // alpha
                if disp_cnt & (1 << 6) != 0 {
                    // 1D mapping
                    sprite.tile_offset = (tile << 7).wrapping_shl((disp_cnt >> 22) & 0x1);
                    sprite.tile_stride = width << 1;
                } else {
                    // 2D mapping, 256 or 128 pixels
                    let is_256 = disp_cnt & (1 << 5) != 0;
                    let (x_mask, stride) = if is_256 { (0x1F, 512) } else { (0x0F, 256) };
                    let offset = ((tile & x_mask) << 4).wrapping_add((tile & !x_mask) << 7);
                    let bytes = size[1].cast_unsigned().wrapping_mul(stride);

                    // if this is a direct color bitmap, and the width is 128 or 256
                    // then it might be a display capture
                    (sprite.kind, sprite.tile_offset, sprite.tile_stride) =
                        match Self::find_capture(&captures, offset, bytes) {
                            None => (2, offset, stride),
                            Some(block) if is_256 => (4, offset & 0x1_FFFF, block >> 2),
                            Some(block) => (3, offset & 0x7FFF, block),
                        };
                }
            } else {
                let is_256_color = attr0 & (1 << 13) != 0;
                if disp_cnt & (1 << 4) != 0 {
                    // 1D mapping
                    sprite.tile_offset = (tile << 5).wrapping_shl((disp_cnt >> 20) & 0x3);
                    sprite.tile_stride = (width << 2).wrapping_shl(is_256_color.into());
                } else {
                    // 2D mapping
                    sprite.tile_offset = tile << 5;
                    sprite.tile_stride = 32 * 32;
                }
                sprite.kind = is_256_color.into();
                sprite.pal_offset = match (is_256_color, disp_cnt & (1 << 31) != 0) {
                    (true, true) => (attr2 >> 12).wrapping_add(1),
                    (true, false) => 0,
                    (false, _) => (attr2 >> 12) << 4,
                };
            }

            self.sprite_use_mosaic |= sprite.mosaic != 0 && gpu2d.obj_mosaic_size[0] > 0;
        }

        update_uniforms(
            &self.objects.gl,
            self.sprite_config_buffer,
            0,
            std::slice::from_ref(&*self.sprite_config),
        );
    }

    fn draw_vertices(&self, (buffer, array): (glow::Buffer, glow::VertexArray), vertices: &[u16], size: i32) {
        let gl = &self.objects.gl;
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes_of(vertices));
            gl.bind_vertex_array(Some(array));
            let count = (vertices.len() as i32).checked_div(size).unwrap_or(0);
            gl.draw_arrays(glow::TRIANGLES, 0, count);
        }
    }

    /// Draws the sprites at their own size to the sprite texture.
    fn prerender_sprites(&self) {
        let sprites = &self.sprite_config.oam[..self.num_sprites];
        let mut vertices: Vec<u16> = Vec::new();
        for (i, _) in (0_u16..).zip(sprites).filter(|(_, sprite)| sprite.kind < 3) {
            for (right, bottom) in CORNERS {
                vertices.extend([right.into(), bottom.into(), i]);
            }
        }
        if vertices.is_empty() {
            return;
        }

        let gl = &self.objects.gl;
        disable_tests_and_blending(gl);
        color_mask(gl, 0, 0xF);
        draw_to(gl, self.sprite_framebuffer, [1024, 512]);
        unsafe {
            gl.use_program(Some(self.shaders.sprite_pre));
            gl.depth_mask(false);
            let buffer = Some(self.sprite_config_buffer);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, SPRITE_CONFIG, buffer);
        }
        bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.obj_vram_texture));
        bind_texture(gl, 1, glow::TEXTURE_2D, Some(self.obj_pal_texture));
        self.draw_vertices(self.sprite_pre_vertices, &vertices, 3);
    }

    /// Restricts drawing to lines `first..end`.
    fn set_lines(&self, first: i32, end: i32) {
        let gl = &self.objects.gl;
        let [first, end] = [first, end].map(|line| line.wrapping_mul(self.scale));
        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, first, self.screen_size()[0], end.wrapping_sub(first));
        }
    }

    /// Draws the upscaled OBJ layer up to line `end`.
    fn render_obj_layer(&self, end: i32, shared: &Shared) {
        let first = self.last_sprite_line;
        if first >= end {
            return;
        }
        let gl = &self.objects.gl;

        let mosaic_lines = &self.sprite_mosaic_lines[first as usize..end as usize];
        update_uniforms(gl, self.sprite_scanline_buffer, first as usize, mosaic_lines);

        disable_tests_and_blending(gl);
        draw_to(gl, self.obj_layer_framebuffer, self.screen_size());
        bind_texture(gl, 0, glow::TEXTURE_2D, Some(self.sprite_texture));
        bind_texture(gl, 1, glow::TEXTURE_2D_ARRAY, Some(shared.capture_128));
        bind_texture(gl, 2, glow::TEXTURE_2D_ARRAY, Some(shared.capture_256));
        self.set_lines(first, end);

        // NOTE
        // this requires two passes for mosaic emulation, because mosaic flags get set for
        // transparent pixels too, and priority is only checked against opaque pixels
        unsafe {
            gl.use_program(Some(self.shaders.sprite));
            let buffer = Some(self.sprite_config_buffer);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, SPRITE_CONFIG, buffer);
            let buffer = Some(self.sprite_scanline_buffer);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, SPRITE_SCANLINE_CONFIG, buffer);

            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth_f64(1.0);
            color_mask(gl, 0, 0xF);
            color_mask(gl, 1, 0xF);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

            color_mask(gl, 0, 0);
            gl.depth_mask(false);

            let render_transparent = self.shaders.render_transparent.as_ref();
            if self.sprite_use_mosaic {
                gl.uniform_1_i32(render_transparent, 1);
                color_mask(gl, 1, 0xA);
                self.render_sprites(false, &(first..end));
            }

            gl.uniform_1_i32(render_transparent, 0);
            color_mask(gl, 1, 0x4);
            self.render_sprites(true, &(first..end));

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            color_mask(gl, 0, 0xF);
            color_mask(gl, 1, 0xB);
            self.render_sprites(false, &(first..end));

            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// Draws either the sprites that make up the OBJ window or the others.
    fn render_sprites(&self, window: bool, lines: &std::ops::Range<i32>) {
        if window && self.nds.gpu.gpu2d[self.num].disp_cnt & (1 << 15) == 0 {
            return;
        }

        let mut vertices: Vec<u16> = Vec::new();
        for (i, sprite) in (0_u16..).zip(&self.sprite_config.oam[..self.num_sprites]) {
            if (sprite.obj_mode == 2) != window {
                continue;
            }
            let ([x, y], [width, height]) = (sprite.position, sprite.bound_size);
            for (y, visible) in [y, y & 0xFF].into_iter().zip(sprite_visible(y, height, lines)) {
                if !visible {
                    continue;
                }
                for (right, bottom) in CORNERS {
                    let x = if right { x.wrapping_add(width) } else { x };
                    let y = if bottom { y.wrapping_add(height) } else { y };
                    vertices.extend([x as u16, y as u16, right.into(), bottom.into(), i]);
                }
            }
        }
        if !vertices.is_empty() {
            self.draw_vertices(self.sprite_vertices, &vertices, 5);
        }
    }

    // ---- Composition ---------------------------

    fn update_compositor_config(&self) {
        let Registers { disp_cnt, layer_enable, bg_cnt, blend_cnt, blend_coef, .. } =
            self.registers;
        let [eva, evb, evy] = blend_coef.map(u32::from);
        let config = CompositorConfig {
            bg_prio: std::array::from_fn(|layer| {
                if bit(layer_enable, layer as u32) { i32::from(bg_cnt[layer] & 0x3) } else { -1 }
            }),
            enable_obj: bit(layer_enable, 4).into(),
            enable_3d: bit(disp_cnt, 3).into(),
            blend_cnt: blend_cnt.into(),
            blend_effect: u32::from(blend_cnt >> 6) & 0x3,
            blend_coef: [eva, evb, evy, 0],
        };
        update_uniforms(&self.objects.gl, self.compositor_buffer, 0, &[config]);
    }

    /// Composites the lines up to `end`.
    fn render_screen(&self, end: i32, shared: &Shared) {
        let first = self.last_line;
        if first >= end {
            return;
        }
        let gl = &self.objects.gl;
        disable_tests_and_blending(gl);
        color_mask(gl, 0, 0xF);
        draw_to(gl, self.output_framebuffer, self.screen_size());
        self.set_lines(first, end);

        let Registers { enabled, forced_blank, disp_cnt, .. } = self.registers;
        unsafe {
            gl.depth_mask(false);
            if forced_blank != 0 || !enabled {
                // engine A is black when off
                let level = if !enabled && self.num == 0 { 0.0 } else { 1.0 };
                gl.clear_color(level, level, level, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.disable(glow::SCISSOR_TEST);
                return;
            }

            let scanlines = &self.scanlines[first as usize..end as usize];
            update_uniforms(gl, self.scanline_buffer, first as usize, scanlines);
            self.update_compositor_config();

            gl.use_program(Some(self.shaders.compositor));
            for (binding, buffer) in [
                (LAYER_CONFIG, self.layer_config_buffer),
                (SCANLINE_CONFIG, self.scanline_buffer),
                (COMPOSITOR_CONFIG, self.compositor_buffer),
            ] {
                gl.bind_buffer_base(glow::UNIFORM_BUFFER, binding, Some(buffer));
            }

            for (layer, unit) in (0_usize..4).zip(0_u32..) {
                let texture = if layer == 0 && disp_cnt & (1 << 3) != 0 {
                    Some(shared.output_3d)
                } else {
                    self.bg_layers[layer].map(|(_, texture)| texture)
                };
                bind_texture(gl, unit, glow::TEXTURE_2D, texture);

                let clamp = self.layer_config.bg[layer].clamp != 0;
                let wrap = if clamp { glow::CLAMP_TO_BORDER } else { glow::REPEAT } as i32;
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap);
            }
            bind_texture(gl, 4, glow::TEXTURE_2D_ARRAY, Some(self.obj_layer_texture));
            bind_texture(gl, 5, glow::TEXTURE_2D_ARRAY, Some(shared.capture_128));
            bind_texture(gl, 6, glow::TEXTURE_2D_ARRAY, Some(shared.capture_256));
            bind_texture(gl, 7, glow::TEXTURE_2D, Some(self.shaders.mosaic_texture));

            shared.draw_rect(gl);
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// Takes over what the sprites of `line` need; they are drawn with that line.
    pub fn draw_sprites(&mut self, line: u32) {
        let mut nds = self.nds;
        let oam_mask = 1_u32.wrapping_shl(self.num as u32);
        let screen_on = self.is_screen_on();
        let gpu = &mut nds.gpu;
        let gpu2d = &gpu.gpu2d[self.num];

        self.sprite_mosaic_lines[line as usize] = gpu2d.obj_mosaic_line.cast_signed();

        // TODO CHECKME might not be right to do it here
        let mut dirty = (gpu2d.disp_cnt ^ self.sprite_disp_cnt) & 0x80F0_00F0 != 0;
        self.sprite_disp_cnt = gpu2d.disp_cnt;

        if screen_on {
            let gl = &self.objects.gl;
            let texture = self.obj_vram_texture;
            let vram_dirty = &mut gpu.vram_dirty;
            dirty |= if self.num == 0 {
                let map = &gpu.vram_map_aobj.map;
                let changed: BitField<8> = gpu.vram_dirty_aobj.derive_state(map, vram_dirty);
                gpu.make_vram_flat_aobj_coherent(&changed);
                upload_vram(gl, texture, gpu.vram_flat_aobj.bytes(), &changed)
            } else {
                let map = &gpu.vram_map_bobj.map;
                let changed: BitField<4> = gpu.vram_dirty_bobj.derive_state(map, vram_dirty);
                gpu.make_vram_flat_bobj_coherent(&changed);
                upload_vram(gl, texture, gpu.vram_flat_bobj.bytes(), &changed)
            };
        }

        if gpu.oam_dirty & oam_mask != 0 || self.sprite_config_dirty {
            let bytes = &gpu.oam.bytes()[self.num << 10..][..0x400];
            for (entry, bytes) in self.oam.iter_mut().zip(bytes.as_chunks().0) {
                *entry = u16::from_le_bytes(*bytes);
            }
            gpu.oam_dirty &= !oam_mask;
            self.sprite_config_dirty = false;
            dirty = true;
        }

        // `draw_scanline` for the next scanline will be called after this
        // so it will be able to do the actual sprite rendering
        self.sprite_dirty |= dirty;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_tell_what_to_draw_again() {
        let old = Registers::default();
        let disp_cnt = |disp_cnt| Registers { disp_cnt, ..old };
        assert_eq!(old.diff(&old), (0, false));
        assert_eq!(old.diff(&disp_cnt(0x8)), (0x1, true), "3D on BG0");
        assert_eq!(old.diff(&disp_cnt(0x1)), (0xC, false));
        assert_eq!(old.diff(&disp_cnt(0x2000)), (0, true), "window 0");
        assert_eq!(old.diff(&Registers { bg_cnt: [0, 0, 0x3, 0x4], ..old }), (0x8, true));
        assert_eq!(old.diff(&Registers { bg_cnt: [0, 0x2000, 0x2000, 0], ..old }), (0x2, true));
        assert_eq!(old.diff(&Registers { blend_coef: [0, 0, 1], ..old }), (0, true));
    }

    #[test]
    fn dirty_ranges_wrap_around() {
        let mut dirty = BitField::<16>::default();
        dirty.set(0);
        assert!(Range { start: 0x78000, size: 0x10000 }.is_dirty(&dirty));
        assert!(!Range { start: 0x78000, size: 0x8000 }.is_dirty(&dirty));
        assert!(Range { start: 0, size: 0x200 }.is_dirty(&dirty));
    }

    #[test]
    fn sprites_below_127_also_come_in_from_the_top() {
        assert_eq!(sprite_visible(-16, 32, &(0..192)), [true, false]);
        assert_eq!(sprite_visible(-128, 64, &(0..192)), [false, true]);
        assert_eq!(sprite_visible(10, 8, &(0..10)), [false, false]);
    }
}
