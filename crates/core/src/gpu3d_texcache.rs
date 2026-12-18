//! `GPU3D_Texcache.cpp`: 3D textures, decoded and kept until the VRAM they came
//! from changes.
//!
//! Textures of one size share array textures; those no longer valid leave
//! their layer to the next one.

use std::collections::HashMap;

use xxhash_rust::xxh64::xxh64;

use crate::{
    bitfield::BitField,
    gpu::{DIRTY_SHIFT, Gpu},
    mem::HeapMem,
};

#[must_use]
pub const fn texture_width(tex_param: u32) -> u32 {
    8_u32.wrapping_shl((tex_param >> 20) & 0x7)
}

#[must_use]
pub const fn texture_height(tex_param: u32) -> u32 {
    8_u32.wrapping_shl((tex_param >> 23) & 0x7)
}

/// Where the textures go: array textures of 32-bit RGB6A5 texels.
pub trait TexLoader {
    type Handle: Copy;

    fn generate(&mut self, width: u32, height: u32, layers: u32) -> Self::Handle;
    fn upload(&mut self, handle: Self::Handle, width: u32, height: u32, layer: u32, texels: &[u32]);
    fn delete(&mut self, handle: Self::Handle);
}

const OPAQUE: u32 = 0x1F00_0000;

const fn rgb5_to_rgb6(val: u16) -> u32 {
    let val = val as u32;
    let mut rgb = ((val & 0x1F) << 1) | ((val & 0x3E0) << 4) | ((val & 0x7C00) << 7);
    // components other than 0 get an odd value
    rgb |= ((rgb >> 1) | (rgb >> 2) | (rgb >> 3) | (rgb >> 4) | (rgb >> 5)) & 0x01_0101;
    rgb
}

/// Bit 15 decides between opaque and transparent.
const fn direct_color(color: u16) -> u32 {
    rgb5_to_rgb6(color) | if color & 0x8000 != 0 { OPAQUE } else { 0 }
}

/// `(a * weight_a + b * weight_b) >> shift` per component.
const fn mix(a: u16, b: u16, weight_a: u32, weight_b: u32, shift: u32) -> u16 {
    let mut ret = 0;
    let mut i = 0;
    while i < 3 {
        let mask = [0x001F, 0x03E0, 0x7C00][i];
        let a = (a as u32 & mask).wrapping_mul(weight_a);
        let b = (b as u32 & mask).wrapping_mul(weight_b);
        ret |= a.wrapping_add(b).wrapping_shr(shift) & mask;
        i = i.wrapping_add(1);
    }
    ret as u16 | 0x8000
}

fn decode_bitmap(output: &mut [u32], addr: u32, gpu: &Gpu) {
    let vram = gpu.vram_flat_texture.region();
    for (out, i) in output.iter_mut().zip(0_u32..) {
        *out = direct_color(unsafe { vram.read(addr.wrapping_add(i << 1)) });
    }
}

fn decode_compressed(
    (width, height): (u32, u32),
    output: &mut [u32],
    (addr, aux_addr, pal_addr): (u32, u32, u32),
    gpu: &Gpu,
) {
    let vram = gpu.vram_flat_texture.region();
    let pal = gpu.vram_flat_tex_pal.region();
    let blocks_per_row = width >> 2;
    // we process a whole block at the time
    for by in 0..height >> 2 {
        for bx in 0..blocks_per_row {
            let block = by.wrapping_mul(blocks_per_row).wrapping_add(bx);
            let data: u32 = unsafe { vram.read(addr.wrapping_add(block << 2)) };
            let aux: u16 = unsafe { vram.read(aux_addr.wrapping_add(block << 1)) };

            let pal_offset = pal_addr.wrapping_add(u32::from(aux & 0x3FFF) << 2);
            let mut colors: [u16; 4] = std::array::from_fn(|i| unsafe {
                0x8000 | pal.read::<u16>(pal_offset.wrapping_add((i as u32) << 1))
            });
            let [color0, color1, ..] = colors;
            match aux >> 14 {
                0 => colors[3] = 0,
                1 => {
                    colors[2] = mix(color0, color1, 1, 1, 1);
                    colors[3] = 0;
                }
                2 => {}
                _ => {
                    colors[2] = mix(color0, color1, 5, 3, 3);
                    colors[3] = mix(color0, color1, 3, 5, 3);
                }
            }

            let colors = colors.map(direct_color);
            let first = (by << 2).wrapping_mul(width).wrapping_add(bx << 2);
            for i in 0..16 {
                let color = colors[(data.wrapping_shr(i << 1) & 0x3) as usize];
                let row = (i >> 2).wrapping_mul(width);
                output[first.wrapping_add(row).wrapping_add(i & 0x3) as usize] = color;
            }
        }
    }
}

/// `index_bits` of palette index, the rest alpha.
fn decode_translucent(
    output: &mut [u32],
    addr: u32,
    pal_addr: u32,
    index_bits: u32,
    gpu: &Gpu,
) {
    let vram = gpu.vram_flat_texture.region();
    let pal = gpu.vram_flat_tex_pal.region();
    let index_mask = 1_u32.wrapping_shl(index_bits).wrapping_sub(1);
    for (out, i) in output.iter_mut().zip(0_u32..) {
        let val = u32::from(unsafe { vram.read::<u8>(addr.wrapping_add(i)) });
        let color = unsafe { pal.read(pal_addr.wrapping_add((val & index_mask) << 1)) };
        let mut alpha = val.wrapping_shr(index_bits);
        if index_bits == 5 {
            alpha = (alpha << 2) | (alpha >> 1);
        }
        *out = rgb5_to_rgb6(color) | (alpha << 24);
    }
}

fn decode_paletted(
    output: &mut [u32],
    addr: u32,
    pal_addr: u32,
    color_bits: u32,
    color0_transparent: bool,
    gpu: &Gpu,
) {
    let vram = gpu.vram_flat_texture.region();
    let pal = gpu.vram_flat_tex_pal.region();
    let mask = 1_u32.wrapping_shl(color_bits).wrapping_sub(1);
    // 8, 4 or 2 bits: 1, 2 or 4 texels per byte
    let texels_shift = 3_u32.wrapping_sub(color_bits.trailing_zeros());
    let texels = 1_usize.wrapping_shl(texels_shift);
    for (out, i) in output.chunks_exact_mut(texels).zip(0_u32..) {
        let mut val = u32::from(unsafe { vram.read::<u8>(addr.wrapping_add(i)) });
        for out in out {
            let index = val & mask;
            val = val.wrapping_shr(color_bits);
            let color = unsafe { pal.read(pal_addr.wrapping_add(index << 1)) };
            let alpha = if color0_transparent && index == 0 { 0 } else { OPAQUE };
            *out = rgb5_to_rgb6(color) | alpha;
        }
    }
}

/// Part of VRAM a texture was made from, and what it contained.
#[derive(Clone, Copy, Default)]
struct Source {
    start: u32,
    size: u32,
    hash: u64,
}

impl Source {
    fn new(start: u32, size: u32, vram: &HeapMem) -> Self {
        Self { start, size, hash: masked_hash(vram.bytes(), start, size) }
    }

    fn changed<const WORDS: usize>(&self, dirty: &BitField<WORDS>, vram: &HeapMem) -> bool {
        if self.size == 0 {
            return false;
        }
        let first = self.start >> DIRTY_SHIFT;
        let end = self.start.wrapping_add(self.size).wrapping_add(0x1FF) >> DIRTY_SHIFT;
        // melonDS does not wrap this at the end of the region
        BitField::<WORDS>::range_masks(first, end.wrapping_sub(first))
            .any(|(word, mask)| dirty.data[word & WORDS.wrapping_sub(1)] & mask != 0)
            && masked_hash(vram.bytes(), self.start, self.size) != self.hash
    }
}

fn masked_hash(vram: &[u8], start: u32, size: u32) -> u64 {
    let (mut start, mut size) = (start as usize, size as usize);
    let mut hash = 0;
    while size > 0 {
        // wraps around, only do the part inside
        let piece = size.min(vram.len().wrapping_sub(start));
        hash = xxh64(&vram[start..][..piece], hash);
        start = 0;
        size = size.wrapping_sub(piece);
    }
    hash
}

#[derive(Clone, Copy)]
struct Layer<H> {
    handle: H,
    layer: u32,
}

struct Entry<H> {
    /// Texels, 4x4 block info, palette.
    texture: [Source; 2],
    palette: Source,
    size_class: usize,
    storage: Layer<H>,
    /// For the compute renderer: a very cheap way to make variant lookup faster.
    last_variant: u32,
}

pub struct Texcache<L: TexLoader> {
    loader: L,
    cache: HashMap<u64, Entry<L::Handle>>,
    /// Of each size.
    free: [Vec<Layer<L::Handle>>; 64],
    arrays: Vec<L::Handle>,
    buffer: Vec<u32>,
}

impl<L: TexLoader> Texcache<L> {
    pub fn new(loader: L) -> Self {
        Self {
            loader,
            cache: HashMap::new(),
            free: std::array::from_fn(|_| Vec::new()),
            arrays: Vec::new(),
            buffer: Vec::new(),
        }
    }

    /// Forgets the textures whose VRAM changed. Returns whether any texture
    /// VRAM did, and for the two halves of the clear bitmap a bit each.
    pub fn update(&mut self, gpu: &mut Gpu) -> (bool, u8) {
        let texture_dirty: BitField<16> =
            gpu.vram_dirty_texture.derive_state(&gpu.vram_map_texture, &mut gpu.vram_dirty);
        let pal_dirty: BitField<4> =
            gpu.vram_dirty_tex_pal.derive_state(&gpu.vram_map_tex_pal, &mut gpu.vram_dirty);

        let texture_changed = gpu.make_vram_flat_texture_coherent(&texture_dirty);
        let pal_changed = gpu.make_vram_flat_tex_pal_coherent(&pal_dirty);
        if !texture_changed && !pal_changed {
            return (false, 0);
        }

        // check if slots 2 and 3 are dirty (for the clear bitmap)
        let mut clear_bitmap_dirty = 0;
        for (slot, bit) in [(2, 1 << 0), (3, 1 << 1)] {
            if texture_dirty.check_range(slot << 8, 256) {
                clear_bitmap_dirty |= bit;
            }
        }

        let free = &mut self.free;
        self.cache.retain(|_, entry| {
            let [texels, blocks] = &entry.texture;
            let changed = (texture_changed
                && (texels.changed(&texture_dirty, &gpu.vram_flat_texture)
                    || blocks.changed(&texture_dirty, &gpu.vram_flat_texture)))
                || (pal_changed && entry.palette.changed(&pal_dirty, &gpu.vram_flat_tex_pal));
            if changed {
                free[entry.size_class].push(entry.storage);
            }
            !changed
        });
        (true, clear_bitmap_dirty)
    }

    /// The array texture and its layer with a texture, whose format must not be
    /// 0 (none).
    pub fn get(&mut self, tex_param: u32, pal_base: u32, gpu: &Gpu) -> (L::Handle, u32) {
        let (handle, layer, _) = self.get_with_variant(tex_param, pal_base, gpu);
        (handle, layer)
    }

    /// [`Self::get`], and the texture's `LastVariant` for the compute renderer
    /// to remember which of its variants used it last.
    pub fn get_with_variant(
        &mut self,
        tex_param: u32,
        pal_base: u32,
        gpu: &Gpu,
    ) -> (L::Handle, u32, &mut u32) {
        // remove sampling and texcoord gen params
        let tex_param = tex_param & !0xC00F_0000;
        let fmt = (tex_param >> 26) & 0x7;
        let mut key = u64::from(tex_param);
        if fmt != 7 {
            key |= u64::from(pal_base) << 32;
            if fmt == 5 {
                key &= !(1 << 29);
            }
        }
        if self.cache.contains_key(&key) {
            let entry = self.cache.get_mut(&key).unwrap_or_else(|| unreachable!());
            return (entry.storage.handle, entry.storage.layer, &mut entry.last_variant);
        }

        // apparently a new texture
        let size = (texture_width(tex_param), texture_height(tex_param));
        let texels = size.0.wrapping_mul(size.1);
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(texels as usize, 0);

        let addr = (tex_param & 0xFFFF) << 3;
        let vram = &gpu.vram_flat_texture;
        let mut palette = Source::default();
        let mut blocks = Source::default();
        let texture_size = match fmt {
            7 => {
                decode_bitmap(&mut buffer, addr, gpu);
                texels << 1
            }
            5 => {
                let slot1 = if addr >= 0x40000 { 0x30000 } else { 0x20000 };
                let aux = ((addr & 0x1FFFC) >> 1).wrapping_add(slot1);
                let pal_addr = pal_base << 4;
                blocks = Source::new(aux, texels >> 3, vram);
                palette = Source::new(pal_addr & 0x1_FFFF, 0x10000, &gpu.vram_flat_tex_pal);
                decode_compressed(size, &mut buffer, (addr, aux, pal_addr), gpu);
                texels >> 2
            }
            _ => {
                let (bits, colors) = match fmt {
                    1 => (8, 32), // A3I5
                    6 => (8, 8),  // A5I3
                    2 => (2, 4),
                    3 => (4, 16),
                    _ => (8, 256),
                };
                let pal_addr = if fmt == 2 { pal_base << 3 } else { pal_base << 4 } & 0x1_FFFF;
                palette = Source::new(pal_addr, colors << 1, &gpu.vram_flat_tex_pal);
                match fmt {
                    1 => decode_translucent(&mut buffer, addr, pal_addr, 5, gpu),
                    6 => decode_translucent(&mut buffer, addr, pal_addr, 3, gpu),
                    _ => {
                        let color0 = tex_param & (1 << 29) != 0;
                        decode_paletted(&mut buffer, addr, pal_addr, bits, color0, gpu);
                    }
                }
                texels.wrapping_mul(bits) >> 3
            }
        };
        let texture = [Source::new(addr, texture_size, vram), blocks];

        let size_class = ((tex_param >> 20) & 0x3F) as usize;
        let storage = self.storage(size_class, size);
        self.loader.upload(storage.handle, size.0, size.1, storage.layer, &buffer);
        self.buffer = buffer;

        let entry = Entry { texture, palette, size_class, storage, last_variant: 0 };
        let entry = self.cache.entry(key).insert_entry(entry).into_mut();
        (storage.handle, storage.layer, &mut entry.last_variant)
    }

    /// A layer not in use.
    fn storage(&mut self, size_class: usize, (width, height): (u32, u32)) -> Layer<L::Handle> {
        let free = &mut self.free[size_class];
        if let Some(layer) = free.pop() {
            return layer;
        }
        // allocate new array texture: 8 MiB, up to 64 layers
        let size_shift = width.trailing_zeros().wrapping_add(height.trailing_zeros());
        let layers = (1_u32 << 21).wrapping_shr(size_shift).min(64);
        let handle = self.loader.generate(width, height, layers);
        self.arrays.push(handle);
        free.extend((1..layers).map(|layer| Layer { handle, layer }));
        Layer { handle, layer: 0 }
    }

    pub fn reset(&mut self) {
        for array in self.arrays.drain(..) {
            self.loader.delete(array);
        }
        self.free.iter_mut().for_each(Vec::clear);
        self.cache.clear();
    }
}

impl<L: TexLoader> Drop for Texcache<L> {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    #[derive(Default)]
    struct TestLoader {
        uploads: Vec<(u32, u32, Vec<u32>)>,
        arrays: u32,
    }

    impl TexLoader for TestLoader {
        type Handle = u32;

        fn generate(&mut self, _: u32, _: u32, _: u32) -> u32 {
            self.arrays = self.arrays.wrapping_add(1);
            self.arrays
        }
        fn upload(&mut self, handle: u32, _: u32, _: u32, layer: u32, texels: &[u32]) {
            self.uploads.push((handle, layer, texels.to_vec()));
        }
        fn delete(&mut self, _: u32) {}
    }

    #[test]
    fn colors() {
        assert_eq!(rgb5_to_rgb6(0x7FFF), 0x3F_3F3F);
        assert_eq!(rgb5_to_rgb6(1 | 16 << 10), 0x21_0003);
        assert_eq!(mix(0x801F, 0x8000, 5, 3, 3), 0x8013);
        assert_eq!(mix(0x7C00, 0x03FF, 1, 1, 1), 0x8000 | 0xF << 10 | 0xF << 5 | 0xF);
    }

    /// An 8x8 texture with 16 colors at 0, its palette at 0x10.
    const PARAM: u32 = 3 << 26 | 1 << 29;

    #[test]
    fn textures_live_until_their_vram_changes() {
        let mut nds = Nds::new_for_test();
        let gpu = &mut nds.gpu;
        gpu.map_vram(0, 0x80);
        gpu.arm9_write_vram(0x0680_0000, 0x0000_0021_u32);
        gpu.map_vram(0, 0x83); // texture slot 0
        gpu.map_vram(4, 0x80);
        gpu.arm9_write_vram(0x0688_0010, 0x7FFF_0000_u32);
        gpu.arm9_write_vram(0x0688_0014, 0x0000_001F_u32);
        gpu.map_vram(4, 0x83); // texture palette

        let mut cache = Texcache::new(TestLoader::default());
        assert!(cache.update(gpu).0);
        assert_eq!(cache.get(PARAM, 1, gpu), (1, 0));
        let texels = &cache.loader.uploads[0].2;
        assert_eq!(texels[..3], [OPAQUE | 0x3F_3F3F, OPAQUE | 0x3F, 0]);
        assert_eq!(texels.len(), 64);

        assert_eq!(cache.update(gpu), (false, 0));
        assert_eq!(cache.get(PARAM | 0xF << 16, 1, gpu), (1, 0), "repeat flags do not matter");
        assert_eq!(cache.loader.uploads.len(), 1);

        // elsewhere, then in the texture
        for (addr, uploads) in [(0x0680_0100, 1), (0x0680_0002, 2)] {
            gpu.map_vram(0, 0x80);
            gpu.arm9_write_vram(addr, 0x2222_u16);
            gpu.map_vram(0, 0x83);
            assert_eq!(cache.update(gpu), (true, 0));
            assert_eq!(cache.get(PARAM, 1, gpu).0, 1);
            assert_eq!(cache.loader.uploads.len(), uploads);
        }
    }
}
