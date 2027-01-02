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

impl Tuning {
    /// This, for a console streamed by Remote Desktop beside a first console
    /// with these JIT settings.
    #[must_use]
    pub(crate) const fn streamed(self, first_jit: bool, first_fast_memory: bool) -> Self {
        Self {
            jit: self.jit || first_jit,
            fast_memory: if self.jit { self.fast_memory } else { first_fast_memory },
            threaded_3d: true,
        }
    }
}

/// A one-off instruction for the second console, queued by its menu.
///
/// Commands rather than direct calls because every core call for this
/// console must run on *its* thread, between frames (see `orders.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Reboot the cart, as `Emulation ▸ Reset` does.
    Reset(String),
    OpenRom(Box<Cart>),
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
    /// Set the DSi's battery level and whether it charges.
    SetDsiBattery(melon_core_api::DsiBattery),
    /// The CPU and renderer settings its window's Emu and Video settings ask
    /// for. The renderer is software, except for a Remote Desktop stream,
    /// which draws as its client asks (see `run_loop::draw_as_asked`).
    Tune(Tuning),
    /// Stop the console for good, closing its window.
    Stop,
}

#[cfg(test)]
mod tests {
    use super::Tuning;

    #[test]
    fn a_streamed_console_takes_the_first_ones_jit() {
        let own = Tuning { jit: false, fast_memory: true, threaded_3d: false };
        let on = Tuning { jit: true, fast_memory: false, threaded_3d: true };
        assert_eq!(own.streamed(true, false), on);
        assert_eq!(on.streamed(false, true), on, "its own JIT setting stands");
        assert!(!own.streamed(false, true).jit, "a first console without it is left so");
    }
}
