//! `GPU.cpp`: the LCD's timing, VRAM and its mapping, and what the 2D and 3D
//! engines share.
//!
//! VRAM invalidation tracking
//!
//! - we want to know when a VRAM region used for graphics changed
//! - for some regions unmapping is mandatory to modify them (Texture, TexPal and ExtPal) and
//!   we don't want to completely invalidate them every time they're unmapped and remapped
//!
//! For this reason we don't track the dirtyness per mapping region, but instead per VRAM bank
//! with `vram_dirty`.
//!
//! This is more or less a description of [`VramTrackingSet::derive_state`]
//! Each time before the memory is read two things could have happened
//! to each 16kb piece (16kb is the smallest unit in which mappings can
//! be made thus also the size `vram_map_*` use):
//! - this piece was remapped compared to last time we checked,
//!   which means this location in memory is invalid.
//! - this piece wasn't remapped, which means we need to check whether
//!   it was changed. This can be archived by checking `vram_dirty`.
//!   `vram_dirty` need to be reset for the respective VRAM bank.

use std::{marker::PhantomPinned, num::NonZeroU32, ops::BitOrAssign, ptr};

use crate::{
    bitfield::BitField,
    gpu_soft::SoftRenderer,
    gpu2d::Gpu2d,
    gpu3d::Gpu3d,
    logging::debug,
    mem::HeapMem,
    nds::{EVENT_DISPLAY_FIFO, EVENT_LCD, IRQ_HBLANK, IRQ_VBLANK, IRQ_VCOUNT, Nds, NdsPtr},
    savestate::Savestate,
};

const LINE_CYCLES: i32 = 355 * 6;
const HBLANK_CYCLES: i32 = 48 + 256 * 6;

// functions of `EVENT_LCD`
const LCD_START_HBLANK: u32 = 0;
const LCD_START_SCANLINE: u32 = 1;
const LCD_FINISH_FRAME: u32 = 2;

// flags for VRAM blocks that can serve for display captures
// each block is 32K, thus each of banks A/B/C/D contains 4 blocks
/// the contents of this block are a display capture
const CB_IS_CAPTURE: u16 = 1 << 15;
/// this block contains a complete capture (not in progress)
const CB_COMPLETE: u16 = 1 << 14;
/// this block has been synced back to emulated VRAM
const CB_SYNCED: u16 = 1 << 13;

/// Bytes a bit of `vram_dirty` stands for, as a shift.
pub const DIRTY_SHIFT: u32 = 9;

const VRAM_BANK_SIZES: [usize; 9] = [
    128 << 10, // A
    128 << 10,
    128 << 10,
    128 << 10,
    64 << 10, // E
    16 << 10,
    16 << 10,
    32 << 10, // H
    16 << 10,
];

/// Banks of the LCDC region in units of 16 KiB; 9 = none.
const LCDC_BANKS: [u8; 64] = {
    let mut banks = [9; 64];
    let starts = [0, 8, 16, 24, 32, 36, 37, 38, 40, 41];
    let mut bank = 0_usize;
    while bank < 9 {
        let mut page = starts[bank];
        while page < starts[bank.wrapping_add(1)] {
            banks[page] = bank as u8;
            page = page.wrapping_add(1);
        }
        bank = bank.wrapping_add(1);
    }
    banks
};

/// What VRAM can be read as. Overlapping banks are ORed.
pub trait VramWord: Copy + Default + BitOrAssign {}
impl VramWord for u8 {}
impl VramWord for u16 {}
impl VramWord for u32 {}
impl VramWord for u64 {}

/// Which banks each 16 KiB page of a region has.
pub struct VramMap<const PAGES: usize> {
    pub map: [u32; PAGES],
    /// The memory behind a page with just one bank.
    ptr: [*mut u8; PAGES],
    /// The index of such a page's capture block.
    cbf: [Option<u8>; PAGES],
}

impl<const PAGES: usize> VramMap<PAGES> {
    const fn new() -> Self {
        Self { map: [0; PAGES], ptr: [ptr::null_mut(); PAGES], cbf: [None; PAGES] }
    }

    const fn update(&mut self, vram: &[HeapMem; 9], page: usize) {
        self.ptr[page] = unique_bank_ptr(vram, self.map[page], (page as u32) << 14);
        self.cbf[page] = unique_bank_cbf(self.map[page], page);
    }

    fn remap(
        &mut self,
        vram: &[HeapMem; 9],
        pages: impl IntoIterator<Item = usize>,
        bank_mask: u32,
        mapped: bool,
    ) {
        for page in pages {
            set_mask(&mut self.map[page], bank_mask, mapped);
            self.update(vram, page);
        }
    }
}

const fn set_mask(map: &mut u32, mask: u32, set: bool) {
    if set {
        *map |= mask;
    } else {
        *map &= !mask;
    }
}

/// The set bits of `mask`.
#[inline(always)]
fn banks(mut mask: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let bank = mask.trailing_zeros();
            mask &= mask.wrapping_sub(1);
            bank as usize
        })
    })
}

const fn unique_bank_ptr(vram: &[HeapMem; 9], mask: u32, offset: u32) -> *mut u8 {
    if mask.count_ones() != 1 {
        return ptr::null_mut();
    }
    let region = vram[mask.trailing_zeros() as usize].region();
    unsafe { region.mem.add((offset & region.mask) as usize) }
}

const fn unique_bank_cbf(mask: u32, page: usize) -> Option<u8> {
    if mask.count_ones() != 1 || mask & 0x1F0 != 0 {
        return None;
    }
    Some(((mask.trailing_zeros() << 2) | ((page >> 1) & 0x3) as u32) as u8)
}

/// Which parts of a region the renderer last saw. A mapping, of which there
/// are `N`, spans `BITS` of `vram_dirty`.
pub struct VramTrackingSet<const N: usize, const BITS: usize> {
    mapping: [u32; N],
}

impl<const N: usize, const BITS: usize> VramTrackingSet<N, BITS> {
    const fn new() -> Self {
        // this is not a real VRAM bank
        // so it will always be a mismatch => the bank will be completely invalidated
        Self { mapping: [0x8000; N] }
    }

    /// What changed since the last call; resets `vram_dirty` of these banks.
    /// `WORDS` is the region's size in bits / 64, rounded up.
    pub fn derive_state<const WORDS: usize>(
        &mut self,
        current: &[u32; N],
        dirty: &mut [BitField<4>; 9],
    ) -> BitField<WORDS> {
        let mut result = BitField::default();
        let mut to_be_zeroed = 0;
        for (i, (mapping, current)) in self.mapping.iter_mut().zip(current).enumerate() {
            to_be_zeroed |= current;
            if mapping != current {
                result.set_range(i.wrapping_mul(BITS) as u32, BITS as u32);
                *mapping = *current;
                continue;
            }
            for bank in banks(*current) {
                let data = &dirty[bank].data;
                let to = i.wrapping_mul(BITS);
                if BITS >= 64 {
                    for (result, data) in result.data[to >> 6..].iter_mut().zip(data) {
                        *result |= data;
                    }
                } else {
                    let bank_bits = VRAM_BANK_SIZES[bank] >> DIRTY_SHIFT;
                    let from = to & bank_bits.wrapping_sub(1);
                    let bits = data[from >> 6].wrapping_shr(from as u32)
                        & 1_u64.wrapping_shl(BITS as u32).wrapping_sub(1);
                    result.data[to >> 6] |= bits.wrapping_shl(to as u32);
                }
            }
        }
        for bank in banks(to_be_zeroed) {
            dirty[bank].clear();
        }
        result
    }
}

/// Copies the dirty parts of a region with its banks resolved to `flat`;
/// returns whether there were any.
fn copy_linear_vram<const WORDS: usize>(
    vram: &[HeapMem; 9],
    flat: &HeapMem,
    mappings: &[u32],
    mapping_shift: u32,
    dirty: &BitField<WORDS>,
    slow_mask: fn(u32) -> u32,
) -> bool {
    const GRANULARITY: usize = 1 << DIRTY_SHIFT;

    let flat = flat.region();
    let mut change = false;
    for bit in dirty.iter() {
        let offset = bit << DIRTY_SHIFT;
        let mapping = mappings[offset.wrapping_shr(mapping_shift) as usize];
        let src = unique_bank_ptr(vram, mapping, offset);
        unsafe {
            let dst = flat.mem.add((offset & flat.mask) as usize);
            if src.is_null() {
                let mask = slow_mask(mapping);
                for i in (0..GRANULARITY as u32).step_by(8) {
                    let val: u64 = read_banks(vram, mask, offset | i);
                    dst.add(i as usize).cast::<u64>().write_unaligned(val);
                }
            } else {
                ptr::copy_nonoverlapping(src, dst, GRANULARITY);
            }
        }
        change = true;
    }
    change
}

#[inline(always)]
fn read_banks<T: VramWord>(vram: &[HeapMem; 9], mask: u32, addr: u32) -> T {
    let mut ret = T::default();
    for bank in banks(mask) {
        ret |= unsafe { vram[bank].region().read(addr) };
    }
    ret
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RendererSettings {
    /// scale factor, for renderers that support upscaling
    pub scale_factor: i32,
    /// whether to use separate threads for rendering
    pub threaded: bool,
    /// whether to use hi-res vertex coordinates when applying upscaling
    pub hires_coordinates: bool,
    /// "improved polygon splitting" (regular OpenGL renderer)
    pub better_polygons: bool,
}

pub trait Renderer {
    fn init(&mut self) -> bool;
    fn reset(&mut self);
    fn stop(&mut self);

    fn pre_savestate(&mut self) {}
    fn post_savestate(&mut self) {}

    fn set_render_settings(&mut self, settings: &RendererSettings);

    fn draw_scanline(&mut self, line: u32);
    fn draw_sprites(&mut self, line: u32);

    fn start_3d_rendering(&mut self);
    fn finish_3d_rendering(&mut self);
    fn restart_3d_rendering(&mut self);

    fn vblank(&mut self) {}
    fn vblank_end(&mut self) {}

    /// A display capture to `len` blocks of a bank begins.
    fn alloc_capture(&mut self, bank: u32, start: u32, len: u32);
    /// The emulated VRAM needs the contents of a capture.
    fn sync_vram_capture(&mut self, bank: u32, start: u32, len: u32, complete: bool);

    /// The finished top and bottom screens, 256x192 32-bit BGRA, if this
    /// renderer keeps them in RAM.
    fn framebuffers(&self) -> Option<[&[u32]; 2]>;
    /// The same for a renderer that draws with OpenGL: an array texture with top
    /// and bottom as layers, and its scale.
    fn gl_framebuffer(&self) -> Option<(NonZeroU32, i32)> {
        None
    }
    /// Reads one of those layers at that scale, 32-bit BGRA.
    fn read_gl_framebuffer(&self, _screen: u32) -> Vec<u32> {
        Vec::new()
    }
    fn swap_buffers(&mut self);

    fn needs_shader_compile(&self) -> bool {
        false
    }

    /// Compiles one of the shaders; returns the current step and their count.
    fn shader_compile_step(&mut self) -> (u32, u32) {
        (0, 0)
    }
}

pub struct Gpu {
    nds: NdsPtr,

    /// First, so that its thread ends before what it draws from is dropped.
    rend: Box<dyn Renderer>,

    pub screens_enabled: bool,
    pub screen_swap: bool,

    pub vcount: u16,
    pub total_scanlines: u16,
    pub disp_stat: [u16; 2],
    pub vram_cnt: [u8; 9],
    pub vram_stat: u8,

    /// Of engines A and B.
    pub master_brightness: [u16; 2],

    disp_fifo: [u16; 16],
    disp_fifo_read_ptr: u8,
    disp_fifo_write_ptr: u8,
    pub disp_fifo_buffer: [u16; 256],

    pub capture_cnt: u32,
    pub capture_enable: bool,

    pub palette: HeapMem,
    pub oam: HeapMem,
    /// Banks A-I
    pub vram: [HeapMem; 9],

    pub vram_map_lcdc: u32,
    pub vram_map_abg: VramMap<0x20>,
    pub vram_map_aobj: VramMap<0x10>,
    pub vram_map_bbg: VramMap<0x8>,
    pub vram_map_bobj: VramMap<0x8>,
    pub vram_map_abg_ext_pal: [u32; 4],
    pub vram_map_aobj_ext_pal: [u32; 1],
    pub vram_map_bbg_ext_pal: [u32; 4],
    pub vram_map_bobj_ext_pal: [u32; 1],
    pub vram_map_texture: [u32; 4],
    pub vram_map_tex_pal: [u32; 8],
    pub vram_map_arm7: [u32; 2],

    /// Engines A and B.
    pub gpu2d: [Gpu2d; 2],
    pub gpu3d: Gpu3d,

    pub vram_dirty: [BitField<4>; 9],
    pub vram_dirty_abg: VramTrackingSet<32, 32>,
    pub vram_dirty_aobj: VramTrackingSet<16, 32>,
    pub vram_dirty_bbg: VramTrackingSet<8, 32>,
    pub vram_dirty_bobj: VramTrackingSet<8, 32>,
    pub vram_dirty_abg_ext_pal: VramTrackingSet<4, 16>,
    pub vram_dirty_bbg_ext_pal: VramTrackingSet<4, 16>,
    pub vram_dirty_aobj_ext_pal: VramTrackingSet<1, 16>,
    pub vram_dirty_bobj_ext_pal: VramTrackingSet<1, 16>,
    pub vram_dirty_texture: VramTrackingSet<4, 256>,
    pub vram_dirty_tex_pal: VramTrackingSet<8, 32>,

    pub vram_flat_abg: HeapMem,
    pub vram_flat_bbg: HeapMem,
    pub vram_flat_aobj: HeapMem,
    pub vram_flat_bobj: HeapMem,
    pub vram_flat_abg_ext_pal: HeapMem,
    pub vram_flat_bbg_ext_pal: HeapMem,
    pub vram_flat_aobj_ext_pal: HeapMem,
    pub vram_flat_bobj_ext_pal: HeapMem,
    pub vram_flat_texture: HeapMem,
    pub vram_flat_tex_pal: HeapMem,

    /// A bit per engine.
    pub oam_dirty: u32,
    /// A bit per 512 bytes; 4 bits further the first color of each.
    pub palette_dirty: u32,

    vcount_override: bool,
    next_vcount: u16,
    run_fifo: bool,
    vmatch: [u16; 2],

    vram_capture_block_flags: [u16; 16],

    /// The renderer works on this while being called from it.
    _pin: PhantomPinned,
}

impl Gpu {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            rend: Box::new(SoftRenderer::new(nds)),
            screens_enabled: false,
            screen_swap: false,
            vcount: 0,
            total_scanlines: 0,
            disp_stat: [0; 2],
            vram_cnt: [0; 9],
            vram_stat: 0,
            master_brightness: [0; 2],
            disp_fifo: [0; 16],
            disp_fifo_read_ptr: 0,
            disp_fifo_write_ptr: 0,
            disp_fifo_buffer: [0; 256],
            capture_cnt: 0,
            capture_enable: false,
            palette: HeapMem::new(2 << 10),
            oam: HeapMem::new(2 << 10),
            vram: VRAM_BANK_SIZES.map(HeapMem::new),
            vram_map_lcdc: 0,
            vram_map_abg: VramMap::new(),
            vram_map_aobj: VramMap::new(),
            vram_map_bbg: VramMap::new(),
            vram_map_bobj: VramMap::new(),
            vram_map_abg_ext_pal: [0; 4],
            vram_map_aobj_ext_pal: [0],
            vram_map_bbg_ext_pal: [0; 4],
            vram_map_bobj_ext_pal: [0],
            vram_map_texture: [0; 4],
            vram_map_tex_pal: [0; 8],
            vram_map_arm7: [0; 2],
            gpu2d: [Gpu2d::new(0, nds), Gpu2d::new(1, nds)],
            gpu3d: Gpu3d::new(nds),
            vram_dirty: [BitField::default(); 9],
            vram_dirty_abg: VramTrackingSet::new(),
            vram_dirty_aobj: VramTrackingSet::new(),
            vram_dirty_bbg: VramTrackingSet::new(),
            vram_dirty_bobj: VramTrackingSet::new(),
            vram_dirty_abg_ext_pal: VramTrackingSet::new(),
            vram_dirty_bbg_ext_pal: VramTrackingSet::new(),
            vram_dirty_aobj_ext_pal: VramTrackingSet::new(),
            vram_dirty_bobj_ext_pal: VramTrackingSet::new(),
            vram_dirty_texture: VramTrackingSet::new(),
            vram_dirty_tex_pal: VramTrackingSet::new(),
            vram_flat_abg: HeapMem::new(512 << 10),
            vram_flat_bbg: HeapMem::new(128 << 10),
            vram_flat_aobj: HeapMem::new(256 << 10),
            vram_flat_bobj: HeapMem::new(128 << 10),
            vram_flat_abg_ext_pal: HeapMem::new(32 << 10),
            vram_flat_bbg_ext_pal: HeapMem::new(32 << 10),
            vram_flat_aobj_ext_pal: HeapMem::new(8 << 10),
            vram_flat_bobj_ext_pal: HeapMem::new(8 << 10),
            vram_flat_texture: HeapMem::new(512 << 10),
            vram_flat_tex_pal: HeapMem::new(128 << 10),
            oam_dirty: 0x3,
            palette_dirty: 0x5F,
            vcount_override: false,
            next_vcount: 0,
            run_fifo: false,
            vmatch: [0; 2],
            vram_capture_block_flags: [0; 16],
            _pin: PhantomPinned,
        }
    }

    /// For a renderer made from outside.
    #[cfg(feature = "opengl")]
    pub(crate) const fn nds(&self) -> NdsPtr {
        self.nds
    }

    pub(crate) fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(
            EVENT_LCD,
            &[
                |nds, line| nds.gpu.start_hblank(line),
                |nds, line| nds.gpu.start_scanline(line),
                |nds, lines| nds.gpu.finish_frame(lines),
            ],
        );
        nds.register_event_funcs(EVENT_DISPLAY_FIFO, &[|nds, x| nds.gpu.display_fifo(x)]);
    }

    fn reset_vram_cache(&mut self) {
        self.vram_dirty = [BitField::default(); 9];

        self.vram_dirty_abg = VramTrackingSet::new();
        self.vram_dirty_bbg = VramTrackingSet::new();
        self.vram_dirty_aobj = VramTrackingSet::new();
        self.vram_dirty_bobj = VramTrackingSet::new();
        self.vram_dirty_abg_ext_pal = VramTrackingSet::new();
        self.vram_dirty_bbg_ext_pal = VramTrackingSet::new();
        self.vram_dirty_aobj_ext_pal = VramTrackingSet::new();
        self.vram_dirty_bobj_ext_pal = VramTrackingSet::new();
        self.vram_dirty_texture = VramTrackingSet::new();
        self.vram_dirty_tex_pal = VramTrackingSet::new();

        for flat in [
            &mut self.vram_flat_abg,
            &mut self.vram_flat_bbg,
            &mut self.vram_flat_aobj,
            &mut self.vram_flat_bobj,
            &mut self.vram_flat_abg_ext_pal,
            &mut self.vram_flat_bbg_ext_pal,
            &mut self.vram_flat_aobj_ext_pal,
            &mut self.vram_flat_bobj_ext_pal,
            &mut self.vram_flat_texture,
            &mut self.vram_flat_tex_pal,
        ] {
            flat.bytes_mut().fill(0);
        }

        self.oam_dirty = 0x3;
        self.palette_dirty = 0x5F;
    }

    pub fn reset(&mut self) {
        self.screens_enabled = false;
        self.screen_swap = false;

        self.vcount = 0;
        self.vcount_override = false;
        self.next_vcount = 0;
        self.total_scanlines = 0;

        self.disp_stat = [0; 2];
        self.vmatch = [0; 2];

        self.palette.bytes_mut().fill(0);
        self.oam.bytes_mut().fill(0);
        for bank in &mut self.vram {
            bank.bytes_mut().fill(0);
        }

        self.vram_cnt = [0; 9];
        self.vram_stat = 0;

        self.vram_map_lcdc = 0;
        self.vram_map_abg = VramMap::new();
        self.vram_map_aobj = VramMap::new();
        self.vram_map_bbg = VramMap::new();
        self.vram_map_bobj = VramMap::new();
        self.vram_map_abg_ext_pal = [0; 4];
        self.vram_map_aobj_ext_pal = [0];
        self.vram_map_bbg_ext_pal = [0; 4];
        self.vram_map_bobj_ext_pal = [0];
        self.vram_map_texture = [0; 4];
        self.vram_map_tex_pal = [0; 8];
        self.vram_map_arm7 = [0; 2];

        self.vram_capture_block_flags = [0; 16];

        for gpu2d in &mut self.gpu2d {
            gpu2d.reset();
        }
        self.gpu3d.reset();

        self.rend.reset();

        self.reset_vram_cache();
    }

    pub fn stop(&mut self) {
        self.rend.stop();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"GPUG");

        self.rend.pre_savestate();

        if file.saving() {
            self.sync_all_vram_captures();
        }

        self.vram_capture_block_flags = [0; 16];

        file.var_bool(&mut self.screens_enabled);
        file.var_bool(&mut self.screen_swap);

        file.var(&mut self.vcount);
        file.var_bool(&mut self.vcount_override);
        file.var(&mut self.next_vcount);
        file.var(&mut self.total_scanlines);

        file.var(&mut self.disp_stat);
        file.var(&mut self.vmatch);

        file.var(&mut self.disp_fifo);
        file.var(&mut self.disp_fifo_read_ptr);
        file.var(&mut self.disp_fifo_write_ptr);
        file.var(&mut self.disp_fifo_buffer);

        file.var(&mut self.master_brightness);

        file.var(&mut self.capture_cnt);
        file.var_bool(&mut self.capture_enable);

        file.var_array(self.palette.bytes_mut());
        file.var_array(self.oam.bytes_mut());
        for bank in &mut self.vram {
            file.var_array(bank.bytes_mut());
        }

        file.var(&mut self.vram_cnt);
        file.var(&mut self.vram_stat);

        file.var(&mut self.vram_map_lcdc);

        file.var(&mut self.vram_map_abg.map);
        file.var(&mut self.vram_map_aobj.map);
        file.var(&mut self.vram_map_bbg.map);
        file.var(&mut self.vram_map_bobj.map);

        file.var(&mut self.vram_map_abg_ext_pal);
        file.var(&mut self.vram_map_aobj_ext_pal);
        file.var(&mut self.vram_map_bbg_ext_pal);
        file.var(&mut self.vram_map_bobj_ext_pal);

        file.var(&mut self.vram_map_texture);
        file.var(&mut self.vram_map_tex_pal);
        file.var(&mut self.vram_map_arm7);

        if !file.saving() {
            for page in 0..0x20 {
                self.vram_map_abg.update(&self.vram, page);
            }
            for page in 0..0x10 {
                self.vram_map_aobj.update(&self.vram, page);
            }
            for page in 0..0x8 {
                self.vram_map_bbg.update(&self.vram, page);
                self.vram_map_bobj.update(&self.vram, page);
            }
        }

        for gpu2d in &mut self.gpu2d {
            gpu2d.do_savestate(file);
        }
        self.gpu3d.do_savestate(file);

        if !file.saving() {
            self.reset_vram_cache();
        }

        self.rend.post_savestate();
    }

    /// Falls back to the software renderer if `renderer` does not work.
    pub fn set_renderer(&mut self, renderer: Box<dyn Renderer>) {
        self.sync_all_vram_captures();

        self.rend = renderer;
        if !self.rend.init() {
            // TODO: report error to platform
            self.rend = Box::new(SoftRenderer::new(self.nds));
            self.rend.init();
        }
        self.rend.reset();

        self.reset_vram_cache();
    }

    pub fn set_software_renderer(&mut self) {
        let renderer = Box::new(SoftRenderer::new(self.nds));
        self.set_renderer(renderer);
    }

    /// See [`Renderer::gl_framebuffer`].
    #[must_use]
    pub fn gl_framebuffer(&self) -> Option<(NonZeroU32, i32)> {
        self.rend.gl_framebuffer()
    }

    /// See [`Renderer::read_gl_framebuffer`].
    #[must_use]
    pub fn read_gl_framebuffer(&self, screen: u32) -> Vec<u32> {
        self.rend.read_gl_framebuffer(screen)
    }

    /// Builds the next shader of a renderer that compiles them in steps;
    /// returns which and how many, or `None` with all built.
    pub fn shader_compile_step(&mut self) -> Option<(u32, u32)> {
        self.rend.needs_shader_compile().then(|| self.rend.shader_compile_step())
    }

    pub fn renderer(&mut self) -> &mut dyn Renderer {
        &mut *self.rend
    }

    /// The last finished frame, if the renderer keeps it in RAM.
    #[must_use]
    pub fn framebuffers(&self) -> Option<[&[u32]; 2]> {
        self.rend.framebuffers()
    }

    // ---- Registers ---------------------------

    pub fn read8(&self, addr: u32) -> u8 {
        self.read16(addr & !0x1).to_le_bytes()[(addr & 0x1) as usize]
    }

    pub fn read16(&self, addr: u32) -> u16 {
        match addr {
            0x0400_0064 => self.capture_cnt as u16,
            0x0400_0066 => (self.capture_cnt >> 16) as u16,
            0x0400_006C => self.master_brightness[0],
            0x0400_106C => self.master_brightness[1],
            _ => {
                debug!("unknown GPU read16 {addr:08X}");
                0
            }
        }
    }

    pub fn read32(&self, addr: u32) -> u32 {
        match addr {
            0x0400_0064 => self.capture_cnt,
            0x0400_006C => self.master_brightness[0].into(),
            0x0400_106C => self.master_brightness[1].into(),
            _ => {
                debug!("unknown GPU read32 {addr:08X}");
                0
            }
        }
    }

    const fn disp_fifo_push(&mut self) {
        self.disp_fifo_write_ptr = self.disp_fifo_write_ptr.wrapping_add(2) & 0xF;
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        const CAPTURE_MASK: [u8; 4] = 0xEF3F_1F1F_u32.to_le_bytes();

        let wide = u16::from(val);
        let fifo_ptr = usize::from(self.disp_fifo_write_ptr & 0xE);
        match addr {
            0x0400_0064..=0x0400_0067 => {
                let i = (addr & 0x3) as usize;
                let mut bytes = self.capture_cnt.to_le_bytes();
                bytes[i] = val & CAPTURE_MASK[i];
                self.capture_cnt = u32::from_le_bytes(bytes);
            }

            0x0400_0068 => self.disp_fifo[fifo_ptr] = u16::from_le_bytes([val; 2]),
            0x0400_0069 => {}
            0x0400_006A => self.disp_fifo[fifo_ptr | 1] = u16::from_le_bytes([val; 2]),
            0x0400_006B => self.disp_fifo_push(),

            0x0400_006C | 0x0400_106C => {
                let reg = &mut self.master_brightness[((addr >> 12) & 1) as usize];
                *reg = (*reg & 0xFF00) | (wide & 0x1F);
            }
            0x0400_006D | 0x0400_106D => {
                let reg = &mut self.master_brightness[((addr >> 12) & 1) as usize];
                *reg = (*reg & 0x00FF) | ((wide & 0xC0) << 8);
            }
            _ => debug!("unknown GPU write8 {addr:08X} {val:02X}"),
        }
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        let wide = u32::from(val);
        let fifo_ptr = usize::from(self.disp_fifo_write_ptr & 0xE);
        match addr {
            0x0400_0064 => {
                self.capture_cnt = (self.capture_cnt & 0xFFFF_0000) | (wide & 0x1F1F);
            }
            0x0400_0066 => {
                self.capture_cnt = (self.capture_cnt & 0xFFFF) | ((wide & 0xEF3F) << 16);
            }

            0x0400_0068 => self.disp_fifo[fifo_ptr] = val,
            0x0400_006A => {
                self.disp_fifo[fifo_ptr | 1] = val;
                self.disp_fifo_push();
            }

            0x0400_006C => self.master_brightness[0] = val & 0xC01F,
            0x0400_106C => self.master_brightness[1] = val & 0xC01F,
            _ => debug!("unknown GPU write16 {addr:08X} {val:04X}"),
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        match addr {
            0x0400_0064 => self.capture_cnt = val & 0xEF3F_1F1F,
            0x0400_0068 => {
                self.write16(addr, val as u16);
                self.write16(addr | 2, (val >> 16) as u16);
            }
            0x0400_006C => self.master_brightness[0] = (val & 0xC01F) as u16,
            0x0400_106C => self.master_brightness[1] = (val & 0xC01F) as u16,
            _ => debug!("unknown GPU write32 {addr:08X} {val:08X}"),
        }
    }

    // ---- VRAM mapping ------------------------

    // VRAM mapping notes
    //
    // mirroring:
    // unmapped range reads zero
    // LCD is mirrored every 0x100000 bytes, the gap between each mirror reads zero
    // ABG:
    //   bank A,B,C,D,E mirror every 0x80000 bytes
    //   bank F,G mirror at base+0x8000, mirror every 0x80000 bytes
    // AOBJ:
    //   bank A,B,E mirror every 0x40000 bytes
    //   bank F,G mirror at base+0x8000, mirror every 0x40000 bytes
    // BBG:
    //   bank C mirrors every 0x20000 bytes
    //   bank H mirrors every 0x10000 bytes
    //   bank I mirrors at base+0x4000, mirrors every 0x10000 bytes
    // BOBJ:
    //   bank D mirrors every 0x20000 bytes
    //   bank I mirrors every 0x4000 bytes
    //
    // untested:
    //   ARM7 (TODO)
    //   extended palette (mirroring doesn't apply)
    //   texture/texpal (does mirroring apply?)
    //   -> trying to use extpal/texture/texpal with no VRAM mapped.
    //      would likely read all black, but has to be tested.
    //
    // overlap:
    // when reading: values are read from each bank and ORed together
    // when writing: value is written to each bank

    /// Writes a bank's VRAMCNT.
    pub fn map_vram(&mut self, bank: usize, cnt: u8) {
        /// The bits the register has, per bank.
        const CNT_MASKS: [u8; 9] = [0x9B, 0x9B, 0x9F, 0x9F, 0x87, 0x9F, 0x9F, 0x83, 0x83];

        let cnt = cnt & CNT_MASKS[bank];
        let old = std::mem::replace(&mut self.vram_cnt[bank], cnt);
        if old == cnt {
            return;
        }

        if matches!(bank, 2 | 3) {
            self.vram_stat &= !(bank as u8 & 1).wrapping_add(1);
        }
        for (cnt, mapped) in [(old, false), (cnt, true)] {
            if cnt & (1 << 7) != 0 {
                self.apply_vram_cnt(bank, cnt, mapped);
            }
        }
        // TODO sync capture blocks if we get mapped to ARM7?
    }

    // melonDS's `MapVRAM_AB` to `MapVRAM_I`
    fn apply_vram_cnt(&mut self, bank: usize, cnt: u8, mapped: bool) {
        let mask = 1_u32.wrapping_shl(bank as u32);
        let ofs = usize::from((cnt >> 3) & 0x3);
        let eight = |base: usize| (base << 3..).take(8);
        // the pages of the small banks F and G
        let fg_base = (ofs & 0x1) | ((ofs & 0x2) << 1);
        let vram = &self.vram;

        match (bank, cnt & 0x7) {
            (_, 0) => set_mask(&mut self.vram_map_lcdc, mask, mapped),

            (0..=3, 1) => self.vram_map_abg.remap(vram, eight(ofs), mask, mapped),
            (0 | 1, 2) => self.vram_map_aobj.remap(vram, eight(ofs & 0x1), mask, mapped),
            (2 | 3, 2) => {
                set_mask(&mut self.vram_map_arm7[ofs & 0x1], mask, mapped);
                if mapped {
                    self.vram_dirty[bank].data = [u64::MAX; 4];
                    self.vram_stat |= (bank as u8 & 1).wrapping_add(1);
                    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
                    if let Some(jit) = self.nds.jit.as_mut() {
                        jit.check_and_invalidate_wvram(ofs as u32);
                    }
                }
            }
            (0..=3, 3) => set_mask(&mut self.vram_map_texture[ofs], mask, mapped),
            (2, 4) => self.vram_map_bbg.remap(vram, 0..8, mask, mapped),
            (3, 4) => self.vram_map_bobj.remap(vram, 0..8, mask, mapped),

            (4, 1) => self.vram_map_abg.remap(vram, 0..4, mask, mapped),
            (4, 2) => self.vram_map_aobj.remap(vram, 0..4, mask, mapped),
            (4, 3) => {
                for map in &mut self.vram_map_tex_pal[..4] {
                    set_mask(map, mask, mapped);
                }
            }
            (4, 4) => {
                for map in &mut self.vram_map_abg_ext_pal {
                    set_mask(map, mask, mapped);
                }
            }

            (5 | 6, 1) => self.vram_map_abg.remap(vram, [fg_base, fg_base | 2], mask, mapped),
            (5 | 6, 2) => self.vram_map_aobj.remap(vram, [fg_base, fg_base | 2], mask, mapped),
            (5 | 6, 3) => set_mask(&mut self.vram_map_tex_pal[fg_base], mask, mapped),
            (5 | 6, 4) => {
                let slot = (ofs & 0x1) << 1;
                set_mask(&mut self.vram_map_abg_ext_pal[slot], mask, mapped);
                set_mask(&mut self.vram_map_abg_ext_pal[slot | 1], mask, mapped);
            }
            (5 | 6, 5) => set_mask(&mut self.vram_map_aobj_ext_pal[0], mask, mapped),

            (7, 1) => self.vram_map_bbg.remap(vram, [0, 1, 4, 5], mask, mapped),
            (7, 2) => {
                for map in &mut self.vram_map_bbg_ext_pal {
                    set_mask(map, mask, mapped);
                }
            }

            (8, 1) => self.vram_map_bbg.remap(vram, [2, 3, 6, 7], mask, mapped),
            (8, 2) => self.vram_map_bobj.remap(vram, 0..8, mask, mapped),
            (8, 3) => set_mask(&mut self.vram_map_bobj_ext_pal[0], mask, mapped),
            _ => {}
        }
    }

    // ---- VRAM access -------------------------

    #[inline(always)]
    fn read_mapped<T: VramWord, const PAGES: usize>(&self, map: &VramMap<PAGES>, addr: u32) -> T {
        let page = (addr >> 14) as usize & PAGES.wrapping_sub(1);
        let ptr = map.ptr[page];
        if ptr.is_null() {
            read_banks(&self.vram, map.map[page], addr)
        } else {
            unsafe { ptr.add((addr & 0x3FFF) as usize).cast::<T>().read_unaligned() }
        }
    }

    #[inline(always)]
    fn write_banks<T: VramWord>(&mut self, mask: u32, addr: u32, val: T) {
        for bank in banks(mask) {
            let region = self.vram[bank].region();
            self.vram_dirty[bank].set((addr & region.mask) >> DIRTY_SHIFT);
            unsafe { region.write(addr, val) };
        }
    }

    /// The bank at an address of the LCDC region, if it is mapped there.
    #[inline(always)]
    const fn lcdc_bank_mask(&self, addr: u32) -> u32 {
        let bank = LCDC_BANKS[((addr >> 14) & 0x3F) as usize];
        self.vram_map_lcdc & 0x1FF & 1_u32.wrapping_shl(bank as u32)
    }

    pub fn read_vram_lcdc<T: VramWord>(&self, addr: u32) -> T {
        read_banks(&self.vram, self.lcdc_bank_mask(addr), addr)
    }

    pub fn write_vram_lcdc<T: VramWord>(&mut self, addr: u32, val: T) {
        self.write_banks(self.lcdc_bank_mask(addr), addr, val);
    }

    pub fn read_vram_abg<T: VramWord>(&self, addr: u32) -> T {
        self.read_mapped(&self.vram_map_abg, addr)
    }

    pub fn write_vram_abg<T: VramWord>(&mut self, addr: u32, val: T) {
        self.write_banks(self.vram_map_abg.map[(addr >> 14) as usize & 0x1F], addr, val);
    }

    pub fn read_vram_aobj<T: VramWord>(&self, addr: u32) -> T {
        self.read_mapped(&self.vram_map_aobj, addr)
    }

    pub fn write_vram_aobj<T: VramWord>(&mut self, addr: u32, val: T) {
        self.write_banks(self.vram_map_aobj.map[(addr >> 14) as usize & 0xF], addr, val);
    }

    pub fn read_vram_bbg<T: VramWord>(&self, addr: u32) -> T {
        self.read_mapped(&self.vram_map_bbg, addr)
    }

    pub fn write_vram_bbg<T: VramWord>(&mut self, addr: u32, val: T) {
        self.write_banks(self.vram_map_bbg.map[(addr >> 14) as usize & 0x7], addr, val);
    }

    pub fn read_vram_bobj<T: VramWord>(&self, addr: u32) -> T {
        self.read_mapped(&self.vram_map_bobj, addr)
    }

    pub fn write_vram_bobj<T: VramWord>(&mut self, addr: u32, val: T) {
        self.write_banks(self.vram_map_bobj.map[(addr >> 14) as usize & 0x7], addr, val);
    }

    pub fn read_vram_arm7<T: VramWord>(&self, addr: u32) -> T {
        read_banks(&self.vram, self.vram_map_arm7[(addr >> 17) as usize & 0x1], addr)
    }

    /// Leaves `vram_dirty` alone; mapping a bank to the ARM7 has set all of it.
    pub fn write_vram_arm7<T: VramWord>(&mut self, addr: u32, val: T) {
        for bank in banks(self.vram_map_arm7[(addr >> 17) as usize & 0x1]) {
            unsafe { self.vram[bank].region().write(addr, val) };
        }
    }

    /// Any address from 06000000 to 06FFFFFF, as the ARM9 sees it.
    pub fn arm9_read_vram<T: VramWord>(&mut self, addr: u32) -> T {
        self.sync_vram(addr, false);
        match addr & 0x00E0_0000 {
            0x0000_0000 => self.read_vram_abg(addr),
            0x0020_0000 => self.read_vram_bbg(addr),
            0x0040_0000 => self.read_vram_aobj(addr),
            0x0060_0000 => self.read_vram_bobj(addr),
            _ => self.read_vram_lcdc(addr),
        }
    }

    pub fn arm9_write_vram<T: VramWord>(&mut self, addr: u32, val: T) {
        self.sync_vram(addr, true);
        match addr & 0x00E0_0000 {
            0x0000_0000 => self.write_vram_abg(addr, val),
            0x0020_0000 => self.write_vram_bbg(addr, val),
            0x0040_0000 => self.write_vram_aobj(addr, val),
            0x0060_0000 => self.write_vram_bobj(addr, val),
            _ => self.write_vram_lcdc(addr, val),
        }
    }

    pub fn read_palette<T: VramWord>(&self, addr: u32) -> T {
        unsafe { self.palette.region().read(addr) }
    }

    pub fn write_palette<T: VramWord>(&mut self, addr: u32, val: T) {
        unsafe { self.palette.region().write(addr, val) };
        let bit = if addr & 0x3FE != 0 { 1_u32 } else { 0x10 };
        self.palette_dirty |= bit.wrapping_shl((addr & 0x7FF) >> 9);
    }

    pub fn read_oam<T: VramWord>(&self, addr: u32) -> T {
        unsafe { self.oam.region().read(addr) }
    }

    pub fn write_oam<T: VramWord>(&mut self, addr: u32, val: T) {
        unsafe { self.oam.region().write(addr, val) };
        self.oam_dirty |= 1_u32.wrapping_shl((addr & 0x7FF) >> 10);
    }

    // ---- Flat copies of VRAM for the renderers ----

    // Each updates the parts that are `dirty` and returns whether there were any.

    pub fn make_vram_flat_abg_coherent(&mut self, dirty: &BitField<16>) -> bool {
        let map = &self.vram_map_abg.map;
        copy_linear_vram(&self.vram, &self.vram_flat_abg, map, 14, dirty, |mask| mask)
    }

    pub fn make_vram_flat_bbg_coherent(&mut self, dirty: &BitField<4>) -> bool {
        let map = &self.vram_map_bbg.map;
        copy_linear_vram(&self.vram, &self.vram_flat_bbg, map, 14, dirty, |mask| mask)
    }

    pub fn make_vram_flat_aobj_coherent(&mut self, dirty: &BitField<8>) -> bool {
        let map = &self.vram_map_aobj.map;
        copy_linear_vram(&self.vram, &self.vram_flat_aobj, map, 14, dirty, |mask| mask)
    }

    pub fn make_vram_flat_bobj_coherent(&mut self, dirty: &BitField<4>) -> bool {
        let map = &self.vram_map_bobj.map;
        copy_linear_vram(&self.vram, &self.vram_flat_bobj, map, 14, dirty, |mask| mask)
    }

    pub fn make_vram_flat_abg_ext_pal_coherent(&mut self, dirty: &BitField<1>) -> bool {
        let map = &self.vram_map_abg_ext_pal;
        copy_linear_vram(&self.vram, &self.vram_flat_abg_ext_pal, map, 13, dirty, |mask| mask)
    }

    pub fn make_vram_flat_bbg_ext_pal_coherent(&mut self, dirty: &BitField<1>) -> bool {
        let map = &self.vram_map_bbg_ext_pal;
        copy_linear_vram(&self.vram, &self.vram_flat_bbg_ext_pal, map, 13, dirty, |mask| mask)
    }

    pub fn make_vram_flat_aobj_ext_pal_coherent(&mut self, dirty: &BitField<1>) -> bool {
        let map = &self.vram_map_aobj_ext_pal;
        // With F and G overlapping, melonDS is off by one bank: it checks bits 4 and 5.
        copy_linear_vram(&self.vram, &self.vram_flat_aobj_ext_pal, map, 13, dirty, |mask| {
            (mask & 0x30) << 1
        })
    }

    pub fn make_vram_flat_bobj_ext_pal_coherent(&mut self, dirty: &BitField<1>) -> bool {
        let map = &self.vram_map_bobj_ext_pal;
        copy_linear_vram(&self.vram, &self.vram_flat_bobj_ext_pal, map, 13, dirty, |mask| mask)
    }

    pub fn make_vram_flat_texture_coherent(&mut self, dirty: &BitField<16>) -> bool {
        let map = &self.vram_map_texture;
        copy_linear_vram(&self.vram, &self.vram_flat_texture, map, 17, dirty, |mask| mask)
    }

    pub fn make_vram_flat_tex_pal_coherent(&mut self, dirty: &BitField<4>) -> bool {
        let map = &self.vram_map_tex_pal;
        copy_linear_vram(&self.vram, &self.vram_flat_tex_pal, map, 14, dirty, |mask| mask)
    }

    // ---- Display -----------------------------

    pub fn set_power_cnt(&mut self, val: u16) {
        // POWCNT1 effects:
        // * bit0: asplodes hardware??? not tested.
        // * bit1: disables engine A palette and OAM (zero-filled) (TODO: affects mem timings???)
        // * bit2: disables rendering engine, resets its internal state (polygons and registers)
        // * bit3: disables geometry engine
        // * bit9: disables engine B palette, OAM and rendering (screen turns white)
        // * bit15: screen swap
        self.gpu2d[0].set_enabled(val & (1 << 1) != 0);
        self.gpu2d[1].set_enabled(val & (1 << 9) != 0);
        self.gpu3d.set_enabled(val & (1 << 3) != 0, val & (1 << 2) != 0);

        self.screen_swap = val & (1 << 15) != 0;
    }

    fn set_disp_stat_irq(&mut self, cpu: u32, num: u32) {
        let irq_mask = 1_u16.wrapping_shl(num);

        // DISPSTAT IRQs are edge-triggered
        // if the flag was already set, no IRQ will be triggered
        let stat = &mut self.disp_stat[cpu as usize];
        if *stat & irq_mask != 0 {
            return;
        }
        *stat |= irq_mask;
        if *stat & (irq_mask << 3) != 0 {
            self.nds.set_irq(cpu, num);
        }
    }

    const fn uses_display_fifo(&self) -> bool {
        (self.gpu2d[0].disp_cnt >> 16) & 0x3 == 3
            || (self.capture_cnt & (1 << 25) != 0 && (self.capture_cnt >> 29) & 0x3 != 0)
    }

    fn sample_display_fifo(&mut self, offset: usize, num: usize) {
        for val in &mut self.disp_fifo_buffer[offset..][..num] {
            *val = self.disp_fifo[usize::from(self.disp_fifo_read_ptr & 0xF)];
            self.disp_fifo_read_ptr = self.disp_fifo_read_ptr.wrapping_add(1) & 0xF;
        }
    }

    fn display_fifo(&mut self, x: u32) {
        // sample the FIFO
        // as this starts 16 cycles (~3 pixels) before display start,
        // we aren't aligned to the 8-pixel grid
        match x {
            0 => {}
            8 => self.sample_display_fifo(0, 5),
            _ => self.sample_display_fifo(x.wrapping_sub(11) as usize, 8),
        }

        if x < 256 {
            // transfer the next 8 pixels
            self.nds.check_dmas(0, 0x04);
            self.nds.schedule_event(EVENT_DISPLAY_FIFO, true, 6 * 8, 0, x.wrapping_add(8));
        } else {
            self.sample_display_fifo(253, 3); // sample the remaining pixels
        }
    }

    pub fn start_frame(&mut self) {
        self.screens_enabled = self.nds.power_control9 & (1 << 0) != 0;

        // only run the display FIFO if needed:
        // * if it is used for display or capture
        // * if we have display FIFO DMA
        self.run_fifo = self.uses_display_fifo() || self.nds.dmas_in_mode(0, 0x04);

        self.total_scanlines = 0;
        self.start_scanline(0);
    }

    fn start_hblank(&mut self, line: u32) {
        let mut nds = self.nds;

        self.disp_stat[0] |= 1 << 1;
        self.disp_stat[1] |= 1 << 1;

        let reset_regs = self.vcount == 262;

        // note: this should be done around 48 cycles after the scanline start
        for gpu2d in &mut self.gpu2d {
            gpu2d.update_registers_pre_draw(reset_regs);
        }

        if self.vcount < 192 {
            // draw
            // note: this should start 48 cycles after the scanline start
            if line < 192 {
                self.rend.draw_scanline(line);
            }
            if line < 191 {
                self.rend.draw_sprites(line.wrapping_add(1));
            }

            nds.check_dmas(0, 0x02);
        } else if self.vcount == 215 {
            self.rend.start_3d_rendering();
        } else if self.vcount == 262 {
            // sprites are pre-rendered one scanline in advance
            self.rend.draw_sprites(0);
        }

        for gpu2d in &mut self.gpu2d {
            gpu2d.update_registers_post_draw(reset_regs);
        }

        for cpu in 0..2 {
            if self.disp_stat[cpu as usize] & (1 << 4) != 0 {
                nds.set_irq(cpu, IRQ_HBLANK);
            }
        }

        let func =
            if matches!(self.vcount, 262 | 511) { LCD_FINISH_FRAME } else { LCD_START_SCANLINE };
        let delay = LINE_CYCLES.wrapping_sub(HBLANK_CYCLES);
        nds.schedule_event(EVENT_LCD, true, delay, func, line.wrapping_add(1));
    }

    fn finish_frame(&mut self, lines: u32) {
        self.rend.swap_buffers();

        self.total_scanlines = lines as u16;

        if self.gpu3d.abort_frame {
            self.rend.restart_3d_rendering();
            self.gpu3d.abort_frame = false;
        }
    }

    /// What a frame in sleep mode is.
    pub const fn blank_frame(&mut self) {
        // TODO do it on the renderer!!
        self.total_scanlines = 263;
    }

    /// order of operations on hardware:
    /// 1. VCount is incremented
    /// 2. things are done based on the new value (ie. 262 is when the DISPSTAT VBlank flag is cleared)
    /// 3. if VCOUNT was written to, the new value is applied
    /// 4. VMatch is checked
    ///
    /// if VCount is set to 263 or more, it will count all the way to 511 and wrap around
    /// if the 261->262 transition is skipped, the VBlank flag remains set (until the end of the next frame)
    /// -> this suppresses the next VBlank IRQ
    /// likely, skipping 191->192 behaves similarly
    ///
    /// ultimately, messing with VCount can cause a lot of weird shit, seeing as VCount controls
    /// a lot of the renderer logic and the LCD sync signals.
    /// certain VCount transitions can cause odd effects such as LCDs fading out.
    fn start_scanline(&mut self, line: u32) {
        let mut nds = self.nds;

        // clear HBlank flags
        self.disp_stat[0] &= !(1 << 1);
        self.disp_stat[1] &= !(1 << 1);

        // update hardware status
        self.vcount = if line == 0 { 0 } else { self.vcount.wrapping_add(1) & 0x1FF };

        for gpu2d in &mut self.gpu2d {
            gpu2d.update_windows(self.vcount);
        }

        match self.vcount {
            2..194 => nds.check_dmas(0, 0x03),
            194 => nds.stop_dmas(0, 0x03),
            _ => {}
        }

        if self.vcount < 192 && self.run_fifo {
            nds.schedule_event(EVENT_DISPLAY_FIFO, false, 32, 0, 0);
        }

        if self.vcount == 0 {
            if self.capture_cnt & (1 << 31) != 0 {
                self.capture_enable = true;
                self.check_capture_start();
            }
        } else if self.vcount == 192 {
            // VBlank
            self.set_disp_stat_irq(0, IRQ_VBLANK);
            self.set_disp_stat_irq(1, IRQ_VBLANK);

            if self.capture_enable {
                self.check_capture_end();
            }

            self.disp_fifo_read_ptr = 0;
            self.disp_fifo_write_ptr = 0;

            // in reality rendering already finishes at line 144
            // and games might already start to modify texture memory.
            // That doesn't matter for us because we cache the entire
            // texture memory anyway and only update it before the start
            // of the next frame.
            // So we can give the rasteriser a bit more headroom
            self.rend.finish_3d_rendering();

            self.disp_stat[0] |= 1 << 0;
            self.disp_stat[1] |= 1 << 0;

            nds.stop_dmas(0, 0x04);

            nds.check_dmas(0, 0x01);
            nds.check_dmas(1, 0x11);

            self.gpu3d.vblank();

            self.rend.vblank();

            if self.capture_enable {
                self.capture_cnt &= !(1 << 31);
                self.capture_enable = false;
            }
        } else if self.vcount == 262 {
            // VBlank end
            self.disp_stat[0] &= !(1 << 0);
            self.disp_stat[1] &= !(1 << 0);

            // melonDS never calls `vblank_end`
        }

        // if VCount was written to during the previous scanline, apply the new value
        if self.vcount_override {
            self.vcount = self.next_vcount;
            self.vcount_override = false;
        }

        // check for VCount match
        for cpu in 0..2 {
            if self.vcount == self.vmatch[cpu as usize] {
                self.set_disp_stat_irq(cpu, IRQ_VCOUNT);
            } else {
                self.disp_stat[cpu as usize] &= !(1 << 2);
            }
        }

        nds.gba_cart_slot.run(LINE_CYCLES.cast_unsigned());

        nds.schedule_event(EVENT_LCD, true, HBLANK_CYCLES, LCD_START_HBLANK, line);
    }

    pub fn restart_3d_frame(&mut self) {
        self.rend.restart_3d_rendering();
    }

    pub const fn set_disp_stat(&mut self, cpu: u32, val: u16, mask: u16) {
        const RO_MASK: u16 = 0x0047;

        let i = cpu as usize;
        let stat = (self.disp_stat[i] & (!mask | RO_MASK)) | (val & mask & !RO_MASK);
        self.disp_stat[i] = stat;
        self.vmatch[i] = (stat >> 8) | ((stat & 0x80) << 1);
    }

    pub const fn set_vcount(&mut self, val: u16, mask: u16) {
        // the VCount register is 9 bits wide
        let val = val & mask & 0x1FF;

        // VCount write is delayed until the next scanline

        // TODO: how does the 3D engine react to VCount writes while it's rendering?
        // 3D engine seems to give up on the current frame in that situation, repeating the last two scanlines
        // TODO: also check the various DMA types that can be involved

        self.next_vcount = (self.next_vcount & !mask) | val;

        // CHECKME: this probably shouldn't be done if the vcount written is the same as the vcount of the next scanline
        self.gpu3d.abort_frame = true;
        self.vcount_override = true;
    }

    // ---- Display captures --------------------

    // VRAM syncing code for display capture blocks
    //
    // The software renderer will write display captures straight to VRAM, making this unnecessary.
    // However, hardware-accelerated renderers may want to keep display captures in GPU memory unless
    // it is necessary to read them back. This syncing system assists with that.
    //
    // Those checks are limited to banks A..D, since those are the only ones that can be used for
    // display capture.

    #[inline(always)]
    fn sync_vram(&mut self, addr: u32, write: bool) {
        let page = (addr >> 14) as usize;
        let mask = match addr & 0x00E0_0000 {
            0x0000_0000 => self.vram_map_abg.map[page & 0x1F],
            0x0020_0000 => self.vram_map_bbg.map[page & 0x7],
            0x0040_0000 => self.vram_map_aobj.map[page & 0xF],
            0x0060_0000 => self.vram_map_bobj.map[page & 0x7],
            _ => self.vram_map_lcdc & 1_u32.wrapping_shl((addr >> 17) & 0x7),
        };
        for bank in banks(mask & 0xF) {
            let block = (bank << 2) | ((addr >> 15) & 0x3) as usize;
            if self.vram_capture_block_flags[block] & CB_IS_CAPTURE != 0 {
                self.sync_vram_capture_block(block, write);
            }
        }
    }

    /// Applies `func` to all blocks of the capture described by `flags`.
    fn for_capture_blocks(&mut self, bank: usize, flags: u16, mut func: impl FnMut(&mut u16)) {
        let len = (flags >> 4) & 0x3;
        for i in 0..len {
            let block = usize::from(flags.wrapping_add(i) & 0x3);
            func(&mut self.vram_capture_block_flags[(bank << 2) | block]);
        }
    }

    fn capture_flags_clear(&mut self, bank: usize, block: usize) {
        let flags = self.vram_capture_block_flags[(bank << 2) | block];
        self.for_capture_blocks(bank, flags, |block| *block = 0);
    }

    fn capture_flags_or(&mut self, bank: usize, block: usize, val: u16) {
        let flags = self.vram_capture_block_flags[(bank << 2) | block];
        self.for_capture_blocks(bank, flags, |block| *block |= val);
    }

    /// Destination bank, first block and size of the current capture.
    const fn capture_dst(&self) -> (u32, u32, u32) {
        (
            (self.capture_cnt >> 16) & 0x3,
            (self.capture_cnt >> 18) & 0x3,
            (self.capture_cnt >> 20) & 0x3,
        )
    }

    fn check_capture_start(&mut self) {
        let (dst_bank, dst_off, size) = self.capture_dst();
        if self.vram_map_lcdc & 1_u32.wrapping_shl(dst_bank) == 0 {
            return;
        }
        let len = size.max(1);

        // if needed, invalidate old captures
        let bank = dst_bank as usize;
        for i in 0..len {
            let block = (dst_off.wrapping_add(i) & 0x3) as usize;
            let old = self.vram_capture_block_flags[(bank << 2) | block];
            if old & CB_IS_CAPTURE == 0 {
                continue;
            }

            let old_start = u32::from(old & 0x3);
            let old_size = u32::from((old >> 6) & 0x3);
            if old_start == dst_off && old_size == size {
                continue;
            }

            // we have an old capture here, and it was at a different offset/size
            // sync it and invalidate it
            self.rend.sync_vram_capture(dst_bank, old_start, old_size, old & CB_COMPLETE != 0);
            self.capture_flags_clear(bank, old_start as usize);
        }

        // mark involved VRAM blocks as being a new capture
        let flags = CB_IS_CAPTURE | (dst_off | (dst_bank << 2) | (len << 4) | (size << 6)) as u16;
        self.for_capture_blocks(bank, flags, |block| *block = flags);
        self.rend.alloc_capture(dst_bank, dst_off, size);
    }

    fn check_capture_end(&mut self) {
        // mark this capture as complete
        // TODO this will break if they change CaptureCnt during a capture
        let (dst_bank, dst_off, size) = self.capture_dst();
        let flags = self.vram_capture_block_flags[((dst_bank << 2) | dst_off) as usize];
        if flags & CB_IS_CAPTURE != 0
            && u32::from(flags & 0x3) == dst_off
            && u32::from((flags >> 6) & 0x3) == size
        {
            self.capture_flags_or(dst_bank as usize, dst_off as usize, CB_COMPLETE);
        }
    }

    fn sync_vram_capture_block(&mut self, block: usize, write: bool) {
        // sync the capture which contains this block
        let flags = self.vram_capture_block_flags[block];
        let bank = block >> 2;
        let start = flags & 0x3;
        let len = (flags >> 6) & 0x3;

        if flags & CB_SYNCED == 0 {
            let complete = flags & CB_COMPLETE != 0;
            self.rend.sync_vram_capture(bank as u32, start.into(), len.into(), complete);
        }

        if write {
            // if this block was written to by the CPU, invalidate the entire capture
            // the renderer will need to use the emulated VRAM contents
            self.capture_flags_clear(bank, start.into());
        } else if flags & CB_SYNCED == 0 {
            // if this block was simply read by the CPU, we just need to mark it as synced
            self.capture_flags_or(bank, start.into(), CB_SYNCED);
        }
    }

    fn sync_all_vram_captures(&mut self) {
        for block in 0..16 {
            let flags = self.vram_capture_block_flags[block];
            if flags & CB_IS_CAPTURE != 0 && flags & CB_SYNCED == 0 {
                self.sync_vram_capture_block(block, true);
            }
        }
    }

    /// The capture an LCDC offset belongs to, as bank << 2 | first block.
    #[must_use]
    pub fn capture_block_lcdc(&self, offset: u32) -> Option<u32> {
        let block = offset >> 15;
        let flags = self.vram_capture_block_flags[block as usize];
        (flags & CB_IS_CAPTURE != 0).then(|| (block & 0xC) | u32::from(flags & 0x3))
    }

    fn capture_of(&self, block: Option<u8>) -> Option<u8> {
        let flags = self.vram_capture_block_flags[usize::from(block?)];
        (flags & CB_IS_CAPTURE != 0).then_some((flags & 0xF) as u8)
    }

    /// Per BG page of an engine, the capture it shows: bank << 2 | first block.
    #[must_use]
    pub fn capture_info_bg(&self, num: u32) -> Vec<Option<u8>> {
        let cbf: &[_] = if num == 0 { &self.vram_map_abg.cbf } else { &self.vram_map_bbg.cbf };
        cbf.iter().map(|block| self.capture_of(*block)).collect()
    }

    #[must_use]
    pub fn capture_info_obj(&self, num: u32) -> Vec<Option<u8>> {
        let cbf: &[_] = if num == 0 { &self.vram_map_aobj.cbf } else { &self.vram_map_bobj.cbf };
        cbf.iter().map(|block| self.capture_of(*block)).collect()
    }

    /// The same per 32 KiB of texture memory.
    #[must_use]
    pub fn capture_info_texture(&self) -> [Option<u8>; 16] {
        std::array::from_fn(|block| {
            // for now we don't bother with overlapping banks
            // this may change if a game happens to do this
            let mask = self.vram_map_texture[block >> 2];
            let unique = mask.count_ones() == 1 && mask & 0xF != 0;
            self.capture_of(
                unique.then(|| ((mask.trailing_zeros() << 2) | (block & 0x3) as u32) as u8),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banks_map_to_their_regions() {
        let mut nds = Nds::new_for_test();
        let gpu = &mut nds.gpu;
        gpu.map_vram(0, 0x80);
        gpu.map_vram(6, 0x80);
        gpu.arm9_write_vram(0x0680_0010, 0x1111_u16);
        gpu.arm9_write_vram(0x0689_4010, 0x2222_u16);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0690_0010), 0x1111, "mirror");
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0682_0010), 0, "B is unmapped");

        // A at ABG 20000, G at 4000 and C000
        gpu.map_vram(0, 0x89);
        gpu.map_vram(6, 0x89);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0602_0010), 0x1111);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0600_4010), 0x2222);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0600_C010), 0x2222);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0680_0010), 0);

        // overlapping banks are ORed, and both written
        gpu.map_vram(0, 0x81);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0600_4010), 0x2222);
        gpu.arm9_write_vram(0x0600_4010, 0x4444_u16);
        gpu.map_vram(6, 0);
        assert_eq!(gpu.arm9_read_vram::<u16>(0x0600_4010), 0x4444);
        assert_eq!(gpu.vram_map_abg.map[..9], [1, 1, 1, 1, 1, 1, 1, 1, 0]);
    }

    #[test]
    fn arm7_vram() {
        let mut nds = Nds::new_for_test();
        let gpu = &mut nds.gpu;
        gpu.map_vram(2, 0x82);
        gpu.map_vram(3, 0x8A);
        assert_eq!(gpu.vram_stat, 3);
        gpu.write_vram_arm7(0x0602_0000, 0x55_u8);
        assert_eq!(gpu.vram[3].bytes()[0], 0x55);
        gpu.map_vram(3, 0);
        assert_eq!((gpu.vram_stat, gpu.read_vram_arm7::<u8>(0x0602_0000)), (1, 0));
    }

    #[test]
    fn flat_copies_follow_writes_and_remaps() {
        let mut nds = Nds::new_for_test();
        let gpu = &mut nds.gpu;
        let update = |gpu: &mut Gpu| {
            let dirty: BitField<16> =
                gpu.vram_dirty_abg.derive_state(&gpu.vram_map_abg.map, &mut gpu.vram_dirty);
            gpu.make_vram_flat_abg_coherent(&dirty);
            dirty.iter().count()
        };
        assert_eq!(update(gpu), 1024, "all of it at first");
        gpu.map_vram(5, 0x81); // F at 0000 and 8000
        assert_eq!(update(gpu), 64);
        assert_eq!(update(gpu), 0);
        gpu.arm9_write_vram(0x0600_8234, 0xABCD_u16);
        assert_eq!(update(gpu), 2);
        assert_eq!(gpu.vram_flat_abg.bytes()[0x234], 0xCD);
        assert_eq!(gpu.vram_flat_abg.bytes()[0x8235], 0xAB);
        gpu.map_vram(4, 0x81); // E below it
        gpu.arm9_write_vram(0x0600_0238, 0x12_u16);
        assert_eq!(update(gpu), 128);
        assert_eq!(gpu.vram_flat_abg.bytes()[0x234], 0xCD);
        assert_eq!(gpu.vram_flat_abg.bytes()[0x238], 0x12);
    }

    #[test]
    fn dispstat_and_vcount() {
        let mut nds = Nds::new_for_test();
        nds.gpu.set_disp_stat(0, 0xFFFF, 0xFFFF);
        assert_eq!((nds.gpu.disp_stat[0], nds.gpu.vmatch[0]), (0xFFB8, 0x1FF));
        nds.gpu.set_disp_stat(0, 0x0520, 0xFFFF);
        nds.gpu.set_vcount(5, 0xFFFF);
        nds.gpu.start_scanline(1);
        assert_eq!((nds.gpu.vcount, nds.gpu.disp_stat[0]), (5, 0x0524));
        assert_eq!(nds.if_[0], 1 << IRQ_VCOUNT);
    }
}
