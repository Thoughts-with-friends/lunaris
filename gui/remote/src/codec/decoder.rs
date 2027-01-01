//! Datagrams in, picture out — in any order, with any of them missing.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{
    FRAME_PIXELS, SCREEN_HEIGHT, SCREEN_WIDTH,
    colour::from_565,
    tile::{self, TILE_COUNT},
    wire,
};

/// Rebuilds the picture from whatever datagrams arrive.
///
/// Every datagram stands alone, so this has no notion of a frame being
/// complete: it paints the tiles it is given and the picture is that much more
/// correct. What is lost is repainted by the host's rolling refresh within one
/// refresh period.
///
/// # Showing a frame with its sound
///
/// Sound is buffered before it is heard, so a picture shown on arrival runs
/// ahead of it. [`Self::take_screens_at`] is told which moment of the host's
/// media clock is being heard and holds newer pictures back until then. That
/// also evens out the network's jitter.
pub struct Decoder {
    pixels: Vec<u16>,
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
    pixels: Vec<u16>,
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
        Self {
            pixels: vec![0; FRAME_PIXELS],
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
        let Some((seq, tiles)) = wire::read_video_header(bytes) else {
            self.malformed += 1;
            return false;
        };
        if self.is_stale(seq) {
            self.reordered += 1;
            return false;
        }
        if seq != self.newest_seq {
            self.hold_finished();
            self.begin(seq);
        }
        self.paint(&bytes[wire::VIDEO_HEADER..], tiles)
    }

    fn fragment(&mut self, bytes: &[u8]) -> bool {
        let Some(&screen) = bytes.get(9) else {
            return false;
        };
        let seq = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
        if self.is_stale(seq) || screen > 1 {
            return false;
        }
        let screen = usize::from(screen);
        if seq != self.newest_seq {
            // Before the pixels change: completing a picture writes over them.
            self.hold_finished();
        }
        let start = screen * SCREEN_WIDTH * SCREEN_HEIGHT;
        let Some(complete) = self.pictures[screen].push(
            seq,
            bytes,
            &mut self.pixels[start..start + SCREEN_WIDTH * SCREEN_HEIGHT],
        ) else {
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

    /// Paint the tile records in `body`, refusing the whole datagram if any of
    /// them is malformed.
    fn paint(&mut self, body: &[u8], tiles: u16) -> bool {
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
            if index >= TILE_COUNT || at + length > body.len() {
                self.malformed += 1;
                return false;
            }
            let Some(used) = tile::unpack(&body[at..at + length], &mut scratch) else {
                self.malformed += 1;
                return false;
            };
            debug_assert_eq!(used, length, "a tile's coded length must match its record");
            tile::scatter(&mut self.pixels, index, &scratch);
            self.tiles_applied += 1;
            at += length;
        }
        self.dirty = tiles > 0;
        self.dirty
    }

    /// Take the picture, if anything has been painted since the last call.
    ///
    /// Handed back in the framebuffer's own `0x00RRGGBB`, so the front end's
    /// existing conversion and upscaling work on it unchanged.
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
fn to_screens(pixels: &[u16]) -> [Vec<u32>; 2] {
    let (top, bottom) = pixels.split_at(SCREEN_WIDTH * SCREEN_HEIGHT);
    [top, bottom].map(|screen| screen.iter().map(|p| from_565(*p)).collect())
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

    #[test]
    fn a_foreign_datagram_is_refused() {
        let mut decoder = Decoder::new();
        assert!(!decoder.apply(b"not ours"));
        assert!(!decoder.apply(&[]));
        // Right magic, wrong kind.
        assert!(!decoder.apply(b"MRD1\x04rubbish"));
        // Right magic and kind, no room for the header.
        assert!(!decoder.apply(b"MRD1\x02"));
        assert_eq!(decoder.refused().1, 4, "all four should count as malformed");
    }

    /// A tile record claiming more bytes than the datagram holds must be
    /// refused rather than indexed with.
    #[test]
    fn an_overlong_tile_record_is_refused() {
        let mut datagram = crate::wire::begin_video(1);
        datagram.extend_from_slice(&0u16.to_le_bytes());
        datagram.extend_from_slice(&9999u16.to_le_bytes());
        crate::wire::finish_video(&mut datagram, 1);
        let mut decoder = Decoder::new();
        assert!(!decoder.apply(&datagram));
    }
}
