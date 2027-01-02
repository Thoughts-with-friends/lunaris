//! The machine that only displays: no cart, no save, no emulation.

use std::{
    io,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    RemoteStats, Tuning,
    control::{self, Request},
    session::{self, Session},
    wire,
};

/// The client end of a Remote Desktop session.
pub struct RemoteClient {
    session: Arc<Session>,
}

impl RemoteClient {
    /// Bind `bind_addr`, announce to `host_addr`, and wait for its welcome —
    /// for as long as it takes, until `cancel` is set.
    ///
    /// # Errors
    /// If the port cannot be bound, the socket fails, or `cancel` is set.
    pub fn connect(
        bind_addr: SocketAddr,
        host_addr: SocketAddr,
        mut tuning: Tuning,
        cancel: &AtomicBool,
    ) -> io::Result<Self> {
        tuning.normalize();
        let socket = UdpSocket::bind(bind_addr)?;
        session::exchange_hello(&socket, host_addr, cancel)?;
        Ok(Self { session: Session::start(socket, host_addr, tuning)? })
    }

    /// Send this repaint's controls.
    ///
    /// Called at the **start** of a repaint, before any decoding — see
    /// `crate::app`'s client path for why that ordering is worth several
    /// milliseconds of felt latency. Sent every repaint whatever the player is
    /// doing, because the state is whole rather than differential; see
    /// [`wire::Input`]. `render` is how this end would like the picture
    /// drawn; see [`wire::Render`].
    pub fn send_input(&self, keys: u32, touch: Option<(u16, u16)>, render: wire::Render) {
        let seq = self.session.next_seq();
        let datagram = wire::encode_input(wire::Input { keys, touch, seq, render });
        if self.session.send(&datagram) {
            let counters = &self.session.counters;
            counters.bump(&counters.inputs, 1);
        }
    }

    /// The newest picture, if anything has been painted since the last call.
    pub fn take_screens(&self) -> Option<[Vec<u32>; 2]> {
        self.session.take_screens()
    }

    /// The newest picture whose sound is being heard.
    ///
    /// `unplayed` is how much of the sound taken so far the caller has not
    /// played yet. Pictures go through at once while no sound arrives.
    pub fn take_screens_with_sound(&self, unplayed: std::time::Duration) -> Option<[Vec<u32>; 2]> {
        self.session.take_screens_with_sound(unplayed)
    }

    /// Apply changed settings to the running session (not the port).
    pub fn set_tuning(&self, mut tuning: Tuning) {
        tuning.normalize();
        // The rate shown is the host's, learned from its datagrams.
        tuning.audio_rate = self.stats().audio_rate;
        self.session.set_tuning(&tuning);
    }

    /// Everything waiting to be played, and the rate it is at.
    ///
    /// The rate is the host's transport rate, not the console's: the caller
    /// hands both to [`crate::audio::Audio::push_at`], whose resampler does the
    /// upsampling on the way to the sound card.
    pub fn take_audio(&self) -> (Vec<i16>, u32) {
        self.session.take_audio()
    }

    /// Asks the host to carry `request` out on the streamed console, and
    /// waits for it (blocks: run it off the UI thread).
    ///
    /// # Errors
    /// If the host cannot be reached or refuses (its message).
    pub fn request(&self, request: &Request) -> Result<Vec<u8>, String> {
        control::request(self.session.remote, request)
            .map_err(|e| format!("Cannot reach the host: {e}"))?
    }

    /// The address this end is bound to.
    ///
    /// # Errors
    /// If the socket cannot report it.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.session.local_addr()
    }

    /// The host this end is watching.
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

impl Drop for RemoteClient {
    fn drop(&mut self) {
        self.session.shutdown.store(true, Ordering::Relaxed);
    }
}
