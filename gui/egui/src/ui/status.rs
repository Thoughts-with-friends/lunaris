//! The status bar at the bottom of the window: every item
//! is a chip that changes what it shows, or opens where it is set.
//!
//! The settings a chip shows open as a pop-up just above it (volume, speed,
//! renderer and internal resolution, xBRZ), the way Azahar's status bar
//! works, rather than as a window somewhere else.
//!
//! ```text
//!  ● Running · Pause  ⇄ Remote…  game.nds ……  59.8 fps  ♪ 100%  1x  1024×768  xBRZ 2x  ⚙ melonDS  instance1
//!   pause / resume    Wireless   ROM info     limiter   ╰──── pop-ups ─────────────╯  Settings  folder
//! ```
//!
//! What a click asks of the app is returned as an [`Action`] like a menu
//! entry's; what a pop-up sets is changed in place.

use egui::{Color32, RichText, Ui};

use crate::{
    app::{MelonEgui, Pane},
    i18n::I18nKey as K,
    ui::menu::Action,
    upscale,
    video::Renderer,
};

/// Height of the bar, in points (part of [`crate::app::CHROME_HEIGHT`]).
pub const STATUS_HEIGHT: f32 = 26.0;

const SUCCESS: Color32 = Color32::from_rgb(96, 214, 150);
const WARNING: Color32 = Color32::from_rgb(255, 196, 90);
const ACCENT: Color32 = Color32::from_rgb(124, 140, 255);
const ACCENT_2: Color32 = Color32::from_rgb(198, 120, 255);
const FAINT: Color32 = Color32::from_rgb(105, 110, 135);

/// Highest internal resolution the chip steps to (the core's own limit).
const MAX_INTERNAL_SCALE: u32 = 16;

/// "0.5x", "1x", "1.5x", ...
fn speed_label(speed: f32) -> String {
    format!("{speed}x")
}

/// Each xBRZ choice the pop-up lists: off, then 2x .. 6x.
fn xbrz_choices() -> impl Iterator<Item = (upscale::Method, u8)> {
    std::iter::once((upscale::Method::None, 0)).chain(
        (upscale::MIN_FACTOR.max(2)..=upscale::MAX_FACTOR).map(|f| (upscale::Method::Xbrz, f)),
    )
}

/// A pop-up anchored just above `chip`, opened and closed by clicking it and
/// closed by a click anywhere else. Returns what `add` returned while open.
fn popup_above<R>(chip: &egui::Response, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    egui::Popup::from_toggle_button_response(chip)
        .align(egui::RectAlign::TOP)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(add)
        .map(|inner| inner.inner)
}

/// Whether a slider's change should be written to disk now: when a drag ends,
/// or for a change that was not a drag (a click, a key), but not every frame
/// of a drag.
fn settled(slider: &egui::Response) -> bool {
    slider.drag_stopped() || slider.changed() && !slider.dragged()
}

/// The mic's white noise loudness, 0 to 100 percent (also in the settings).
pub(crate) fn mic_level_slider(ui: &mut Ui, level: &mut u8, label: &str) -> egui::Response {
    ui.add(egui::Slider::new(level, 0..=100).suffix("%").text(label))
}

/// A tinted, rounded button.
fn chip(ui: &mut Ui, text: impl Into<String>, color: Color32) -> egui::Response {
    ui.add(chip_button(text, color))
}

fn chip_button(text: impl Into<String>, color: Color32) -> egui::Button<'static> {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38);
    egui::Button::new(RichText::new(text).size(11.5).color(color))
        .fill(fill)
        .stroke(egui::Stroke::NONE)
        .corner_radius(9.0)
}

impl MelonEgui {
    /// Draw the bar, returning whatever a chip asked for.
    pub(crate) fn status_bar(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        ui.horizontal_centered(|ui| {
            // Tight enough for everything to fit the default window.
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().button_padding.x = 4.0;
            // The right-hand chips first (right to left, so the last chip
            // first), then the left-hand items in whatever room is left: drawn
            // the other way round, a long game name ran under the chips.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                action = self.status_right(ui);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let left = self.status_left(ui);
                    action = left.or(action.take());
                });
            });
        });
        action
    }

    /// The state, a Remote Desktop session, and the game.
    fn status_left(&self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        let tr = self.translations.get(&self.language);
        let loaded = self.is_loaded();
        let (state, color) = match (loaded, self.paused) {
            (true, true) => (tr.t(K::StatusPaused), WARNING),
            (true, false) => (tr.t(K::StatusRunning), SUCCESS),
            // A client shows a console running somewhere else.
            (false, _) if self.mode == crate::app::Mode::RemoteClient => {
                (tr.t(K::StatusRemoteScreen), SUCCESS)
            }
            (false, _) => (tr.t(K::StatusIdle), FAINT),
        };
        if chip(ui, format!("● {state}"), color).clicked() {
            action = Some(if loaded { Action::TogglePause } else { Action::OpenRom });
        }

        let remote = match (&self.remote_host, &self.remote_client) {
            (Some(host), _) => Some((tr.f(K::StatusRemoteClient, &[&host.remote_addr()]), SUCCESS)),
            (_, Some(client)) => {
                Some((tr.f(K::StatusRemoteHost, &[&client.remote_addr()]), SUCCESS))
            }
            _ if self.remote_pending.is_some() => Some((
                tr.s(if self.remote_pending_host {
                    K::StatusRemoteWaiting
                } else {
                    K::StatusRemoteConnecting
                }),
                WARNING,
            )),
            _ => None,
        };
        if let Some((text, color)) = remote
            && chip(ui, text, color).clicked()
        {
            action = Some(Action::TogglePane(Pane::Wireless));
        }

        let name = if loaded { self.cart_label() } else { tr.s(K::StatusNoGame) };
        let game = ui.add(
            egui::Label::new(RichText::new(name).size(11.5)).truncate().sense(egui::Sense::click()),
        );
        if game.clicked() {
            action = Some(if loaded { Action::TogglePane(Pane::RomInfo) } else { Action::OpenRom });
        }
        action
    }

    /// fps, volume, speed, internal resolution, xBRZ, settings, instance —
    /// laid out right to left, so in reverse.
    fn status_right(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        let mut changed = false;

        if chip(ui, format!("instance{}", self.active_instance), FAINT).clicked() {
            action = Some(Action::OpenDirectory);
        }
        if chip(ui, crate::backend::CORE_CHIP, ACCENT_2).clicked() {
            action = Some(Action::OpenSettings);
        }

        // xBRZ (off, 2x .. 6x): the 2D under either renderer.
        let video = self.video;
        let (text, color) = match video.upscale {
            upscale::Method::Xbrz => (format!("xBRZ {}x", self.video.upscale_factor()), ACCENT_2),
            upscale::Method::None => (self.i18n().s(K::StatusXbrzOff), FAINT),
        };
        let xbrz = chip(ui, text, color);
        changed |= popup_above(&xbrz, |ui| self.xbrz_popup(ui)).unwrap_or(false);

        // The 3D renderer and, under OpenGL, its internal resolution; a Remote
        // Desktop client shows the host's pictures as they come, at 1x.
        let client = self.mode == crate::app::Mode::RemoteClient;
        let scale = if video.renderer.is_gl() && !client { video.scale() } else { 1 };
        let res = format!(
            "{}×{}",
            crate::app::SCREEN_WIDTH * scale as usize,
            crate::app::SCREEN_HEIGHT * scale as usize
        );
        let res = chip(ui, res, if client { FAINT } else { ACCENT_2 });
        changed |= popup_above(&res, |ui| self.resolution_popup(ui)).unwrap_or(false);

        // Real time while a second console or a LAN link needs it.
        let speed = chip(ui, speed_label(self.effective_speed()), ACCENT);
        changed |= popup_above(&speed, |ui| self.speed_popup(ui)).unwrap_or(false);

        let volume = (self.volume() * 100.0).round() as u32;
        let (text, color) = if volume == 0 {
            (format!("♪ {}", self.i18n().s(K::StatusMuted)), FAINT)
        } else {
            (format!("♪ {volume}%"), ACCENT)
        };
        // Keep the popup anchor still as the percentage changes digits.
        let volume = ui.add(chip_button(text, color).min_size(egui::vec2(68.0, 0.0)));
        changed |= popup_above(&volume, |ui| self.volume_popup(ui)).unwrap_or(false);

        // White noise on the mic, for carts that want a breath; not saved.
        let (text, color) = match self.mic_level {
            0 => (self.i18n().s(K::StatusMicOff), FAINT),
            level => (self.i18n().f(K::StatusMicLevel, &[&level]), WARNING),
        };
        let mic = ui.add(chip_button(text, color).min_size(egui::vec2(64.0, 0.0)));
        popup_above(&mic, |ui| self.mic_popup(ui));

        // View > Show FPS; a click toggles the framerate limiter. A Remote
        // Desktop client has no console to limit: it shows the pictures received.
        if self.mode == crate::app::Mode::RemoteClient && self.view.show_fps {
            chip(ui, format!("{:.1} fps", self.fps), SUCCESS);
        } else if self.is_loaded() && self.view.show_fps {
            let tr = self.translations.get(&self.language);
            let mut text = format!("{:.1} fps", self.fps);
            if !self.limit_framerate {
                text = format!("{text} · {}", tr.t(K::StatusUnlimited));
            }
            // Without this the window looks hung rather than deliberately still.
            if !self.video.render {
                text = format!("{text} {}", tr.t(K::OsdRenderingOff));
            }
            if chip(ui, text, SUCCESS).clicked() {
                self.limit_framerate ^= true;
                changed = true;
            }
        }

        if changed {
            self.persist();
        }
        action
    }

    /// Volume: a slider, mute, and the way to the rest of the audio settings.
    /// Returns whether something worth saving changed.
    fn volume_popup(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(280.0);
        let tr = self.i18n();
        let [no_device, label, boost, mute, unmute, more] =
            [K::NoAudioDevice, K::Volume, K::VolumeBoost, K::Mute, K::Unmute, K::MoreSettings]
                .map(|key| tr.s(key));
        let has_audio = self.has_audio();
        if !has_audio {
            ui.label(no_device);
        }
        ui.label(label);
        // Leave at least one point of travel per percent between the end stops.
        ui.spacing_mut().slider_width = 220.0;
        let mut volume = self.volume();
        let mut percent = (volume * 100.0).round() as u32;
        let slider = egui::Slider::new(&mut percent, 0..=200).smart_aim(false).suffix("%");
        let slider = ui.add_enabled(has_audio, slider);
        let mut changed = settled(&slider);
        if slider.changed() {
            volume = percent as f32 / 100.0;
            self.set_volume(volume);
        }
        // The popup grows upwards, so reserve the warning's height even below 100%.
        ui.add_visible(volume > 1.0, egui::Label::new(RichText::new(boost).small()).wrap());
        ui.horizontal(|ui| {
            let muted = volume <= 0.0;
            let label = if muted { &unmute } else { &mute };
            if ui.add_enabled(has_audio, egui::Button::new(label)).clicked() {
                if muted {
                    let back =
                        if self.volume_before_mute > 0.0 { self.volume_before_mute } else { 1.0 };
                    self.set_volume(back);
                } else {
                    self.volume_before_mute = volume;
                    self.set_volume(0.0);
                }
                changed = true;
            }
            if ui.button(&more).clicked() {
                self.show_settings_page(Pane::AudioSettings);
                ui.close();
            }
        });
        changed
    }

    /// The mic's white noise: a slider, and a way to switch it off.
    fn mic_popup(&mut self, ui: &mut Ui) {
        ui.set_width(240.0);
        let tr = self.i18n();
        let [label, off] = [K::MicWhiteNoise, K::StatusMicOff].map(|key| tr.s(key));
        ui.spacing_mut().slider_width = 180.0;
        mic_level_slider(ui, &mut self.mic_level, "");
        ui.label(RichText::new(label).small());
        if ui.add_enabled(self.mic_level > 0, egui::Button::new(off)).clicked() {
            self.mic_level = 0;
        }
    }

    /// Emulation speed: a slider, the pad's steps, and the limiter.
    fn speed_popup(&mut self, ui: &mut Ui) -> bool {
        ui.set_min_width(240.0);
        let tr = self.i18n();
        let [speed_text, held, limit] =
            [K::Speed, K::SpeedHeld, K::LimitFramerate].map(|key| tr.s(key));
        let locked = self.speed_locked();
        let mut changed = false;
        let mut speed = self.speed;
        let slider = egui::Slider::new(&mut speed, crate::speed::MIN..=crate::speed::MAX)
            .step_by(0.05)
            .text(speed_text)
            .custom_formatter(|v, _| crate::speed::label(v as f32));
        let slider = ui.add_enabled(!locked, slider);
        if slider.changed() {
            self.set_speed(speed);
        }
        changed |= settled(&slider);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal_wrapped(|ui| {
                for step in crate::speed::STEPS {
                    let selected = (self.speed - step).abs() < 0.001;
                    if ui.selectable_label(selected, crate::speed::label(step)).clicked() {
                        self.set_speed(step);
                        changed = true;
                    }
                }
            });
        });
        if locked {
            ui.colored_label(WARNING, held);
        }
        ui.separator();
        changed |= ui.checkbox(&mut self.limit_framerate, limit).changed();
        changed
    }

    /// The 3D renderer and the OpenGL renderers' internal resolution.
    fn resolution_popup(&mut self, ui: &mut Ui) -> bool {
        ui.set_min_width(200.0);
        let tr = self.translations.get(&self.language);
        if self.mode == crate::app::Mode::RemoteClient {
            ui.label(tr.t(K::RdNoInternalResolution));
            return false;
        }
        let gl_ok = self.gl_available();
        let compute_ok = gl_ok && melon_core_api::gl_supports_compute();
        let mut changed = false;
        ui.strong(tr.t(K::Renderer3d));
        for renderer in Renderer::ALL {
            let available = match renderer {
                Renderer::Software => true,
                Renderer::OpenGl => gl_ok,
                Renderer::Compute => compute_ok,
            };
            let button = ui.add_enabled(
                available,
                egui::RadioButton::new(self.video.renderer == renderer, renderer.label(tr)),
            );
            if button.clicked() {
                self.video.renderer = renderer;
                changed = true;
            }
            if !available {
                button.on_disabled_hover_text(tr.t(if gl_ok { K::NoCompute } else { K::NoGl }));
            }
        }
        ui.separator();
        ui.strong(tr.t(K::InternalResolution));
        // As melonDS: the software renderer draws at 1x only, so the choice is
        // offered under an OpenGL renderer and never switches renderer itself.
        let scalable = gl_ok && self.video.renderer.is_gl();
        ui.add_enabled_ui(scalable, |ui| {
            egui::Grid::new("status-internal-resolution").num_columns(4).show(ui, |ui| {
                let current = if scalable { self.video.scale() } else { 1 };
                for scale in 1..=MAX_INTERNAL_SCALE {
                    if ui.selectable_label(current == scale, format!("{scale}x")).clicked() {
                        self.video.internal_scale = scale;
                        changed = true;
                    }
                    if scale % 4 == 0 {
                        ui.end_row();
                    }
                }
            });
        });
        if gl_ok && !scalable {
            ui.label(tr.t(K::SelectGlForResolution));
        }
        changed
    }

    /// xBRZ for the 2D layers: off, or 2x .. 6x.
    fn xbrz_popup(&mut self, ui: &mut Ui) -> bool {
        let (method, factor) = (self.video.upscale, self.video.upscale_factor());
        let tr = self.translations.get(&self.language);
        let mut changed = false;
        ui.strong(tr.t(K::Upscaling2d));
        ui.horizontal(|ui| {
            for (choice, f) in xbrz_choices() {
                let selected = method == choice && (choice == upscale::Method::None || factor == f);
                let label = if choice == upscale::Method::None {
                    tr.s(K::StatusXbrzOff)
                } else {
                    format!("{f}x")
                };
                if ui.selectable_label(selected, label).clicked() {
                    self.video.upscale = choice;
                    if choice == upscale::Method::Xbrz {
                        self.video.upscale_factor = f;
                    }
                    changed = true;
                }
            }
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xbrz_offers_off_then_2x_to_6x() {
        use upscale::Method::{None, Xbrz};
        let seen: Vec<_> = xbrz_choices().collect();
        assert_eq!(seen, [(None, 0), (Xbrz, 2), (Xbrz, 3), (Xbrz, 4), (Xbrz, 5), (Xbrz, 6)]);
    }

    #[test]
    fn speed_labels_drop_trailing_zeros() {
        assert_eq!(speed_label(0.5), "0.5x");
        assert_eq!(speed_label(1.0), "1x");
        assert_eq!(speed_label(1.5), "1.5x");
    }
}
