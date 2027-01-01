//! Small getters and setters the menus and panes use, plus the OSD message
//! helpers (`post*`) every command reports through.

use super::*;

impl MelonEgui {
    /// While the Input dialog is waiting, turn the next key or pad press into
    /// a binding (Escape cancels). Runs before key sampling, so the press does
    /// not also reach the cart.
    pub(crate) fn poll_rebind(&mut self, ctx: &egui::Context) {
        let Some((input, target)) = self.listening else { return };

        // Escape also cancels a controller binding — the only way out when the
        // pad is unplugged.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.listening = None;
            self.capture.reset();
            return;
        }

        // Everything held from the first press until all of it is let go is
        // one chord, from the keyboard or from a pad, whichever came first;
        // see `crate::bindings`'s Chords note.
        let mut held = ctx.input(crate::bindings::held_keys);
        held.extend(self.pads.held_parts());
        if let Some(chord) = self.capture.update(&held) {
            self.bindings.bind(input, target, &chord);
            self.listening = None;
            self.persist();
        }
    }

    // -- the console this window drives -----------------------------------
    //
    // Everything below asks `active_instance` which console that is, so the
    // panes and chips are the same code in every window. The first console is
    // `self.emu`, locked for each call (see `console.rs`); the others run on
    // threads of their own, so they are read from what they last published and
    // driven by queued commands.

    /// Run `f` on the first console, waiting for its thread to finish the
    /// frame it is on. `None` without a cart.
    pub(crate) fn with_emu<R: Send>(&self, f: impl FnOnce(&mut Emu) -> R + Send) -> Option<R> {
        self.emu.as_ref().map(|console| console.run(f))
    }

    /// Whether the console this window drives is running a cart.
    pub fn is_loaded(&self) -> bool {
        if self.drives_guest() { self.current_guest().is_some() } else { self.emu.is_some() }
    }

    /// Whether the window being drawn is another console's than the first.
    pub(crate) const fn drives_guest(&self) -> bool {
        self.active_instance != 1
    }

    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Each other running console's id and frame count. Numbers that keep
    /// climbing show the consoles really run concurrently.
    pub fn guest_frames(&self) -> Vec<(u32, u32)> {
        self.instances
            .iter()
            .filter_map(|it| it.guest.as_ref().map(|guest| (it.id, guest.frame_count())))
            .collect()
    }

    /// Whether any console runs beside the first.
    pub fn has_guest(&self) -> bool {
        self.guests().next().is_some()
    }

    pub fn recent_roms(&self) -> &[PathBuf] {
        &self.recents
    }

    pub fn open_panes(&self) -> Vec<Pane> {
        self.panes.clone()
    }

    pub fn close_pane(&mut self, pane: Pane) {
        self.panes.retain(|open| *open != pane);
    }

    /// What melonDS shows next to "DS slot:".
    pub fn cart_label(&self) -> String {
        if self.drives_guest()
            && let Some(guest) = self.current_guest()
        {
            return guest.rom.file_name().unwrap_or_default().to_string_lossy().into_owned();
        }
        self.emu.as_ref().map_or_else(
            || self.i18n().s(K::None),
            |console| {
                let rom = &console.cart.rom;
                rom.file_name()
                    .map_or_else(|| rom.display().to_string(), |n| n.to_string_lossy().into_owned())
            },
        )
    }

    /// The game controllers the last repaint saw, for the Controls page.
    pub fn connected_pads(&self) -> Vec<String> {
        self.pads.connected().map(str::to_owned).collect()
    }

    /// `(lid closed, battery okay)` read from the core, or `None` without a
    /// cart. Read rather than mirrored, so a cart's own changes show.
    pub fn power_state(&mut self) -> Option<crate::emu::Power> {
        if self.drives_guest() {
            return self.current_guest().map(crate::guest::Guest::power);
        }
        self.with_emu(|emu| crate::emu::Power::of(&mut emu.nds))
    }

    pub fn set_lid_closed(&mut self, closed: bool) {
        if self.drives_guest() {
            return self.command_guest(self.active_instance, crate::guest::Command::SetLid(closed));
        }
        self.with_emu(|emu| emu.nds.set_lid_closed(closed));
    }

    pub fn set_battery_okay(&mut self, okay: bool) {
        if self.drives_guest() {
            return self
                .command_guest(self.active_instance, crate::guest::Command::SetBattery(okay));
        }
        self.with_emu(|emu| emu.nds.set_battery_okay(okay));
    }

    pub fn set_dsi_battery(&mut self, battery: melon_core_api::DsiBattery) {
        if self.drives_guest() {
            let command = crate::guest::Command::SetDsiBattery(battery);
            return self.command_guest(self.active_instance, command);
        }
        self.with_emu(|emu| emu.nds.set_dsi_battery(battery));
    }

    /// The ROM info pane's rows: what each is called, and its value.
    pub fn cart_info(&self) -> Option<Vec<(K, String)>> {
        let (info, rom) = if self.drives_guest() {
            let cart = self.current_guest()?.cart()?;
            (cart.info, cart.rom)
        } else {
            let cart = &self.emu.as_ref()?.cart;
            (cart.info.clone(), cart.rom.clone())
        };
        Some(vec![
            (K::InfoTitle, info.title),
            (K::InfoGameCode, info.gamecode),
            (K::InfoMakerCode, info.maker),
            (K::InfoRomSize, format!("{:.1} MiB", info.size as f64 / (1024.0 * 1024.0))),
            (K::InfoFile, rom.display().to_string()),
        ])
    }

    pub fn state_slot_exists(&self, slot: u8) -> bool {
        if self.drives_guest() {
            let index = usize::from(slot.saturating_sub(1));
            return self
                .current_guest()
                .and_then(crate::guest::Guest::cart)
                .and_then(|cart| cart.state_paths.get(index).cloned())
                .is_some_and(|path| path.exists());
        }
        let index = usize::from(slot.saturating_sub(1));
        self.emu
            .as_ref()
            .and_then(|console| console.cart.state_paths.get(index))
            .is_some_and(|path| path.exists())
    }

    pub const fn can_undo_state_load(&self) -> bool {
        self.undo_state.is_some()
    }

    /// What the Audio settings pane says about the device.
    pub fn audio_status(&self) -> Notice {
        match &self.audio {
            Ok(audio) => Notice::quiet(
                Severity::Success,
                self.i18n().f(K::AudioPlayingOn, &[&audio.description()]),
            ),
            Err(e) => Notice::quiet(Severity::Error, self.i18n().f(K::AudioNone, &[e])),
        }
    }

    /// Whether there is a device to configure at all.
    pub const fn has_audio(&self) -> bool {
        self.audio.is_ok()
    }

    pub const fn volume(&self) -> f32 {
        self.volume_level
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume_level = volume;
        if let Ok(audio) = &mut self.audio {
            audio.volume = volume;
        }
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, dark: bool) {
        self.dark_theme = dark;
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    }

    /// The background behind the screens, at the window's opacity.
    pub fn backdrop(&self) -> Color32 {
        Color32::BLACK.gamma_multiply(self.window_opacity)
    }

    /// Make the panels (menu bar, status bar, panes) as opaque as
    /// [`Self::window_opacity`] says, in both themes; the window itself is
    /// cleared to nothing (`clear_color`), so what is left shows the desktop.
    /// Only on a change: the styles are copied each time.
    pub fn apply_opacity(&mut self, ctx: &egui::Context) {
        let opacity = clamp_opacity(self.window_opacity);
        if self.applied_opacity == Some(opacity) {
            return;
        }
        for (theme, base) in [
            (egui::Theme::Dark, egui::Visuals::dark()),
            (egui::Theme::Light, egui::Visuals::light()),
        ] {
            ctx.style_mut_of(theme, |style| {
                style.visuals.panel_fill = base.panel_fill.gamma_multiply(opacity);
                style.visuals.window_fill = base.window_fill.gamma_multiply(opacity);
            });
        }
        self.applied_opacity = Some(opacity);
    }

    // -- the Date and time dialog -------------------------------------------

    /// Push the dialog's clock into the console.
    pub fn apply_clock(&mut self) {
        let clock = self.clock;
        let tr = self.translations.get(&self.language);
        match self.with_emu(|emu| emu.set_clock(clock)) {
            Some(()) => {
                let when = format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    clock.year, clock.month, clock.day, clock.hour, clock.minute, clock.second
                );
                self.clock_note = Notice::new(Severity::Success, tr.f(K::ClockSet, &[&when]));
            }
            None => self.clock_note = Notice::new(Severity::Warn, tr.s(K::NoCartLoaded)),
        }
        // Every console, always: two carts that disagree about the date behave
        // differently in any game that checks it, and on a link that is a
        // desync waiting to happen.
        for guest in self.guests() {
            guest.send(crate::guest::Command::SetClock(clock));
        }
    }

    /// Post an OSD message from a pane, at whatever severity it earned.
    pub fn post_message(&mut self, severity: Severity, message: impl Into<String>) {
        // Some errors arrive as they were written, in English.
        let message = self.i18n().message(&message.into());
        self.osd = Some((Notice::new(severity, message), Instant::now()));
    }

    /// Show `dir` in the system file manager, creating it first.
    pub fn reveal(&mut self, dir: &Path) {
        if let Err(error) = std::fs::create_dir_all(dir) {
            self.post_error(self.i18n().f(K::CannotCreate, &[&dir.display(), &error]));
            return;
        }
        let command = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        match std::process::Command::new(command).arg(dir).spawn() {
            // `explorer` exits non-zero even on success, so a spawned child is
            // as much confirmation as there is to be had.
            Ok(_) => self.post_ok(self.i18n().f(K::Opened, &[&dir.display()])),
            Err(error) => self.post_error(self.i18n().f(K::CannotOpen, &[&dir.display(), &error])),
        }
    }

    /// Post a neutral OSD message: a state change worth mentioning.
    pub(crate) fn post(&mut self, message: impl Into<String>) {
        self.post_message(Severity::Info, message);
    }

    /// Post a failure. Red on screen, `error!` in the log.
    pub(crate) fn post_error(&mut self, message: impl Into<String>) {
        self.post_message(Severity::Error, message);
    }

    /// Post a caveat: it happened, but not as asked. Yellow, `warn!`.
    pub(crate) fn post_warn(&mut self, message: impl Into<String>) {
        self.post_message(Severity::Warn, message);
    }

    /// Post a success. Green on screen.
    pub(crate) fn post_ok(&mut self, message: impl Into<String>) {
        self.post_message(Severity::Success, message);
    }

    /// Open or close one of the auxiliary windows.
    pub fn toggle_pane(&mut self, pane: Pane) {
        // A settings page: switch the one dialog to it, or close it if it is
        // the page already showing.
        if pane.is_settings() {
            if self.settings_page_open() == Some(pane) {
                self.close_settings();
            } else {
                self.show_settings_page(pane);
            }
            return;
        }
        if let Some(at) = self.panes.iter().position(|open| *open == pane) {
            self.panes.remove(at);
        } else {
            self.panes.push(pane);
        }
    }

    /// Whether a dialog that takes typing is open: the settings, the game's
    /// own settings or the cheats. The keyboard is theirs meanwhile, so that a
    /// value typed into a field does not also press the console's buttons.
    pub fn keyboard_held_by_ui(&self) -> bool {
        self.panes
            .iter()
            .any(|pane| pane.is_settings() || matches!(pane, Pane::Cheats | Pane::GameProperties))
    }

    /// The settings dialog's page, if the dialog is open.
    pub fn settings_page_open(&self) -> Option<Pane> {
        // The last one: an older settings file may hold several.
        self.panes.iter().rev().copied().find(|pane| pane.is_settings())
    }

    /// Open the settings dialog on `page` (or switch it there).
    pub fn show_settings_page(&mut self, page: Pane) {
        self.panes.retain(|open| !open.is_settings());
        self.panes.push(page);
        self.settings_page = page;
    }

    /// Close the settings dialog, remembering its page for next time.
    pub fn close_settings(&mut self) {
        if let Some(page) = self.settings_page_open() {
            self.settings_page = page;
        }
        self.panes.retain(|open| !open.is_settings());
    }

    /// Emulation ▸ Settings: open the dialog where it was left, or close it.
    pub fn toggle_settings(&mut self) {
        if self.settings_page_open().is_some() {
            self.close_settings();
        } else {
            self.show_settings_page(self.settings_page);
        }
    }

    /// Whether the OpenGL renderers can be offered at all.
    pub const fn gl_available(&self) -> bool {
        self.gl_loaded && self.gl_screen.is_some()
    }

    /// The View options with `ScreenSizing::Auto` turned into whichever concrete
    /// sizing the console's current output calls for.
    pub(crate) fn resolved_view(&self) -> ViewOptions {
        ViewOptions {
            sizing: self.view.sizing.resolve(self.screens_live[0], self.screens_live[1]),
            ..self.view
        }
    }
}
