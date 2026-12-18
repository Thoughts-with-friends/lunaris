//! The running game's properties (Azahar's "Configure Current Application"):
//! what the cart is, the settings it runs with instead of the global ones, and
//! its cheat codes.
//!
//! ```text
//!  ┌ Properties ─────────────────────────────────────────────┐
//!  │ ┌ Info ──────┐ [General][Graphics][Screens][Audio][Cheats]│
//!  │ │   (icon)   │  Speed   [Use global (1x) ▾]  ──●──        │
//!  │ │ Title  ... │  ...     [This game      ▾]  ──●──        │
//!  │ │ Code   ... │                                            │
//!  │ │ [Reset]    │                                            │
//!  │ └────────────┘                          applies at once [Close]
//!  └─────────────────────────────────────────────────────────┘
//! ```
//!
//! Each row is a setting: "Use global (its value)" leaves it to the settings
//! dialog; "This game" gives the cart its own. See
//! [`crate::file::game_config`] for how the two are kept apart.

use egui::{Context, Ui};

use super::{Pane, cheat_codes::cheat_codes};
use crate::{
    app::MelonEgui,
    file::game_config::{GameConfig, Globals, Overrides},
    i18n::{I18nKey as K, I18nMap},
    ui::view::{AspectRatio, Rotation, SCREEN_GAPS, ScreenLayout, ScreenSizing},
    upscale,
    video::Renderer,
};

/// The dialog's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Tab {
    #[default]
    General,
    Graphics,
    Screens,
    Audio,
    Cheats,
}

impl Tab {
    const ALL: [Self; 5] =
        [Self::General, Self::Graphics, Self::Screens, Self::Audio, Self::Cheats];

    const fn label(self) -> K {
        match self {
            Self::General => K::PageGeneral,
            Self::Graphics => K::PageGraphics,
            Self::Screens => K::PageScreens,
            Self::Audio => K::PageAudio,
            Self::Cheats => K::TabCheats,
        }
    }
}

/// The properties window's first and smallest size.
const PROPERTIES_SIZE: egui::Vec2 = egui::vec2(700.0, 470.0);

/// Draw the properties window, if it is open.
pub(super) fn properties(app: &mut MelonEgui, ctx: &Context, centre: egui::Pos2) {
    let mut open = true;
    let mut close = false;
    let title = app.i18n().s(K::GamePropertiesTitle);
    let tab_id = egui::Id::unique("lunaris-game-tab");
    let mut tab: Tab = ctx.data(|d| d.get_temp(tab_id)).unwrap_or_default();

    // Set aside while drawn, so the rows can edit it beside `&mut app`. A
    // control elsewhere may have changed a setting since the last repaint.
    let mut game = app.game.take();
    if let Some(game) = &mut game {
        game.sync(app);
    }
    let mut changed = false;
    let mut reset = false;

    // Placed by its corner rather than pivoted on its centre, and never
    // smaller than its first size: a centred window whose tab's content is a
    // different size re-centres, which is the jump switching tabs used to make.
    egui::Window::new(title)
        .id(Pane::GameProperties.id())
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(centre - PROPERTIES_SIZE / 2.0)
        .default_size(PROPERTIES_SIZE)
        .min_size(PROPERTIES_SIZE)
        .show(ctx, |ui| {
            let Some(game) = &mut game else {
                ui.label(app.i18n().t(K::NoGameRunning));
                return;
            };
            egui::Panel::left("game-info").resizable(false).exact_size(190.0).show(ui, |ui| {
                reset = info(app, game, ui);
            });
            egui::Panel::bottom("game-buttons").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let tr = app.i18n();
                    ui.weak(tr.t(K::SettingsApplyLive));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let button =
                            egui::Button::new(tr.t(K::CloseButton)).min_size(egui::vec2(90.0, 0.0));
                        close = ui.add(button).clicked();
                    });
                });
            });
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for choice in Tab::ALL {
                        let label = app.i18n().t(choice.label());
                        if ui.selectable_label(tab == choice, label).clicked() {
                            tab = choice;
                        }
                    }
                });
                ui.separator();
                // One scroll area for every tab: a new one per tab measured
                // itself on its first frame, resizing the window for a frame.
                egui::ScrollArea::vertical().id_salt("game-tab").auto_shrink(false).show(
                    ui,
                    |ui| {
                        if tab == Tab::Cheats {
                            cheat_codes(app, ui);
                        } else {
                            let gl_ok = app.gl_available();
                            let tr = app.i18n();
                            let (own, global) = (&mut game.overrides, &game.globals);
                            changed = settings_tab(tr, tab, own, global, gl_ok, ui);
                        }
                    },
                );
            });
        });
    ctx.data_mut(|d| d.insert_temp(tab_id, tab));

    if let Some(game) = &mut game {
        if reset {
            game.overrides = Overrides::default();
            changed = true;
        }
        if changed {
            game.apply(app);
            game.dirty = true;
        }
    }
    let saving =
        game.as_ref().is_some_and(|game| game.dirty) && !ctx.input(|i| i.pointer.any_down());
    app.game = game;
    if saving {
        // Once a slider is let go, not on every frame of its drag.
        if let Some(game) = &mut app.game {
            game.dirty = false;
        }
        app.persist();
    }
    if !open || close {
        app.close_pane(Pane::GameProperties);
    }
}

/// The left-hand column: the cart's icon and particulars. Returns whether
/// "Reset" was pressed.
fn info(app: &MelonEgui, game: &GameConfig, ui: &mut Ui) -> bool {
    let tr = app.i18n();
    ui.add_space(4.0);
    if let Some(rgba) = &game.entry.icon_rgba {
        let id = egui::Id::unique(("lunaris-game-icon", &game.rom));
        let texture =
            ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
                let image = egui::ColorImage::from_rgba_unmultiplied([32, 32], rgba);
                let texture =
                    ui.ctx().load_texture("game-icon", image, egui::TextureOptions::NEAREST);
                ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
                texture
            });
        ui.vertical_centered(|ui| {
            ui.add(egui::Image::new(&texture).fit_to_exact_size(egui::vec2(96.0, 96.0)));
        });
        ui.add_space(6.0);
    }
    ui.vertical_centered(|ui| ui.strong(&game.entry.title));
    ui.separator();
    if let Some(rows) = app.cart_info() {
        egui::Grid::new("game-info-rows").num_columns(2).show(ui, |ui| {
            for (label, value) in rows {
                ui.label(tr.t(label));
                ui.add(egui::Label::new(value).truncate());
                ui.end_row();
            }
        });
    }
    ui.separator();
    ui.label(tr.f(K::GameOwnCount, &[&game.overrides.count()]));
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
        ui.add_enabled(game.overrides.count() > 0, egui::Button::new(tr.t(K::ResetGameSettings)))
            .clicked()
    })
    .inner
}

/// One tab of settings rows. Returns whether any changed.
fn settings_tab(
    tr: &I18nMap,
    tab: Tab,
    own: &mut Overrides,
    global: &Globals,
    gl_ok: bool,
    ui: &mut Ui,
) -> bool {
    let mut changed = false;
    egui::Grid::new(("game-settings", tab)).num_columns(3).spacing([10.0, 8.0]).show(ui, |ui| {
        let mut row = Row { tr, ui, changed: &mut changed };
        match tab {
            Tab::General => {
                row.slider(K::Speed, "speed", &mut own.speed, global.speed, speed_range(), |v| {
                    crate::speed::label(v)
                });
                row.check(
                    K::LimitFramerate,
                    "limit",
                    &mut own.limit_framerate,
                    global.limit_framerate,
                );
                if melon_core_api::JIT_AVAILABLE {
                    row.check(K::EnableJit, "jit", &mut own.jit, global.jit);
                }
            }
            Tab::Graphics => {
                let renderers: Vec<_> = Renderer::ALL
                    .into_iter()
                    .filter(|r| gl_ok || *r == Renderer::Software)
                    .collect();
                row.choose(
                    K::Renderer3d,
                    "renderer",
                    &mut own.renderer,
                    global.renderer,
                    &renderers,
                    |r, tr| r.label(tr).to_owned(),
                );
                row.slider(
                    K::InternalResolution,
                    "scale",
                    &mut own.internal_scale,
                    global.internal_scale,
                    1..=16,
                    |v| format!("{v}x"),
                );
                row.check(
                    K::ThreadedSoftware,
                    "threads",
                    &mut own.threaded_software,
                    global.threaded_software,
                );
                row.check(
                    K::BetterPolygons,
                    "polygons",
                    &mut own.better_polygons,
                    global.better_polygons,
                );
                row.check(
                    K::HiresCoordinates,
                    "hires",
                    &mut own.hires_coordinates,
                    global.hires_coordinates,
                );
                row.choose(
                    K::Upscaling2d,
                    "upscale",
                    &mut own.upscale,
                    global.upscale,
                    &upscale::Method::ALL,
                    |m, tr| m.label(tr).to_owned(),
                );
                row.slider(
                    K::Factor,
                    "factor",
                    &mut own.upscale_factor,
                    global.upscale_factor,
                    upscale::MIN_FACTOR..=upscale::MAX_FACTOR,
                    |v| format!("{v}x"),
                );
                row.check(K::ScreenFiltering, "filtering", &mut own.filtering, global.filtering);
            }
            Tab::Screens => {
                row.choose(
                    K::ScreenLayout,
                    "layout",
                    &mut own.layout,
                    global.layout,
                    &ScreenLayout::ALL,
                    |l, tr| l.label(tr).to_owned(),
                );
                row.choose(
                    K::ScreenSizing,
                    "sizing",
                    &mut own.sizing,
                    global.sizing,
                    &ScreenSizing::ALL,
                    |s, tr| s.label(tr).to_owned(),
                );
                row.choose(
                    K::ScreenRotation,
                    "rotation",
                    &mut own.rotation,
                    global.rotation,
                    &Rotation::ALL,
                    |r, _| format!("{}°", r.degrees()),
                );
                row.choose(K::ScreenGap, "gap", &mut own.gap, global.gap, &SCREEN_GAPS, |g, _| {
                    format!("{g} px")
                });
                row.check(K::SwapScreens, "swap", &mut own.swap, global.swap);
                row.check(
                    K::IntegerScaling,
                    "integer",
                    &mut own.integer_scaling,
                    global.integer_scaling,
                );
                let top = format!("{} ({})", tr.t(K::AspectRatio), tr.t(K::TopScreen));
                row.choose_named(
                    &top,
                    "aspect-top",
                    &mut own.aspect_top,
                    global.aspect_top,
                    &AspectRatio::ALL,
                    |a, tr| a.label(tr).to_owned(),
                );
                let bottom = format!("{} ({})", tr.t(K::AspectRatio), tr.t(K::BottomScreen));
                row.choose_named(
                    &bottom,
                    "aspect-bottom",
                    &mut own.aspect_bottom,
                    global.aspect_bottom,
                    &AspectRatio::ALL,
                    |a, tr| a.label(tr).to_owned(),
                );
            }
            Tab::Audio => {
                row.slider(K::Volume, "volume", &mut own.volume, global.volume, 0.0..=2.0, |v| {
                    format!("{:.0}%", v * 100.0)
                });
                row.check(K::AudioSync, "sync", &mut own.audio_sync, global.audio_sync);
            }
            Tab::Cheats => {}
        }
    });
    changed
}

fn speed_range() -> std::ops::RangeInclusive<f32> {
    crate::speed::MIN..=crate::speed::MAX
}

/// The rows of one tab's grid: name, "global or this game", the control.
struct Row<'a, 'u> {
    tr: &'a I18nMap,
    ui: &'u mut Ui,
    changed: &'a mut bool,
}

impl Row<'_, '_> {
    /// The first two columns, returning the value to show and edit (the
    /// game's own, else the global one) and whether it is the game's own.
    fn source<T: Copy>(
        &mut self,
        label: &str,
        id: &str,
        own: &mut Option<T>,
        global: &str,
        value: T,
    ) -> (T, bool) {
        let ui = &mut *self.ui;
        ui.label(label);
        let use_global = self.tr.f(K::UseGlobal, &[&global]);
        let this_game = self.tr.s(K::GameValue);
        let mut custom = own.is_some();
        egui::ComboBox::from_id_salt(("game-source", id))
            .width(190.0)
            .selected_text(if custom { this_game.clone() } else { use_global.clone() })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut custom, false, use_global);
                ui.selectable_value(&mut custom, true, this_game);
            });
        if custom != own.is_some() {
            // Starting from the global value, so choosing "this game" changes
            // nothing until the control does.
            *own = custom.then_some(value);
            *self.changed = true;
        }
        (own.unwrap_or(value), custom)
    }

    /// Store an edit of the third column's control.
    fn store<T: Copy + PartialEq>(&mut self, own: &mut Option<T>, edited: T) {
        if own.is_some() && *own != Some(edited) {
            *own = Some(edited);
            *self.changed = true;
        }
    }

    fn check(&mut self, label: K, id: &str, own: &mut Option<bool>, global: bool) {
        let shown = self.tr.s(if global { K::On } else { K::Off });
        let (mut value, custom) = self.source(self.tr.t(label), id, own, &shown, global);
        self.ui.add_enabled(custom, egui::Checkbox::without_text(&mut value));
        self.ui.end_row();
        self.store(own, value);
    }

    fn slider<T: egui::emath::Numeric>(
        &mut self,
        label: K,
        id: &str,
        own: &mut Option<T>,
        global: T,
        range: std::ops::RangeInclusive<T>,
        show: impl Fn(T) -> String,
    ) {
        let shown = show(global);
        let (mut value, custom) = self.source(self.tr.t(label), id, own, &shown, global);
        let slider =
            egui::Slider::new(&mut value, range).custom_formatter(|v, _| show(T::from_f64(v)));
        self.ui.add_enabled(custom, slider);
        self.ui.end_row();
        self.store(own, value);
    }

    fn choose<T: Copy + PartialEq>(
        &mut self,
        label: K,
        id: &str,
        own: &mut Option<T>,
        global: T,
        all: &[T],
        name: impl Fn(T, &I18nMap) -> String,
    ) {
        let label = self.tr.s(label);
        self.choose_named(&label, id, own, global, all, name);
    }

    fn choose_named<T: Copy + PartialEq>(
        &mut self,
        label: &str,
        id: &str,
        own: &mut Option<T>,
        global: T,
        all: &[T],
        name: impl Fn(T, &I18nMap) -> String,
    ) {
        let tr = self.tr;
        let shown = name(global, tr);
        let (mut value, custom) = self.source(label, id, own, &shown, global);
        self.ui.add_enabled_ui(custom, |ui| {
            egui::ComboBox::from_id_salt(("game-value", id))
                .selected_text(name(value, tr))
                .show_ui(ui, |ui| {
                    for &choice in all {
                        ui.selectable_value(&mut value, choice, name(choice, tr));
                    }
                });
        });
        self.ui.end_row();
        self.store(own, value);
    }
}
