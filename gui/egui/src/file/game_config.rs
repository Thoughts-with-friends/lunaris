//! Per-game settings: what one cart runs with instead of the global settings
//! (Azahar's "Configure Current Application").
//!
//! # The model
//!
//! Every overridable setting is either the global one or this game's own
//! value. While a cart runs, the app's fields hold the setting *in effect*:
//!
//! ```text
//!  begin  globals ← the app's fields; then each override → the app's field
//!  play   any control edits the setting in effect: the game's own value when
//!         it has one, the global one otherwise
//!  disk   settings.json gets the globals (an overridden field from `globals`,
//!         any other straight from the app); games/<rom>.json the overrides
//!  end    each overridden field ← its global value again
//! ```
//!
//! So `globals` is only trusted for the fields the game overrides (nothing else
//! can change those behind its back); [`GameConfig::sync`] refreshes the rest
//! before the properties dialog shows them.
//!
//! The file is `instances/instanceN/games/<rom stem>.json` for instance N,
//! named the way the cart's `.mch` is: each console keeps its own, the way it
//! keeps its own settings.

use std::path::{Path, PathBuf};

use crate::{
    app::MelonEgui,
    file::settings::Settings,
    ui::view::{AspectRatio, Rotation, ScreenLayout, ScreenSizing},
    upscale,
    video::Renderer,
};

/// Declare [`Overrides`] (an `Option` per setting, the file's contents) and
/// [`Globals`] (the global value of each) from one list.
///
/// Each entry says how to read the setting from the app, how to set it there,
/// and where it lives in [`Settings`].
macro_rules! overridable {
    ($(
        $(#[$doc:meta])*
        $field:ident: $ty:ty {
            get: |$g:ident| $get:expr,
            set: |$s:ident, $v:ident| $set:expr,
            disk: |$d:ident| $disk:expr $(,)?
        }
    )*) => {
        /// This game's own values; `None` follows the global setting.
        #[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(default)]
        pub struct Overrides {
            $($(#[$doc])* pub $field: Option<$ty>,)*
        }

        /// The global value of every overridable setting.
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct Globals {
            $(pub $field: $ty,)*
        }

        impl Globals {
            /// The values `app` holds now.
            fn read(app: &MelonEgui) -> Self {
                Self { $($field: { let $g = app; $get },)* }
            }
        }

        impl Overrides {
            /// How many settings this game has its own value for.
            pub fn count(&self) -> usize {
                [$(self.$field.is_some(),)*].into_iter().filter(|&own| own).count()
            }

            /// Put each setting's value in effect into `app`: the game's own,
            /// else the global one.
            fn apply(&self, globals: &Globals, app: &mut MelonEgui) {
                $({
                    let $v = self.$field.unwrap_or(globals.$field);
                    let $s = &mut *app;
                    $set;
                })*
            }

            /// Only the overridden settings back to their global values.
            fn restore(&self, globals: &Globals, app: &mut MelonEgui) {
                $(if self.$field.is_some() {
                    let $v = globals.$field;
                    let $s = &mut *app;
                    $set;
                })*
            }

            /// Take each overridden setting's value from `app` (where a
            /// control may have changed it), and each other one into `globals`.
            fn sync(&mut self, globals: &mut Globals, app: &MelonEgui) {
                $({
                    let now = { let $g = app; $get };
                    match &mut self.$field {
                        Some(own) => *own = now,
                        None => globals.$field = now,
                    }
                })*
            }

            /// Write the global values of the overridden settings into
            /// `settings`, which was gathered from the app.
            fn globals_into(&self, globals: &Globals, settings: &mut Settings) {
                $(if self.$field.is_some() {
                    let $d = &mut *settings;
                    $disk = globals.$field;
                })*
            }
        }
    };
}

overridable! {
    // -- General -------------------------------------------------------------
    speed: f32 {
        get: |a| a.speed,
        // Not `set_speed`: that also drops the pacing debt, and this runs on
        // every repaint an instance window is drawn (its game's values are
        // put back on top of its settings), which would starve the first
        // console of frames.
        set: |a, v| a.speed = crate::speed::clamp(v),
        disk: |s| s.speed,
    }
    limit_framerate: bool {
        get: |a| a.limit_framerate,
        set: |a, v| a.limit_framerate = v,
        disk: |s| s.limit_framerate,
    }
    jit: bool {
        get: |a| a.jit,
        set: |a, v| a.jit = v,
        disk: |s| s.jit,
    }

    // -- Graphics ------------------------------------------------------------
    renderer: Renderer {
        get: |a| a.video.renderer,
        set: |a, v| a.video.renderer = v,
        disk: |s| s.video.renderer,
    }
    internal_scale: u32 {
        get: |a| a.video.internal_scale,
        set: |a, v| a.video.internal_scale = v,
        disk: |s| s.video.internal_scale,
    }
    threaded_software: bool {
        get: |a| a.video.threaded_software,
        set: |a, v| a.video.threaded_software = v,
        disk: |s| s.video.threaded_software,
    }
    better_polygons: bool {
        get: |a| a.video.better_polygons,
        set: |a, v| a.video.better_polygons = v,
        disk: |s| s.video.better_polygons,
    }
    hires_coordinates: bool {
        get: |a| a.video.hires_coordinates,
        set: |a, v| a.video.hires_coordinates = v,
        disk: |s| s.video.hires_coordinates,
    }
    upscale: upscale::Method {
        get: |a| a.video.upscale,
        set: |a, v| a.video.upscale = v,
        disk: |s| s.video.upscale,
    }
    upscale_factor: u8 {
        get: |a| a.video.upscale_factor,
        set: |a, v| a.video.upscale_factor = v,
        disk: |s| s.video.upscale_factor,
    }
    filtering: bool {
        get: |a| a.view.filtering,
        set: |a, v| a.view.filtering = v,
        disk: |s| s.view.filtering,
    }

    // -- Layout --------------------------------------------------------------
    layout: ScreenLayout {
        get: |a| a.view.layout,
        set: |a, v| a.view.layout = v,
        disk: |s| s.view.layout,
    }
    sizing: ScreenSizing {
        get: |a| a.view.sizing,
        set: |a, v| a.view.sizing = v,
        disk: |s| s.view.sizing,
    }
    rotation: Rotation {
        get: |a| a.view.rotation,
        set: |a, v| a.view.rotation = v,
        disk: |s| s.view.rotation,
    }
    gap: u32 {
        get: |a| a.view.gap,
        set: |a, v| a.view.gap = v,
        disk: |s| s.view.gap,
    }
    swap: bool {
        get: |a| a.view.swap,
        set: |a, v| a.view.swap = v,
        disk: |s| s.view.swap,
    }
    integer_scaling: bool {
        get: |a| a.view.integer_scaling,
        set: |a, v| a.view.integer_scaling = v,
        disk: |s| s.view.integer_scaling,
    }
    aspect_top: AspectRatio {
        get: |a| a.view.aspect_top,
        set: |a, v| a.view.aspect_top = v,
        disk: |s| s.view.aspect_top,
    }
    aspect_bottom: AspectRatio {
        get: |a| a.view.aspect_bottom,
        set: |a, v| a.view.aspect_bottom = v,
        disk: |s| s.view.aspect_bottom,
    }

    // -- Sound ---------------------------------------------------------------
    volume: f32 {
        get: |a| a.volume(),
        set: |a, v| a.set_volume(v),
        disk: |s| s.volume,
    }
    audio_sync: bool {
        get: |a| a.audio_sync,
        set: |a, v| a.audio_sync = v,
        disk: |s| s.audio_sync,
    }
}

/// The running cart's own settings, and the globals they stand in for.
#[derive(Debug, Clone)]
pub struct GameConfig {
    /// Where [`Self::overrides`] are kept.
    pub path: PathBuf,
    /// The cart's file, for the properties dialog.
    pub rom: PathBuf,
    pub overrides: Overrides,
    pub globals: Globals,
    /// The banner's title (else the file stem) and 32x32 RGBA icon.
    pub entry: lunaris_rom_library::RomEntry,
    /// Changed in the properties dialog and not yet written.
    pub dirty: bool,
}

impl GameConfig {
    /// Where `instance`'s settings for `rom` are kept.
    pub fn path_for(instance: u32, rom: &Path) -> PathBuf {
        let stem = rom.file_stem().map_or_else(|| "game".into(), |s| s.to_string_lossy());
        crate::file::settings::instance_data_dir(instance, "games").join(format!("{stem}.json"))
    }

    /// Start `rom` on the console whose state is in `app`: remember the
    /// globals, then put the game's own values in effect.
    pub fn begin(app: &mut MelonEgui, rom: &Path) {
        let path = Self::path_for(app.active_instance, rom);
        let overrides = read(&path);
        let globals = Globals::read(app);
        overrides.apply(&globals, app);
        if overrides.count() > 0 {
            log::info!("{} per-game settings from {}", overrides.count(), path.display());
        }
        let entry = lunaris_rom_library::RomEntry::read(rom);
        app.game =
            Some(Self { path, rom: rom.to_path_buf(), overrides, globals, entry, dirty: false });
    }

    /// Stop the running cart's settings: save them, and put the globals back.
    pub fn end(app: &mut MelonEgui) {
        let Some(mut game) = app.game.take() else { return };
        game.overrides.sync(&mut game.globals, app);
        game.save();
        game.overrides.restore(&game.globals, app);
    }

    /// Bring `overrides` and `globals` up to what `app` holds now.
    pub fn sync(&mut self, app: &MelonEgui) {
        self.overrides.sync(&mut self.globals, app);
    }

    /// Take the globals afresh from `app`, which has just been given its
    /// global settings again, and put the game's own values back on top.
    ///
    /// For a console whose state was set aside and is being put back: what it
    /// saved are the globals (see [`Self::globals_into`]), and a global changed
    /// meanwhile has to be the one a setting the game does not override reads.
    pub fn reapply(&mut self, app: &mut MelonEgui) {
        self.globals = Globals::read(app);
        self.overrides.apply(&self.globals, app);
    }

    /// Put every setting's value in effect into `app` after `overrides`
    /// changed.
    pub fn apply(&self, app: &mut MelonEgui) {
        self.overrides.apply(&self.globals, app);
    }

    /// `settings` (gathered from the app) as `settings.json` should hold it:
    /// the global values, not this game's.
    pub fn globals_into(&self, settings: &mut Settings) {
        self.overrides.globals_into(&self.globals, settings);
    }

    /// Write the overrides; a game with none has no file.
    pub fn save(&self) {
        let result = if self.overrides.count() == 0 {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        } else {
            write(&self.path, &self.overrides)
        };
        if let Err(e) = result {
            log::error!("could not write {}: {e}", self.path.display());
        }
    }
}

/// A game's overrides from `path`; none when there is no file, or it is broken
/// (which is logged: the game then runs on the globals).
fn read(path: &Path) -> Overrides {
    let Ok(json) = std::fs::read_to_string(path) else { return Overrides::default() };
    serde_json::from_str(&json).unwrap_or_else(|e| {
        log::error!("ignoring {}: {e}", path.display());
        Overrides::default()
    })
}

fn write(path: &Path, overrides: &Overrides) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(overrides).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::Overrides;

    #[test]
    fn only_what_a_game_sets_is_written() {
        let overrides = Overrides { speed: Some(2.0), swap: Some(true), ..Overrides::default() };
        assert_eq!(overrides.count(), 2);
        let json = serde_json::to_string(&overrides).unwrap_or_default();
        let back: Overrides = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, overrides);
    }

    #[test]
    fn a_file_from_another_version_still_reads() {
        // A setting this version does not know, and one it lacks.
        let back: Overrides =
            serde_json::from_str(r#"{"speed": 1.5, "made_up": true}"#).unwrap_or_default();
        assert_eq!(back.speed, Some(1.5));
        assert_eq!(back.renderer, None);
    }
}
