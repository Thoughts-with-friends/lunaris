//! The menu commands the second console's window can send it.

use super::*;

/// How an instance's console runs, from its own settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning {
    /// The JIT, as `Emu settings ▸ JIT`.
    pub jit: bool,
    /// Its fast memory.
    pub fast_memory: bool,
    /// The software renderer's 3D on a thread of its own.
    pub threaded_3d: bool,
}

/// A one-off instruction for the second console, queued by its menu.
///
/// Commands rather than direct calls because every core call for this
/// console must run on *its* thread, between frames (see `orders.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Reboot the cart, as `Emulation ▸ Reset` does.
    Reset(String),
    OpenRom(Cart),
    /// Advance exactly one frame while paused.
    FrameStep,
    /// Write a savestate: a numbered slot, or an explicit path.
    SaveState(Option<u8>, Option<PathBuf>),
    /// Read one back.
    LoadState(Option<u8>, Option<PathBuf>),
    /// Take back the last [`Command::LoadState`].
    UndoStateLoad,
    /// Replace the cart's backup memory and reboot, as `File ▸ Import
    /// savefile` does.
    ImportSave(Vec<u8>),
    /// Write the cart's backup memory to this file, as `File ▸ Export
    /// savefile` does.
    ExportSave(PathBuf),
    /// Hand the console a fresh cheat list, or an empty one when cheats are
    /// switched off.
    SetCheats(PathBuf, Vec<Cheat>),
    /// Write pending backup memory out now rather than on the next tick.
    FlushSave,
    /// Set the emulated real-time clock.
    SetClock(crate::emu::Clock),
    /// Open or close the lid, as `System ▸ Power management` does.
    SetLid(bool),
    /// Say the battery is fine (`true`) or low.
    SetBattery(bool),
    /// The CPU and renderer settings its window's Emu and Video settings ask
    /// for. The renderer is always software: the OpenGL context is the UI
    /// thread's.
    Tune(Tuning),
    /// Stop the console for good, closing its window.
    Stop,
}
