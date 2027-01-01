//! `Platform.h`: what the core asks of the frontend. Logging goes through
//! `logging.rs` instead.

use crate::spi_firmware::Firmware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Unspecified, not necessarily an error.
    Unknown,
    /// An external call to `Nds::stop`.
    External,
    /// It tried to enter GBA mode, which melonDS does not support.
    GbaModeNotSupported,
    /// An error in the emulated console.
    BadExceptionRegion,
    /// The console shut itself down normally.
    PowerOff,
}

/// Keys of accessories in the GBA slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddonKey {
    GuitarGripGreen,
    GuitarGripRed,
    GuitarGripYellow,
    GuitarGripBlue,
}

/// What the DS Motion Pak measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionQuery {
    /// along the x axis of the DS, positive to the right
    AccelerationX,
    /// positive to the top of the DS
    AccelerationY,
    /// positive from the bottom of the DS towards the player
    AccelerationZ,
    RotationX,
    RotationY,
    RotationZ,
}

/// `Platform::AACDecoder`: an AAC decoder context, for the DSi DSP HLE.
/// Dropping it is `AAC_DeInit`.
pub trait AacDecoder {
    /// `AAC_Configure`: new parameters (sampling frequency, channels).
    fn configure(&mut self, frequency: i32, channels: i32) -> bool;

    /// `AAC_DecodeFrame`: one raw AAC frame, without any ADIF or ADTS
    /// headers, into interleaved 16-bit samples.
    fn decode_frame(&mut self, input: &[u8], output: &mut [i16]) -> bool;
}

/// The frontend's callbacks; every method defaults to doing nothing.
#[allow(unused_variables)]
pub trait Platform {
    /// No more frames should be requested.
    fn signal_stop(&mut self, reason: StopReason) {}

    /// The console changed its clock.
    fn write_date_time(&mut self, date_time: DateTime) {}

    /// The console changed its firmware, at `offset` or after it.
    fn write_firmware(&mut self, firmware: &Firmware, offset: usize) {}

    /// The cartridge changed `len` bytes of its save memory from `offset` on.
    fn write_nds_save(&mut self, save: &[u8], offset: usize, len: usize) {}

    /// The same for the GBA cartridge.
    fn write_gba_save(&mut self, save: &[u8], offset: usize, len: usize) {}

    // Local multiplayer. Packet type: DS-style TX header (12 bytes) +
    // original 802.11 frame. Received ones go to the start of `data`; their
    // length is returned, 0 for none, with their timestamp.

    fn mp_begin(&mut self) {}
    fn mp_end(&mut self) {}
    fn mp_send_packet(&mut self, data: &[u8], timestamp: u64) {}
    fn mp_recv_packet(&mut self, data: &mut [u8]) -> (usize, u64) {
        (0, 0)
    }
    fn mp_send_cmd(&mut self, data: &[u8], timestamp: u64) {}
    /// `data` is empty if this console had nothing to reply.
    fn mp_send_reply(&mut self, data: &[u8], timestamp: u64, aid: u16) {}
    fn mp_send_ack(&mut self, data: &[u8], timestamp: u64) {}
    /// `None` if the host is gone.
    fn mp_recv_host_packet(&mut self, data: &mut [u8]) -> Option<(usize, u64)> {
        Some((0, 0))
    }
    /// Fills 1024 bytes of `data` for each client, from client 1 on. Returns
    /// which of those in `aid_mask` replied.
    fn mp_recv_replies(&mut self, data: &mut [u8], timestamp: u64, aid_mask: u16) -> u16 {
        0
    }

    /// Sends an Ethernet frame to the network.
    fn net_send_packet(&mut self, data: &[u8]) {}
    /// The length of the received Ethernet frame, 0 for none.
    fn net_recv_packet(&mut self, data: &mut [u8]) -> usize {
        0
    }

    fn addon_key_down(&mut self, key: AddonKey) -> bool {
        false
    }
    /// Starts rumbling for `len` ms.
    fn addon_rumble_start(&mut self, len: u32) {}
    fn addon_rumble_stop(&mut self) {}
    /// Accelerations in m/s², rotations in rad/s.
    fn addon_motion_query(&mut self, query: MotionQuery) -> f32 {
        0.0
    }

    fn mic_start(&mut self) {}
    fn mic_stop(&mut self) {}

    /// Fills `data` from its start, returning the number of samples there were.
    fn mic_read_input(&mut self, data: &mut [i16]) -> usize {
        0
    }

    /// DSi: camera `num` (0 outer, 1 inner) starts sending frames.
    fn camera_start(&mut self, num: u32) {}
    fn camera_stop(&mut self, num: u32) {}
    /// Fills `frame` with a `width`×`height` picture, as YUYV words of two pixels each
    /// if `yuv`, otherwise as 0xRRGGBB words.
    fn camera_capture_frame(
        &mut self,
        num: u32,
        frame: &mut [u32],
        width: u32,
        height: u32,
        yuv: bool,
    ) {
    }

    /// `AAC_Init`: a decoder context, or `None` if there is none.
    fn aac_init(&mut self) -> Option<Box<dyn AacDecoder>> {
        None
    }
}

/// A platform that ignores everything.
pub struct NullPlatform;

impl Platform for NullPlatform {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}
