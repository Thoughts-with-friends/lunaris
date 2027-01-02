//! The windows beside the main one, the `--shot` capture, and remembering the
//! main window's position.
//!
//! # The other consoles' windows ([`MelonEgui::guest_view`])
//!
//! Each has its own `instanceN/settings.json` (view, language, theme,
//! controls, sound...), yet is drawn by the same `MelonEgui` and the same
//! panes. So each repaint, for each instance with a console (see
//! [`crate::app::Instance`]):
//!
//! ```text
//!  1. enter_instance        its settings and per-instance state in place
//!  2. play its sound, upload its newest picture
//!  3. draw its viewport: menu bar, status bar, screens, panes; hand its
//!     input to its thread; read its close button
//!  4. leave_instance        saved if changed, the first console's back
//!  5. act on its menu click (apply_to_guest)
//! ```

use crate::app::*;

impl MelonEgui {
    /// Keys and touch for the console in place, read from *its* viewport's
    /// input (egui keeps one per viewport, so one keypress cannot drive two
    /// consoles), with its own bindings and controller. Runs inside its
    /// viewport's pass, so the input is this pass's rather than the previous
    /// one's.
    fn send_guest_input(&mut self, ctx: &egui::Context, touch: Option<(u16, u16)>) {
        self.poll_rebind(ctx);
        let pad = self.pad_sample();
        let keys = self.held_keys(ctx, pad.keys);
        if let Some(guest) = self.current_guest() {
            guest.set_input(keys, touch);
        }
    }

    /// Every other console's window: its own screens, menu, panes and input.
    pub(crate) fn guest_view(&mut self, ctx: &egui::Context) {
        self.measure_instance_fps();
        for index in 0..self.instances.len() {
            self.instance_view(ctx, index);
        }
    }

    /// Instance `index`'s window, if its console runs.
    fn instance_view(&mut self, ctx: &egui::Context, index: usize) {
        let Some((id, true)) = self.instances.get(index).map(|it| (it.id, it.guest.is_some()))
        else {
            return;
        };
        // The first console's game and cheats are set aside with the rest of
        // its state, so nothing drawn here reads or saves them.
        let host_settings = self.enter_instance(index);
        self.tune_instance(index, &host_settings);
        // A host that keeps the streamed console's window closed: it only
        // plays for the remote player, so its picture and sound are dropped
        // here rather than left to pile up.
        if self.remote_hide_window && self.remote_host.is_some() && id == REMOTE_INSTANCE {
            if let Some(guest) = self.current_guest() {
                let _ = (guest.take_screens(), guest.take_audio());
            }
            self.leave_instance(index, &host_settings);
            return;
        }
        self.play_instance_audio();
        // Converted (and xBRZ-scaled) on the instance's screen worker, not
        // here: see `crate::ui::screen_worker` for what doing it here cost.
        let screens = self.current_guest().and_then(crate::guest::Guest::take_screens);
        let (video, view) = (self.video, self.view);
        if let Some(instance) = self.instances.get_mut(index)
            && let Some(worker) = &instance.screens
        {
            if let Some(screens) = screens {
                worker.submit(screens, video.upscale, video.upscale_factor());
            }
            if let Some(images) = worker.take() {
                crate::ui::layout::upload_images(
                    ctx,
                    &mut instance.textures,
                    [&format!("instance{id}-top"), &format!("instance{id}-bottom")],
                    images,
                    &view,
                );
            }
        }
        let textures = self.instances.get(index).and_then(|it| it.textures.clone());
        let mut shown = textures.map(|textures| self.show_guest_window(ctx, index, textures));
        // Settings belong to the viewport that opened them. Dispatch while
        // this instance's runtime settings are still installed.
        if let Some((action, _)) = &mut shown
            && matches!(
                action,
                Some(Action::OpenSettings | Action::OpenPage(_) | Action::TogglePane(_))
            )
            && let Some(action) = action.take()
        {
            self.apply_to_guest(id, action);
        }
        if self.remote_host.is_none() || id != REMOTE_INSTANCE {
            self.apply_cheats();
        }
        self.leave_instance(index, &host_settings);

        let Some((action, closed)) = shown else { return };
        ctx.set_zoom_factor(self.ui_scale);
        self.set_theme(ctx, self.dark_theme);
        // Routed to *this* console (it used to drive the first one).
        if let Some(action) = action {
            self.apply_to_guest(id, action);
        }
        if closed {
            if self.remote_host.is_some() && id == REMOTE_INSTANCE {
                self.stop_remote();
            } else {
                self.close_guest(id);
            }
        }
    }

    /// Draw instance `index`'s viewport. Returns its menu or status-bar click
    /// (if any) and whether its close button was pressed.
    fn show_guest_window(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        textures: [TextureHandle; 2],
    ) -> (Option<Action>, bool) {
        let Some((viewport, placed)) =
            self.instances.get(index).map(|it| (it.viewport(), it.opened_at.clone()))
        else {
            return (None, false);
        };
        let view = self.resolved_view();
        let builder = egui::ViewportBuilder::default()
            .with_title(format!(
                "{} — {}",
                self.i18n().f(crate::i18n::I18nKey::InstanceTitle, &[&self.active_instance]),
                self.cart_label()
            ))
            // winit's drag-and-drop initialises COM as STA, which conflicts with
            // the audio thread's MTA (see `crate::audio`).
            .with_drag_and_drop(false);
        // Where it was last time. Fixed for the window's life: egui re-applies
        // a builder that changes, which would fight the user moving it.
        let builder = placed.place(builder);

        let (mut action, mut closed) = (None, false);
        ctx.show_viewport_immediate(viewport, builder, |ui, _class| {
            let ctx = &ui.ctx().clone();
            ctx.set_zoom_factor(self.ui_scale);
            self.set_theme(ctx, self.dark_theme);
            egui::Panel::top("instance-menu").show(ui, |ui| action = menu::bar(self, ui));
            egui::Panel::bottom("instance-status")
                .exact_size(crate::ui::status::STATUS_HEIGHT)
                .show(ui, |ui| {
                    if let Some(clicked) = self.status_bar(ui) {
                        action = Some(clicked);
                    }
                });
            let bottom = screen_panel(ui, &view, &textures).bottom;
            super::screen::register_touch(ui, bottom);
            let touch = super::screen::screen_touch(ctx, view.rotation);
            if let Some(instance) = self.instances.get_mut(index) {
                instance.touch = touch;
            }
            self.send_guest_input(ctx, touch);
            panes::show(self, ctx);
            // Resizing must use *this* viewport's context, or the wrong window
            // would resize.
            if let Some(Action::ScreenSize(scale)) = action {
                self.resize_for_scale(ctx, scale);
                action = None;
            }
            let info = ctx.input(|i| i.viewport().clone());
            closed = info.close_requested();
            if let Some(instance) = self.instances.get_mut(index) {
                instance.window.remember(&info);
            }
        });
        (action, closed)
    }

    /// A second window showing the *same* console (melonDS's "Open new
    /// window"). It shares the textures, so it costs a blit and no emulation.
    pub(crate) fn second_view(&mut self, ctx: &egui::Context) {
        if !self.second_window {
            return;
        }
        let Some(textures) = self.textures.clone() else {
            return;
        };
        let view = self.resolved_view();
        let id = egui::ViewportId::from_hash_of("lunaris-second-view");
        let builder = egui::ViewportBuilder::default()
            .with_title(self.i18n().t(crate::i18n::I18nKey::SecondViewTitle))
            .with_inner_size(default_window_size())
            .with_drag_and_drop(false);

        let mut closed = false;
        ctx.show_viewport_immediate(id, builder, |ui, _class| {
            screen_panel(ui, &view, &textures);
            closed = ui.input(|i| i.viewport().close_requested());
        });
        if closed {
            self.second_window = false;
        }
    }

    /// Drive a pending `--shot`: once enough frames have run, ask egui for a
    /// screenshot; when it arrives (a later repaint), write it and quit.
    pub(crate) fn service_shot(&mut self, ctx: &egui::Context) {
        let Some((at, path)) = &self.shot else {
            return;
        };

        if let Some(image) = self.shot_capture.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let rgba: Vec<u8> = image.pixels().iter().flat_map(Color32::to_array).collect();
            let [w, h] = image.resolution();
            save_png(path, &rgba, w, h, image::ExtendedColorType::Rgba8);
            self.shot_core_picture(path.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.shot_capture.is_none() && self.frames_run >= *at {
            let (tx, rx) = std::sync::mpsc::channel();
            self.shot_capture = Some(rx);
            log::info!("shot: {} frames run, requesting capture", self.frames_run);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |image| {
                    // Only fails once the window is already closing.
                    let _ = tx.send(image);
                }),
            ));
        }
    }

    /// Under an OpenGL renderer, also write the core's own texture at its
    /// internal resolution (`<out>_core_top.png`, `<out>_core_bottom.png`):
    /// the window capture cannot show that the internal resolution was used.
    pub(crate) fn shot_core_picture(&mut self, path: PathBuf) {
        let Some(console) = &self.emu else { return };
        let mut emu = console.lock();
        let Some(output) = emu.nds.gl_output() else { return };

        let (w, h) = (output.width as usize, output.height as usize);
        let mut pixels = vec![0u32; w * h];
        for (screen, name) in [(0u8, "top"), (1, "bottom")] {
            if emu.nds.gl_read_output(screen, &mut pixels) == 0 {
                log::error!("shot: could not read the {name} screen back from the GL renderer");
                continue;
            }
            // BGRA in memory, like the software framebuffers.
            let rgb: Vec<u8> = pixels
                .iter()
                .flat_map(|&px| [(px >> 16) as u8, (px >> 8) as u8, px as u8])
                .collect();
            let out = path.with_file_name(format!(
                "{}_core_{name}.png",
                path.file_stem().unwrap_or_default().to_string_lossy()
            ));
            save_png(&out, &rgb, w, h, image::ExtendedColorType::Rgb8);
        }
    }

    /// Remember the main window's position and size for the next run.
    pub(crate) fn update_window_info(&mut self, ctx: &egui::Context) {
        // Read inside `input`, written outside it: writing while egui holds its
        // input lock would deadlock.
        let info = ctx.input(|i| i.raw.viewports.get(&egui::ViewportId::ROOT).cloned());
        if let Some(info) = info {
            self.window.remember(&info);
        }
    }
}

impl WindowConfig {
    /// Take a window's position and size from what egui last saw of it.
    pub(crate) fn remember(&mut self, info: &egui::ViewportInfo) {
        let maximized = info.maximized.unwrap_or(false);
        // A maximised window's rectangle is not the one to restore to.
        if !maximized {
            if let Some(pos) = info.outer_rect.map(|rect| rect.min) {
                (self.pos_x, self.pos_y) = (pos.x, pos.y);
            }
            if let Some(size) = info.inner_rect.map(|rect| rect.size()) {
                (self.width, self.height) = (size.x, size.y);
            }
        }
        self.maximized = maximized;
    }

    /// A window opened where this one was.
    pub(crate) fn place(&self, builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
        builder
            .with_inner_size([self.width, self.height])
            .with_position([self.pos_x, self.pos_y])
            .with_maximized(self.maximized)
    }
}

/// Write a PNG for `--shot`, logging the outcome either way.
fn save_png(path: &Path, bytes: &[u8], w: usize, h: usize, colour: image::ExtendedColorType) {
    match image::save_buffer(path, bytes, w as u32, h as u32, colour) {
        Ok(()) => log::info!("shot: wrote {} ({w}x{h})", path.display()),
        Err(e) => log::error!("shot: failed to write {}: {e}", path.display()),
    }
}

/// The main window's last position and size, saved in `settings.json`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    /// Left edge of the outer window (including OS decorations).
    pub pos_x: f32,
    /// Top edge of the outer window.
    pub pos_y: f32,
    /// Inner width (excluding OS decorations).
    pub width: f32,
    /// Inner height (excluding the title bar).
    pub height: f32,
    /// Whether the window was maximised when it closed.
    pub maximized: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self { pos_x: 100.0, pos_y: 100.0, width: 512.0, height: 768.0, maximized: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(min: Pos2, size: egui::Vec2, maximized: bool) -> egui::ViewportInfo {
        egui::ViewportInfo {
            outer_rect: Some(Rect::from_min_size(min, size)),
            inner_rect: Some(Rect::from_min_size(min, size)),
            maximized: Some(maximized),
            ..Default::default()
        }
    }

    #[test]
    fn a_window_remembers_where_it_was_but_not_its_maximised_rectangle() {
        let mut window = WindowConfig::default();
        window.remember(&info(pos2(300.0, 40.0), egui::vec2(600.0, 900.0), false));
        assert_eq!(
            (window.pos_x, window.pos_y, window.width, window.height),
            (300.0, 40.0, 600.0, 900.0)
        );
        window.remember(&info(pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0), true));
        assert!(window.maximized);
        window.remember(&info(pos2(-8.0, -8.0), egui::vec2(1936.0, 1096.0), true));
        assert_eq!((window.width, window.height), (600.0, 900.0), "restores to the size before");
    }
}
