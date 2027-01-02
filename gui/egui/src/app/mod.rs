//! The front end's state ([`MelonEgui`]) and everything it does.
//!
//! # How the pieces fit
//!
//! ```text
//!  eframe calls update() every repaint          (ui/frame.rs)
//!     │
//!     ├─ advance()        run the console        (app/emulation.rs)
//!     ├─ menu::bar()      draw menus → Action    (ui/menu)
//!     ├─ screens/osd      draw the picture       (ui/screen.rs, ui/osd.rs)
//!     ├─ panes::show()    settings windows       (ui/panes)
//!     ├─ guest_view()     other consoles' windows (ui/window.rs)
//!     └─ apply(Action)    do what was clicked    (app/commands.rs)
//!                            │
//!                            └─ disk work        (file/*)
//! ```
//!
//! The `impl MelonEgui` blocks are split by responsibility:
//!
//! | file                | responsibility                                     |
//! |---------------------|----------------------------------------------------|
//! | `boot.rs`           | construction, settings load/save                   |
//! | `emulation.rs`      | pacing and running the first console               |
//! | `console.rs`        | the first console's own thread                     |
//! | `commands.rs`       | menu [`Action`] → work, per kind of window         |
//! | `instance.rs`       | per-instance state, swapped in for its window      |
//! | `instances.rs`      | opening/closing the other consoles                 |
//! | `lan_session.rs`    | LAN mode: wireless carried over UDP                |
//! | `remote_session.rs` | Remote Desktop mode: picture out, input back       |
//! | `net_address.rs`    | parsing the address boxes                          |
//! | `worker.rs`         | running a network handshake off the UI thread      |
//! | `query.rs`          | small getters/setters the menus and panes use      |
//! | `ram_search.rs`     | the RAM search pane's scanning                     |

pub(crate) use std::{
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

pub(crate) use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, pos2};
pub(crate) use melon_core_api::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub(crate) use crate::{
    audio::Audio,
    emu::Emu,
    file::{
        mch::{self, Cheat},
        settings::Settings,
    },
    gl_screen,
    mp::Airwaves,
    ui::{
        menu::{self, Action},
        notice::{Notice, Severity},
        panes,
        view::{self, Rotation, ScreenSizing, ViewOptions},
    },
    upscale,
    video::VideoOptions,
};

mod boot;
mod commands;
mod console;
mod emulation;
mod instance;
mod instances;
mod lan_session;
mod net_address;
mod query;
mod ram_search;
mod remote_session;
mod worker;

pub(crate) use console::{Console, Control, Follower};
pub(crate) use gl_screen::FULL_CLIP;
pub(crate) use instance::Instance;
pub(crate) use instances::REMOTE_INSTANCE;
pub(crate) use lan_session::LanSession;
pub(crate) use net_address::parse_remote_address;

/// Every translatable string; `self.i18n().t(K::…)` turns one into text.
pub(crate) use crate::i18n::I18nKey as K;
pub(crate) use crate::ui::{
    layout::{paint_screens, screen_panel, touch_coords, upload_screens},
    window::WindowConfig,
};

/// Which of the three things this window is.
///
/// A type rather than a scattering of `is_some()` checks, for the reason
/// [`DialogPurpose`] is a type: several places have to agree about it — whether
/// a cart is loaded, whether to repaint, which menu entries do anything — and a
/// `match` that must be exhaustive is what keeps them agreeing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// An ordinary console, possibly with a second one beside it.
    #[default]
    Local,
    /// Both consoles run here; the second one's picture and sound go out over
    /// the network and its controls come back. See [`::remote`].
    RemoteHost,
    /// No emulation at all: a screen and a pair of speakers for a console
    /// running somewhere else.
    ///
    /// The client stores a separate copy of the remote player's cartridge save.
    RemoteClient,
}

impl Mode {
    /// Whether this window runs an emulator of its own.
    #[must_use]
    pub const fn emulates(self) -> bool {
        matches!(self, Self::Local | Self::RemoteHost)
    }
}

/// A Remote Desktop session being established off the UI thread.
pub(crate) enum RemoteSession {
    // Boxed because the two ends are very different sizes — the host carries an
    // encoder with a whole frame of reference pixels in it — and this value
    // only ever travels once, down a channel, on the way to being unwrapped.
    Host(Box<::remote::RemoteHost>),
    Client(Box<::remote::RemoteClient>),
}

/// What an open file dialog is asking about.
///
/// Held alongside the dialog so that its answer cannot be applied to the wrong
/// command — the dialog is answered several repaints after it was opened, by
/// which time the menu that opened it is long gone. See [`crate::file::picker`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogPurpose {
    /// A cart to boot.
    OpenRom,
    /// A cart for instance `.0`, while its console is generation `.1`.
    GuestOpenRom(u32, u64),
    /// A `.sav` to write into the cart's backup memory.
    ImportSave,
    /// Where to write the cart's backup memory.
    ExportSave,
    /// Where to write a savestate.
    SaveState,
    /// A savestate to read.
    LoadState,
    /// A `.mch` cheat file to merge in.
    ImportCheats,
    /// The same, for the console of instance `.0`. Kept as separate variants
    /// rather than a flag so that a missing case is a compile error rather than
    /// a command that quietly drives the wrong console — which is the bug this
    /// whole mechanism exists to prevent.
    GuestImportCheats(u32),
    GuestImportSave(u32),
    GuestExportSave(u32),
    RemoteImport(u64),
    ShareSave(u64),
    RemoteExport(u64),
    GuestSaveState(u32),
    GuestLoadState(u32),
    /// A directory for one of the Path settings.
    Directory(u32, crate::ui::panes::PathSetting),
    /// One of the files the console starts from.
    SystemFile(crate::ui::panes::SystemFile),
}

/// The DS video frame rate. See [`crate::emu::FRAME_RATE`].
pub(crate) const FRAME_RATE: f64 = crate::emu::FRAME_RATE;

/// How many emulated frames a single repaint may run to catch up. A window that
/// was dragged or occluded can leave an arbitrarily large debt; running all of
/// it would make the picture lurch, so the surplus is dropped instead.
pub(crate) const MAX_CATCH_UP: u32 = 4;

/// Emulated frames per repaint while a `--shot` capture is pending, or while the
/// framerate limiter is off. Large enough to be much faster than real time,
/// small enough that the window still pumps its event loop in between.
pub(crate) const UNLIMITED_BURST: u32 = 64;

/// How often pending backup memory is written to disk.
const SAVE_FLUSH_INTERVAL: Duration = Duration::from_secs(1);

/// How many of a renderer's shaders to build before giving up on it.
///
/// Only the compute renderer compiles lazily, and it has 33; the ceiling is
/// there so a driver that never reports itself finished cannot hang the window
/// instead of falling back.
const SHADER_COMPILE_LIMIT: u32 = 256;

/// How long an OSD message stays up.
pub(crate) const OSD_LIFETIME: Duration = Duration::from_secs(3);

/// Room the menu bar and the status bar take, in points. Used to size the
/// window so that the screens land on an exact scale.
pub(crate) const CHROME_HEIGHT: f32 = 26.0 + crate::ui::status::STATUS_HEIGHT;

/// The faintest the window background may go: below this the menus and panes
/// stop being readable over whatever is behind the window.
pub const OPACITY_MIN: f32 = 0.3;

/// A fully opaque background, the default.
pub const OPACITY_MAX: f32 = 1.0;

/// `opacity` held to [`OPACITY_MIN`]..=[`OPACITY_MAX`]; a hand-edited file's
/// non-number reads as opaque.
#[must_use]
pub fn clamp_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() { opacity.clamp(OPACITY_MIN, OPACITY_MAX) } else { OPACITY_MAX }
}

/// Numbered savestate slots, as melonDS offers.
pub const STATE_SLOTS: u8 = 8;

pub use crate::{
    file::settings::RECENT_LIMIT,
    ui::panes::{CheatEditor, Pane, RamSearch},
};

/// The size the window opens at: both screens at 2x, which is legible without
/// filling a modern display.
pub fn default_window_size() -> [f32; 2] {
    view::window_size_for_scale(2.0, &ViewOptions::default(), CHROME_HEIGHT).into()
}

pub struct MelonEgui {
    /// The first console, on a thread of its own (see `console.rs`).
    pub(crate) emu: Option<Console>,

    /// Every language's strings, read once at startup.
    pub translations: crate::i18n::Translations,

    /// Uploaded once per emulated frame; `[top, bottom]`.
    pub(crate) textures: Option<[TextureHandle; 2]>,
    /// Converts this console's pictures off the UI thread while xBRZ is on.
    pub(crate) screen_worker: crate::ui::screen_worker::ScreenWorker,
    pub(crate) paused: bool,
    /// One frame is owed even though the core is paused — the Frame step
    /// command, which is the only way to advance while stopped.
    pub(crate) step_pending: bool,
    pub view: ViewOptions,
    pub video: VideoOptions,
    /// What was last handed to the core's render knobs, so they are only poked
    /// when something actually changed.
    pub(crate) applied_render: Option<(bool, u8)>,
    /// The blitter for the OpenGL renderer's output, once its shader has built.
    pub(crate) gl_screen: Option<gl_screen::Shared>,
    /// Whether glad has bound GL for eframe's context.
    pub(crate) gl_loaded: bool,
    /// How to give the first console's thread an OpenGL context of its own.
    pub(crate) gl_share: Option<crate::gl_share::GlShare>,
    /// The render settings the core was last given, so it is only poked when
    /// something actually changed — a renderer swap reallocates every render
    /// target, and even a scale change is not free.
    pub(crate) applied_renderer: Option<melon_core_api::RenderSettings>,
    /// Whether to pace the core against wall-clock time. Off, it runs as fast
    /// as it can, matching melonDS's "Limit framerate".
    pub limit_framerate: bool,
    /// White noise on the microphone, the only mic input this build has:
    /// its loudness, 0 (silence) to 100 percent. Not saved, as blowing is brief.
    pub mic_level: u8,
    /// How fast the console runs relative to real time, 0.5x to 4x. Stepped by
    /// the pad's left-stick click and by the Emu settings pane; see
    /// [`crate::speed`] and [`Self::effective_speed`].
    pub speed: f32,
    /// The cart's Action Replay codes, read from its `.mch` when it booted.
    /// Held whether or not cheats are on, so the master switch loses nothing.
    pub cheats: Vec<Cheat>,
    /// melonDS's "Enable cheats". Off, the core is handed an empty list, which
    /// is what makes cheats cost nothing at all rather than merely do nothing.
    pub cheats_enabled: bool,
    /// What was last handed to the core, so the list is only pushed on a
    /// change: it is copied into the console each time.
    pub(crate) applied_cheats: Option<(bool, Vec<Cheat>)>,
    /// melonDS's "Enable JIT", as the Emu settings pane holds it.
    pub jit: bool,
    /// What the core was last told, so it is only told on a change.
    pub(crate) applied_jit: Option<(bool, bool)>,
    /// melonDS's "JIT ▸ Fast memory".
    pub jit_fast_memory: bool,
    /// Which console the next cart boots on.
    pub system: crate::file::settings::SystemSettings,
    /// The Cheat codes dialog's right-hand editor, kept here so the pane itself
    /// stays a function of the app rather than owning state of its own.
    pub cheat_editor: CheatEditor,
    /// Which row of the cheat list the editor is showing, if any.
    ///
    /// An index rather than a copy of the code, so that the checkbox column and
    /// the editor cannot end up describing two different entries. Every path
    /// that replaces [`Self::cheats`] wholesale has to clear it — see
    /// [`Self::select_cheat`].
    pub cheat_selected: Option<usize>,
    /// Which system font is filling in for the characters egui's own fonts
    /// cannot draw, or `None` if none was found. Kept as the path rather than
    /// as a sentence, so the Interface pane says it in whatever language is
    /// current — see [`Self::font_note`].
    pub(crate) font_fallback: Option<PathBuf>,
    /// What the last stopped console left behind: the reason, the state of the
    /// airwaves, and the tail of the core's own log. Shown in a pane and
    /// written to a file, because a console that stops has to explain itself
    /// to someone who is not watching a terminal.
    pub crash_report: Option<String>,
    /// The host's game controllers, shared by both consoles; which one drives
    /// which is [`Self::pad_choice`].
    pub(crate) pads: crate::pad::Pads,
    /// Whether the keyboard drives this console; off keeps the key map.
    pub keyboard_enabled: bool,
    /// Whether a controller drives this console; off keeps the button map.
    pub pad_enabled: bool,
    /// Which controller drives this console.
    pub pad_choice: crate::pad::PadChoice,
    /// The output stream, or the reason there is none.
    pub(crate) audio: Result<Audio, String>,
    /// Where the settings say the sound goes, and where [`Self::audio`] was
    /// opened (`None`: not yet), so it is reopened only on a change.
    pub audio_output: crate::file::settings::AudioOutput,
    pub(crate) audio_opened: Option<crate::file::settings::AudioOutput>,
    /// The volume, 0.0 to 2.0, kept apart from the stream so that it survives
    /// a device that is off or missing.
    pub(crate) volume_level: f32,
    /// Pace emulation against the sound card rather than the clock, so audio
    /// plays without gaps even if the two clocks disagree slightly.
    pub audio_sync: bool,
    pub pause_when_unfocused: bool,
    pub confirm_on_quit: bool,
    pub dark_theme: bool,
    pub ui_scale: f32,
    /// Background opacity, [`OPACITY_MIN`] to [`OPACITY_MAX`]; see
    /// [`Self::apply_opacity`].
    pub window_opacity: f32,
    /// The opacity last written into egui's styles, so they are only
    /// rewritten on a change.
    pub(crate) applied_opacity: Option<f32>,
    /// Directory overrides; `None` means "beside the ROM".
    pub save_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    /// The Date and time dialog's working copy, applied on its button.
    pub clock: crate::emu::Clock,
    pub clock_note: Notice,
    pub ram_search: RamSearch,
    /// Recently opened ROMs, newest first.
    pub(crate) recents: Vec<PathBuf>,
    /// Folder listed on the start screen.
    pub(crate) rom_dir: Option<PathBuf>,
    /// Start screen shown while no cart is loaded.
    pub(crate) launcher: lunaris_rom_library::egui_launcher::Launcher,
    /// The start screen's list is stale (recents or folder changed).
    pub(crate) launcher_dirty: bool,
    /// Which auxiliary windows are open.
    pub(crate) panes: Vec<Pane>,
    /// The settings dialog's page when it was last open, to reopen it there.
    pub(crate) settings_page: Pane,
    /// The running cart's own settings, while one runs on this console.
    pub(crate) game: Option<crate::file::game_config::GameConfig>,
    /// The volume before the status bar's Mute, which Unmute goes back to.
    pub(crate) volume_before_mute: f32,
    /// Whether the second view of this console is open.
    pub(crate) second_window: bool,
    /// The shared wireless medium every console here sits on.
    pub airwaves: Airwaves,
    /// The consoles beside this one ("Launch new instance"), instance 2
    /// onwards: each a separate DS on the same airwaves, running on a thread of
    /// its own (see [`crate::guest`]) in a window of its own (see
    /// [`instance`]). One per id up to `INSTANCE_COUNT`, running or not.
    pub(crate) instances: Vec<Instance>,
    /// A LAN session being established (a client takes up to 5 s).
    pub(crate) lan_pending: Option<Receiver<Result<melon_net::Lan, String>>>,
    pub(crate) lan_rom: Option<PathBuf>,
    /// The LAN session the console runs on, once it is up.
    pub(crate) lan: Option<LanSession>,
    /// Listening for the games hosts announce, while the Wireless pane asks.
    pub(crate) lan_discovery: Option<melon_net::Lan>,
    /// The name this player shows in LAN sessions.
    pub lan_player_name: String,
    /// How many players a hosted LAN game takes, 2 to 16.
    pub lan_max_players: u8,
    /// Which of the three things this window is.
    pub mode: Mode,
    /// The Remote Desktop session this window is the host of, if it is one.
    /// Shared with the second console's thread, which is where the encoding
    /// happens.
    pub(crate) remote_host: Option<std::sync::Arc<::remote::RemoteHost>>,
    /// The Remote Desktop session this window is the client of, if it is one.
    pub(crate) remote_client: Option<::remote::RemoteClient>,
    pub(crate) save_sync: crate::remote_save::Sync,
    /// A Remote Desktop session being established off the UI thread.
    pub(crate) remote_pending: Option<Receiver<Result<RemoteSession, String>>>,
    /// Set to abandon the pending handshake: Stop while a host is still
    /// waiting, or a client still knocking. Present exactly while
    /// `remote_pending` is.
    pub(crate) remote_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Whether the pending handshake is this machine hosting (`true`) or
    /// joining, for the readiness line.
    pub(crate) remote_pending_host: bool,
    /// Asks the Guest IP whether it is hosting, while this machine is not in a
    /// session. `None` if its thread could not start.
    pub(crate) remote_probe: Option<::remote::Prober>,
    /// "Is the other machine ready?", recomputed every repaint from the
    /// session's pings or the prober: red when not, green when it is.
    pub remote_readiness: Notice,
    /// How Remote Desktop behaves, as the Wireless pane sets it.
    pub remote_tuning: ::remote::Tuning,
    /// See [`crate::file::settings::Settings::remote_hide_window`].
    pub remote_hide_window: bool,
    /// What the live Remote Desktop session is doing, sampled each repaint so
    /// the pane and the menu read one consistent set of numbers.
    pub remote_stats: Option<::remote::RemoteStats>,
    /// Guest's editable LAN host address.
    pub lan_guest_address: String,
    /// Host's editable local bind address.
    pub lan_bind_address: String,
    /// Human-readable LAN room and connection status.
    pub lan_status: Notice,
    pub lan_room: String,
    /// Whether each screen had anything on it last frame, which is what
    /// `ScreenSizing::Auto` decides on.
    pub(crate) screens_live: [bool; 2],
    /// Fractional emulated frames owed, carried across repaints so a 60 Hz
    /// display does not slowly outrun the DS's 59.83 Hz.
    pub(crate) frame_debt: f64,
    pub(crate) last_tick: Instant,
    pub(crate) last_save_flush: Instant,
    /// Emulated frames run and the wall-clock window they took, for the
    /// throughput readout.
    pub(crate) fps_frames: u32,
    pub(crate) fps_since: Instant,
    pub(crate) fps: f64,
    /// The newest OSD message and when it was posted.
    pub(crate) osd: Option<(Notice, Instant)>,
    /// The state the console was in before the last `Load state`, so that it can
    /// be taken back.
    pub(crate) undo_state: Option<Vec<u8>>,
    /// Emulated frames run since the cart booted, for [`Self::service_shot`].
    pub(crate) frames_run: u64,
    /// Which keys and which pad inputs each DS button answers to.
    pub bindings: crate::bindings::Bindings,
    /// The named maps in the instance's `keybinding_presets` folder (see
    /// [`crate::bindings::Preset`]), and which instance they were read for.
    pub binding_presets: Vec<crate::bindings::Preset>,
    pub binding_presets_of: u32,
    /// The name typed for the next preset to be saved.
    pub preset_name: String,
    /// The chord being held while [`Self::listening`] waits.
    pub capture: crate::bindings::Capture,
    /// The binding the Input dialog is waiting for a press to fill in.
    ///
    /// While this is set the next chord held and let go — keys, or pad
    /// buttons and sticks — is taken as the new binding rather than as a
    /// button press for the console, which is
    /// why it lives here rather than in the pane: [`Self::advance`] has to know
    /// not to hand that press to the cart.
    pub listening: Option<(crate::bindings::DsInput, crate::bindings::Target)>,

    /// The file dialog that is open, if any, and what it is asking about.
    ///
    /// One at a time: the dialogs are not parented to the window, so two open
    /// at once would be two unrelated windows with no way to tell which
    /// belonged to which command.
    pub(crate) dialog: Option<crate::file::picker::Pending<DialogPurpose>>,
    /// The UI's language and the strings that go with it.
    pub language: crate::i18n::Language,
    pub(crate) active_instance: u32,
    pub(crate) follow_main_language: bool,
    pub(crate) username: String,
    /// `--shot`: capture the window once this many frames have run, write it
    /// there, and quit. `None` in normal use.
    pub(crate) shot: Option<(u64, PathBuf)>,
    /// Where the capture will arrive, once it has been asked for.
    pub(crate) shot_capture: Option<std::sync::mpsc::Receiver<std::sync::Arc<ColorImage>>>,

    pub window: WindowConfig,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_is_held_in_range() {
        assert!((clamp_opacity(0.0) - OPACITY_MIN).abs() < f32::EPSILON);
        assert!((clamp_opacity(2.0) - OPACITY_MAX).abs() < f32::EPSILON);
        assert!((clamp_opacity(f32::NAN) - OPACITY_MAX).abs() < f32::EPSILON);
        assert!((clamp_opacity(0.5) - 0.5).abs() < f32::EPSILON);
    }
}
