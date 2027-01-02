//! Starting up, and everything remembered between runs.
//!
//! # Startup ([`MelonEgui::new`], called once by eframe)
//!
//! 1. Load `instance1/settings.json`, and each other instance's own.
//! 2. Build the state from them (the sound device opens on its own thread).
//! 3. `--renderer` overrides the saved renderer for this run only.
//! 4. Bind OpenGL to eframe's context and build the blitter (`init_gl`).
//! 5. Install a CJK font fallback, then the theme and UI scale.
//! 6. Boot the ROM given on the command line, and with `--mp` the second
//!    console too.
//!
//! [`MelonEgui::settings`] is the reverse: it gathers everything worth keeping
//! into a [`Settings`] for `settings.json`.

use super::*;

impl MelonEgui {
    /// `renderer` is `--renderer`'s override of the saved Video settings, for
    /// this run only — see `crate::take_renderer`.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        rom: Option<PathBuf>,
        shot: Option<(u64, PathBuf)>,
        renderer: Option<(crate::video::Renderer, u32)>,
        launch_second: bool,
    ) -> Self {
        let settings = Settings::load();
        let now = Instant::now();
        let mut app = Self {
            emu: None,
            // Every locale file, once. One that is broken or missing must not
            // stop the emulator starting: the English stands in, and
            // `report_translation_problems` says why.
            translations: crate::i18n::Translations::load(),
            language: settings.language,
            active_instance: 1,
            follow_main_language: settings.follow_main_language,
            username: settings.username,
            textures: None,
            screen_worker: crate::ui::screen_worker::ScreenWorker::spawn(
                "lunaris-screens1".to_owned(),
            ),
            paused: false,
            step_pending: false,
            view: settings.view,
            // `render` is deliberately forced on at startup whatever was saved:
            // a window that opens frozen reads as a crash.
            video: VideoOptions { render: true, ..settings.video },
            applied_render: None,
            gl_screen: None,
            gl_loaded: false,
            gl_share: None,
            applied_renderer: None,
            limit_framerate: settings.limit_framerate,
            mic_level: 0,
            speed: crate::speed::clamp(settings.speed),
            cheats: Vec::new(),
            cheats_enabled: settings.cheats_enabled,
            applied_cheats: None,
            jit: settings.jit,
            applied_jit: None,
            jit_fast_memory: settings.jit_fast_memory,
            system: settings.system.clone(),
            cheat_editor: CheatEditor::default(),
            cheat_selected: None,
            crash_report: None,
            font_fallback: None,
            pads: crate::pad::Pads::new(),
            keyboard_enabled: settings.keyboard_enabled,
            pad_enabled: settings.pad_enabled,
            pad_choice: settings.pad.clone(),
            // Opened below by `ensure_audio`, once the strings it reports in
            // can be looked up. `CreationContext` already runs after winit has
            // taken the UI thread, and the device gets a thread of its own
            // regardless.
            audio: Err(String::new()),
            audio_output: settings.audio_output.clone(),
            audio_opened: None,
            volume_level: settings.volume,
            audio_sync: settings.audio_sync,
            pause_when_unfocused: false,
            confirm_on_quit: false,
            dark_theme: settings.dark_theme,
            ui_scale: if settings.ui_scale > 0.0 { settings.ui_scale } else { 1.0 },
            window_opacity: clamp_opacity(settings.window_opacity),
            applied_opacity: None,
            save_dir: settings
                .save_dir
                .or_else(|| Some(crate::file::settings::instance_data_dir(1, "saves"))),
            state_dir: settings
                .state_dir
                .or_else(|| Some(crate::file::settings::instance_data_dir(1, "states"))),
            clock: crate::emu::utc_clock(),
            clock_note: Notice::default(),
            ram_search: RamSearch::default(),
            recents: settings.recents,
            rom_dir: settings.rom_dir,
            launcher: Default::default(),
            launcher_dirty: true,
            panes: settings.open_panes,
            settings_page: Pane::Console,
            volume_before_mute: 1.0,
            game: None,
            second_window: false,
            airwaves: Airwaves::new(),
            instances: (2..=crate::file::settings::INSTANCE_COUNT).map(Instance::load).collect(),
            lan_pending: None,
            lan_rom: None,
            lan: None,
            lan_discovery: None,
            lan_player_name: settings.lan_player_name.clone(),
            lan_max_players: settings.lan_max_players,
            mode: Mode::Local,
            remote_host: None,
            remote_client: None,
            save_sync: Default::default(),
            remote_pending: None,
            remote_cancel: None,
            remote_pending_host: false,
            remote_probe: ::remote::Prober::start()
                .inspect_err(|e| log::warn!("no Remote Desktop prober: {e}"))
                .ok(),
            remote_readiness: Notice::default(),
            remote_tuning: settings.remote,
            remote_hide_window: settings.remote_hide_window,
            remote_stats: None,
            bindings: settings.bindings.clone(),
            binding_presets: crate::bindings::load_presets(1),
            binding_presets_of: 1,
            preset_name: String::new(),
            capture: crate::bindings::Capture::default(),
            listening: None,
            dialog: None,
            // The environment variable still wins, because it is what a
            // scripted two-machine test sets; otherwise the address is the last
            // one that was typed, read back out of `settings.json`.
            lan_guest_address: std::env::var("MELON_EGUI_LAN_ADDR")
                .unwrap_or_else(|_| settings.lan_host_address.clone()),
            lan_bind_address: settings.lan_bind_address.clone(),
            // Filled in below, once the strings can be looked up.
            lan_status: Notice::default(),
            lan_room: String::new(),
            screens_live: [true, true],
            frame_debt: 0.0,
            last_tick: now,
            last_save_flush: now,
            fps_frames: 0,
            fps_since: now,
            fps: 0.0,
            osd: None,
            undo_state: None,
            frames_run: 0,
            shot,
            shot_capture: None,
            window: crate::app::WindowConfig::default(),
        };
        app.ensure_audio();
        if let Some((renderer, scale)) = renderer {
            app.video.renderer = renderer;
            app.video.internal_scale = scale;
        }
        if let Some(gl) = &cc.gl {
            app.init_gl(gl);
        }

        app.lan_status = Notice::quiet(Severity::Info, app.i18n().s(K::LanStatusOffline));
        app.lan_room = app.i18n().s(K::LanNoRoom);
        app.report_translation_problems();
        // Before the theme, so the first frame drawn already has it: a ROM
        // title in kana is otherwise a row of boxes until something else
        // rebuilds the font atlas.
        app.font_fallback = crate::fonts::install(&cc.egui_ctx);
        let note = app.font_note();
        log::log!(note.severity.level(), "{}", note.text);
        app.set_theme(&cc.egui_ctx, app.dark_theme);
        if settings.ui_scale > 0.0 {
            cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        }
        match rom {
            Some(rom) => app.load(&rom),
            None => app.post(app.i18n().s(K::NoCartHint)),
        }
        // `--mp`, which only means anything once a cart is loaded.
        if launch_second && app.is_loaded() {
            app.launch_instance();
        }
        app
    }

    /// Bind melonDS's GL entry points and build the blitter, against eframe's
    /// context (current on this thread now; the shader must live in the
    /// context that draws it). Either failing leaves the software renderer.
    fn init_gl(&mut self, gl: &std::sync::Arc<eframe::glow::Context>) {
        self.gl_loaded = melon_core_api::gl_load(std::sync::Arc::clone(gl));
        self.gl_share = crate::gl_share::GlShare::capture(gl);
        match melon_core_api::gl_info() {
            // A driver can bind and still be too old for melonDS's shaders.
            Some(info) => log::info!("OpenGL bound: {info}"),
            None => log::warn!(
                "could not bind OpenGL for this context, so the OpenGL renderers are \
                 unavailable and the software rasteriser is used"
            ),
        }
        match gl_screen::Screen::new(gl) {
            Ok(screen) => self.gl_screen = Some(std::sync::Arc::new(screen)),
            Err(e) => log::warn!("no GL blitter ({e}); OpenGL renderer disabled"),
        }
    }

    /// Record `rom` at the top of the recent list and save.
    pub(crate) fn push_recent(&mut self, rom: &Path) {
        let mut settings = self.settings();
        settings.push_recent(rom);
        self.recents = settings.recents.clone();
        self.launcher_dirty = true;
        settings.save();
    }

    /// Collect everything worth remembering and write it out.
    pub(crate) fn persist(&self) {
        self.settings().save_for(self.active_instance);
        if let Some(game) = &self.game {
            let mut game = game.clone();
            game.sync(self);
            game.save();
        }

        // The translation templates are written at startup instead — see
        // `crate::file::settings::ensure_instance_layout`. A front end killed by the
        // task manager never reaches here, and a template nobody can find is
        // no better than none.
    }

    /// Everything worth remembering, gathered up: the global settings, even
    /// while a game runs on its own (see [`crate::file::game_config`]).
    pub(crate) fn settings(&self) -> Settings {
        let mut settings = self.runtime_settings();
        if let Some(game) = &self.game {
            game.globals_into(&mut settings);
        }
        settings
    }

    /// The settings in effect now, a running game's own included.
    pub(crate) fn runtime_settings(&self) -> Settings {
        Settings {
            recents: self.recents.clone(),
            rom_dir: self.rom_dir.clone(),
            view: self.view,
            video: self.video,
            open_panes: self.panes.clone(),
            limit_framerate: self.limit_framerate,
            audio_sync: self.audio_sync,
            speed: self.speed,
            cheats_enabled: self.cheats_enabled,
            jit: self.jit,
            jit_fast_memory: self.jit_fast_memory,
            system: self.system.clone(),
            volume: self.volume(),
            state_dir: self.state_dir.clone(),
            save_dir: self.save_dir.clone(),
            ui_scale: self.ui_scale,
            dark_theme: self.dark_theme,
            window_opacity: self.window_opacity,
            language: self.language.clone(),
            follow_main_language: self.follow_main_language,
            username: self.username.clone(),
            // Remembered so a VPN address, which nobody has memorised, is typed
            // once rather than once per session.
            lan_host_address: self.lan_guest_address.clone(),
            lan_bind_address: self.lan_bind_address.clone(),
            lan_player_name: self.lan_player_name.clone(),
            lan_max_players: self.lan_max_players,
            remote: self.remote_tuning,
            remote_hide_window: self.remote_hide_window,
            bindings: self.bindings.clone(),
            keyboard_enabled: self.keyboard_enabled,
            pad_enabled: self.pad_enabled,
            pad: self.pad_choice.clone(),
            audio_output: self.audio_output.clone(),
            window: self.window.clone(),
        }
    }

    /// Apply persisted settings to the currently active UI runtime.
    pub(crate) fn apply_runtime_settings(&mut self, settings: &Settings, instance: u32) {
        self.active_instance = instance;
        self.username.clone_from(&settings.username);
        self.follow_main_language = settings.follow_main_language;
        self.view = settings.view;
        self.video = VideoOptions { render: true, ..settings.video };
        self.limit_framerate = settings.limit_framerate;
        self.audio_sync = settings.audio_sync;
        self.speed = crate::speed::clamp(settings.speed);
        self.cheats_enabled = settings.cheats_enabled;
        self.jit = settings.jit;
        self.jit_fast_memory = settings.jit_fast_memory;
        self.system.clone_from(&settings.system);
        self.dark_theme = settings.dark_theme;
        self.ui_scale = if settings.ui_scale > 0.0 { settings.ui_scale } else { 1.0 };
        self.window_opacity = clamp_opacity(settings.window_opacity);
        self.save_dir = settings
            .save_dir
            .clone()
            .or_else(|| Some(crate::file::settings::instance_data_dir(instance, "saves")));
        self.state_dir = settings
            .state_dir
            .clone()
            .or_else(|| Some(crate::file::settings::instance_data_dir(instance, "states")));
        self.recents = settings.recents.clone();
        self.rom_dir = settings.rom_dir.clone();
        self.launcher_dirty = true;
        self.panes = settings.open_panes.clone();
        self.lan_player_name = settings.lan_player_name.clone();
        self.lan_max_players = settings.lan_max_players;
        self.remote_tuning = settings.remote;
        self.remote_hide_window = settings.remote_hide_window;
        self.bindings = settings.bindings.clone();
        self.keyboard_enabled = settings.keyboard_enabled;
        self.pad_enabled = settings.pad_enabled;
        self.pad_choice = settings.pad.clone();
        self.audio_output = settings.audio_output.clone();
        self.volume_level = settings.volume;
        if instance == 1 || !settings.follow_main_language {
            self.set_language(&settings.language);
        }
        if let Ok(audio) = &mut self.audio {
            audio.volume = settings.volume;
        }
    }

    // -- state the menu and the panes ask about -----------------------------

    /// Switch the UI's language.
    ///
    /// A lookup, not a load: every language's strings were read once at
    /// startup ([`crate::i18n::Translations`]). That matters because the two
    /// consoles may be set to different languages, and `guest_view` applies
    /// each console's settings once per repaint — a load here would be two file
    /// reads and two map rebuilds per frame for as long as the second window is
    /// open.
    pub fn set_language(&mut self, language: &crate::i18n::Language) {
        if self.language != *language {
            self.language.clone_from(language);
        }
    }

    /// Re-say the status lines that were stored as text, after the user picked
    /// a new language.
    ///
    /// Only the idle wording: a line describing a live or pending connection
    /// names addresses this cannot reconstruct, and is replaced by the next
    /// event on that connection anyway. Not done in [`Self::set_language`],
    /// which runs twice per repaint while the second window is open.
    pub fn retranslate_idle_status(&mut self) {
        let busy = self.lan_pending.is_some() || self.lan.is_some() || self.remote_running();
        if !busy {
            self.lan_status = Notice::quiet(Severity::Info, self.i18n().s(K::LanStatusOffline));
            self.lan_room = self.i18n().s(K::LanNoRoom);
        }
    }

    /// Which font fills in for CJK text, said in the current language.
    #[must_use]
    pub fn font_note(&self) -> Notice {
        match &self.font_fallback {
            Some(path) => {
                Notice::quiet(Severity::Success, self.i18n().f(K::CjkFallback, &[&path.display()]))
            }
            None => Notice::quiet(Severity::Warn, self.i18n().s(K::NoCjkFont)),
        }
    }

    /// Read `locales/` again, and say what could not be read.
    pub fn reload_translations(&mut self) {
        self.translations = crate::i18n::Translations::load();
        self.report_translation_problems();
    }

    /// Say which locale files could not be read, and whether the language the
    /// settings name is missing, in which case the UI is in English.
    pub(crate) fn report_translation_problems(&mut self) {
        for problem in self.translations.take_problems() {
            let said = self.i18n().f(K::LocaleUnreadable, &[&problem]);
            self.post_message(Severity::Warn, said);
        }
        if self.translations.locale(&self.language).is_none() {
            let dir = crate::i18n::Translations::dir();
            let said = self.i18n().f(K::LocaleMissing, &[&self.language, &dir.display()]);
            self.post_message(Severity::Warn, said);
        }
    }

    /// The strings for the language currently in force.
    #[must_use]
    pub fn i18n(&self) -> &crate::i18n::I18nMap {
        self.translations.get(&self.language)
    }

    /// Write the settings out, for a pane that changed one.
    pub fn save_settings(&self) {
        self.persist();
    }
}
