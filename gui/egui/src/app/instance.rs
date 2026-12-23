//! The consoles beside the first one, each an [`Instance`], and putting one's
//! state in place while its window is drawn.
//!
//! # One `MelonEgui`, N consoles
//!
//! The first console (instance 1) runs on the UI thread and its state is the
//! app's own fields. Every other console is an [`Instance`] in
//! [`MelonEgui::instances`], keyed by its id (2, 3, ...): a console on a thread
//! of its own ([`crate::guest::Guest`]), its window's picture and touch, its
//! cheat list, and — while it is not the one being drawn — its settings and
//! per-window state.
//!
//! Every pane, menu and chip reads the app's own fields, and those always
//! describe the console whose window is being drawn. So each repaint, for each
//! instance with a console:
//!
//! ```text
//!  enter_instance(i)   first console's settings set aside (as in effect)
//!                      the swappable state exchanged: game, sound,
//!                      rebinding, fps, cheats
//!                      instance i's settings applied, its game's own values
//!                      on top
//!  ...draw...          the same panes and chips, the same code; what differs is
//!                      `active_instance` (its id, its directory), and every
//!                      console operation asks `active_instance` which console
//!                      to drive (see `query.rs`)
//!  leave_instance(i)   instance i's settings saved if they changed,
//!                      everything swapped back
//! ```
//!
//! So adding something per-instance is a field here (or in
//! [`crate::file::settings::Settings`] when it is saved), never a branch on a
//! particular instance number; and more consoles is a larger
//! [`crate::file::settings::INSTANCE_COUNT`].

use super::*;

/// One console beside the first: the console itself, and its state that is
/// neither in its settings file nor in the core.
pub(crate) struct Instance {
    /// Its number: 2, 3, ... (1 is the app's own console). Names its
    /// directory, its viewport and its airwaves seat.
    pub(crate) id: u32,
    /// The console, while it runs.
    pub(crate) guest: Option<crate::guest::Guest>,
    /// Bumped whenever the console closes, so a file dialog opened for the
    /// old one cannot act on a new one.
    pub(crate) generation: u64,
    /// Its newest picture, uploaded; `[top, bottom]`.
    pub(crate) textures: Option<[TextureHandle; 2]>,
    /// Touch captured inside its viewport, where egui knows its active widget.
    pub(crate) touch: Option<(u16, u16)>,
    /// Its frame count and when it was read, for its fps.
    pub(crate) fps_window: (u32, Instant),
    /// Converts its pictures off the UI thread, while its console runs.
    pub(crate) screens: Option<crate::ui::screen_worker::ScreenWorker>,
    /// What was last sent to its console as [`crate::guest::Command::Tune`].
    pub(crate) tuned: Option<crate::guest::Tuning>,
    /// Its window's position and size as last seen, saved as its settings'
    /// `window`.
    pub(crate) window: WindowConfig,
    /// Where its window opened this time (see `show_guest_window`).
    pub(crate) opened_at: WindowConfig,

    // -- swapped with the app's own fields while its window is drawn ---------
    /// Its settings, as last saved. Only meaningful while it is set aside.
    pub(crate) settings: Settings,
    /// The JSON last written to its `settings.json`, so it is only rewritten
    /// when something changed.
    pub(crate) saved: String,
    /// Its running cart's own settings.
    pub(crate) game: Option<crate::file::game_config::GameConfig>,
    /// Its sound output, and the setting it was opened for.
    pub(crate) audio: Result<Audio, String>,
    pub(crate) audio_opened: Option<crate::file::settings::AudioOutput>,
    /// The binding its Controls page is waiting for a press to fill in.
    pub(crate) listening: Option<(crate::bindings::DsInput, crate::bindings::Target)>,
    /// Its frames per second, for the status bar.
    pub(crate) fps: f64,
    /// Its cheat list and the cheat dialog's state.
    pub(crate) cheats: crate::file::cheats::InstanceCheats,
}

impl Instance {
    /// Instance `id`, with its settings read and nothing running: no sound
    /// until [`MelonEgui::ensure_audio`] opens what its settings ask for.
    pub(crate) fn load(id: u32) -> Self {
        let settings = Settings::load_for(id);
        Self {
            id,
            guest: None,
            generation: 0,
            textures: None,
            touch: None,
            fps_window: (0, Instant::now()),
            screens: None,
            tuned: None,
            window: settings.window.clone(),
            opened_at: settings.window.clone(),
            settings,
            saved: String::new(),
            game: None,
            audio: Err(String::new()),
            audio_opened: None,
            listening: None,
            fps: 0.0,
            cheats: crate::file::cheats::InstanceCheats::default(),
        }
    }

    /// Its window's viewport.
    pub(crate) fn viewport(&self) -> egui::ViewportId {
        crate::ui::layout::instance_viewport_id(self.id)
    }

    /// The console has gone: write its game settings out (its settings file
    /// already holds the globals, so nothing needs restoring), and let its
    /// sound device and picture go.
    pub(crate) fn close(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.guest = None;
        self.screens = None;
        self.textures = None;
        self.touch = None;
        if let Some(game) = self.game.take() {
            game.save();
        }
        self.audio = Err(String::new());
        self.audio_opened = None;
        self.listening = None;
        self.fps = 0.0;
    }

    /// Measure its frames per second from its frame count, once a second.
    fn measure_fps(&mut self) {
        let Some(frames) = self.guest.as_ref().map(crate::guest::Guest::frame_count) else {
            return;
        };
        let (at, since) = self.fps_window;
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(1) {
            self.fps = f64::from(frames.wrapping_sub(at)) / elapsed.as_secs_f64();
            self.fps_window = (frames, Instant::now());
        }
    }
}

impl MelonEgui {
    /// Instance `id`, if there is one by that number.
    pub(crate) fn instance(&self, id: u32) -> Option<&Instance> {
        self.instances.iter().find(|instance| instance.id == id)
    }

    pub(crate) fn instance_mut(&mut self, id: u32) -> Option<&mut Instance> {
        self.instances.iter_mut().find(|instance| instance.id == id)
    }

    /// The console of instance `id`, while it runs.
    pub(crate) fn guest_of(&self, id: u32) -> Option<&crate::guest::Guest> {
        self.instance(id)?.guest.as_ref()
    }

    /// Every console running beside the first.
    pub(crate) fn guests(&self) -> impl Iterator<Item = &crate::guest::Guest> {
        self.instances.iter().filter_map(|instance| instance.guest.as_ref())
    }

    /// The console the window being drawn drives, when it is not the first.
    pub(crate) fn current_guest(&self) -> Option<&crate::guest::Guest> {
        self.guest_of(self.active_instance)
    }

    /// Exchange the swappable half of instance `index` with the app's own
    /// fields.
    fn swap_live(&mut self, index: usize) {
        let Some(other) = self.instances.get_mut(index) else { return };
        std::mem::swap(&mut self.game, &mut other.game);
        std::mem::swap(&mut self.audio, &mut other.audio);
        std::mem::swap(&mut self.audio_opened, &mut other.audio_opened);
        std::mem::swap(&mut self.listening, &mut other.listening);
        std::mem::swap(&mut self.fps, &mut other.fps);
        other.cheats.swap_with(
            &mut self.cheats,
            &mut self.cheat_selected,
            &mut self.cheat_editor,
            &mut self.applied_cheats,
        );
    }

    /// Put instance `index`'s state in place of the first console's. Returns
    /// the first console's settings as they are in effect, for
    /// [`Self::leave_instance`].
    pub(crate) fn enter_instance(&mut self, index: usize) -> Settings {
        let host = self.runtime_settings();
        self.swap_live(index);
        let Some((id, settings)) =
            self.instances.get(index).map(|instance| (instance.id, instance.settings.clone()))
        else {
            return host;
        };
        self.apply_runtime_settings(&settings, id);
        // The settings just applied are the globals, so they are what the
        // game's own values go on top of.
        if let Some(mut game) = self.game.take() {
            game.reapply(self);
            self.game = Some(game);
        }
        self.sync_instance_game();
        self.ensure_audio();
        host
    }

    /// Put the first console's state back, saving instance `index`'s.
    pub(crate) fn leave_instance(&mut self, index: usize, host: &Settings) {
        if let Some(mut game) = self.game.take() {
            game.sync(self);
            self.game = Some(game);
        }
        let mut updated = self.settings();
        if let Some(instance) = self.instances.get(index) {
            // `settings()` reads the first console's window; this one's is
            // its own.
            updated.window = instance.window.clone();
        }
        let json = serde_json::to_string(&updated).unwrap_or_default();
        if let Some(instance) = self.instances.get_mut(index) {
            if json != instance.saved {
                updated.save_for(instance.id);
                instance.saved = json;
            }
            instance.settings = updated;
        }
        self.swap_live(index);
        self.apply_runtime_settings(host, 1);
    }

    /// Start (or stop) the game settings of the console in place when its
    /// cart changed, so the game's values land in its state.
    fn sync_instance_game(&mut self) {
        let rom =
            self.current_guest().filter(|_| self.remote_host.is_none()).map(|g| g.rom.clone());
        if self.game.as_ref().map(|game| &game.rom) == rom.as_ref() {
            return;
        }
        crate::file::game_config::GameConfig::end(self);
        if let Some(rom) = rom {
            crate::file::game_config::GameConfig::begin(self, &rom);
        }
    }

    /// Open the sound output the settings ask for, if it is not the one open.
    pub(crate) fn ensure_audio(&mut self) {
        use crate::file::settings::AudioOutput;
        if self.audio_opened.as_ref() == Some(&self.audio_output) {
            return;
        }
        // The old device closes first: some drivers refuse a second stream.
        self.audio = Err(String::new());
        self.audio = match &self.audio_output {
            AudioOutput::Off => Err(self.i18n().s(K::AudioOff)),
            AudioOutput::Default => Audio::spawn(),
            AudioOutput::Device(name) => Audio::spawn_on(Some(name)),
        };
        if let Ok(audio) = &mut self.audio {
            audio.volume = self.volume_level;
        }
        log::info!("instance{}: {}", self.active_instance, self.audio_status().text);
        self.audio_opened = Some(self.audio_output.clone());
    }

    /// Hand instance `index`'s console the JIT and renderer settings its own
    /// settings (now in place) ask for, on a change only: turning the JIT on
    /// starts an empty block cache.
    ///
    /// The console Remote Desktop streams must keep real time: on a link, one
    /// slow console slows both, and nobody sits at its window to notice. So it
    /// always draws 3D on a thread of its own, and has the JIT if the `first`
    /// console has it, whatever its own settings (off by default) say.
    pub(crate) fn tune_instance(&mut self, index: usize, first: &Settings) {
        let mut wanted = crate::guest::Tuning {
            jit: self.jit,
            fast_memory: self.jit_fast_memory,
            threaded_3d: self.video.threaded_software,
        };
        if self.remote_host.is_some() && self.active_instance == REMOTE_INSTANCE {
            wanted = wanted.streamed(first.jit, first.jit_fast_memory);
        }
        let Some(instance) = self.instances.get_mut(index) else { return };
        if instance.tuned == Some(wanted) {
            return;
        }
        if let Some(guest) = &instance.guest {
            guest.send(crate::guest::Command::Tune(wanted));
            instance.tuned = Some(wanted);
        }
    }

    /// Play what the console in place made, on its own output.
    pub(crate) fn play_instance_audio(&mut self) {
        let Some(samples) = self.current_guest().map(crate::guest::Guest::take_audio) else {
            return;
        };
        if let (Ok(audio), false) = (&mut self.audio, samples.is_empty()) {
            audio.push(&samples);
        }
    }

    /// Every instance's fps, measured from its frame count.
    pub(crate) fn measure_instance_fps(&mut self) {
        for instance in &mut self.instances {
            instance.measure_fps();
        }
    }
}
