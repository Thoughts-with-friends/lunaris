//! The first console, running on a thread of its own, as melonDS's EmuThread.
//!
//! # Why a thread
//!
//! Run from the UI thread, every repaint's widgets, texture uploads and the
//! other windows' passes come out of the console's frame time, and a wireless
//! round's blocking reply collection stalls the whole window. On its own thread
//! the console is paced by the wall clock alone, exactly as the other
//! instances' consoles already are (see [`crate::guest`]).
//!
//! # Who runs the frames
//!
//! ```text
//!  Control::threaded   frames run on               when
//!  ─────────────────   ─────────────────────────   ──────────────────────────────
//!  true                this thread (run_loop)      the software renderer, and the
//!                                                  OpenGL ones once this thread
//!                                                  has a context sharing eframe's
//!                                                  (`gl_share.rs`, Windows)
//!  false               the UI thread (advance)     OpenGL without such a context,
//!                                                  and `--shot`, which must stop
//!                                                  on an exact frame
//! ```
//!
//! With its own OpenGL context, every core call runs on this thread
//! ([`Console::call`]): the renderer's framebuffers and vertex arrays exist in
//! this context only. Each OpenGL frame is finished before its texture is
//! published, as melonDS's EmuThread fences it, and the UI thread samples that
//! texture from eframe's context.
//!
//! # Sharing the console
//!
//! The [`Emu`] sits behind a mutex. The thread holds it for one frame at a
//! time; the UI thread takes it for everything else (menus, savestates, the
//! picture). A UI thread waiting for it says so in [`Link::ui_waiting`], and the
//! thread steps aside after its frame, so a menu click never waits behind a run
//! of frames.

use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use eframe::glow::{self, HasContext as _};
use melon_core_api::GlOutput;

use super::{
    FRAME_RATE, UNLIMITED_BURST,
    emulation::{catch_up_limit, earn_frames},
};
use crate::{emu::Emu, gl_share::ThreadContext, guest::CartStatus};

/// Work handed to the console's thread by [`Console::call`].
type Job = Box<dyn FnOnce(&mut Emu) + Send>;

/// What the UI thread decides each repaint and the console's thread follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Control {
    /// Whether this thread runs the frames at all (see the module docs).
    pub(crate) threaded: bool,
    /// Neither paused nor held by "pause when unfocused".
    pub(crate) running: bool,
    /// The speed, real time being 1.0.
    pub(crate) speed: f32,
    /// The framerate limiter: off runs frames as fast as they come.
    pub(crate) limit: bool,
    /// Audio sync: hold off while the output ring is more than 3/4 full.
    pub(crate) audio_sync: bool,
    /// Buttons held, as a DS key mask.
    pub(crate) keys: u32,
    /// The stylus, or `None` lifted.
    pub(crate) touch: Option<(u16, u16)>,
    /// Feed the microphone white noise.
    pub(crate) mic_level: u8,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            threaded: false,
            running: false,
            speed: crate::speed::DEFAULT,
            limit: true,
            audio_sync: false,
            keys: 0,
            touch: None,
            mic_level: 0,
        }
    }
}

/// Another instance's console keeping level with this one (see
/// `guest/run_loop.rs`), which this one waits for in turn.
#[derive(Clone)]
pub(crate) struct Follower {
    /// Its frame count after its last batch.
    pub(crate) frames: Arc<AtomicU32>,
    /// Whether it is held, in which case it is not waited for.
    pub(crate) paused: Arc<AtomicBool>,
}

/// What the two threads share besides the console.
#[derive(Default)]
struct Link {
    control: Mutex<Control>,
    /// Frames owed by Frame step, taken by the thread.
    steps: AtomicU32,
    /// How full the audio ring is, as `f32` bits, for audio sync.
    fill: AtomicU32,
    /// Frames this thread has run since it started.
    frames: AtomicU64,
    /// Sound made by those frames, not yet played.
    audio: Mutex<Vec<i16>>,
    /// Why the console stopped, once; the thread runs nothing until it is read.
    stop: Mutex<Option<String>>,
    halted: AtomicBool,
    /// The console's frame count after its last frame, for the other
    /// instances to keep level with.
    clock: Arc<AtomicU32>,
    /// The other instances' consoles, so neither side runs ahead.
    followers: Mutex<Vec<Follower>>,
    /// How many UI-thread callers are waiting for the console.
    ui_waiting: AtomicU32,
    quit: AtomicBool,
    /// Whether the thread has an OpenGL context of its own (`gl_share.rs`),
    /// in which case every core call goes through [`Console::call`].
    gl: AtomicBool,
    /// Work from the UI thread, run between frames; [`Self::wake`] says some
    /// arrived.
    jobs: Mutex<Vec<Job>>,
    wake: Condvar,
    /// The OpenGL renderer's finished picture, after the last frame.
    gl_output: Mutex<Option<GlOutput>>,
}

/// The first console and the thread that runs it.
pub(crate) struct Console {
    /// The cart, read once at boot so the menus need not wait for the console.
    pub(crate) cart: CartStatus,
    emu: Arc<Mutex<Emu>>,
    link: Arc<Link>,
    /// The thread's frame count as of the last [`Self::take_frames`].
    seen: u64,
    thread: Option<JoinHandle<()>>,
}

impl Console {
    /// Start the thread for a booted console. It runs nothing until
    /// [`Self::set_control`] says so.
    ///
    /// With `gl`, a context sharing eframe's, the OpenGL renderers run on the
    /// thread too (see `gl_share.rs`); without, only the software renderer
    /// does, and OpenGL frames stay on the UI thread.
    pub(crate) fn spawn(mut emu: Emu, gl: Option<ThreadContext>) -> Self {
        let cart = CartStatus::of(&emu);
        let link = Arc::new(Link::default());
        link.clock.store(emu.nds.frame_count(), Ordering::Release);
        let emu = Arc::new(Mutex::new(emu));
        let (ready, started) = std::sync::mpsc::channel();
        let thread = {
            let (emu, link) = (Arc::clone(&emu), Arc::clone(&link));
            std::thread::Builder::new()
                .name("lunaris-instance1".to_owned())
                .spawn(move || {
                    let mut context = gl;
                    let gl = context.as_mut().and_then(ThreadContext::make_current);
                    let gl = gl.filter(|gl| melon_core_api::gl_load(Arc::clone(gl)));
                    if gl.is_none() {
                        let _ = context.take();
                    }
                    if gl.is_some() {
                        log::info!("OpenGL renderers run on the console's own thread");
                    }
                    link.gl.store(gl.is_some(), Ordering::Release);
                    let _ = ready.send(());
                    run_loop(&emu, &link, gl.as_deref());
                    if gl.is_some() {
                        // Its framebuffers and vertex arrays live in this
                        // context, which goes with the thread.
                        let mut emu = emu.lock().unwrap_or_else(PoisonError::into_inner);
                        emu.nds.set_render_settings(melon_core_api::RenderSettings::default());
                    }
                })
                .ok()
        };
        if thread.is_some() {
            let _ = started.recv();
        }
        Self { cart, emu, link, seen: 0, thread }
    }

    /// Whether core calls go to the thread rather than being made here: once
    /// it has an OpenGL context, the renderer's objects are only valid there.
    pub(crate) fn on_thread(&self) -> bool {
        self.thread.is_some() && self.link.gl.load(Ordering::Acquire)
    }

    /// Run `f` on the console, on whichever thread may make core calls (see
    /// [`Self::on_thread`]), waiting for it.
    pub(crate) fn run<R: Send>(&self, f: impl FnOnce(&mut Emu) -> R + Send) -> R {
        if self.on_thread() { self.call(f) } else { f(&mut self.lock()) }
    }

    /// Run `f` on the console's thread, between frames, and wait for it.
    fn call<R: Send>(&self, f: impl FnOnce(&mut Emu) -> R + Send) -> R {
        let (answer, result) = std::sync::mpsc::sync_channel(1);
        let job: Box<dyn FnOnce(&mut Emu) + Send + '_> = Box::new(move |emu: &mut Emu| {
            let _ = answer.send(f(emu));
        });
        // SAFETY: this waits below until the job has run or been dropped, so
        // nothing it borrows is gone before it is.
        let job: Job = unsafe { std::mem::transmute(job) };
        self.link.jobs.lock().unwrap_or_else(PoisonError::into_inner).push(job);
        self.link.wake.notify_all();
        result.recv().expect("the console's thread ran the job")
    }

    /// The OpenGL renderer's picture as of the last frame, without waiting for
    /// the next.
    pub(crate) fn gl_output(&self) -> Option<GlOutput> {
        if self.on_thread() {
            *self.link.gl_output.lock().unwrap_or_else(PoisonError::into_inner)
        } else {
            self.lock().nds.gl_output()
        }
    }

    /// The console, for the UI thread. Waits at most one frame.
    pub(crate) fn lock(&self) -> MutexGuard<'_, Emu> {
        self.link.ui_waiting.fetch_add(1, Ordering::AcqRel);
        let emu = self.emu.lock().unwrap_or_else(PoisonError::into_inner);
        self.link.ui_waiting.fetch_sub(1, Ordering::AcqRel);
        emu
    }

    /// The console's frame count, kept current by whoever runs its frames.
    /// The other instances follow it (see `guest/run_loop.rs`).
    pub(crate) fn frame_clock(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.link.clock)
    }

    /// Publish the frame count after frames ran on the UI thread.
    pub(crate) fn publish_frame(&self) {
        let frame = self.lock().nds.frame_count();
        self.link.clock.store(frame, Ordering::Release);
    }

    /// The other instances' consoles to keep level with.
    pub(crate) fn set_followers(&self, followers: Vec<Follower>) {
        *self.link.followers.lock().unwrap_or_else(PoisonError::into_inner) = followers;
    }

    /// Hand down this repaint's decisions.
    pub(crate) fn set_control(&self, control: Control) {
        *self.link.control.lock().unwrap_or_else(PoisonError::into_inner) = control;
    }

    /// Owe one more Frame step.
    pub(crate) fn step(&self) {
        self.link.steps.fetch_add(1, Ordering::AcqRel);
    }

    /// Tell the thread how full the audio ring is, for audio sync.
    pub(crate) fn set_fill(&self, fill: f32) {
        self.link.fill.store(fill.to_bits(), Ordering::Relaxed);
    }

    /// How many frames the thread has run since the last call.
    pub(crate) fn take_frames(&mut self) -> u32 {
        let now = self.link.frames.load(Ordering::Acquire);
        let ran = now.wrapping_sub(self.seen);
        self.seen = now;
        u32::try_from(ran).unwrap_or(u32::MAX)
    }

    /// Whether a Frame step is still owed or its frame not yet shown, so a
    /// paused window keeps repainting until the stepped picture is up.
    pub(crate) fn stepping(&self) -> bool {
        self.link.steps.load(Ordering::Acquire) > 0
            || self.link.frames.load(Ordering::Acquire) != self.seen
    }

    /// The sound the thread's frames made since the last call.
    pub(crate) fn take_audio(&self) -> Vec<i16> {
        std::mem::take(&mut *self.link.audio.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Why the console stopped, once. Reading it lets the thread run again
    /// (the UI pauses first, so it does not until asked).
    pub(crate) fn take_stop(&self) -> Option<String> {
        let note = self.link.stop.lock().unwrap_or_else(PoisonError::into_inner).take();
        if note.is_some() {
            self.link.halted.store(false, Ordering::Release);
        }
        note
    }
}

impl Drop for Console {
    /// Stop the thread before the console goes, so dropping the [`Emu`] (which
    /// flushes its save) happens with nobody running it.
    fn drop(&mut self) {
        self.link.quit.store(true, Ordering::Release);
        self.link.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The most unplayed sound kept for the UI thread: a quarter second of stereo.
const AUDIO_BACKLOG: usize = 48_000 / 2;

/// How long the thread naps while it has nothing to run.
const IDLE_NAP: Duration = Duration::from_millis(2);

/// The longest the thread steps aside for a waiting UI thread after a frame.
const YIELD_LIMIT: Duration = Duration::from_millis(4);

/// The thread body. `gl` is its own OpenGL context, current here, if it has
/// one.
fn run_loop(emu: &Mutex<Emu>, link: &Link, gl: Option<&glow::Context>) {
    let mut debt = 0.0f64;
    let mut last = Instant::now();
    let mut watch = Watch::default();
    while !link.quit.load(Ordering::Acquire) {
        run_jobs(emu, link);
        let control = *link.control.lock().unwrap_or_else(PoisonError::into_inner);
        let elapsed = last.elapsed();
        last = Instant::now();

        if !control.threaded || link.halted.load(Ordering::Acquire) {
            debt = 0.0;
            sleep(link, IDLE_NAP);
            continue;
        }

        if control.running && watch.waits(link) {
            sleep(link, FOLLOW_NAP);
            continue;
        }
        let due = frames_due(link, &control, &mut debt, elapsed);
        if due == 0 {
            sleep(link, nap(&control, debt));
            continue;
        }
        for _ in 0..due {
            if !run_one(emu, link, gl) || watch.waits(link) {
                break;
            }
            run_jobs(emu, link);
        }
    }
    run_jobs(emu, link);
}

/// Sleep up to `time`, waking early for work from the UI thread.
fn sleep(link: &Link, time: Duration) {
    let jobs = link.jobs.lock().unwrap_or_else(PoisonError::into_inner);
    if !jobs.is_empty() || link.quit.load(Ordering::Acquire) {
        return;
    }
    let _ = link.wake.wait_timeout(jobs, time);
}

/// Run the UI thread's queued [`Console::call`]s.
fn run_jobs(emu: &Mutex<Emu>, link: &Link) {
    let jobs = std::mem::take(&mut *link.jobs.lock().unwrap_or_else(PoisonError::into_inner));
    if jobs.is_empty() {
        return;
    }
    let mut emu = emu.lock().unwrap_or_else(PoisonError::into_inner);
    for job in jobs {
        job(&mut emu);
    }
    if link.gl.load(Ordering::Acquire) {
        // A renderer switch changes where the picture is.
        *link.gl_output.lock().unwrap_or_else(PoisonError::into_inner) = emu.nds.gl_output();
    }
}

/// Whether a follower has fallen behind, so this console holds back for it.
///
/// Both sides keep level, not just the follower: a follower that cannot keep up
/// (a heavier cart, no JIT) would otherwise fall further behind with every
/// frame, and its wireless clock with it — which a client feels as its controls
/// lagging, since it acts on its host's packets only once its clock reaches
/// theirs. A follower that is held, or has not moved for a while (booting,
/// stopped), is not waited for.
#[derive(Default)]
struct Watch {
    /// Each follower's last count and when it changed.
    seen: Vec<(u32, Instant)>,
}

impl Watch {
    fn waits(&mut self, link: &Link) -> bool {
        let followers = link.followers.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mine = link.clock.load(Ordering::Acquire);
        self.seen.resize(followers.len(), (0, Instant::now()));
        followers.iter().zip(self.seen.iter_mut()).any(|(follower, (last, changed))| {
            let frames = follower.frames.load(Ordering::Acquire);
            if frames != *last {
                *last = frames;
                *changed = Instant::now();
            }
            let behind = mine.wrapping_sub(frames).cast_signed();
            !follower.paused.load(Ordering::Acquire)
                && changed.elapsed() < STALL_LIMIT
                && (LEAD_LIMIT..=RESYNC_FRAMES).contains(&behind)
        })
    }
}

/// How many frames ahead of a follower this console may get before it waits:
/// the follower publishes its count after a batch, so a little slack.
const LEAD_LIMIT: i32 = 3;

/// Consoles further apart than this are not following each other (a reset, a
/// state load); as `guest/run_loop.rs`'s limit.
const RESYNC_FRAMES: i32 = 120;

/// A follower whose count has not moved for this long is not waited for.
const STALL_LIMIT: Duration = Duration::from_millis(250);

/// How long to wait for a follower to move.
const FOLLOW_NAP: Duration = Duration::from_micros(500);

/// How many frames this pass owes, as [`super::MelonEgui`]'s own pacing does it.
fn frames_due(link: &Link, control: &Control, debt: &mut f64, elapsed: Duration) -> u32 {
    let due = if !control.running {
        // Time spent paused is not owed.
        *debt = 0.0;
        link.steps.swap(0, Ordering::AcqRel)
    } else if !control.limit {
        // One at a time, so the controls are re-read between frames.
        1
    } else {
        let rate = FRAME_RATE * f64::from(control.speed);
        earn_frames(debt, elapsed.as_secs_f64(), rate, catch_up_limit(control.speed))
    };
    let fill = f32::from_bits(link.fill.load(Ordering::Relaxed));
    let audio_sync = control.audio_sync
        && control.limit
        && control.running
        && crate::speed::is_real_time(control.speed);
    if audio_sync && fill > 0.75 { 0 } else { due.min(UNLIMITED_BURST) }
}

/// How long to sleep before the next frame is owed.
fn nap(control: &Control, debt: f64) -> Duration {
    if !control.running || !control.limit {
        return IDLE_NAP;
    }
    let rate = FRAME_RATE * f64::from(control.speed.max(0.01));
    let left = ((1.0 - debt).max(0.0) / rate).min(IDLE_NAP.as_secs_f64() * 4.0);
    Duration::from_secs_f64(left).max(Duration::from_micros(500))
}

/// Run one frame with the newest controls. `false` once it must stop: the
/// console stopped, or the UI thread took the frames back.
fn run_one(emu: &Mutex<Emu>, link: &Link, gl: Option<&glow::Context>) -> bool {
    let mut guard = emu.lock().unwrap_or_else(PoisonError::into_inner);
    // Checked under the lock: the UI thread switches to OpenGL holding it, and
    // a frame must not start on this thread after that.
    let control = *link.control.lock().unwrap_or_else(PoisonError::into_inner);
    if !control.threaded || link.quit.load(Ordering::Acquire) {
        return false;
    }
    guard.set_input(control.keys, control.touch);
    guard.nds.set_mic_level(control.mic_level);
    let result = guard.run_frame_checked();
    link.clock.store(guard.nds.frame_count(), Ordering::Release);
    if let Some(gl) = gl {
        let output = guard.nds.gl_output();
        if output.is_some() {
            // The UI thread samples the texture from its own context: the
            // frame has to be finished on the GPU before it is published.
            // SAFETY: this thread's context is current.
            unsafe { gl.finish() };
        }
        *link.gl_output.lock().unwrap_or_else(PoisonError::into_inner) = output;
    }
    let samples = guard.drain_audio(usize::MAX);
    drop(guard);

    if !samples.is_empty() {
        let mut audio = link.audio.lock().unwrap_or_else(PoisonError::into_inner);
        if audio.len().saturating_add(samples.len()) <= AUDIO_BACKLOG {
            audio.extend_from_slice(&samples);
        }
    }
    if let Err(note) = result {
        link.halted.store(true, Ordering::Release);
        *link.stop.lock().unwrap_or_else(PoisonError::into_inner) = Some(note);
        return false;
    }
    link.frames.fetch_add(1, Ordering::AcqRel);
    step_aside(link);
    true
}

/// Let a waiting UI thread have the console before the next frame.
fn step_aside(link: &Link) {
    let since = Instant::now();
    while link.ui_waiting.load(Ordering::Acquire) > 0 && since.elapsed() < YIELD_LIMIT {
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control() -> Control {
        Control { threaded: true, running: true, ..Control::default() }
    }

    #[test]
    fn paused_owes_only_frame_steps() {
        let link = Link::default();
        let mut debt = 0.5;
        link.steps.store(2, Ordering::Relaxed);
        let paused = Control { running: false, ..control() };
        assert_eq!(frames_due(&link, &paused, &mut debt, Duration::from_secs(1)), 2);
        assert_eq!(debt, 0.0);
        assert_eq!(frames_due(&link, &paused, &mut debt, Duration::from_secs(1)), 0);
    }

    #[test]
    fn real_time_earns_a_frame_a_sixtieth() {
        let link = Link::default();
        let mut debt = 0.0;
        let ran: u32 = (0..60)
            .map(|_| frames_due(&link, &control(), &mut debt, Duration::from_secs_f64(1.0 / 60.0)))
            .sum();
        assert!((59..=60).contains(&ran), "{ran}");
    }

    #[test]
    fn a_full_audio_ring_holds_real_time_back() {
        let link = Link::default();
        link.fill.store(0.9f32.to_bits(), Ordering::Relaxed);
        let mut debt = 0.0;
        let synced = Control { audio_sync: true, ..control() };
        assert_eq!(frames_due(&link, &synced, &mut debt, Duration::from_millis(100)), 0);
        let fast = Control { speed: 2.0, ..synced };
        assert!(frames_due(&link, &fast, &mut debt, Duration::from_millis(100)) > 0);
    }

    /// A real cart on the thread: real time, a UI lock that never waits long,
    /// a pause that holds, and a frame step that runs exactly one frame.
    #[test]
    #[ignore = "needs the ROMs in test_roms.json"]
    fn the_thread_runs_a_real_cart_at_real_time() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_roms.json");
        let text = std::fs::read_to_string(&root).expect("copy test_roms.example.json");
        let roms: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&text).expect("a flat object of paths");
        let rom = roms.values().next().expect("at least one ROM");
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let emu = Emu::boot_with(std::path::Path::new(rom), Some(&dir), Some(&dir)).unwrap();
        let mut console = Console::spawn(emu, None);

        console.set_control(control());
        std::thread::sleep(Duration::from_secs(2));
        let ran = console.take_frames();
        assert!((110..=125).contains(&ran), "{ran} frames in 2 s");

        let since = Instant::now();
        let frame = console.lock().nds.frame_count();
        assert!(since.elapsed() < Duration::from_millis(50), "{:?}", since.elapsed());
        assert!(frame > 0);

        console.set_control(Control { running: false, ..control() });
        std::thread::sleep(Duration::from_millis(100));
        console.take_frames();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(console.take_frames(), 0, "paused");

        console.step();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(console.take_frames(), 1, "one frame step");
        assert!(!console.stepping());
        drop(console);
    }

    /// A second console following the first stays within a frame or two of
    /// it, rather than drifting by each one's own clock.
    #[test]
    #[ignore = "needs the ROMs in test_roms.json"]
    fn a_second_console_keeps_level_with_the_first() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_roms.json");
        let text = std::fs::read_to_string(&root).expect("copy test_roms.example.json");
        let roms: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&text).expect("a flat object of paths");
        let rom = std::path::PathBuf::from(roms.values().next().expect("at least one ROM"));
        let tmp = tempfile::tempdir().unwrap();
        let (one, two) = (tmp.path().join("1"), tmp.path().join("2"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let air = crate::mp::Airwaves::new();
        const DS: melon_core_api::System = melon_core_api::System::Ds;
        let emu = Emu::boot_mp(&rom, Some(&one), Some(&one), 0, air.client(0), "One", &DS).unwrap();
        let console = Console::spawn(emu, None);
        let cart = crate::guest::Cart {
            rom,
            save_dir: two.clone(),
            state_dir: two,
            username: "Two".to_owned(),
            system: DS,
            cheats_enabled: false,
            instance: 2,
        };
        let guest =
            crate::guest::Guest::spawn(cart, air.client(1), 0, None, Some(console.frame_clock()));
        console.set_followers(vec![guest.follower().unwrap()]);
        guest.send(crate::guest::Command::Tune(crate::guest::Tuning {
            jit: cfg!(feature = "jit"),
            fast_memory: true,
            threaded_3d: true,
        }));
        console.set_control(control());
        // The second one boots on its own thread, then catches up.
        std::thread::sleep(Duration::from_secs(1));
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(500));
            let host = console.frame_clock().load(Ordering::Acquire);
            let second = guest.frame_count();
            assert!(host.abs_diff(second) <= 5, "first {host}, second {second}");
        }
        assert!(console.frame_clock().load(Ordering::Acquire) > 150);
        drop(guest);
    }

    #[test]
    fn the_first_console_waits_for_a_follower_left_behind() {
        let link = Link::default();
        let follower = Follower {
            frames: Arc::new(AtomicU32::new(100)),
            paused: Arc::new(AtomicBool::new(false)),
        };
        *link.followers.lock().unwrap() = vec![follower.clone()];
        let mut watch = Watch::default();
        link.clock.store(101, Ordering::Release);
        assert!(!watch.waits(&link), "a frame or two ahead runs on");
        link.clock.store(110, Ordering::Release);
        assert!(watch.waits(&link), "ten ahead waits");
        follower.paused.store(true, Ordering::Release);
        assert!(!watch.waits(&link), "a held follower is not waited for");
        follower.paused.store(false, Ordering::Release);
        link.clock.store(5000, Ordering::Release);
        assert!(!watch.waits(&link), "too far apart to be following");
        link.clock.store(90, Ordering::Release);
        assert!(!watch.waits(&link), "behind the follower runs on");
    }

    #[test]
    fn the_limiter_off_runs_one_frame_a_pass() {
        let link = Link::default();
        let mut debt = 0.0;
        let free = Control { limit: false, ..control() };
        assert_eq!(frames_due(&link, &free, &mut debt, Duration::ZERO), 1);
    }
}
