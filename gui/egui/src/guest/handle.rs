//! The handle the UI thread holds, and what crosses between the two.

use super::*;

/// A handle to the second console.
pub struct Guest {
    pub(crate) rom: PathBuf,
    pub(crate) input: Arc<Mutex<Input>>,
    pub(crate) output: Arc<Mutex<Output>>,
    /// Menu commands waiting to be performed between frames. A queue rather
    /// than a single slot so that two clicks in one repaint both land.
    pub(crate) commands: Arc<Mutex<Vec<Command>>>,
    /// Asks the thread to wind up. Set by [`Drop`], so closing the window and
    /// dropping the handle are the same thing.
    pub(crate) quit: Arc<AtomicBool>,
    /// Mirrors the front end's own pause, so the second console stops with the
    /// first rather than running on alone.
    pub(crate) paused: Arc<AtomicBool>,
    /// Frames run, readable without taking the output lock.
    pub(crate) frames: Arc<AtomicU32>,
    follow: bool,
    pub(crate) handle: Option<JoinHandle<()>>,
}

impl Guest {
    /// Start the second console on its own thread.
    ///
    /// `host_frame` is the first console's frame count as its own thread
    /// publishes it ([`crate::app::Console::frame_clock`]). Local guests follow
    /// it frame by frame. Remote Desktop uses it to align after save selection
    /// and resets, then runs on wall time so streaming and host stalls stay local.
    #[cfg(test)]
    pub fn spawn(
        cart: Cart,
        mp: Client,
        start_frame: u32,
        stream: Option<Arc<RemoteHost>>,
        host_frame: Option<Arc<AtomicU32>>,
    ) -> Self {
        Self::spawn_with_gl(cart, mp, start_frame, stream, host_frame, None)
    }

    /// [`Self::spawn`], with an OpenGL context for the thread: a streamed
    /// console draws there at the internal resolution its Remote Desktop
    /// client asks for.
    pub(crate) fn spawn_with_gl(
        cart: Cart,
        mp: Client,
        start_frame: u32,
        stream: Option<Arc<RemoteHost>>,
        host_frame: Option<Arc<AtomicU32>>,
        gl: Option<crate::gl_share::ThreadContext>,
    ) -> Self {
        let input = Arc::new(Mutex::new(Input::default()));
        let output = Arc::new(Mutex::new(Output::default()));
        let commands = Arc::new(Mutex::new(Vec::new()));
        let quit = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU32::new(start_frame));
        let follow = host_frame.is_some() && stream.is_none();
        let host_frame = host_frame.unwrap_or_else(|| Arc::new(AtomicU32::new(start_frame)));

        let rom = cart.rom.clone();
        let handle = {
            let (input, output, commands, quit, paused, frames) = (
                Arc::clone(&input),
                Arc::clone(&output),
                Arc::clone(&commands),
                Arc::clone(&quit),
                Arc::clone(&paused),
                Arc::clone(&frames),
            );
            let host_frame = host_frame.clone();
            std::thread::Builder::new()
                .name("lunaris-instance2".to_owned())
                .spawn(move || {
                    let mut context = gl;
                    let gl =
                        context.as_mut().and_then(crate::gl_share::ThreadContext::make_current);
                    if !gl.is_some_and(melon_core_api::gl_load) {
                        drop(context.take());
                    }
                    // The console, and with it its renderer's objects, goes
                    // before the context they live in.
                    run(RunConfig {
                        cart,
                        mp,
                        start_frame,
                        host_frame,
                        follow,
                        stream,
                        shared: &Shared { input, output, commands, quit, paused, frames },
                    });
                    drop(context);
                })
                .ok()
        };

        Self { rom, input, output, commands, quit, paused, frames, follow, handle }
    }

    /// Queue a menu command for the console's thread. The result arrives later
    /// through [`Self::take_note`].
    pub fn send(&self, command: Command) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.push(command);
        }
    }

    /// Hand down this repaint's input.
    pub fn set_input(&self, keys: u32, touch: Option<(u16, u16)>) {
        if let Ok(mut input) = self.input.lock() {
            *input = Input { keys, touch };
        }
    }

    /// Run or hold, following the front end's own pause.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// The newest picture, if there is a new one since last time. Taken rather
    /// than borrowed, so the lock is not held across a texture upload.
    pub fn take_screens(&self) -> Option<[Screen; 2]> {
        self.output.lock().ok()?.screens.take()
    }

    /// Anything the console has to say — a boot failure, a stop — once.
    pub fn take_note(&self) -> Option<Note> {
        self.output.lock().ok()?.note.take()
    }

    /// Whether the console has stopped for good, so the front end can close its
    /// window rather than show a still picture forever.
    pub fn finished(&self) -> bool {
        self.output.lock().is_ok_and(|out| out.finished)
    }

    /// The lid and the battery, as of the last frame.
    pub fn power(&self) -> crate::emu::Power {
        self.output.lock().map_or_else(|_| crate::emu::Power::default(), |out| out.power)
    }

    /// The running cart, once it has booted.
    pub(crate) fn cart(&self) -> Option<CartStatus> {
        self.output.lock().ok()?.cart.clone()
    }

    /// The sound made since the last call.
    pub fn take_audio(&self) -> Vec<i16> {
        self.output.lock().map(|mut out| std::mem::take(&mut out.audio)).unwrap_or_default()
    }

    /// What the first console's thread watches to wait for this one: its
    /// frame count and whether it is held.
    pub(crate) fn follower(&self) -> Option<crate::app::Follower> {
        self.follow.then(|| crate::app::Follower {
            frames: Arc::clone(&self.frames),
            paused: Arc::clone(&self.paused),
        })
    }

    /// Frames run, for the stop report.
    pub fn frame_count(&self) -> u32 {
        self.frames.load(Ordering::Relaxed)
    }
}

impl Drop for Guest {
    /// Stop the thread and wait for it, so the save is flushed and the airwaves
    /// seat is released before anything else happens.
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// What the UI thread hands down each repaint.
#[derive(Clone, Copy, Default)]
pub(crate) struct Input {
    pub(crate) keys: u32,
    /// Touch position, or `None` for the stylus lifted.
    pub(crate) touch: Option<(u16, u16)>,
}

/// What the console hands up.
#[derive(Default)]
pub(crate) struct Output {
    pub(crate) opened: Option<PathBuf>,
    pub(crate) switch: RomSwitch,
    /// The newest picture, `[top, bottom]`. `None` until the first frame.
    pub(crate) screens: Option<[Screen; 2]>,
    /// Frames run, for the stop report.
    pub(crate) frames: u32,
    /// The last thing worth saying: a boot failure, or why it stopped.
    pub(crate) note: Option<Note>,
    /// Set once the console has stopped for good.
    pub(crate) finished: bool,
    /// The lid and the battery as the core last said, for the Power
    /// management dialog.
    pub(crate) power: crate::emu::Power,
    /// The running cart, for the ROM info and Properties dialogs.
    pub(crate) cart: Option<CartStatus>,
    /// Sound not yet played, interleaved stereo at the SPU's rate. The UI
    /// thread plays it on the instance's own output; capped, so a window that
    /// stops taking it does not grow it forever.
    pub(crate) audio: Vec<i16>,
}

/// What the UI shows about the second console's cart, which only its own
/// thread can read.
#[derive(Clone, Debug)]
pub(crate) struct CartStatus {
    pub(crate) rom: PathBuf,
    pub(crate) info: crate::emu::CartInfo,
    /// Each numbered savestate slot's file, so the menu can tell which exist.
    pub(crate) state_paths: Vec<PathBuf>,
}

impl CartStatus {
    pub(crate) fn of(emu: &Emu) -> Self {
        Self {
            rom: emu.rom_path.clone(),
            info: emu.info.clone(),
            state_paths: (1..=crate::app::STATE_SLOTS).map(|slot| emu.state_path(slot)).collect(),
        }
    }
}

/// The halves of [`Guest`] the thread keeps.
pub(crate) struct Shared {
    pub(crate) input: Arc<Mutex<Input>>,
    pub(crate) output: Arc<Mutex<Output>>,
    pub(crate) commands: Arc<Mutex<Vec<Command>>>,
    pub(crate) quit: Arc<AtomicBool>,
    pub(crate) paused: Arc<AtomicBool>,
    pub(crate) frames: Arc<AtomicU32>,
}

/// Something the second console has to say, as a key and its values rather
/// than as text: this thread has no access to the UI's strings, and the UI
/// may switch language before the note is read.
#[derive(Clone, Debug)]
pub struct Note {
    pub key: K,
    pub args: Vec<String>,
}

impl Note {
    pub(crate) fn new(key: K, args: &[&dyn std::fmt::Display]) -> Self {
        Self { key, args: args.iter().map(ToString::to_string).collect() }
    }

    /// The note in the UI's language.
    #[must_use]
    pub fn render(&self, tr: &crate::i18n::I18nMap) -> String {
        let args: Vec<&dyn std::fmt::Display> =
            self.args.iter().map(|arg| arg as &dyn std::fmt::Display).collect();
        tr.f(self.key, &args)
    }

    /// The note in English, for the log and the stop report.
    #[must_use]
    pub fn english(&self) -> String {
        self.render(&crate::i18n::I18nMap::english())
    }
}

impl Shared {
    pub(crate) fn say(&self, note: Note) {
        log::info!("second instance: {}", note.english());
        if let Ok(mut out) = self.output.lock() {
            out.note = Some(note);
        }
    }
}

/// One screen's worth of pixels, BGRA8888.
pub(crate) type Screen = Vec<u32>;
