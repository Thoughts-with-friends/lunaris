//! Datagrams in, picture out — in any order, with any of them missing.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{
    colour::from_565,
    tile::{self, Grid},
    wire,
};

/// Rebuilds the picture from whatever datagrams arrive.
///
/// Every datagram stands alone, so this has no notion of a frame being
/// complete: it paints the tiles it is given and the picture is that much more
/// correct. What is lost is repainted by the host's rolling refresh within one
/// refresh period.
///
/// The picture is at whatever internal resolution the host drew it at, which
/// every datagram names; a change of resolution starts a fresh picture.
///
/// # Showing a frame with its sound
///
/// Sound is buffered before it is heard, so a picture shown on arrival runs
/// ahead of it. [`Self::take_screens_at`] is told which moment of the host's
/// media clock is being heard and holds newer pictures back until then. That
/// also evens out the network's jitter.
pub struct Decoder {
    grid: Grid,
    /// Both screens, in RGB565.
    pixels: [Vec<u16>; 2],
    pictures: [super::jpeg::Picture; 2],
    /// The newest frame any applied tile came from. Tiles from older frames are
    /// refused, so a datagram that overtook another cannot paint stale pixels
    /// over fresh ones.
    newest_seq: u32,
    /// When the first datagram of `newest_seq` arrived.
    newest_arrived: Instant,
    /// Finished pictures whose sound is not being heard yet, oldest first.
    held: VecDeque<Held>,
    /// Set whenever a tile is applied, so the front end only rebuilds its
    /// textures when there is something new to show.
    dirty: bool,
    /// How many distinct frames have contributed, for the statistics pane.
    pub frames_seen: u64,
    tiles_applied: u64,
    reordered: u64,
    malformed: u64,
}

/// A picture waiting for its sound.
struct Held {
    seq: u32,
    arrived: Instant,
    pixels: [Vec<u16>; 2],
}

/// The longest a picture waits for its sound. Past this the sound is missing
/// rather than late, and the picture goes on without it.
const MAX_HOLD: Duration = Duration::from_millis(150);

/// The most pictures held: [`MAX_HOLD`] at 60 fps, and some room.
const MAX_HELD: usize = 12;

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    #[must_use]
    pub fn new() -> Self {
        let screen = || vec![0; Grid::NATIVE.screen_pixels()];
        Self {
            grid: Grid::NATIVE,
            pixels: [screen(), screen()],
            pictures: Default::default(),
            newest_seq: 0,
            newest_arrived: Instant::now(),
            held: VecDeque::new(),
            dirty: false,
            frames_seen: 0,
            tiles_applied: 0,
            reordered: 0,
            malformed: 0,
        }
    }

    /// Apply one video datagram, reporting whether anything was painted.
    pub fn apply(&mut self, bytes: &[u8]) -> bool {
        if wire::kind_of(bytes) == Some(wire::Kind::Jpeg) {
            return self.fragment(bytes);
        }
        let header = wire::read_video_header(bytes);
        let Some((header, grid)) = header
            .and_then(|header| Some((header, Grid::new(usize::from(header.scale))?)))
            .filter(|(header, _)| header.screen <= 1)
        else {
            self.malformed += 1;
            return false;
        };
        if self.is_stale(header.seq) {
            self.reordered += 1;
            return false;
        }
        if header.seq != self.newest_seq {
            self.hold_finished();
            self.begin(header.seq);
        }
        self.resize(grid);
        let body = &bytes[wire::VIDEO_HEADER..];
        self.paint(usize::from(header.screen), body, header.tiles)
    }

    fn fragment(&mut self, bytes: &[u8]) -> bool {
        let Some((seq, screen, grid)) = super::jpeg::read_header(bytes) else {
            self.malformed += 1;
            return false;
        };
        if self.is_stale(seq) || screen > 1 {
            return false;
        }
        let screen = usize::from(screen);
        if seq != self.newest_seq {
            // Before the pixels change: completing a picture writes over them.
            self.hold_finished();
        }
        self.resize(grid);
        let Some(complete) = self.pictures[screen].push(seq, grid, bytes, &mut self.pixels[screen])
        else {
            self.malformed += 1;
            return false;
        };
        if complete {
            if self.newest_seq != seq {
                self.begin(seq);
            }
            self.dirty = true;
        }
        true
    }

    /// Make the picture `grid`'s size, starting it afresh (black) if that is
    /// a change. What was on screen was kept by [`Self::hold_finished`].
    fn resize(&mut self, grid: Grid) {
        if grid == self.grid {
            return;
        }
        self.grid = grid;
        for screen in &mut self.pixels {
            screen.clear();
            screen.resize(grid.screen_pixels(), 0);
        }
    }

    /// Count `seq` as the newest frame.
    fn begin(&mut self, seq: u32) {
        self.frames_seen += 1;
        self.newest_seq = seq;
        self.newest_arrived = Instant::now();
    }

    /// Keep the current picture for [`Self::take_screens_at`] before a newer
    /// frame paints over it, unless it was shown already.
    fn hold_finished(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        if self.held.len() >= MAX_HELD {
            self.held.pop_front();
        }
        self.held.push_back(Held {
            seq: self.newest_seq,
            arrived: self.newest_arrived,
            pixels: self.pixels.clone(),
        });
    }

    /// Whether `seq` names a frame older than what is already on screen.
    ///
    /// `wrapping_sub` rather than `<`, so a sequence that has passed
    /// `u32::MAX` reads as newer rather than as four billion frames of history.
    fn is_stale(&self, seq: u32) -> bool {
        self.newest_seq != 0 && seq.wrapping_sub(self.newest_seq) > u32::MAX / 2
    }

    /// Paint the tile records in `body` onto `screen`, refusing the whole
    /// datagram if any of them is malformed.
    fn paint(&mut self, screen: usize, body: &[u8], tiles: u16) -> bool {
        let mut scratch = [0u16; tile::TILE_PIXELS];
        let mut at = 0;
        for _ in 0..tiles {
            if at + 4 > body.len() {
                self.malformed += 1;
                return false;
            }
            let index = usize::from(u16::from_le_bytes([body[at], body[at + 1]]));
            let length = usize::from(u16::from_le_bytes([body[at + 2], body[at + 3]]));
            at += 4;
            if index >= self.grid.tiles() || at + length > body.len() {
                self.malformed += 1;
                return false;
            }
            let Some(used) = tile::unpack(&body[at..at + length], &mut scratch) else {
                self.malformed += 1;
                return false;
            };
            debug_assert_eq!(used, length, "a tile's coded length must match its record");
            self.grid.scatter(&mut self.pixels[screen], index, &scratch);
            self.tiles_applied += 1;
            at += length;
        }
        self.dirty = tiles > 0;
        self.dirty
    }

    /// Take the picture, if anything has been painted since the last call.
    ///
    /// Handed back in the framebuffer's own `0x00RRGGBB`, so the front end's
    /// existing conversion and upscaling work on it unchanged. Each screen is
    /// at the host's internal resolution: [`Grid::of_screen`] reads it back.
    pub fn take_screens(&mut self) -> Option<[Vec<u32>; 2]> {
        self.take_screens_at(None)
    }

    /// The newest picture due by `heard`, the media-clock moment now being
    /// heard; `None` (no sound to follow) means whatever is newest.
    pub fn take_screens_at(&mut self, heard: Option<u32>) -> Option<[Vec<u32>; 2]> {
        let due = |seq: u32, arrived: Instant| {
            heard.is_none_or(|heard| heard.wrapping_sub(seq) <= u32::MAX / 2)
                || arrived.elapsed() >= MAX_HOLD
        };
        if self.dirty && due(self.newest_seq, self.newest_arrived) {
            self.dirty = false;
            self.held.clear();
            return Some(to_screens(&self.pixels));
        }
        let mut show = None;
        while self.held.front().is_some_and(|held| due(held.seq, held.arrived)) {
            show = self.held.pop_front();
        }
        show.map(|held| to_screens(&held.pixels))
    }

    /// Datagrams refused as out of order, and as malformed.
    ///
    /// The session counts every refusal into its own `discarded` total; this
    /// splits that in two, which only the decoder's own tests need.
    #[cfg(test)]
    #[must_use]
    pub const fn refused(&self) -> (u64, u64) {
        (self.reordered, self.malformed)
    }
}

/// Both screens in the framebuffer's format.
fn to_screens(pixels: &[Vec<u16>; 2]) -> [Vec<u32>; 2] {
    pixels.each_ref().map(|screen| screen.iter().map(|p| from_565(*p)).collect())
}

#[cfg(test)]
mod tests {
    use super::{Decoder, MAX_HOLD};
    use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, encoder::Encoder};

    /// A decoder that received one flat frame per `(seq, colour)`.
    fn received(frames: &[(u32, u32)], jpeg: bool) -> Decoder {
        let mut encoder = Encoder::new(8);
        let mut decoder = Decoder::new();
        let mut out = Vec::new();
        for &(seq, colour) in frames {
            let screen = vec![colour; SCREEN_WIDTH * SCREEN_HEIGHT];
            encoder.encode_stream(&screen, &screen, seq, &mut out, jpeg);
            for datagram in &out {
                assert!(decoder.apply(datagram));
            }
        }
        decoder
    }

    #[test]
    fn a_picture_waits_until_its_sound_is_heard() {
        let (black, white) = (0, 0x00FF_FFFF);
        for jpeg in [false, true] {
            let mut decoder = received(&[(100, black), (200, white), (300, black)], jpeg);
            assert!(decoder.take_screens_at(Some(99)).is_none(), "nothing is due yet");
            assert_eq!(decoder.take_screens_at(Some(100)).unwrap()[0][0], black);
            assert!(decoder.take_screens_at(Some(199)).is_none(), "shown once");
            assert!(decoder.take_screens_at(Some(250)).unwrap()[1][0] > 0x00F0_0000);
            assert_eq!(decoder.take_screens_at(Some(300)).unwrap()[1][0] >> 20, 0);
            assert!(decoder.take_screens_at(Some(400)).is_none());
        }
    }

    #[test]
    fn late_pictures_are_skipped_and_no_sound_means_no_wait() {
        let mut decoder = received(&[(1, 0), (2, 0), (3, 0x00FF_FFFF)], false);
        assert!(decoder.take_screens_at(None).unwrap()[0][0] > 0);
        assert!(decoder.take_screens_at(None).is_none(), "the older ones are dropped");
    }

    #[test]
    fn a_picture_does_not_wait_forever_for_lost_sound() {
        let mut decoder = received(&[(100, 0), (200, 0)], false);
        assert!(decoder.take_screens_at(Some(1)).is_none());
        std::thread::sleep(MAX_HOLD);
        assert!(decoder.take_screens_at(Some(1)).is_some());
    }

    /// The media clock wraps; a frame just past the wrap is newer, not older.
    #[test]
    fn the_media_clock_may_wrap() {
        let mut decoder = received(&[(u32::MAX, 0), (5, 0)], false);
        assert!(decoder.take_screens_at(Some(u32::MAX - 1)).is_none());
        assert!(decoder.take_screens_at(Some(1)).is_some());
        assert!(decoder.take_screens_at(Some(1)).is_none());
        assert!(decoder.take_screens_at(Some(5)).is_some());
    }

    /// The host changed resolution: the client's picture follows it, and the
    /// picture from before is still shown at its own size.
    #[test]
    fn the_picture_follows_the_hosts_resolution() {
        let mut encoder = Encoder::new(8);
        let mut decoder = Decoder::new();
        let mut out = Vec::new();
        let small = vec![0x00FF_0000; SCREEN_WIDTH * SCREEN_HEIGHT];
        encoder.encode_stream(&small, &small, 1, &mut out, false);
        out.iter().for_each(|datagram| assert!(decoder.apply(datagram)));
        let large = vec![0x0000_FF00; crate::tile::Grid::new(3).unwrap().screen_pixels()];
        for jpeg in [false, true] {
            encoder.encode_stream(&large, &large, if jpeg { 3 } else { 2 }, &mut out, jpeg);
            out.iter().for_each(|datagram| assert!(decoder.apply(datagram)));
        }
        let first = decoder.take_screens_at(Some(1)).unwrap();
        assert_eq!(first[1].len(), small.len());
        let last = decoder.take_screens_at(Some(3)).unwrap();
        assert_eq!(last[0].len(), large.len());
        assert!(last[0][0] & 0x0000_FF00 > 0x0000_F000);
    }

    #[test]
    fn a_foreign_datagram_is_refused() {
        let mut decoder = Decoder::new();
        assert!(!decoder.apply(b"not ours"));
        assert!(!decoder.apply(&[]));
        // Right magic, wrong kind.
        assert!(!decoder.apply(b"MRD2\x04rubbish"));
        // Right magic and kind, no room for the header.
        assert!(!decoder.apply(b"MRD2\x02"));
        assert_eq!(decoder.refused().1, 4, "all four should count as malformed");
    }

    /// A tile record claiming more bytes than the datagram holds must be
    /// refused rather than indexed with.
    #[test]
    fn an_overlong_tile_record_is_refused() {
        let mut datagram = crate::wire::begin_video(1, 1, 0);
        datagram.extend_from_slice(&0u16.to_le_bytes());
        datagram.extend_from_slice(&9999u16.to_le_bytes());
        crate::wire::finish_video(&mut datagram, 1);
        let mut decoder = Decoder::new();
        assert!(!decoder.apply(&datagram));
    }
}
