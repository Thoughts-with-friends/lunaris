//! Independent JPEG pictures for fast motion. Each screen has one bounded
//! assembly buffer. Missing fragments expire when a newer picture arrives.
use std::io::Cursor;

use image::{
    ExtendedColorType, ImageDecoder,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
};

use crate::{
    MAX_DATAGRAM, colour,
    tile::Grid,
    wire::{self, Kind},
};

// Prefix, sequence, screen index, scale, fragment index, total JPEG length.
const HEADER: usize = wire::PREFIX + 4 + 1 + 1 + 2 + 4;
const CHUNK: usize = MAX_DATAGRAM - HEADER;
/// The largest picture assembled: far past any 16x screen at quality 75, and
/// small enough that a forged length cannot make the client allocate much.
const MAX_LEN: usize = 32 << 20;

/// Which frame a fragment is of, and of which screen at which resolution.
pub(super) fn read_header(packet: &[u8]) -> Option<(u32, u8, Grid)> {
    let header = packet.get(..HEADER)?;
    let seq = u32::from_le_bytes(header[5..9].try_into().ok()?);
    let grid = Grid::new(usize::from(header[10]))?;
    Some((seq, header[9], grid))
}

pub(super) fn encode(
    pixels: &[u32],
    grid: Grid,
    screen: usize,
    seq: u32,
    out: &mut Vec<Vec<u8>>,
) -> Option<usize> {
    if pixels.len() != grid.screen_pixels() {
        return None;
    }
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for p in pixels {
        rgb.extend_from_slice(&p.to_be_bytes()[1..]);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode(&rgb, grid.width() as u32, grid.height() as u32, ExtendedColorType::Rgb8)
        .ok()?;
    if jpeg.len() > MAX_LEN {
        return None;
    }
    let len = u32::try_from(jpeg.len()).ok()?;
    for (index, chunk) in jpeg.chunks(CHUNK).enumerate() {
        let mut packet = wire::header(Kind::Jpeg);
        packet.extend_from_slice(&seq.to_le_bytes());
        packet.push(screen as u8);
        packet.push(grid.scale() as u8);
        packet.extend_from_slice(&(index as u16).to_le_bytes());
        packet.extend_from_slice(&len.to_le_bytes());
        packet.extend_from_slice(chunk);
        out.push(packet);
    }
    Some(jpeg.len() + HEADER * jpeg.len().div_ceil(CHUNK))
}

#[derive(Default)]
pub(super) struct Picture {
    seq: Option<u32>,
    data: Vec<u8>,
    /// One bit a fragment.
    received: Vec<u64>,
    count: usize,
}

impl Picture {
    /// Take one fragment; `pixels` is the screen at `grid`'s size. A valid
    /// fragment may leave a picture incomplete.
    pub(super) fn push(
        &mut self,
        seq: u32,
        grid: Grid,
        packet: &[u8],
        pixels: &mut [u16],
    ) -> Option<bool> {
        let header = packet.get(..HEADER)?;
        let index = usize::from(u16::from_le_bytes([header[11], header[12]]));
        let len = u32::from_le_bytes(header[13..17].try_into().ok()?) as usize;
        let start = index * CHUNK;
        if len > MAX_LEN || start >= len || packet.len() != HEADER + CHUNK.min(len - start) {
            return None;
        }
        if self.seq.is_some_and(|last| seq.wrapping_sub(last) > u32::MAX / 2) {
            return None;
        }
        let fragments = len.div_ceil(CHUNK);
        if self.seq != Some(seq) {
            self.seq = Some(seq);
            self.count = 0;
            self.data.resize(len, 0);
            self.received.clear();
            self.received.resize(fragments.div_ceil(64), 0);
        }
        let (word, bit) = (index / 64, 1u64 << (index % 64));
        if self.data.len() != len || self.received.get(word)? & bit != 0 {
            return None;
        }
        self.data[start..len.min(start + CHUNK)].copy_from_slice(&packet[HEADER..]);
        self.received[word] |= bit;
        self.count += 1;
        if self.count != fragments {
            return Some(false);
        }
        let decoder = JpegDecoder::new(Cursor::new(&self.data)).ok()?;
        let size = (grid.width() as u32, grid.height() as u32);
        if decoder.dimensions() != size
            || decoder.color_type() != image::ColorType::Rgb8
            || pixels.len() != grid.screen_pixels()
        {
            return None;
        }
        let mut rgb = vec![0; grid.screen_pixels() * 3];
        decoder.read_image(&mut rgb).ok()?;
        for (dst, src) in pixels.iter_mut().zip(rgb.as_chunks::<3>().0) {
            *dst = colour::to_565(u32::from_be_bytes([0, src[0], src[1], src[2]]));
        }
        Some(true)
    }
}
