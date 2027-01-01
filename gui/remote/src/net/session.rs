//! The socket, the threads that keep it fed, and the state both ends share.

use std::{
    collections::VecDeque,
    io,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    MAX_DATAGRAM, RemoteStats, Tuning,
    decoder::Decoder,
    stats::Counters,
    wire::{self, Input, Kind, PeerState},
};

/// How often each end pings the other, in wall time. Also the pace at which a
/// joining client repeats its `HELLO` while the host is not up yet.
pub(crate) const PING_INTERVAL: Duration = Duration::from_millis(500);

/// Sound waiting to be played, and the rate it arrived at.
#[derive(Default)]
pub struct AudioQueue {
    pub samples: VecDeque<i16>,
    /// The rate the host is sending at, taken from the newest datagram. The
    /// client resamples from this rather than assuming the console's rate —
    /// see [`crate::audio`].
    pub rate: u32,
    /// Where the newest sample ends on the host's media clock.
    end: u32,
    /// `end` as of the last batch taken to be played, and when that was.
    taken: Option<(u32, Instant)>,
}

/// How long after the last sound pictures still follow it. Longer without any
/// (sound switched off, the host paused) and they are shown on arrival.
const SOUND_GONE: Duration = Duration::from_millis(500);

/// What both ends share.
///
/// One struct for both, because a host and a client differ only in which
/// fields they happen to use: the receive loop, the probe answering, and the
/// counters are identical. `input` is only read by a host and `audio` and
/// `decoder` only by a client, which costs an unused mutex each and saves the
/// whole thing being written twice.
pub struct Session {
    socket: UdpSocket,
    pub remote: SocketAddr,
    pub counters: Counters,
    pub shutdown: Arc<AtomicBool>,
    /// When the session began; what [`Counters::last_pong_us`] counts from.
    epoch: Instant,
    /// The newest controls the remote player sent — host side.
    input: Mutex<Input>,
    /// Sound waiting to be played — client side.
    audio: Mutex<AudioQueue>,
    /// The picture being rebuilt — client side.
    decoder: Mutex<Decoder>,
    /// How many sample pairs may wait before the oldest are dropped.
    audio_backlog_pairs: AtomicUsize,
    /// Sequence for outgoing input.
    out_seq: AtomicU32,
    /// The newest input sequence accepted, so an overtaking datagram cannot
    /// un-press a button a newer one pressed.
    input_seq: AtomicU32,
}

impl Session {
    /// Bind the threads that keep `socket` serviced.
    ///
    /// **Both** ends ping. Each one's readiness display is "has the other end
    /// answered me lately", and only the end that sent a ping can time the
    /// answer to it.
    pub fn start(socket: UdpSocket, remote: SocketAddr, tuning: Tuning) -> io::Result<Arc<Self>> {
        // Short enough that shutdown is prompt, long enough that an idle link
        // is not a spin loop.
        socket.set_read_timeout(Some(Duration::from_millis(50)))?;
        let session = Arc::new(Self {
            socket,
            remote,
            counters: Counters::default(),
            shutdown: Arc::new(AtomicBool::new(false)),
            epoch: Instant::now(),
            input: Mutex::new(Input::default()),
            audio: Mutex::new(AudioQueue::default()),
            decoder: Mutex::new(Decoder::new()),
            audio_backlog_pairs: AtomicUsize::new(tuning.audio_backlog_pairs()),
            out_seq: AtomicU32::new(1),
            input_seq: AtomicU32::new(0),
        });
        session.set_tuning(&tuning);

        spawn("lunaris-remote-rx", &session, Session::receive_loop)?;
        spawn("lunaris-remote-ping", &session, Session::probe_loop)?;
        Ok(session)
    }

    /// Apply the settings that may change while the session runs.
    pub fn set_tuning(&self, tuning: &Tuning) {
        self.audio_backlog_pairs.store(tuning.audio_backlog_pairs(), Ordering::Relaxed);
        self.counters.set(&self.counters.audio_rate, u64::from(tuning.audio_rate));
    }

    /// Now, on this end's media clock ([`wire::media_ticks`]).
    pub fn media_now(&self) -> u32 {
        wire::media_ticks(self.epoch.elapsed())
    }

    pub fn send(&self, bytes: &[u8]) -> bool {
        self.socket.send_to(bytes, self.remote).is_ok()
    }

    /// The next sequence number for an outgoing input datagram.
    pub fn next_seq(&self) -> u32 {
        self.out_seq.fetch_add(1, Ordering::Relaxed)
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// What the session is doing, including whether the other end is still
    /// answering.
    pub fn stats(&self) -> RemoteStats {
        self.counters.snapshot(self.epoch)
    }

    /// The remote player's current controls.
    pub fn input(&self) -> Input {
        *self.input.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The newest picture, if anything has been painted since the last call.
    pub fn take_screens(&self) -> Option<[Vec<u32>; 2]> {
        self.decoder.lock().unwrap_or_else(|e| e.into_inner()).take_screens()
    }

    /// The newest picture whose sound is being heard, given how much of what
    /// [`Self::take_audio`] handed out is still `unplayed`.
    pub fn take_screens_with_sound(&self, unplayed: Duration) -> Option<[Vec<u32>; 2]> {
        let taken = self.audio.lock().unwrap_or_else(|e| e.into_inner()).taken;
        let heard = taken
            .filter(|(_, at)| at.elapsed() < SOUND_GONE)
            .map(|(end, _)| end.wrapping_sub(wire::media_ticks(unplayed)));
        self.decoder.lock().unwrap_or_else(|e| e.into_inner()).take_screens_at(heard)
    }

    /// Everything waiting to be played, and the rate it is at.
    pub fn take_audio(&self) -> (Vec<i16>, u32) {
        let mut queue = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        if !queue.samples.is_empty() {
            queue.taken = Some((queue.end, Instant::now()));
        }
        (queue.samples.drain(..).collect(), queue.rate)
    }

    // -- the threads ---------------------------------------------------------

    fn receive_loop(&self) {
        let mut buffer = vec![0u8; MAX_DATAGRAM * 2];
        while !self.shutdown.load(Ordering::Relaxed) {
            let Ok((len, from)) = self.socket.recv_from(&mut buffer) else {
                continue;
            };
            // Someone else asking whether this host is free: it is not.
            // Answered before the sender check, because the asker is by
            // definition not the peer.
            if from != self.remote && wire::kind_of(&buffer[..len]) == Some(Kind::Probe) {
                let busy = wire::answer_probe(&buffer[..len], PeerState::Busy);
                let _ = self.socket.send_to(&busy, from);
                continue;
            }
            if from != self.remote {
                continue;
            }
            self.receive(&buffer[..len]);
        }
    }

    fn probe_loop(&self) {
        while !self.shutdown.load(Ordering::Relaxed) {
            self.send(&wire::encode_ping(wire::wall_clock_micros()));
            std::thread::sleep(PING_INTERVAL);
        }
    }

    fn receive(&self, datagram: &[u8]) {
        let counters = &self.counters;
        let Some(kind) = wire::kind_of(datagram) else {
            counters.bump(&counters.discarded, 1);
            return;
        };
        match kind {
            Kind::Video | Kind::Jpeg => self.receive_video(datagram),
            Kind::Audio => self.receive_audio(datagram),
            Kind::Input => self.receive_input(datagram),
            // Answered here rather than queued: the probe is timing the path,
            // and time spent waiting for another thread to notice it is not
            // part of the path.
            Kind::Ping => {
                self.send(&wire::echo_ping(datagram));
            }
            Kind::Pong => {
                if let Some(sent) = wire::read_pong(datagram)
                    && let Some(rtt) = wire::wall_clock_micros().checked_sub(sent)
                {
                    counters.observe_rtt(Duration::from_micros(rtt));
                }
                counters.heard_from_peer(self.epoch);
            }
            Kind::Probe => {
                self.send(&wire::answer_probe(datagram, PeerState::Busy));
            }
            Kind::Hello => {
                self.send(&wire::header(Kind::Welcome));
            }
            Kind::Welcome | Kind::ProbeReply => {}
        }
    }

    fn receive_video(&self, datagram: &[u8]) {
        let counters = &self.counters;
        let mut decoder = self.decoder.lock().unwrap_or_else(|e| e.into_inner());
        let before = decoder.frames_seen;
        if !decoder.apply(datagram) {
            counters.bump(&counters.discarded, 1);
            return;
        }
        counters.bump(&counters.video_datagrams, 1);
        counters.bump(&counters.video_bytes, datagram.len() as u64);
        if decoder.frames_seen != before {
            counters.bump(&counters.frames, 1);
        }
    }

    fn receive_audio(&self, datagram: &[u8]) {
        let counters = &self.counters;
        let Some((end, rate, samples)) = wire::decode_audio(datagram) else {
            counters.bump(&counters.discarded, 1);
            return;
        };
        let mut queue = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        queue.rate = rate;
        queue.end = end;
        queue.samples.extend(samples.iter().copied());
        // Audio that is queued is audio that is late. Trimming from the front
        // costs one audible moment; not trimming costs a sound track that
        // slides further behind the picture for as long as the session runs.
        let limit = self.audio_backlog_pairs.load(Ordering::Relaxed) * 2;
        if queue.samples.len() > limit {
            let excess = queue.samples.len() - limit;
            queue.samples.drain(..excess);
            counters.bump(&counters.audio_dropped, excess as u64 / 2);
        }
        counters.bump(&counters.audio_pairs, samples.len() as u64 / 2);
        counters.set(&counters.audio_rate, u64::from(rate));
    }

    fn receive_input(&self, datagram: &[u8]) {
        let counters = &self.counters;
        let Some(input) = wire::decode_input(datagram) else {
            counters.bump(&counters.discarded, 1);
            return;
        };
        let newest = self.input_seq.load(Ordering::Relaxed);
        if newest != 0 && input.seq.wrapping_sub(newest) > u32::MAX / 2 {
            counters.bump(&counters.discarded, 1);
            return;
        }
        self.input_seq.store(input.seq, Ordering::Relaxed);
        *self.input.lock().unwrap_or_else(|e| e.into_inner()) = input;
        counters.bump(&counters.inputs, 1);
    }
}

/// Run `body` on a named thread for as long as the session lives.
fn spawn(name: &str, session: &Arc<Session>, body: fn(&Session)) -> io::Result<()> {
    let session = Arc::clone(session);
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || body(&session))
        .map(|_| ())
        .map_err(|error| io::Error::other(format!("cannot start {name}: {error}")))
}

/// Answer a client's `HELLO` on `socket`, returning where it came from.
///
/// Blocks until one arrives or `cancel` is set, so the caller runs it off the
/// UI thread. A `Probe` arriving meanwhile is answered "waiting", which is how
/// a client that has not pressed Join yet learns that this host is ready.
///
/// # Errors
/// [`io::ErrorKind::Interrupted`] when cancelled, or the socket's own error.
pub fn accept_hello(socket: &UdpSocket, cancel: &AtomicBool) -> io::Result<SocketAddr> {
    accept_stream(socket, cancel).map(|(peer, _)| peer)
}

pub(crate) fn accept_stream(
    socket: &UdpSocket,
    cancel: &AtomicBool,
) -> io::Result<(SocketAddr, bool)> {
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut buffer = vec![0u8; MAX_DATAGRAM];
    while !cancel.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buffer) {
            Ok((len, client)) if wire::kind_of(&buffer[..len]) == Some(Kind::Hello) => {
                let welcome = wire::header(Kind::Welcome);
                // Three copies: losing the welcome costs the client its whole
                // connection attempt, and it is five bytes.
                for _ in 0..3 {
                    socket.send_to(&welcome, client)?;
                }
                return Ok((client, buffer[wire::PREFIX..len] == [Kind::Jpeg as u8]));
            }
            Ok((len, from)) if wire::kind_of(&buffer[..len]) == Some(Kind::Probe) => {
                // Best effort: a prober that has gone away is not an error.
                let _ =
                    socket.send_to(&wire::answer_probe(&buffer[..len], PeerState::Waiting), from);
            }
            Ok(_) => continue,
            Err(ref error) if would_block(error) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(cancelled())
}

/// Announce to `host` on `socket` until it answers or `cancel` is set.
///
/// Never gives up on its own: someone may press Join before the other side has
/// pressed Host, and should simply connect the moment they do. Until then the
/// UI shows the host as not ready, and Stop sets `cancel`. Repeating the
/// `HELLO` also covers a VPN dropping the first datagram after the tunnel
/// comes up.
///
/// # Errors
/// [`io::ErrorKind::Interrupted`] when cancelled, or the socket's own error.
pub fn exchange_hello(socket: &UdpSocket, host: SocketAddr, cancel: &AtomicBool) -> io::Result<()> {
    socket.set_read_timeout(Some(PING_INTERVAL))?;
    let mut hello = wire::header(Kind::Hello);
    hello.push(Kind::Jpeg as u8);
    let mut buffer = vec![0u8; MAX_DATAGRAM];
    while !cancel.load(Ordering::Relaxed) {
        socket.send_to(&hello, host)?;
        match socket.recv_from(&mut buffer) {
            Ok((len, from))
                if from == host && wire::kind_of(&buffer[..len]) == Some(Kind::Welcome) =>
            {
                return Ok(());
            }
            Ok(_) => continue,
            // Nothing listens there yet. A reset arrives at once rather than
            // after the timeout, so the wait is paid here or this would spin.
            Err(ref error) if error.kind() == io::ErrorKind::ConnectionReset => {
                std::thread::sleep(PING_INTERVAL);
            }
            Err(ref error) if would_block(error) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(cancelled())
}

/// The error a cancelled handshake returns.
#[must_use]
pub fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

/// Whether a socket error only means "nothing yet": the read timeout expiring,
/// or — on Windows, where an ICMP port-unreachable for an earlier send surfaces
/// on the *next* receive — the other end not listening yet.
pub(crate) fn would_block(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::ConnectionReset
    )
}
