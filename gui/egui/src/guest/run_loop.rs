//! The second console's thread body.
//!
//! # Flow
//!
//! ```text
//! boot (Emu::boot_mp) ─ fail ─→ report, finish
//!   │
//!   ├─ load its .mch cheats, start at the first console's frame count
//!   ▼
//! loop until Guest is dropped:
//!   1. perform queued menu commands      (orders.rs)
//!   2. paused?        → sleep 4 ms, retry
//!   3. frame step owed → run those frames now
//!   4. otherwise keep level with the first console's frame count (one
//!      frame ahead at most), or — for streams and standalone guests — run as
//!      many frames as the wall clock has earned (max 4)
//!      - input: the UI's sample, or (Remote Desktop) the remote player's,
//!        re-read before every frame
//!   5. publish the picture, drain/stream the audio, flush the save each 1 s
//! ```

use super::*;

/// Everything the thread is started with. See [`Guest::spawn`].
pub(crate) struct RunConfig<'a> {
    pub(crate) cart: Cart,
    pub(crate) mp: Client,
    pub(crate) start_frame: u32,
    pub(crate) host_frame: Arc<AtomicU32>,
    /// Whether to wait for the first console between frames.
    pub(crate) follow: bool,
    /// Present in Remote Desktop mode; see [`Guest::spawn`].
    pub(crate) stream: Option<Arc<RemoteHost>>,
    pub(crate) shared: &'a Shared,
}

/// The thread body.
pub(crate) fn run(config: RunConfig) {
    let RunConfig { cart, mp, start_frame, host_frame, follow, stream, shared } = config;
    let stream = stream.as_deref();

    let mut emu = match cart.boot(mp) {
        Ok(emu) => emu,
        Err(e) => return finish(shared, Note::new(K::GuestBootFailed, &[&e])),
    };
    // The wireless clock's epoch is the frame count, so a console joining a
    // session in progress has to start from its peer's.
    emu.nds.set_frame_count(start_frame);
    if let Ok(mut out) = shared.output.lock() {
        out.cart = Some(CartStatus::of(&emu));
    }
    shared.say(Note::new(K::GuestRunningFrom, &[&start_frame]));

    let frame_time = Duration::from_secs_f64(1.0 / FRAME_RATE);
    let mut next = Instant::now();
    let mut last_flush = Instant::now();
    // The state before the last `LoadState`, for "Undo state load".
    let mut undo: Option<Vec<u8>> = None;
    // Frames owed by `Command::FrameStep`, the only way a paused console moves.
    let mut stepping = 0u32;
    let mut saves = crate::remote_save::HostSave::default();

    while !shared.quit.load(Ordering::Relaxed) {
        if let Some(stream) = stream {
            let held = saves.held();
            let reboot = saves.service(stream, &mut emu, shared);
            if reboot || (held && !saves.held()) {
                // The first DS kept running while the client chose its save.
                emu.nds.set_frame_count(host_frame.load(Ordering::Relaxed));
                undo = None;
                if reboot && cart.cheats_enabled {
                    load_cheats(&mut emu, &cart.rom, cart.instance);
                }
                next = Instant::now();
            }
            if saves.held() {
                next = Instant::now();
                std::thread::sleep(Duration::from_millis(4));
                continue;
            }
        }
        // Between frames is the only safe point for core calls.
        if perform_commands(&mut emu, shared, &mut undo, &mut stepping, &host_frame)
            == Outcome::Stopped
        {
            return;
        }

        if shared.paused.load(Ordering::Relaxed) && stepping == 0 {
            next = Instant::now();
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }

        // A frame step runs regardless of the clock.
        if stepping > 0 {
            let step = std::mem::take(&mut stepping);
            if run_frames(&mut emu, shared, step, |_| {}) == Outcome::Stopped {
                return;
            }
            after_frames(&mut emu, shared, stream);
            next = Instant::now();
            continue;
        }

        let behind = if follow {
            frames_behind(emu.nds.frame_count(), host_frame.load(Ordering::Acquire))
        } else {
            None
        };
        let due = match behind {
            Some(behind) => {
                // The wall clock is the first console's business; this one's
                // stays current only for the day it stops following.
                next = Instant::now();
                behind.min(MAX_CATCH_UP)
            }
            None => frames_due(&mut next, frame_time),
        };
        if due == 0 && behind.is_some() {
            std::thread::sleep(FOLLOW_NAP);
            continue;
        }
        if due == 0 {
            // Ahead of the clock: wait rather than spin. Staying level with
            // the first console in *wall* time is what lets a wireless round's
            // blocking reply collection work.
            std::thread::sleep(next.saturating_duration_since(Instant::now()).min(frame_time));
            continue;
        }

        let local = shared.input.lock().map(|input| *input).unwrap_or_default();
        if let Some(stream) = stream {
            draw_as_asked(&mut emu, stream.input().render);
        }
        let outcome = match stream {
            None => {
                emu.set_input(local.keys, local.touch);
                run_frames(&mut emu, shared, due, |_| {})
            }
            // Remote Desktop: the remote player's controls are re-read before
            // every frame so a batch is not driven by one stale sample. Keys
            // from both sides are OR-ed; the stylus is the remote player's
            // alone (two pointers on one touchscreen would make it jitter).
            Some(stream) => run_frames(&mut emu, shared, due, |emu| {
                let remote = stream.input();
                emu.set_input(local.keys | remote.keys, remote.touch);
            }),
        };
        if outcome == Outcome::Stopped {
            return;
        }
        after_frames(&mut emu, shared, stream);

        if last_flush.elapsed() >= Duration::from_secs(1) {
            emu.flush_save();
            last_flush = Instant::now();
        }
    }
    emu.flush_save();
}

/// Draw as the Remote Desktop client asks: its own renderer settings, since
/// only the finished pictures reach it. A console rebooted for a save import
/// starts with the software renderer, so this puts the request back.
fn draw_as_asked(emu: &mut Emu, render: ::remote::wire::Render) {
    use melon_core_api::Renderer;
    let renderer = match render {
        ::remote::wire::Render::Software => Renderer::Software,
        ::remote::wire::Render::OpenGl(_) => Renderer::OpenGl,
        ::remote::wire::Render::Compute(_) => Renderer::Compute,
    };
    emu.set_render(renderer, u32::from(render.scale()));
}

/// How many frames the wall clock has earned since `next`, at most
/// [`MAX_CATCH_UP`]. A longer stall is forgotten rather than run as a burst,
/// which on a link would flood the other console with rounds.
fn frames_due(next: &mut Instant, frame_time: Duration) -> u32 {
    let now = Instant::now();
    let mut due = 0;
    while *next <= now && due < MAX_CATCH_UP {
        *next += frame_time;
        due += 1;
    }
    if due > 0 && *next < now {
        *next = now;
    }
    due
}

/// How many frames this console is behind the first, counting the frame the
/// first is running now as one it may run alongside; `None` when the two are
/// too far apart to be following each other (a reset, a state load), in which
/// case the wall clock paces it until they meet again.
///
/// Keeping level by frames rather than each by its own clock is what keeps the
/// wireless clocks together: both start from the frame count, and a console
/// that dropped the frames a stall owed would fall further behind its host's
/// packets with every stall — seconds behind, after a while, and a client
/// acts on its host's packets only once its own clock reaches theirs.
fn frames_behind(mine: u32, host: u32) -> Option<u32> {
    let ahead_of_host = mine.wrapping_sub(host).cast_signed();
    if ahead_of_host.unsigned_abs() > RESYNC_FRAMES {
        return None;
    }
    // The host's count is of finished frames, and it may be blocked inside the
    // next one waiting for this console's reply: that frame is owed too.
    Some(u32::try_from(1i32.saturating_sub(ahead_of_host)).unwrap_or(0))
}

/// How far apart, in frames, two consoles may be and still be following each
/// other.
const RESYNC_FRAMES: u32 = 120;

/// How long to wait for the first console to finish its frame.
const FOLLOW_NAP: Duration = Duration::from_micros(500);

/// Read this console's own `.mch` (instance `instance`'s) and install its
/// codes.
pub(super) fn load_cheats(emu: &mut Emu, rom: &Path, instance: u32) {
    let dir = crate::file::settings::instance_data_dir(instance, "cheats");
    let path = crate::file::settings::Settings::redirect(Some(&dir), rom, "mch");
    let cheats: Vec<Cheat> = crate::file::mch::load(&path)
        .unwrap_or_default()
        .iter()
        .map(crate::file::mch::Cheat::to_core)
        .collect();
    if !cheats.is_empty() {
        emu.nds.set_cheats(&cheats);
        log::info!(
            "instance{instance} loaded {} cheat codes from {}",
            cheats.len(),
            path.display()
        );
    }
}

/// Whether the run loop may carry on, or the console has stopped for good.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Continue,
    Stopped,
}

/// Report `note` and mark the console as finished, so the UI closes its window.
pub(crate) fn finish(shared: &Shared, note: Note) {
    shared.say(note);
    if let Ok(mut out) = shared.output.lock() {
        out.finished = true;
    }
}

/// Run `count` frames, calling `before_each` ahead of every one, and stop
/// early (reporting why) if the console stops.
fn run_frames(
    emu: &mut Emu,
    shared: &Shared,
    count: u32,
    mut before_each: impl FnMut(&mut Emu),
) -> Outcome {
    for _ in 0..count {
        before_each(emu);
        if let Err(reason) = emu.run_frame_checked() {
            finish(shared, Note::new(K::GuestCrashed, &[&reason]));
            return Outcome::Stopped;
        }
    }
    Outcome::Continue
}

/// What follows every batch of frames: publish the frame count and picture,
/// and take the audio.
fn after_frames(emu: &mut Emu, shared: &Shared, stream: Option<&RemoteHost>) {
    shared.frames.store(emu.nds.frame_count(), Ordering::Relaxed);
    publish(emu, shared, stream);
    // Drained even without a stream: the core buffers its output until read,
    // so leaving it would be a backlog that only grows.
    let samples = emu.drain_audio(AUDIO_DRAIN_PAIRS);
    let power = crate::emu::Power::of(&mut emu.nds);
    match stream {
        Some(stream) if !samples.is_empty() => stream.send_audio(&samples),
        Some(_) => {}
        // Played here, on this instance's own output.
        None => {
            if let Ok(mut out) = shared.output.lock() {
                out.power = power;
                if out.audio.len().saturating_add(samples.len()) <= AUDIO_BACKLOG {
                    out.audio.extend_from_slice(&samples);
                }
            }
            return;
        }
    }
    if let Ok(mut out) = shared.output.lock() {
        out.power = power;
    }
}

/// The most unplayed sound kept for the UI thread: a quarter second of
/// stereo. Past that the window is not taking it, and older sound is worth
/// less than none.
const AUDIO_BACKLOG: usize = 48_000 / 2;

/// Hand the picture to the UI thread and, in Remote Desktop mode, to the
/// encoder — both from **one** read of the framebuffers, so neither misses
/// frames to the other. The network worker compresses the latest
/// available picture independently of both consoles.
fn publish(emu: &mut Emu, shared: &Shared, stream: Option<&RemoteHost>) {
    if let Some(output) = emu.nds.gl_output() {
        return publish_gl(emu, shared, stream, output);
    }
    let Some((top, bottom)) = emu.nds.framebuffers() else {
        return;
    };
    if let Some(stream) = stream {
        stream.send_frame(top, bottom);
    }
    // A copy: the core keeps drawing into its own buffers.
    let screens = [top.to_vec(), bottom.to_vec()];
    show(emu, shared, screens);
}

/// [`publish`] for the OpenGL renderers, which keep the picture on the GPU:
/// read back at the internal resolution for the stream, and every
/// `scale`-th pixel of it for this machine's own window.
fn publish_gl(
    emu: &mut Emu,
    shared: &Shared,
    stream: Option<&RemoteHost>,
    output: melon_core_api::GlOutput,
) {
    let (width, height) = (output.width as usize, output.height as usize);
    let mut screens = [vec![0; width * height], vec![0; width * height]];
    for (screen, pixels) in (0u8..).zip(&mut screens) {
        if emu.nds.gl_read_output(screen, pixels) != pixels.len() {
            return;
        }
    }
    if let Some(stream) = stream {
        stream.send_frame(&screens[0], &screens[1]);
    }
    let step = (width / SCREEN_WIDTH).max(1);
    let native = screens.map(|screen| {
        (0..SCREEN_WIDTH * SCREEN_HEIGHT)
            .map(|at| {
                let (x, y) = (at % SCREEN_WIDTH, at / SCREEN_WIDTH);
                screen.get(y * step * width + x * step).copied().unwrap_or(0)
            })
            .collect()
    });
    show(emu, shared, native);
}

/// Hand a picture at the DS's own resolution to this machine's window.
fn show(emu: &mut Emu, shared: &Shared, screens: [Vec<u32>; 2]) {
    debug_assert_eq!(screens[0].len(), SCREEN_WIDTH * SCREEN_HEIGHT);
    if let Ok(mut out) = shared.output.lock() {
        out.screens = Some(screens);
        out.frames = emu.nds.frame_count();
    }
}

/// The most sample pairs drained in one go (a frame is ~800 at 48 kHz).
const AUDIO_DRAIN_PAIRS: usize = 8192;

/// The DS's video frame rate.
const FRAME_RATE: f64 = crate::emu::FRAME_RATE;

/// The most frames one pass runs to catch up with the clock.
const MAX_CATCH_UP: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_follower_runs_up_to_the_frame_its_host_is_on() {
        assert_eq!(frames_behind(10, 10), Some(1), "the host's current frame");
        assert_eq!(frames_behind(11, 10), Some(0), "level with it: wait");
        assert_eq!(frames_behind(12, 10), Some(0), "ahead: wait");
        assert_eq!(frames_behind(7, 10), Some(4), "behind: catch up");
        assert_eq!(frames_behind(u32::MAX, 2), Some(4), "across the wrap");
    }

    #[test]
    fn consoles_far_apart_stop_following() {
        assert_eq!(frames_behind(0, 5000), None, "the host was not reset with it");
        assert_eq!(frames_behind(5000, 0), None, "the host was reset");
    }
}
