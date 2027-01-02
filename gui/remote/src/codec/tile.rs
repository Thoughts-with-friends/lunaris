//! The 16×16 tile grid, and the coder that squeezes one tile.
//!
//! A tile is the unit of everything here: the unit the encoder decides to send,
//! the unit a datagram carries whole, and the unit the decoder paints. Nothing
//! larger is ever a unit — that is what lets a datagram stand on its own.

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// The side of a tile, in pixels.
///
/// 16 is the usual compromise: small enough that a moving sprite dirties only
/// the tiles it touches, large enough that the 4-byte per-tile record does not
/// dominate. It also divides both screen dimensions exactly at every internal
/// resolution, so there are no partial tiles to special-case.
pub const TILE: usize = 16;

/// Pixels in one tile.
pub const TILE_PIXELS: usize = TILE * TILE;

/// The highest internal resolution the host's OpenGL renderers draw at.
pub const MAX_SCALE: usize = 16;

/// One tile's pixels, flattened row by row.
pub type Pixels = [u16; TILE_PIXELS];

/// The tile grid of one screen at an internal resolution.
///
/// Tiles are numbered left to right, then top to bottom. A screen at the
/// highest resolution has 49 152 of them, so an index always fits the `u16` of
/// a tile record; which screen it is on is said once per datagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    scale: usize,
}

impl Grid {
    /// The DS's own 256×192.
    pub const NATIVE: Self = Self { scale: 1 };

    /// The grid at `scale` times the DS's resolution, if that is one the host
    /// can draw at.
    #[must_use]
    pub const fn new(scale: usize) -> Option<Self> {
        if scale >= 1 && scale <= MAX_SCALE { Some(Self { scale }) } else { None }
    }

    /// The grid of a screen of `pixels` pixels, if that is a whole
    /// resolution's worth.
    #[must_use]
    pub fn of_screen(pixels: usize) -> Option<Self> {
        (1..=MAX_SCALE)
            .find(|scale| SCREEN_WIDTH * SCREEN_HEIGHT * scale * scale == pixels)
            .map(|scale| Self { scale })
    }

    /// How many times the DS's resolution this is.
    #[must_use]
    pub const fn scale(self) -> usize {
        self.scale
    }

    /// One screen's width.
    #[must_use]
    pub const fn width(self) -> usize {
        SCREEN_WIDTH * self.scale
    }

    /// One screen's height.
    #[must_use]
    pub const fn height(self) -> usize {
        SCREEN_HEIGHT * self.scale
    }

    /// Pixels in one screen.
    #[must_use]
    pub const fn screen_pixels(self) -> usize {
        self.width() * self.height()
    }

    /// Tiles in one screen.
    #[must_use]
    pub const fn tiles(self) -> usize {
        self.screen_pixels() / TILE_PIXELS
    }

    /// Where tile `index` starts in one screen's pixels.
    #[must_use]
    pub const fn origin(self, index: usize) -> usize {
        let tiles_x = self.width() / TILE;
        let ty = index / tiles_x;
        let tx = index % tiles_x;
        ty * TILE * self.width() + tx * TILE
    }

    /// Whether tile `index` differs between two screens.
    #[must_use]
    pub fn differs(self, a: &[u16], b: &[u16], index: usize) -> bool {
        let origin = self.origin(index);
        (0..TILE).any(|row| {
            let at = origin + row * self.width();
            a[at..at + TILE] != b[at..at + TILE]
        })
    }

    /// Copy one tile out of a screen into a flat scratch buffer.
    pub fn gather(self, screen: &[u16], index: usize, out: &mut Pixels) {
        let origin = self.origin(index);
        for row in 0..TILE {
            let at = origin + row * self.width();
            out[row * TILE..(row + 1) * TILE].copy_from_slice(&screen[at..at + TILE]);
        }
    }

    /// Write one tile back into a screen.
    pub fn scatter(self, screen: &mut [u16], index: usize, tile: &Pixels) {
        let origin = self.origin(index);
        for row in 0..TILE {
            let at = origin + row * self.width();
            screen[at..at + TILE].copy_from_slice(&tile[row * TILE..(row + 1) * TILE]);
        }
    }
}

/// The largest run a single token can express.
const MAX_RUN: usize = 129;
/// The most literals a single token can introduce.
const MAX_LITERAL: usize = 128;

/// The most bytes one coded tile can occupy.
///
/// Two over raw, which is what makes [`pack`] safe to use unconditionally
/// rather than needing a "store this one raw instead" fallback.
pub const MAX_CODED: usize = TILE_PIXELS * 2 + 2;

/// PackBits-style run/literal coding over 16-bit pixels.
///
/// A token below `0x80` introduces `token + 1` literal pixels; a token at or
/// above it repeats the single pixel that follows `token - 0x80 + 2` times.
pub fn pack(tile: &Pixels, out: &mut Vec<u8>) {
    let mut at = 0;
    while at < TILE_PIXELS {
        // How far the pixel at `at` repeats.
        let mut run = 1;
        while at + run < TILE_PIXELS && tile[at + run] == tile[at] && run < MAX_RUN {
            run += 1;
        }
        if run >= 2 {
            out.push(0x80 | (run - 2) as u8);
            out.extend_from_slice(&tile[at].to_le_bytes());
            at += run;
            continue;
        }
        // No run here, so gather literals until one starts. A run of two costs
        // the same as two literals, so literals end only on a run of three.
        let start = at;
        while at < TILE_PIXELS && at - start < MAX_LITERAL {
            let ahead = TILE_PIXELS - at;
            if ahead >= 3 && tile[at] == tile[at + 1] && tile[at] == tile[at + 2] {
                break;
            }
            at += 1;
        }
        out.push((at - start - 1) as u8);
        for pixel in &tile[start..at] {
            out.extend_from_slice(&pixel.to_le_bytes());
        }
    }
}

/// Undo [`pack`], returning how many bytes were consumed.
///
/// `None` for anything malformed. A datagram from a different version — or from
/// nowhere in particular, since a UDP port takes whatever is sent to it — must
/// be refused rather than trusted with an index.
#[must_use]
pub fn unpack(bytes: &[u8], out: &mut Pixels) -> Option<usize> {
    let mut read = 0;
    let mut written = 0;
    while written < TILE_PIXELS {
        let token = *bytes.get(read)?;
        read += 1;
        if token & 0x80 == 0 {
            let count = usize::from(token) + 1;
            if written + count > TILE_PIXELS || read + count * 2 > bytes.len() {
                return None;
            }
            for slot in &mut out[written..written + count] {
                *slot = u16::from_le_bytes([bytes[read], bytes[read + 1]]);
                read += 2;
            }
            written += count;
        } else {
            let count = usize::from(token & 0x7F) + 2;
            if written + count > TILE_PIXELS || read + 2 > bytes.len() {
                return None;
            }
            let pixel = u16::from_le_bytes([bytes[read], bytes[read + 1]]);
            read += 2;
            out[written..written + count].fill(pixel);
            written += count;
        }
    }
    Some(read)
}

#[cfg(test)]
mod tests {
    use super::{Grid, MAX_CODED, MAX_SCALE, Pixels, TILE, TILE_PIXELS, pack, unpack};

    #[test]
    fn a_tile_round_trips_whatever_is_in_it() {
        let cases: [Pixels; 3] = [
            // Flat: the case the run coder is for.
            [0x1234; TILE_PIXELS],
            // Alternating: the case that must not be *worse* than raw.
            std::array::from_fn(|i| if i % 2 == 0 { 0xFFFF } else { 0 }),
            // Pseudo-random: the worst case.
            std::array::from_fn(|i| (i as u16).wrapping_mul(40_503)),
        ];
        for tile in cases {
            let mut packed = Vec::new();
            pack(&tile, &mut packed);
            let mut back = [0u16; TILE_PIXELS];
            let used = unpack(&packed, &mut back).expect("a well-formed tile");
            assert_eq!(used, packed.len());
            assert_eq!(back, tile);
            assert!(packed.len() <= MAX_CODED, "a tile coded to {} bytes", packed.len());
        }
    }

    #[test]
    fn a_flat_tile_costs_almost_nothing() {
        let mut packed = Vec::new();
        pack(&[0x07E0; TILE_PIXELS], &mut packed);
        assert!(packed.len() <= 8, "a flat tile coded to {} bytes", packed.len());
    }

    #[test]
    fn a_malformed_tile_is_refused_rather_than_trusted() {
        let mut packed = Vec::new();
        pack(&[0x1234; TILE_PIXELS], &mut packed);
        let mut back = [0u16; TILE_PIXELS];
        assert!(unpack(&packed[..packed.len() - 1], &mut back).is_none(), "truncated");
        assert!(unpack(&[], &mut back).is_none(), "empty");
        assert!(unpack(&[0x7F, 0, 0], &mut back).is_none(), "a token promising too much");
    }

    /// The grid must address every pixel exactly once, or the rolling refresh
    /// would leave a stripe of the screen permanently stale.
    #[test]
    fn the_tile_grid_covers_the_screen_exactly_at_every_resolution() {
        for scale in [1, 2, 3, 5] {
            let grid = Grid::new(scale).unwrap();
            let mut seen = vec![0u8; grid.screen_pixels()];
            for index in 0..grid.tiles() {
                let origin = grid.origin(index);
                for row in 0..TILE {
                    for column in 0..TILE {
                        seen[origin + row * grid.width() + column] += 1;
                    }
                }
            }
            assert!(
                seen.iter().all(|count| *count == 1),
                "the {scale}x grid overlaps or leaves gaps"
            );
        }
    }

    #[test]
    fn a_screen_says_its_own_resolution() {
        assert_eq!(Grid::of_screen(256 * 192), Some(Grid::NATIVE));
        assert_eq!(Grid::of_screen(1024 * 768).map(Grid::scale), Some(4));
        assert_eq!(Grid::of_screen(1000), None);
        assert!(Grid::new(0).is_none() && Grid::new(MAX_SCALE + 1).is_none());
        let largest = Grid::new(MAX_SCALE).unwrap();
        assert!(largest.tiles() <= usize::from(u16::MAX) + 1, "an index must fit a tile record");
    }
}
