//! The machine both consoles run on.
//!
//! It streams the second console out and takes the remote player's controls
//! back. The guest thread also services the encrypted save channel.

use std::{
    io,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    RemoteStats, Tuning,
    audio::Downsampler,
    control::{ControlServer, Pending},
    encoder::{Encoder, Pacer},
    session::{self, Session},
    wire::{self, Input},
};

/// How many sample pairs one audio datagram carries.
///
/// 240 pairs is 10 ms at the default 24 kHz transport rate, so a lost datagram
/// is a 10 ms gap — a click rather than a dropout — and the datagram stays well
/// inside the MTU.
const AUDIO_CHUNK_PAIRS: usize = 240;

/// The host end of a Remote Desktop session.
pub struct RemoteHost {
    session: Arc<Session>,
    video: Arc<Mutex<Video>>,
    wake: std::sync::mpsc::SyncSender<()>,
    audio: Mutex<Downsampler>,
    tuning: Mutex<Tuning>,
    control: ControlServer,
    finishing: AtomicBool,
}

#[derive(Default)]
struct Frame {
    top: Vec<u32>,
    bottom: Vec<u32>,
    /// When it was drawn, on the media clock.
    stamp: u32,
}

struct Video {
    pacer: Pacer,
    latest: Frame,
    pending: bool,
    refresh_period: u8,
}

// Keep a single replaceable frame, like shocora's StreamTap. Only the
// worker advances the codec reference, so overwritten frames cost no deltas.
fn stream_video(
    session: Arc<Session>,
    video: Arc<Mutex<Video>>,
    wake: std::sync::mpsc::Receiver<()>,
    refresh_period: u8,
    jpeg: bool,
) {
    let mut encoder = Encoder::new(refresh_period);
    let mut datagrams = Vec::new();
    let mut frame = Frame::default();
    let counters = &session.counters;
    while wake.recv().is_ok() {
        {
            let mut slot = video.lock().unwrap_or_else(|e| e.into_inner());
            if !slot.pending {
                continue;
            }
            std::mem::swap(&mut frame, &mut slot.latest);
            slot.pending = false;
            encoder.set_refresh_period(slot.refresh_period);
        }
        let cost =
            encoder.encode_stream(&frame.top, &frame.bottom, frame.stamp, &mut datagrams, jpeg);
        for datagram in &datagrams {
            if session.send(datagram) {
                counters.bump(&counters.video_datagrams, 1);
                counters.bump(&counters.video_bytes, datagram.len() as u64);
            }
        }
        let mut slot = video.lock().unwrap_or_else(|e| e.into_inner());
        slot.pacer.observe(cost.bytes);
        counters.bump(&counters.frames, 1);
        counters.set(&counters.last_frame_tiles, cost.tiles as u64);
        counters.set(&counters.last_frame_bytes, cost.bytes as u64);
        counters.set(&counters.video_millifps, (slot.pacer.frames_per_second() * 1000.0) as u64);
    }
}

impl RemoteHost {
    pub fn request_finish(&self) {
        self.finishing.store(true, Ordering::Release);
    }
    pub fn finishing(&self) -> bool {
        self.finishing.load(Ordering::Acquire)
    }
    pub fn control_connected(&self) -> bool {
        self.control.connected()
    }
    pub fn control_ended(&self) -> bool {
        self.control.ended()
    }

    /// Bind `bind_addr` and wait for one client, until `cancel` is set.
    ///
    /// Blocks, so the caller runs it off the UI thread.
    ///
    /// # Errors
    /// If the port cannot be bound, the socket fails while waiting, or
    /// `cancel` is set.
    pub fn accept(bind_addr: SocketAddr, tuning: Tuning, cancel: &AtomicBool) -> io::Result<Self> {
        Self::accept_with_key(bind_addr, tuning, cancel, crate::control::new_key()?)
    }

    /// Accept a stream using a persistent identity for save transfers.
    pub fn accept_with_key(
        bind_addr: SocketAddr,
        mut tuning: Tuning,
        cancel: &AtomicBool,
        key: [u8; 32],
    ) -> io::Result<Self> {
        tuning.normalize();
        // The previous receive and ping threads can still own the port briefly.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let socket = loop {
            match UdpSocket::bind(bind_addr) {
                Ok(socket) => break socket,
                Err(e)
                    if e.kind() == io::ErrorKind::AddrInUse
                        && std::time::Instant::now() < deadline =>
                {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(session::cancelled());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => return Err(e),
            }
        };
        let control_addr = SocketAddr::new(bind_addr.ip(), socket.local_addr()?.port());
        let (client, jpeg) = session::accept_stream(&socket, cancel)?;
        let control = ControlServer::start_with_key(control_addr, client.ip(), key)?;
        let session = Session::start(socket, client, tuning)?;
        let video = Arc::new(Mutex::new(Video {
            pacer: Pacer::new(&tuning),
            latest: Frame::default(),
            pending: false,
            refresh_period: tuning.refresh_period,
        }));
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        let worker = video.clone();
        let link = session.clone();
        std::thread::Builder::new()
            .name("remote-video".into())
            .spawn(move || stream_video(link, worker, receiver, tuning.refresh_period, jpeg))
            .inspect_err(|_| session.shutdown.store(true, Ordering::Relaxed))?;
        Ok(Self {
            session,
            video,
            wake,
            audio: Mutex::new(Downsampler::new()),
            tuning: Mutex::new(tuning),
            control,
            finishing: AtomicBool::new(false),
        })
    }

    /// Apply changed settings to the running session (not the port). Cheap
    /// when nothing changed, so it may be called every repaint.
    pub fn set_tuning(&self, mut tuning: Tuning) {
        tuning.normalize();
        let mut current = self.tuning.lock().unwrap_or_else(|e| e.into_inner());
        if *current == tuning {
            return;
        }
        *current = tuning;
        drop(current);
        self.session.set_tuning(&tuning);
        let mut video = self.video.lock().unwrap_or_else(|e| e.into_inner());
        video.pacer = Pacer::new(&tuning);
        video.refresh_period = tuning.refresh_period;
    }

    /// Offer one frame to the stream.
    ///
    /// Both screens at the internal resolution they were drawn at, which the
    /// client learns from the datagrams; see [`Input::render`] for how it asks
    /// for one.
    ///
    /// Called from the streamed console's own thread for **every** emulated
    /// frame; whether it is encoded is decided here by [`Pacer`]. Doing this on
    /// the UI thread would spend the other console's frame time on it, which is
    /// exactly the frame rate loss Remote Desktop exists to remove.
    ///
    /// A skipped frame costs nothing and delays nothing: its changes simply
    /// accumulate into the next frame that is sent.
    pub fn send_frame(&self, top: &[u32], bottom: &[u32]) {
        let counters = &self.session.counters;
        let mut video = self.video.lock().unwrap_or_else(|e| e.into_inner());
        if !video.pacer.due() {
            counters.bump(&counters.frames_skipped, 1);
            return;
        }

        if video.pending {
            counters.bump(&counters.frames_skipped, 1);
        }
        video.latest.top.clear();
        video.latest.top.extend_from_slice(top);
        video.latest.bottom.clear();
        video.latest.bottom.extend_from_slice(bottom);
        video.latest.stamp = self.session.media_now();
        video.pending = true;
        drop(video);
        let _ = self.wake.try_send(());
    }

    /// Put a frame's worth of the console's sound on the wire.
    ///
    /// `samples` is interleaved stereo `i16` at the console's own rate. It is
    /// decimated to [`Tuning::audio_rate`] on the way out and resampled back up
    /// by the client — see [`crate::audio`] for why that is where the quality
    /// is kept.
    pub fn send_audio(&self, samples: &[i16]) {
        self.send_audio_at(samples, crate::CONSOLE_SAMPLE_RATE);
    }

    /// [`Self::send_audio`] for a console whose sound is at `rate` Hz.
    pub fn send_audio_at(&self, samples: &[i16], rate: u32) {
        let tuning = *self.tuning.lock().unwrap_or_else(|e| e.into_inner());
        if !tuning.audio || samples.is_empty() {
            return;
        }
        let mut reduced = Vec::with_capacity(samples.len());
        self.audio.lock().unwrap_or_else(|e| e.into_inner()).run(
            samples,
            rate,
            tuning.audio_rate,
            &mut reduced,
        );

        let counters = &self.session.counters;
        // Anything past the lag limit is dropped here rather than sent: a
        // datagram that arrives too late to play is bandwidth spent making the
        // sound later still.
        let limit = tuning.audio_backlog_pairs() * 2;
        let reduced = if reduced.len() > limit {
            counters.bump(&counters.audio_dropped, (reduced.len() - limit) as u64 / 2);
            &reduced[reduced.len() - limit..]
        } else {
            &reduced[..]
        };

        // The batch ends now; each datagram ends that much earlier.
        let now = self.session.media_now();
        let mut left = reduced.len() / 2;
        for chunk in reduced.chunks(AUDIO_CHUNK_PAIRS * 2) {
            left -= chunk.len() / 2;
            let ahead = left as u64 * 10_000 / u64::from(tuning.audio_rate);
            let datagram =
                wire::encode_audio(now.wrapping_sub(ahead as u32), tuning.audio_rate, chunk);
            if self.session.send(&datagram) {
                counters.bump(&counters.audio_pairs, chunk.len() as u64 / 2);
            }
        }
    }

    /// The remote player's current controls.
    ///
    /// Read afresh before **each** emulated frame rather than once per batch:
    /// a console catching up on several frames at once would otherwise apply
    /// one stale sample to all of them, which is felt as the stylus lagging
    /// behind the finger.
    #[must_use]
    pub fn input(&self) -> Input {
        self.session.input()
    }

    /// The client's next save / savestate request, for the streamed
    /// console's thread to carry out and answer.
    #[must_use]
    pub fn take_request(&self) -> Option<Pending> {
        self.control.take()
    }

    /// The address this end is bound to.
    ///
    /// # Errors
    /// If the socket cannot report it.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.session.local_addr()
    }

    /// The client that connected.
    #[must_use]
    pub fn remote_addr(&self) -> SocketAddr {
        self.session.remote
    }

    /// What the session is doing, for the diagnostics pane.
    #[must_use]
    pub fn stats(&self) -> RemoteStats {
        self.session.stats()
    }
}

impl Drop for RemoteHost {
    fn drop(&mut self) {
        self.session.shutdown.store(true, Ordering::Relaxed);
    }
}
