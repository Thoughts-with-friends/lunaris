//! The datagram layouts, in one place.
//!
//! Every datagram starts with [`MAGIC`] and a [`Kind`]. Nothing here allocates
//! a header of its own or reads a field by hand — a layout that is written down
//! twice is a layout that will disagree with itself.

use crate::MAX_DATAGRAM;

/// Identifies this protocol's datagrams.
///
/// The digit is the protocol's version: a peer of another version reads as
/// nobody at all rather than as garbled pictures.
pub const MAGIC: &[u8; 4] = b"MRD2";

/// `MAGIC` plus the kind byte, which every datagram begins with.
pub const PREFIX: usize = 5;

/// What a datagram is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Client announcing itself.
    Hello = 0,
    /// Host accepting.
    Welcome = 1,
    /// Some of a frame's tiles. Independently applicable.
    Video = 2,
    /// A run of interleaved stereo samples, at the rate named in its header.
    Audio = 3,
    /// The remote player's buttons and stylus, as a whole state.
    Input = 4,
    /// Latency probe, carrying the sender's wall clock in microseconds.
    Ping = 5,
    /// Latency probe echo, carrying the `Ping`'s value untouched.
    Pong = 6,
    /// "Are you ready?" — sent outside any session by a machine that has not
    /// joined yet, carrying its wall clock like a `Ping`. See [`crate::probe`].
    Probe = 7,
    /// The answer to a `Probe`: its stamp, then one [`PeerState`] byte.
    ProbeReply = 8,
    Jpeg = 9,
}

impl Kind {
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Hello),
            1 => Some(Self::Welcome),
            2 => Some(Self::Video),
            3 => Some(Self::Audio),
            4 => Some(Self::Input),
            5 => Some(Self::Ping),
            6 => Some(Self::Pong),
            7 => Some(Self::Probe),
            8 => Some(Self::ProbeReply),
            9 => Some(Self::Jpeg),
            _ => None,
        }
    }
}

/// Start a datagram of `kind`, sized so an ordinary one never reallocates.
#[must_use]
pub fn header(kind: Kind) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(MAX_DATAGRAM);
    bytes.extend_from_slice(MAGIC);
    bytes.push(kind as u8);
    bytes
}

/// Read a datagram's kind, refusing anything that is not ours.
#[must_use]
pub fn kind_of(bytes: &[u8]) -> Option<Kind> {
    (bytes.len() >= PREFIX && &bytes[..4] == MAGIC).then(|| Kind::from_wire(bytes[4])).flatten()
}

// -- the media clock ---------------------------------------------------------

/// `elapsed` in units of the host's media clock: 0.1 ms.
///
/// Every picture and every run of sound is stamped with it in its sequence
/// field, so the client can play the two together. The unit is coarse enough
/// that the wrapping comparisons hold across a pause of two days, and the
/// result is never zero, which means "nothing yet" to the decoder.
#[must_use]
pub fn media_ticks(elapsed: std::time::Duration) -> u32 {
    ((elapsed.as_micros() / 100) as u32).max(1)
}

// -- video -------------------------------------------------------------------

/// A video datagram's header: the prefix, the frame sequence, the internal
/// resolution, the screen, the tile count.
pub const VIDEO_HEADER: usize = PREFIX + 4 + 1 + 1 + 2;

/// Which frame a video datagram is of, and where its tiles go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoHeader {
    pub seq: u32,
    /// How many times the DS's resolution the frame was drawn at.
    pub scale: u8,
    /// 0 for the top screen, 1 for the bottom.
    pub screen: u8,
    pub tiles: u16,
}

/// Begin a video datagram. The tile count is filled in by [`finish_video`] once
/// it is known.
#[must_use]
pub fn begin_video(frame_seq: u32, scale: u8, screen: u8) -> Vec<u8> {
    let mut bytes = header(Kind::Video);
    bytes.extend_from_slice(&frame_seq.to_le_bytes());
    bytes.push(scale);
    bytes.push(screen);
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

/// Write the tile count into a finished video datagram.
pub fn finish_video(bytes: &mut [u8], tiles: u16) {
    bytes[11..13].copy_from_slice(&tiles.to_le_bytes());
}

/// Read a video datagram's header.
#[must_use]
pub fn read_video_header(bytes: &[u8]) -> Option<VideoHeader> {
    if bytes.len() < VIDEO_HEADER || kind_of(bytes) != Some(Kind::Video) {
        return None;
    }
    Some(VideoHeader {
        seq: u32::from_le_bytes(bytes[5..9].try_into().ok()?),
        scale: bytes[9],
        screen: bytes[10],
        tiles: u16::from_le_bytes([bytes[11], bytes[12]]),
    })
}

// -- audio -------------------------------------------------------------------

/// An audio datagram's header: the prefix, the sequence, the sample rate.
///
/// The rate travels with every datagram rather than being agreed once, so a
/// client never has to be configured to match and a host may change it
/// mid-session without a renegotiation.
pub const AUDIO_HEADER: usize = PREFIX + 4 + 4;

/// Build an audio datagram from interleaved stereo `i16` at `rate` Hz. `seq`
/// is when its last sample ends on the media clock ([`media_ticks`]).
#[must_use]
pub fn encode_audio(seq: u32, rate: u32, samples: &[i16]) -> Vec<u8> {
    let mut bytes = header(Kind::Audio);
    bytes.extend_from_slice(&seq.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// Read an audio datagram, returning its sequence, rate and samples.
#[must_use]
pub fn decode_audio(bytes: &[u8]) -> Option<(u32, u32, Vec<i16>)> {
    if bytes.len() < AUDIO_HEADER || kind_of(bytes) != Some(Kind::Audio) {
        return None;
    }
    let seq = u32::from_le_bytes(bytes[5..9].try_into().ok()?);
    let rate = u32::from_le_bytes(bytes[9..13].try_into().ok()?);
    let samples =
        bytes[AUDIO_HEADER..].as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair));
    Some((seq, rate, samples.collect()))
}

// -- input -------------------------------------------------------------------

/// The remote player's controls, as a whole state.
///
/// Sent every repaint whether or not anything changed, and never as a change.
/// Over UDP the datagram carrying "the button came up" is the one that gets
/// lost, and a differential protocol would then hold the button down for good.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Input {
    /// The DS button bitmask (`melon_core_api::keys` / `ds_common::emu_thread::key`).
    pub keys: u32,
    /// Where the stylus is, or `None` for lifted.
    pub touch: Option<(u16, u16)>,
    /// Which sample this is, so an overtaking datagram cannot un-press a
    /// button that a newer one pressed.
    pub seq: u32,
    /// How the client would like the streamed console drawn.
    pub render: Render,
}

/// What the client asks the host to draw the streamed console with: its own
/// renderer setting, carried across.
///
/// Only finished pictures cross the network, so the client's renderer and
/// internal resolution would change nothing on the client; they are a request
/// instead, and the pictures come back that large. It rides in every input
/// datagram, so a lost one costs nothing, and a client whose link cannot carry
/// the larger picture simply asks for less.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Render {
    /// melonDS's software renderer, at the DS's own 256×192.
    #[default]
    Software,
    /// The OpenGL renderer at this many times the DS's resolution.
    OpenGl(u8),
    /// The compute-shader renderer at this many times the DS's resolution.
    Compute(u8),
}

impl Render {
    /// How many times the DS's resolution this asks for, held to what the
    /// host can draw.
    #[must_use]
    pub fn scale(self) -> u8 {
        match self {
            Self::Software => 1,
            Self::OpenGl(scale) | Self::Compute(scale) => {
                scale.clamp(1, crate::tile::MAX_SCALE as u8)
            }
        }
    }

    const fn to_wire(self) -> [u8; 2] {
        match self {
            Self::Software => [0, 1],
            Self::OpenGl(scale) => [1, scale],
            Self::Compute(scale) => [2, scale],
        }
    }

    /// Anything unknown reads as the software renderer: the one every host has.
    fn from_wire([kind, scale]: [u8; 2]) -> Self {
        let scale = scale.clamp(1, crate::tile::MAX_SCALE as u8);
        match kind {
            1 => Self::OpenGl(scale),
            2 => Self::Compute(scale),
            _ => Self::Software,
        }
    }
}

/// An input datagram's length: the prefix, sequence, keys, x, y, the
/// stylus-down flag, and the [`Render`] request.
pub const INPUT_LEN: usize = PREFIX + 4 + 4 + 2 + 2 + 1 + 2;

#[must_use]
pub fn encode_input(input: Input) -> Vec<u8> {
    let mut bytes = header(Kind::Input);
    bytes.extend_from_slice(&input.seq.to_le_bytes());
    bytes.extend_from_slice(&input.keys.to_le_bytes());
    let (x, y, down) = match input.touch {
        Some((x, y)) => (x, y, 1u8),
        None => (0, 0, 0),
    };
    bytes.extend_from_slice(&x.to_le_bytes());
    bytes.extend_from_slice(&y.to_le_bytes());
    bytes.push(down);
    bytes.extend_from_slice(&input.render.to_wire());
    bytes
}

#[must_use]
pub fn decode_input(bytes: &[u8]) -> Option<Input> {
    if bytes.len() < INPUT_LEN || kind_of(bytes) != Some(Kind::Input) {
        return None;
    }
    let seq = u32::from_le_bytes(bytes[5..9].try_into().ok()?);
    let keys = u32::from_le_bytes(bytes[9..13].try_into().ok()?);
    let x = u16::from_le_bytes([bytes[13], bytes[14]]);
    let y = u16::from_le_bytes([bytes[15], bytes[16]]);
    let touch = (bytes[17] != 0).then_some((x, y));
    let render = Render::from_wire([bytes[18], bytes[19]]);
    Some(Input { keys, touch, seq, render })
}

// -- probes ------------------------------------------------------------------

/// A `Ping` carrying the sender's wall clock.
#[must_use]
pub fn encode_ping(now_micros: u64) -> Vec<u8> {
    let mut bytes = header(Kind::Ping);
    bytes.extend_from_slice(&now_micros.to_le_bytes());
    bytes
}

/// The `Pong` that answers `ping`, echoing its stamp untouched.
#[must_use]
pub fn echo_ping(ping: &[u8]) -> Vec<u8> {
    let mut bytes = header(Kind::Pong);
    bytes.extend_from_slice(&ping[PREFIX..ping.len().min(PREFIX + 8)]);
    bytes
}

/// The stamp a `Pong` is carrying back.
#[must_use]
pub fn read_pong(bytes: &[u8]) -> Option<u64> {
    (bytes.len() >= PREFIX + 8)
        .then(|| bytes[PREFIX..PREFIX + 8].try_into().ok().map(u64::from_le_bytes))
        .flatten()
}

/// What a host says about itself in a [`Kind::ProbeReply`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PeerState {
    /// Hosting and waiting for a client: joining now will succeed.
    Waiting = 0,
    /// Hosting, but already streaming to someone else.
    Busy = 1,
}

/// A `Probe` carrying the sender's wall clock.
#[must_use]
pub fn encode_probe(now_micros: u64) -> Vec<u8> {
    let mut bytes = header(Kind::Probe);
    bytes.extend_from_slice(&now_micros.to_le_bytes());
    bytes
}

/// The `ProbeReply` that answers `probe` with `state`, echoing its stamp.
#[must_use]
pub fn answer_probe(probe: &[u8], state: PeerState) -> Vec<u8> {
    let mut bytes = header(Kind::ProbeReply);
    let mut stamp = [0u8; 8];
    let carried = probe.get(PREFIX..probe.len().min(PREFIX + 8)).unwrap_or(&[]);
    stamp[..carried.len()].copy_from_slice(carried);
    bytes.extend_from_slice(&stamp);
    bytes.push(state as u8);
    bytes
}

/// The stamp and state a `ProbeReply` carries.
#[must_use]
pub fn read_probe_reply(bytes: &[u8]) -> Option<(u64, PeerState)> {
    if bytes.len() < PREFIX + 9 || kind_of(bytes) != Some(Kind::ProbeReply) {
        return None;
    }
    let stamp = u64::from_le_bytes(bytes[PREFIX..PREFIX + 8].try_into().ok()?);
    let state = match bytes[PREFIX + 8] {
        0 => PeerState::Waiting,
        1 => PeerState::Busy,
        _ => return None,
    };
    Some((stamp, state))
}

/// The sender's wall clock in microseconds, for the latency probe.
///
/// Only ever differenced against another reading **on the same machine** — a
/// `Ping` is timed by whoever sent it, from its own echo — so the two clocks do
/// not have to agree.
#[must_use]
pub fn wall_clock_micros() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_micros().min(u128::from(u64::MAX)) as u64)
}

#[cfg(test)]
mod tests {
    use super::{
        Input, Kind, PeerState, Render, answer_probe, decode_audio, decode_input, echo_ping,
        encode_audio, encode_input, encode_ping, encode_probe, kind_of, read_pong,
        read_probe_reply, read_video_header,
    };

    #[test]
    fn a_probe_reply_carries_the_stamp_and_the_state() {
        let probe = encode_probe(0xDEAD_BEEF);
        assert_eq!(kind_of(&probe), Some(Kind::Probe));
        for state in [PeerState::Waiting, PeerState::Busy] {
            assert_eq!(read_probe_reply(&answer_probe(&probe, state)), Some((0xDEAD_BEEF, state)));
        }
        assert_eq!(read_probe_reply(&encode_ping(1)), None, "a ping is not a reply");
    }

    /// A lifted stylus that decoded as `Some((0, 0))` would drag the pointer to
    /// the corner of the screen every time the player let go.
    #[test]
    fn input_round_trips_including_a_lifted_stylus() {
        for input in [
            Input { keys: 0, touch: None, seq: 1, render: Render::Software },
            Input { keys: 0x3FF, touch: Some((128, 96)), seq: 2, render: Render::OpenGl(6) },
            Input { keys: 1, touch: Some((0, 0)), seq: u32::MAX, render: Render::Compute(16) },
        ] {
            assert_eq!(decode_input(&encode_input(input)), Some(input));
        }
        assert!(decode_input(b"MRD2\x04short").is_none());
    }

    /// The rate has to survive, or the client resamples against the wrong
    /// number and everything is pitched.
    #[test]
    fn audio_round_trips_with_its_rate() {
        let samples: Vec<i16> = (0..64).map(|i| i * 100 - 3_200).collect();
        let (seq, rate, back) =
            decode_audio(&encode_audio(7, 24_000, &samples)).expect("valid audio");
        assert_eq!(seq, 7);
        assert_eq!(rate, 24_000);
        assert_eq!(back, samples);
    }

    /// A request from a peer that asks for more than any host draws is held
    /// to the most there is, not refused.
    #[test]
    fn a_render_request_is_held_to_what_a_host_draws() {
        let mut datagram = encode_input(Input { render: Render::OpenGl(200), ..Input::default() });
        assert_eq!(decode_input(&datagram).unwrap().render, Render::OpenGl(16));
        let at = datagram.len() - 2;
        datagram[at] = 9;
        assert_eq!(decode_input(&datagram).unwrap().render, Render::Software, "an unknown kind");
        assert_eq!(Render::Compute(0).scale(), 1);
    }

    #[test]
    fn a_video_header_round_trips() {
        let mut datagram = super::begin_video(7, 4, 1);
        super::finish_video(&mut datagram, 300);
        let header = read_video_header(&datagram).unwrap();
        assert_eq!((header.seq, header.scale, header.screen, header.tiles), (7, 4, 1, 300));
    }

    #[test]
    fn a_ping_comes_back_with_its_stamp_untouched() {
        let ping = encode_ping(0x0123_4567_89AB_CDEF);
        let pong = echo_ping(&ping);
        assert_eq!(kind_of(&pong), Some(Kind::Pong));
        assert_eq!(read_pong(&pong), Some(0x0123_4567_89AB_CDEF));
    }

    #[test]
    fn a_foreign_or_truncated_datagram_is_refused() {
        assert!(kind_of(b"nope").is_none());
        assert!(kind_of(&[]).is_none());
        assert!(kind_of(b"MRD2\x7F").is_none(), "an unknown kind");
        assert!(read_video_header(b"MRD2\x02").is_none());
        assert!(decode_audio(b"MRD2\x03tiny").is_none());
        // Right length, wrong kind.
        assert!(decode_input(&encode_audio(1, 24_000, &[0; 8])).is_none());
    }
}
