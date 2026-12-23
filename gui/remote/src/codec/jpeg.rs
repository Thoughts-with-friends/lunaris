//! Independent JPEG pictures for fast motion. Each screen has one bounded
//! assembly buffer. Missing fragments expire when a newer picture arrives.
use std::io::Cursor;

use image::{
    ExtendedColorType, ImageDecoder,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
};

use crate::{
    MAX_DATAGRAM, SCREEN_HEIGHT, SCREEN_WIDTH, colour,
    wire::{self, Kind},
};

const PIXELS: usize = SCREEN_WIDTH * SCREEN_HEIGHT;
const SIZE: (u32, u32) = (SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
// Prefix, sequence, screen index, fragment index, total JPEG length.
const HEADER: usize = wire::PREFIX + 8;
const CHUNK: usize = MAX_DATAGRAM - HEADER;

pub(super) fn encode(
    pixels: &[u32],
    screen: usize,
    seq: u32,
    out: &mut Vec<Vec<u8>>,
) -> Option<usize> {
    if pixels.len() != PIXELS {
        return None;
    }
    let mut rgb = Vec::with_capacity(PIXELS * 3);
    for p in pixels {
        rgb.extend_from_slice(&p.to_be_bytes()[1..]);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode(&rgb, SIZE.0, SIZE.1, ExtendedColorType::Rgb8)
        .ok()?;
    let len = u16::try_from(jpeg.len()).ok()?;
    for (index, chunk) in jpeg.chunks(CHUNK).enumerate() {
        let mut packet = wire::header(Kind::Jpeg);
        packet.extend_from_slice(&seq.to_le_bytes());
        packet.push(screen as u8);
        packet.push(index as u8);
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
    received: u64,
}

impl Picture {
    // A valid fragment may leave a picture incomplete.
    pub(super) fn push(&mut self, seq: u32, packet: &[u8], pixels: &mut [u16]) -> Option<bool> {
        let header = packet.get(..HEADER)?;
        let index = usize::from(header[10]);
        let len = usize::from(u16::from_le_bytes([header[11], header[12]]));
        let start = index * CHUNK;
        if start >= len || packet.len() != HEADER + CHUNK.min(len - start) {
            return None;
        }
        if self.seq.is_some_and(|last| seq.wrapping_sub(last) > u32::MAX / 2) {
            return None;
        }
        if self.seq != Some(seq) {
            self.seq = Some(seq);
            self.received = 0;
            self.data.resize(len, 0);
        }
        if self.data.len() != len || self.received & (1 << index) != 0 {
            return None;
        }
        self.data[start..len.min(start + CHUNK)].copy_from_slice(&packet[HEADER..]);
        self.received |= 1 << index;
        if self.received.count_ones() as usize != len.div_ceil(CHUNK) {
            return Some(false);
        }
        let decoder = JpegDecoder::new(Cursor::new(&self.data)).ok()?;
        if decoder.dimensions() != SIZE || decoder.color_type() != image::ColorType::Rgb8 {
            return None;
        }
        let mut rgb = vec![0; PIXELS * 3];
        decoder.read_image(&mut rgb).ok()?;
        for (dst, src) in pixels.iter_mut().zip(rgb.as_chunks::<3>().0) {
            *dst = colour::to_565(u32::from_be_bytes([0, src[0], src[1], src[2]]));
        }
        Some(true)
    }
}
