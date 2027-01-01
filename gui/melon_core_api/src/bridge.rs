//! What the core asks of its platform, answered by the front end's [`Host`].
//!
//! The two differ in how they report receiving nothing:
//!
//! | `Host` returns         | the core gets          |
//! |------------------------|------------------------|
//! | `Some(n)`, n > 0       | `n` bytes              |
//! | `Some(0)`              | nothing for now        |
//! | `Some(n)`, n < 0; `None` | the host is gone, or nothing for ordinary packets |

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use melon_core::platform::{AacDecoder, Platform, StopReason};

use crate::{SharedHost, lock};

pub struct Bridge {
    host: SharedHost,
    /// White noise loudness on the mic, 0 (silence) to 100 percent.
    mic_level: Arc<AtomicU8>,
    /// The state of the noise generator, never 0.
    noise: u32,
}

impl Bridge {
    pub const fn new(host: SharedHost, mic_level: Arc<AtomicU8>) -> Self {
        Self { host, mic_level, noise: 0x9E37_79B9 }
    }

    /// xorshift32
    const fn next_noise(&mut self) -> i16 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        (self.noise >> 16) as i16
    }
}

/// melonDS's numbers for the reasons, which the front end expects.
const fn stop_reason(reason: StopReason) -> i32 {
    match reason {
        StopReason::Unknown => 0,
        StopReason::External => 1,
        StopReason::GbaModeNotSupported => 2,
        StopReason::BadExceptionRegion => 3,
        StopReason::PowerOff => 4,
    }
}

impl Platform for Bridge {
    fn signal_stop(&mut self, reason: StopReason) {
        lock(&self.host).signal_stop(stop_reason(reason));
    }

    fn aac_init(&mut self) -> Option<Box<dyn AacDecoder>> {
        Some(Box::<crate::aac::Aac>::default())
    }

    fn write_nds_save(&mut self, save: &[u8], offset: usize, len: usize) {
        lock(&self.host).write_save(save, offset as u32, len as u32);
    }

    fn mp_begin(&mut self) {
        lock(&self.host).mp_begin();
    }

    fn mp_end(&mut self) {
        lock(&self.host).mp_end();
    }

    fn mp_send_packet(&mut self, data: &[u8], timestamp: u64) {
        lock(&self.host).mp_send_packet(data, timestamp);
    }

    fn mp_recv_packet(&mut self, data: &mut [u8]) -> (usize, u64) {
        let mut timestamp = 0;
        let len = lock(&self.host).mp_recv_packet(data, 0, &mut timestamp);
        (len.and_then(|len| len.try_into().ok()).unwrap_or(0), timestamp)
    }

    fn mp_send_cmd(&mut self, data: &[u8], timestamp: u64) {
        lock(&self.host).mp_send_cmd(data, timestamp);
    }

    fn mp_send_reply(&mut self, data: &[u8], timestamp: u64, aid: u16) {
        lock(&self.host).mp_send_reply(data, timestamp, aid);
    }

    fn mp_send_ack(&mut self, data: &[u8], timestamp: u64) {
        lock(&self.host).mp_send_ack(data, timestamp);
    }

    fn mp_recv_host_packet(&mut self, data: &mut [u8]) -> Option<(usize, u64)> {
        let mut timestamp = 0;
        let len = lock(&self.host).mp_recv_host_packet(data, 0, &mut timestamp)?;
        Some((len.try_into().ok()?, timestamp))
    }

    fn mp_recv_replies(&mut self, data: &mut [u8], timestamp: u64, aid_mask: u16) -> u16 {
        lock(&self.host).mp_recv_replies(data, timestamp, timestamp, aid_mask)
    }

    fn mic_read_input(&mut self, data: &mut [i16]) -> usize {
        // There is no real microphone behind this: silence, or noise on request.
        let level = i32::from(self.mic_level.load(Ordering::Relaxed).min(100));
        if level > 0 {
            data.fill_with(|| {
                let sample = i32::from(self.next_noise()).wrapping_mul(level) / 100;
                sample as i16
            });
        } else {
            data.fill(0);
        }
        data.len()
    }
}
