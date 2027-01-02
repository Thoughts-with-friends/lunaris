//! What the front end remembers between runs, and where it keeps it.
//!
//! melonDS stores its configuration in a directory of its own, which its File
//! menu can open; this is the equivalent. Deliberately small: only the things a
//! user would be annoyed to set twice.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::{
    ui::{panes::Pane, view::ViewOptions},
    video::VideoOptions,
};

/// How many recent ROMs are remembered, matching melonDS's list length.
pub const RECENT_LIMIT: usize = 10;

/// The instance directories used by lunaris.
pub const INSTANCE_COUNT: u32 = 2;

/// The persisted settings.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Most recently opened first.
    pub recents: Vec<PathBuf>,
    /// Folder listed on the start screen.
    pub rom_dir: Option<PathBuf>,
    pub view: ViewOptions,
    pub video: VideoOptions,
    /// Dialogs that were open when the window closed.
    pub open_panes: Vec<Pane>,
    pub limit_framerate: bool,
    pub audio_sync: bool,
    /// How fast the console runs relative to real time. See [`crate::speed`].
    pub speed: f32,
    /// melonDS's "Enable cheats", which is a preference rather than a per-cart
    /// thing: the codes themselves live in the cart's `.mch`.
    pub cheats_enabled: bool,
    /// melonDS's "Enable JIT"; only acted on in a build with the JIT.
    pub jit: bool,
    /// melonDS's "JIT ▸ Fast memory"; only acted on with the JIT on.
    pub jit_fast_memory: bool,
    /// Which console the next cart boots on, and what a DSi starts from.
    pub system: SystemSettings,
    /// Output volume, 0.0 to 1.0.
    pub volume: f32,
    /// Where savestates go. Empty means "beside the ROM", melonDS's default.
    pub state_dir: Option<PathBuf>,
    /// Where `.sav` files go. Empty means "beside the ROM".
    pub save_dir: Option<PathBuf>,
    /// egui's UI scale. 0 means "follow the system".
    pub ui_scale: f32,
    pub dark_theme: bool,
    /// How opaque the window's background is, 0.3 to 1.0. The DS screens themselves always stay opaque.
    pub window_opacity: f32,
    /// Which translation the UI is drawn in.
    pub language: crate::i18n::Language,
    /// A local second window follows the main UI until explicitly overridden.
    pub follow_main_language: bool,
    /// DS firmware nickname, independent of the LAN lobby name.
    pub username: String,
    /// The address the guest join box is pre-filled with — the last one that
    /// was typed into it. Persisted because on a VPN it is a number nobody
    /// remembers and it does not change between sessions.
    pub lan_host_address: String,
    /// The address the host binds. Persisted for the same reason, though it
    /// changes less often.
    pub lan_bind_address: String,
    /// The name this player shows in LAN sessions.
    pub lan_player_name: String,
    /// How many players a hosted LAN game takes, 2 to 16.
    pub lan_max_players: u8,
    /// How Remote Desktop mode behaves. See [`::remote::Tuning`].
    pub remote: ::remote::Tuning,
    /// A Remote Desktop host keeps the streamed console's window closed: its
    /// picture and sound only go to the remote player.
    pub remote_hide_window: bool,
    /// Which key and which pad button each DS button answers to. Defaults to
    /// melonDS's own map; see [`crate::bindings`].
    pub bindings: crate::bindings::Bindings,
    /// Whether the keyboard drives the console. Off keeps the key map, so it
    /// can be switched back without setting it up again.
    pub keyboard_enabled: bool,
    /// Whether a game controller drives the console, likewise.
    pub pad_enabled: bool,
    /// Which controller drives this instance's console.
    pub pad: crate::pad::PadChoice,
    /// Where this instance's sound goes.
    pub audio_output: AudioOutput,

    pub window: crate::app::WindowConfig,
}

/// melonDS's `Emu.ConsoleType`, `DSi.*` and `DLDI.*` settings.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SystemSettings {
    /// A DSi rather than a DS.
    pub dsi: bool,
    /// `DSi.ExternalBIOSEnable`: the three dumps below in place of the free
    /// BIOS and the generated firmware.
    pub dsi_external_bios: bool,
    pub dsi_bios9: Option<PathBuf>,
    pub dsi_bios7: Option<PathBuf>,
    pub dsi_firmware: Option<PathBuf>,
    /// `DSi.NANDPath`; without one the cart boots directly.
    pub dsi_nand: Option<PathBuf>,
    /// `DSi.DSP.HLE`, on by default as in melonDS.
    pub dsi_dsp_hle: bool,
    /// `DSi.SD`.
    pub dsi_sd: SdCardSettings,
    /// `DLDI`: the SD card of a homebrew cart, on either console.
    pub dldi: SdCardSettings,
    /// `Gdb`: the CPUs' GDB stubs.
    pub gdb: GdbSettings,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            dsi: false,
            dsi_external_bios: false,
            dsi_bios9: None,
            dsi_bios7: None,
            dsi_firmware: None,
            dsi_nand: None,
            dsi_dsp_hle: true,
            dsi_sd: SdCardSettings::default(),
            dldi: SdCardSettings::default(),
            gdb: GdbSettings::default(),
        }
    }
}

/// melonDS's `Gdb` table, with its default ports.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GdbSettings {
    pub enabled: bool,
    pub port_arm9: u16,
    pub port_arm7: u16,
    pub arm9_break_on_startup: bool,
    pub arm7_break_on_startup: bool,
}

impl Default for GdbSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port_arm9: 3333,
            port_arm7: 3334,
            arm9_break_on_startup: false,
            arm7_break_on_startup: false,
        }
    }
}

impl GdbSettings {
    fn args(&self) -> Option<melon_core_api::GdbArgs> {
        self.enabled.then_some(melon_core_api::GdbArgs {
            port_arm7: self.port_arm7,
            port_arm9: self.port_arm9,
            arm7_break_on_startup: self.arm7_break_on_startup,
            arm9_break_on_startup: self.arm9_break_on_startup,
        })
    }
}

/// One of melonDS's SD card tables.
#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SdCardSettings {
    pub enabled: bool,
    pub image: Option<PathBuf>,
    /// Which of [`SD_SIZES`].
    pub size: usize,
    pub read_only: bool,
    pub folder_sync: bool,
    pub folder: Option<PathBuf>,
}

/// melonDS's SD card sizes, in bytes: 0 goes by the image or the folder.
pub const SD_SIZES: [u64; 6] = [0, 256 << 20, 512 << 20, 1024 << 20, 2048 << 20, 4096 << 20];

impl SdCardSettings {
    /// The card, when it is enabled. An unset image is an empty path, so the
    /// boot reports it as missing.
    fn card(&self) -> Option<melon_core_api::SdCard> {
        self.enabled.then(|| melon_core_api::SdCard {
            image: self.image.clone().unwrap_or_default(),
            size: SD_SIZES.get(self.size).copied().unwrap_or(0),
            read_only: self.read_only,
            folder: self.folder.clone().filter(|_| self.folder_sync),
        })
    }
}

impl SystemSettings {
    /// The console these settings make. A dump left unset is read from an
    /// empty path, so the boot reports it as missing.
    pub fn system(&self) -> melon_core_api::System {
        let dldi = self.dldi.card();
        let gdb = self.gdb.args();
        if !self.dsi {
            return melon_core_api::System { dldi, gdb, ..melon_core_api::System::DS };
        }
        let path = |path: &Option<PathBuf>| path.clone().unwrap_or_default();
        let external = self.dsi_external_bios.then(|| melon_core_api::DsiDumps {
            arm9i_bios: path(&self.dsi_bios9),
            arm7i_bios: path(&self.dsi_bios7),
            firmware: path(&self.dsi_firmware),
        });
        let setup = melon_core_api::DsiSetup {
            external,
            nand: self.dsi_nand.clone(),
            sd_card: self.dsi_sd.card(),
            dsp_hle: self.dsi_dsp_hle,
        };
        melon_core_api::System { dldi, gdb, ..melon_core_api::System::dsi(setup) }
    }
}

/// Where an instance's sound goes.
#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOutput {
    /// Whatever the system's default output is.
    #[default]
    Default,
    /// The output device with this name, as `lunaris_audio::output_devices`
    /// lists it.
    Device(String),
    /// No sound at all.
    Off,
}

/// What the guest join box holds before anyone has typed in it: this machine,
/// so that two front ends on one computer link without any typing at all.
pub const DEFAULT_LAN_HOST: &str = "127.0.0.1:7064";

/// What the host bind box holds before anyone has typed in it: every interface,
/// which is what a guest on another machine — or through a tunnel — needs.
pub const DEFAULT_LAN_BIND: &str = "0.0.0.0:7064";

impl Default for Settings {
    fn default() -> Self {
        Self {
            recents: Vec::new(),
            rom_dir: None,
            view: ViewOptions::default(),
            video: VideoOptions::default(),
            open_panes: Vec::new(),
            limit_framerate: true,
            audio_sync: false,
            speed: crate::speed::DEFAULT,
            cheats_enabled: false,
            jit: false,
            jit_fast_memory: true,
            system: SystemSettings::default(),
            volume: 0.2,
            state_dir: None,
            save_dir: None,
            ui_scale: 0.0,
            // The core's picture is pixel art, and a pale theme washes it out.
            dark_theme: true,
            window_opacity: crate::app::OPACITY_MAX,
            language: crate::i18n::Language::system(),
            follow_main_language: true,
            username: melon_core_api::DEFAULT_USERNAME.to_owned(),
            lan_host_address: DEFAULT_LAN_HOST.to_owned(),
            lan_bind_address: DEFAULT_LAN_BIND.to_owned(),
            lan_player_name: "Player".to_owned(),
            lan_max_players: 16,
            remote: ::remote::Tuning::default(),
            remote_hide_window: false,
            bindings: crate::bindings::Bindings::default(),
            keyboard_enabled: true,
            pad_enabled: true,
            pad: crate::pad::PadChoice::Auto,
            audio_output: AudioOutput::Default,
            window: crate::app::WindowConfig::default(),
        }
    }
}

impl Settings {
    /// Read the settings file, falling back to defaults on anything unreadable
    /// or unparseable — a corrupt file should not stop the emulator starting.
    pub fn load() -> Self {
        Self::load_for(1)
    }

    /// Read the settings belonging to one emulator instance.
    pub fn load_for(instance: u32) -> Self {
        ensure_instance_layout();
        let path = settings_path(instance);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(mut settings) => {
                settings.normalize();
                settings.clear_missing_defaults(instance);
                settings
            }
            Err(e) => {
                log::warn!("ignoring unreadable {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// Older builds persisted the installation's absolute defaults. Moving the
    /// folder must not leave a dead path, or discard an unrelated custom path.
    fn clear_missing_defaults(&mut self, instance: u32) {
        let suffix = PathBuf::from("instances").join(format!("instance{instance}"));
        for (dir, kind) in [(&mut self.save_dir, "saves"), (&mut self.state_dir, "states")] {
            if let Some(path) = dir
                && path.ends_with(suffix.join(kind))
                && matches!(path.try_exists(), Ok(false))
            {
                *dir = None;
            }
        }
    }

    /// Write the settings out, reporting but not propagating failure: losing the
    /// recent list matters less than interrupting whatever the user was doing.
    pub fn save(&self) {
        self.save_for(1);
    }

    /// Write the settings belonging to one emulator instance.
    pub fn save_for(&self, instance: u32) {
        ensure_instance_layout();
        let dir = instance_dir(instance);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::error!("cannot create {}: {e}", dir.display());
            return;
        }
        let path = settings_path(instance);
        // Default directories follow the executable when the folder is moved.
        // Keep the resolved paths in runtime snapshots used by the second window.
        let mut stored = self.clone();
        if stored.save_dir.as_ref() == Some(&instance_data_dir(instance, "saves")) {
            stored.save_dir = None;
        }
        if stored.state_dir.as_ref() == Some(&instance_data_dir(instance, "states")) {
            stored.state_dir = None;
        }
        let json = match serde_json::to_string_pretty(&stored) {
            Ok(json) => json,
            Err(e) => {
                log::error!("cannot serialize settings: {e}");
                return;
            }
        };
        if let Err(e) = std::fs::write(&path, json) {
            log::error!("cannot write {}: {e}", path.display());
        }
    }

    /// Clamp anything a hand-edited file could put out of range, so a bad
    /// `settings.json` cannot put the front end in a state its own UI could not
    /// produce. `lunaris` does the same to its `config.json`, for the same
    /// reason.
    pub fn normalize(&mut self) {
        // Runtime snapshots also carry the active settings page when switching
        // instances. Only discard it when restoring a session from disk.
        self.open_panes.retain(|pane| !pane.is_settings());
        self.lan_max_players = self.lan_max_players.clamp(2, 16);
        if self.lan_player_name.trim().is_empty() {
            self.lan_player_name = "Player".to_owned();
        }
        self.remote.normalize();
        if self.lan_host_address.trim().is_empty() {
            self.lan_host_address = DEFAULT_LAN_HOST.to_owned();
        }
        if self.lan_bind_address.trim().is_empty() {
            self.lan_bind_address = DEFAULT_LAN_BIND.to_owned();
        }
        self.recents.truncate(RECENT_LIMIT);
        self.speed = crate::speed::clamp(self.speed);
        // A relative save or state directory is one an older version wrote
        // before `instances_dir` was anchored to the executable: it means
        // "wherever this happened to be started from", which is the very thing
        // that used to scatter saves across two trees. Dropped rather than
        // resolved, so it falls back to this instance's own directory -- a
        // directory the user actually chose is always absolute, because it came
        // from a folder dialog.
        self.save_dir = self.save_dir.take().filter(|dir| dir.is_absolute());
        self.state_dir = self.state_dir.take().filter(|dir| dir.is_absolute());
    }

    /// Record `rom` as the newest entry, moving it up if it was already there and
    /// dropping the oldest past [`RECENT_LIMIT`].
    pub fn push_recent(&mut self, rom: &Path) {
        self.recents.retain(|existing| existing != rom);
        self.recents.insert(0, rom.to_owned());
        self.recents.truncate(RECENT_LIMIT);
    }

    /// Where a file for `rom` belongs, given an override directory: inside it if
    /// one is set, otherwise beside the ROM.
    pub fn redirect(dir: Option<&PathBuf>, rom: &Path, extension: &str) -> PathBuf {
        let with_ext = rom.with_extension(extension);
        match dir {
            Some(dir) => match with_ext.file_name() {
                Some(name) => dir.join(name),
                None => with_ext,
            },
            None => with_ext,
        }
    }
}

/// The primary instance directory this front end keeps its files in.
///
/// Beside the executable, so that a copied-out build stays self-contained.
/// Falls back to the working directory if the executable's path is not knowable.
pub fn config_dir() -> PathBuf {
    instance_dir(1)
}

/// The directory containing all per-instance data: saves, savestates, cheats,
/// logs and `settings.json`.
///
/// # Why this is not simply `./instances`
///
/// It was. But that path is relative to the
/// *working directory*, and the working directory is not a property of the
/// program — it is whatever launched it. `cargo run` sets it to the workspace
/// root; double-clicking the executable sets it to the folder the executable is
/// in.
///
/// So one build could hold two complete instance trees at once and silently
/// pick between them by how it was started: a save written under one launch was
/// invisible under the other, and a savestate written from the menu landed in a
/// directory the next run never looked at. That is a data-loss bug wearing the
/// clothes of a path constant.
///
/// # What it is instead
///
/// Resolved once, to an absolute path, from the *executable*, which does not
/// move between launches:
///
/// 1. `MELON_EGUI_INSTANCES`, when it is set — the way to put the tree
///    anywhere, including on the same directory `lunaris` uses.
/// 2. For a build inside `target/<profile>/`, the workspace root above it. A
///    development build then keeps one tree however it was started, and it is
///    the same `./instances` a `cargo run` from the workspace root has always
///    used.
/// 3. Otherwise beside the executable, so that a copied-out build is
///    self-contained.
/// 4. `./instances`, if the executable's own path cannot be read at all.
pub fn instances_dir() -> PathBuf {
    static RESOLVED: OnceLock<PathBuf> = OnceLock::new();
    RESOLVED.get_or_init(resolve_instances_dir).clone()
}

/// [`instances_dir`]'s rules, in order. Separate so the reasoning is readable
/// and so it can be tested against a path without running from one.
fn resolve_instances_dir() -> PathBuf {
    if let Some(from_env) = std::env::var_os(INSTANCES_ENV).filter(|dir| !dir.is_empty()) {
        return PathBuf::from(from_env);
    }
    match std::env::current_exe().ok().and_then(|exe| app_root_for(&exe)) {
        Some(root) => root.join("instances"),
        None => PathBuf::from(INSTANCES_DIR),
    }
}

/// The directory the application's own files sit in: beside the executable,
/// or the workspace root for a build inside `target/` (see [`instances_dir`]).
/// `.` if the executable's path cannot be read.
pub fn app_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| app_root_for(&exe))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Where the tree belongs for an executable at `exe`: the workspace root when
/// it is a `target/<profile>/` build, and the executable's own directory
/// otherwise.
fn app_root_for(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    // `target/debug/lunaris.exe` and `target/release/…` are the two shapes
    // cargo produces; `target/<triple>/<profile>/…` is the cross-compiled one.
    let mut ancestors = dir.ancestors().skip(1).take(2);
    if let Some(root) = ancestors.find_map(|above| {
        (above.file_name()? == "target").then(|| above.parent().map(Path::to_path_buf))?
    }) {
        return Some(root);
    }
    Some(dir.to_path_buf())
}

/// The environment variable that overrides where the instance tree lives.
pub const INSTANCES_ENV: &str = "MELON_EGUI_INSTANCES";

/// Where per-instance data lives when the executable's path is unknowable, as
/// `lunaris` spells it.
pub const INSTANCES_DIR: &str = "./instances";

/// Return the root directory for one emulator instance.
pub fn instance_dir(instance: u32) -> PathBuf {
    instances_dir().join(format!("instance{instance}"))
}

/// Return an instance's dedicated data directory.
pub fn instance_data_dir(instance: u32, kind: &str) -> PathBuf {
    instance_dir(instance).join(kind)
}

/// Create the complete on-disk layout before the first ROM is loaded.
pub fn ensure_instance_layout() {
    for instance in 1..=INSTANCE_COUNT {
        let root = instance_dir(instance);
        for kind in ["saves", "states", "cheats", "logs"] {
            if let Err(error) = std::fs::create_dir_all(root.join(kind)) {
                log::error!("cannot create {}: {error}", root.join(kind).display());
            }
        }
        let settings = root.join("settings.json");
        if !settings.exists()
            && let Ok(json) = serde_json::to_string_pretty(&Settings::default())
            && let Err(error) = std::fs::write(&settings, json)
        {
            log::error!("cannot write {}: {error}", settings.display());
        }
    }
}

fn settings_path(instance: u32) -> PathBuf {
    instance_dir(instance).join("settings.json")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Pane, RECENT_LIMIT, Settings, SystemSettings, app_root_for};

    #[test]
    fn startup_restores_tools_but_closes_settings() {
        let mut settings = Settings { open_panes: Pane::SETTINGS.to_vec(), ..Settings::default() };
        settings.open_panes.push(Pane::RamSearch);
        settings.normalize();
        assert_eq!(settings.open_panes, [Pane::RamSearch]);
    }

    #[test]
    fn moved_guest_uses_its_own_defaults_and_keeps_custom_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let custom = tmp.path().join("custom");
        let mut guest = Settings {
            save_dir: Some(tmp.path().join("old/instances/instance2/saves")),
            state_dir: Some(custom.clone()),
            ..Settings::default()
        };
        guest.clear_missing_defaults(2);
        assert_eq!(guest.save_dir, None);
        assert_eq!(guest.state_dir, Some(custom));
        assert!(guest.follow_main_language);
    }

    /// A development build must find the workspace's own tree however it was
    /// started -- this is the bug that split saves across two directories.
    #[test]
    fn a_target_build_anchors_on_the_workspace_root() {
        let root = Path::new("D:/work/lunaris");
        assert_eq!(
            app_root_for(&root.join("target/release/lunaris.exe")),
            Some(root.to_path_buf()),
        );
        assert_eq!(app_root_for(&root.join("target/debug/lunaris.exe")), Some(root.to_path_buf()),);
        // The cross-compiled shape, `target/<triple>/<profile>/`.
        assert_eq!(
            app_root_for(&root.join("target/x86_64-pc-windows-msvc/release/lunaris.exe")),
            Some(root.to_path_buf()),
        );
    }

    /// A build copied out somewhere keeps its data beside itself.
    #[test]
    fn a_distributed_build_anchors_beside_the_executable() {
        let dir = Path::new("D:/Games/lunaris");
        assert_eq!(app_root_for(&dir.join("lunaris.exe")), Some(dir.to_path_buf()));
    }

    /// A directory that merely *contains* the word is not a cargo target dir.
    #[test]
    fn only_a_real_target_directory_counts() {
        let dir = Path::new("D:/Games/targeting/release");
        assert_eq!(app_root_for(&dir.join("lunaris.exe")), Some(dir.to_path_buf()));
    }

    /// The stale relative directories older versions wrote mean "wherever this
    /// was started from", which is what has to stop being trusted.
    #[test]
    fn a_relative_save_directory_is_dropped_on_load() {
        // Absolute on whatever runs the test: `D:/...` is relative off Windows.
        let absolute = std::env::temp_dir().join("absolute").join("states");
        let mut settings = Settings {
            save_dir: Some(PathBuf::from("./instances/instance1/saves")),
            state_dir: Some(absolute.clone()),
            ..Settings::default()
        };
        settings.normalize();
        assert_eq!(settings.save_dir, None, "a relative directory falls back to the default");
        assert_eq!(
            settings.state_dir,
            Some(absolute),
            "a directory the user chose is absolute and is kept",
        );
    }

    #[test]
    fn recents_put_the_newest_first_without_duplicating() {
        let mut settings = Settings::default();
        settings.push_recent(Path::new("a.nds"));
        settings.push_recent(Path::new("b.nds"));
        settings.push_recent(Path::new("a.nds"));
        assert_eq!(settings.recents, [PathBuf::from("a.nds"), PathBuf::from("b.nds")]);
    }

    #[test]
    fn recents_are_capped() {
        let mut settings = Settings::default();
        for i in 0..RECENT_LIMIT + 5 {
            settings.push_recent(Path::new(&format!("rom{i}.nds")));
        }
        assert_eq!(settings.recents.len(), RECENT_LIMIT);
        // The newest survives and the oldest is gone.
        assert_eq!(settings.recents[0], PathBuf::from("rom14.nds"));
        assert!(!settings.recents.contains(&PathBuf::from("rom0.nds")));
    }

    #[test]
    fn redirect_keeps_the_file_name_and_falls_back_beside_the_rom() {
        let rom = Path::new("D:/roms/game.nds");
        assert_eq!(Settings::redirect(None, rom, "sav"), PathBuf::from("D:/roms/game.sav"));
        assert_eq!(
            Settings::redirect(Some(&PathBuf::from("D:/saves")), rom, "sav"),
            PathBuf::from("D:/saves/game.sav"),
        );
    }

    /// A settings file from a different version must not stop startup.
    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let settings: Settings =
            serde_json::from_str(r#"{"limit_framerate": false, "nonsense": 1}"#).unwrap();
        assert!(!settings.limit_framerate);
        // Everything absent keeps its default.
        assert!(settings.dark_theme);
        assert!(settings.recents.is_empty());
    }

    #[test]
    fn the_console_follows_the_dsi_settings() {
        use melon_core_api::{DsiSetup, System};
        let mut system = SystemSettings::default();
        assert_eq!(system.system(), System::DS);
        system.dsi = true;
        system.dsi_bios9 = Some(PathBuf::from("bios9i.bin"));
        // The dumps only count once they are switched on; HLE is on by default.
        assert_eq!(system.system(), System::dsi(DsiSetup { dsp_hle: true, ..DsiSetup::default() }));
        system.dsi_external_bios = true;
        system.dldi.enabled = true;
        let made = system.system();
        let dumps = made.dsi.and_then(|setup| setup.external).unwrap();
        assert_eq!(dumps.arm9i_bios, Path::new("bios9i.bin"));
        assert_eq!(dumps.arm7i_bios, Path::new(""), "unset, so the boot says it is missing");
        assert!(made.dldi.is_some(), "homebrew gets its card on a DSi too");
    }
}
