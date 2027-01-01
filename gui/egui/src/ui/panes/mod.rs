//! The tool and settings windows behind the menu's dialog entries.
//!
//! Each open window is a [`Pane`] in `app.panes`; [`show`] draws every open
//! one each repaint and drops those the user closed. Unlike melonDS's modal Qt
//! dialogs these never block emulation. Only tool windows reopen on startup.
//!
//! The settings panes ([`Pane::SETTINGS`]) are not windows of their own: they
//! are the pages of one settings dialog, laid out like Azahar's (pages down
//! the left, the open page beside them), and at most one of them is open.
//!
//! ```text
//!  ┌ Settings ─────────────────────────────┐
//!  │ Emulation │ (the open page,           │
//!  │ General   │  scrolled)                │
//!  │ Graphics  │                           │
//!  │ Screens   │                           │
//!  │ Audio     │                           │
//!  │ Controls  │                           │
//!  │ Cheats    │                           │
//!  │ Network   │                           │
//!  │ Power     │                           │
//!  │ Date/time │                           │
//!  │ Interface │                           │
//!  │ Paths     ├───────────────────────────┤
//!  │           │ applies at once   [Close] │
//!  └───────────┴───────────────────────────┘
//! ```
//!
//! Every window opens at the middle of the window it belongs to, not in a
//! corner, so it appears where the eye already is.
//!
//! | file             | panes                                                |
//! |------------------|------------------------------------------------------|
//! | `settings.rs`    | Emu, Preferences, Video, Audio, Input                |
//! | `console.rs`     | Power, Date and time, ROM info, Crash report         |
//! | `cheat_codes.rs` | Cheat codes (list + editor, drag to reorder)         |
//! | `wireless.rs`    | Wireless status (+ `remote.rs`: Remote Desktop part) |
//! | `interface.rs`   | Interface (language, theme, scale), About            |
//! | `paths.rs`       | Path settings                                        |
//! | `ram_search.rs`  | RAM search                                           |

use egui::Context;

use crate::{
    app::MelonEgui,
    file::settings as config,
    i18n::I18nKey as K,
    mp::Kind,
    ui::{notice::Severity, view::AspectRatio},
    upscale,
    video::Renderer,
};

mod cheat_codes;
mod console;
mod game;
mod interface;
mod paths;
mod ram_search;
mod remote;
mod settings;
mod wireless;

pub use cheat_codes::CheatEditor;
use cheat_codes::*;
use console::*;
use interface::*;
pub use paths::PathSetting;
use paths::*;
use ram_search::*;
pub use ram_search::{RamSearch, SearchWidth};
pub use settings::SystemFile;
use settings::*;
use wireless::*;

/// One auxiliary window.
///
/// Serialisable so that whichever dialogs were open are reopened next run, the
/// way a docked tool window would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Pane {
    RomInfo,
    Power,
    Cheats,
    Crash,
    RamSearch,
    DateTime,
    Input,
    EmuSettings,
    Preferences,
    VideoSettings,
    Screens,
    AudioSettings,
    Wireless,
    Interface,
    Paths,
    About,
    /// The running game's properties and its own settings (`game.rs`).
    GameProperties,
}

impl Pane {
    /// The settings dialog's pages, in the order its sidebar lists them.
    pub const SETTINGS: [Self; 11] = [
        Self::EmuSettings,
        Self::Preferences,
        Self::VideoSettings,
        Self::Screens,
        Self::AudioSettings,
        Self::Input,
        Self::Wireless,
        Self::Power,
        Self::DateTime,
        Self::Interface,
        Self::Paths,
    ];

    /// Whether this is a page of the settings dialog rather than a window.
    pub fn is_settings(self) -> bool {
        Self::SETTINGS.contains(&self)
    }

    /// A settings page's name in the dialog's sidebar.
    const fn page_label(self) -> K {
        match self {
            Self::EmuSettings => K::PageEmulation,
            Self::Preferences => K::PageGeneral,
            Self::VideoSettings => K::PageGraphics,
            Self::AudioSettings => K::PageAudio,
            Self::Input => K::PageControls,
            Self::Interface => K::PageInterface,
            Self::Paths => K::PagePaths,
            _ => self.title(),
        }
    }

    /// The window title's key.
    pub const fn title(self) -> K {
        match self {
            Self::RomInfo => K::RomInfo,
            Self::Power => K::PowerManagement,
            Self::Cheats => K::CheatCodesTitle,
            Self::Crash => K::CrashTitle,
            Self::RamSearch => K::RamSearch,
            Self::DateTime => K::DateAndTime,
            Self::Input => K::InputAndHotkeys,
            Self::EmuSettings => K::EmuSettings,
            Self::Preferences => K::PreferencesTitle,
            Self::VideoSettings => K::VideoSettings,
            Self::Screens => K::PageScreens,
            Self::AudioSettings => K::AudioSettings,
            Self::Wireless => K::PageNetwork,
            Self::Interface => K::InterfaceSettings,
            Self::Paths => K::PathSettings,
            Self::About => K::AboutTitle,
            Self::GameProperties => K::GamePropertiesTitle,
        }
    }

    /// The window's egui identity: the pane itself, never its title, so a
    /// language switch keeps each window where it was and the same size.
    pub fn id(self) -> egui::Id {
        egui::Id::unique(("lunaris-pane", self))
    }
}

/// Draw every open pane, closing any whose window was dismissed.
pub fn show(app: &mut MelonEgui, ctx: &Context) {
    // The middle of this viewport: where every window first appears.
    let centre = ctx.content_rect().center();
    if let Some(page) = app.settings_page_open() {
        settings_dialog(app, ctx, page, centre);
    }
    if app.open_panes().contains(&Pane::GameProperties) {
        game::properties(app, ctx, centre);
    }
    for pane in app.open_panes() {
        if pane.is_settings() || pane == Pane::GameProperties {
            continue;
        }
        let mut open = true;
        let title = app.i18n().s(pane.title());
        egui::Window::new(title)
            .id(pane.id())
            .open(&mut open)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(centre)
            .resizable(matches!(pane, Pane::RamSearch | Pane::Crash))
            .default_width(260.0)
            .show(ctx, |ui| body(app, pane, ui));
        if !open {
            app.close_pane(pane);
        }
    }
}

/// The settings dialog's first and smallest size.
const SETTINGS_SIZE: egui::Vec2 = egui::vec2(680.0, 500.0);

/// The one settings dialog, showing `page`.
fn settings_dialog(app: &mut MelonEgui, ctx: &Context, page: Pane, centre: egui::Pos2) {
    let mut open = true;
    let mut picked = None;
    let mut close = false;
    let title = app.i18n().s(K::SettingsTitle);
    egui::Window::new(title)
        .id(egui::Id::unique("lunaris-settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        // By its corner and with a floor on its size, so switching to a page
        // of a different size neither re-centres nor shrinks it (see
        // `game::properties`).
        .default_pos(centre - SETTINGS_SIZE / 2.0)
        .default_size(SETTINGS_SIZE)
        .min_size(SETTINGS_SIZE)
        .show(ctx, |ui| {
            let tr = app.translations.get(&app.language);
            egui::Panel::left("settings-pages").resizable(false).exact_size(150.0).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("settings-navigation").show(ui, |ui| {
                    ui.add_space(4.0);
                    for choice in Pane::SETTINGS {
                        let label = tr.t(choice.page_label());
                        let button = egui::Button::selectable(choice == page, label)
                            .min_size(egui::vec2(ui.available_width(), 26.0));
                        if ui.add(button).clicked() {
                            picked = Some(choice);
                        }
                    }
                });
            });
            egui::Panel::bottom("settings-buttons").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if !matches!(page, Pane::Cheats | Pane::DateTime) {
                        ui.weak(tr.t(K::SettingsApplyLive));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let button =
                            egui::Button::new(tr.t(K::CloseButton)).min_size(egui::vec2(90.0, 0.0));
                        close = ui.add(button).clicked();
                    });
                });
            });
            let heading = tr.s(page.title());
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading(heading);
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("settings-page")
                    .auto_shrink(false)
                    .show(ui, |ui| body(app, page, ui));
            });
        });
    if !open || close {
        app.close_settings();
    } else if let Some(choice) = picked {
        app.show_settings_page(choice);
    }
}

fn body(app: &mut MelonEgui, pane: Pane, ui: &mut egui::Ui) {
    match pane {
        // Drawn by `game::properties`, never as a plain window.
        Pane::GameProperties => {}
        Pane::RomInfo => rom_info(app, ui),
        Pane::Power => power(app, ui),
        Pane::Cheats => cheat_codes(app, ui),
        Pane::Crash => crash(app, ui),
        Pane::RamSearch => ram_search(app, ui),
        Pane::DateTime => date_time(app, ui),
        Pane::Input => input(app, ui),
        Pane::EmuSettings => emu_settings(app, ui),
        Pane::Preferences => preferences(app, ui),
        Pane::VideoSettings => video_settings(app, ui),
        Pane::Screens => screen_settings(app, ui),
        Pane::AudioSettings => audio_settings(app, ui),
        Pane::Wireless => wireless(app, ui),
        Pane::Interface => interface(app, ui),
        Pane::Paths => paths(app, ui),
        Pane::About => about(app, ui),
    }
}

/// A checkbox present for shape but not usable, with the reason on hover.
fn disabled_checkbox(ui: &mut egui::Ui, label: &str, why: &str) {
    let mut off = false;
    ui.add_enabled(false, egui::Checkbox::new(&mut off, label)).on_disabled_hover_text(why);
}

#[cfg(test)]
mod tests {
    use super::{RamSearch, SearchWidth};

    #[test]
    fn the_needle_accepts_decimal_and_hex() {
        let mut search = RamSearch { needle: "255".into(), ..Default::default() };
        assert_eq!(search.parse_needle(), Some(255));
        search.needle = "0xFF".into();
        assert_eq!(search.parse_needle(), Some(255));
        search.needle = "  0x10  ".into();
        assert_eq!(search.parse_needle(), Some(16));
    }

    #[test]
    fn the_needle_rejects_nonsense_and_values_too_wide_for_the_width() {
        let mut search = RamSearch { needle: "abc".into(), ..Default::default() };
        assert_eq!(search.parse_needle(), None);

        search.needle = "300".into();
        search.width = SearchWidth::Byte;
        assert_eq!(search.parse_needle(), None, "300 does not fit in 8 bits");
        search.width = SearchWidth::Half;
        assert_eq!(search.parse_needle(), Some(300));
    }
}
