//! One running DS for the designer: `melon_core` with a ROM file, its save
//! file, the last picture, the sound and the FPGA in Slot-2.
//!
//! ```text
//!  main / emu.rs
//!    |  press_key / press_screen / emulate_frame / get_screens / core ...
//!    v
//!  Console
//!    +-- melon_core_api::Nds   the DS (CPUs, memory, GPU, SPU, Wi-Fi, cart)
//!    |     `-- SaveFile        <save_dir>/<rom name>.sav, at most once a second
//!    +-- lunaris_audio::Audio  SPU samples -> sound card
//!    +-- audio_tap             the last half second, for scopes
//!    `-- Shared<FpgaSlot>      the same board is put into every console booted
//! ```
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use ds_fpga::{FpgaSlot, bus::Shared};
use lunaris_audio::Audio;
use melon_core::nds::Nds as Core;
use melon_core_api::{Host, Nds, SCREEN_HEIGHT, SCREEN_WIDTH, keys};

/// Width and height of one screen.
pub const WIDTH: usize = SCREEN_WIDTH;
pub const HEIGHT: usize = SCREEN_HEIGHT;

/// Interleaved samples [`Console::audio_tap`] keeps (about 0.3 s of stereo).
const AUDIO_TAP_LEN: usize = 32768;

/// A DS button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    A,
    B,
    Select,
    Start,
    Right,
    Left,
    Up,
    Down,
    R,
    L,
    X,
    Y,
}

impl Key {
    const fn mask(self) -> u32 {
        match self {
            Self::A => keys::A,
            Self::B => keys::B,
            Self::Select => keys::SELECT,
            Self::Start => keys::START,
            Self::Right => keys::RIGHT,
            Self::Left => keys::LEFT,
            Self::Up => keys::UP,
            Self::Down => keys::DOWN,
            Self::R => keys::R,
            Self::L => keys::L,
            Self::X => keys::X,
            Self::Y => keys::Y,
        }
    }
}

/// The newest save image, waiting to be written.
#[derive(Default)]
struct SaveFile(Arc<Mutex<Option<Vec<u8>>>>);

impl SaveFile {
    fn lock(&self) -> MutexGuard<'_, Option<Vec<u8>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Host for SaveFile {
    fn write_save(&self, data: &[u8], _writeoffset: u32, _writelen: u32) {
        *self.lock() = Some(data.to_vec());
    }
}

pub struct Console {
    /// Without a ROM this stands idle, so there is always a DS to look at.
    nds: Nds,
    save: SaveFile,
    /// `None`: no ROM.
    save_path: Option<PathBuf>,
    last_save: Instant,
    keys: u32,
    audio: Option<Audio>,
    samples: Vec<i16>,
    audio_tap: VecDeque<i16>,
    fpga: Option<Shared<FpgaSlot>>,
}

impl Console {
    /// A console without a game, standing in until one is chosen.
    pub fn placeholder() -> Self {
        let audio = Audio::spawn().inspect_err(|e| log::warn!("no sound: {e}")).ok();
        let save = SaveFile::default();
        Self {
            nds: Nds::without_cart(0, Box::new(SaveFile(Arc::clone(&save.0)))),
            save,
            save_path: None,
            last_save: Instant::now(),
            keys: 0,
            audio,
            samples: vec![0; 4096],
            audio_tap: VecDeque::with_capacity(AUDIO_TAP_LEN),
            fpga: None,
        }
    }

    /// Boots `rom` with `<save_dir>/<rom name>.sav`, keeping the FPGA and the
    /// volume. The console running before stays if this fails.
    ///
    /// # Errors
    /// If the ROM or its save file cannot be read.
    pub fn boot(&mut self, rom: &Path, save_dir: &Path) -> Result<(), String> {
        self.flush_save();
        let image = std::fs::read(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
        let save_path = save_dir.join(rom.with_extension("sav").file_name().unwrap_or_default());
        let saved = match std::fs::read(&save_path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{}: {e}", save_path.display())),
        };

        let save = SaveFile::default();
        let host = Box::new(SaveFile(Arc::clone(&save.0)));
        self.nds = Nds::new(&image, saved.as_deref(), 0, host).map_err(|e| e.to_string())?;
        self.save = save;
        self.save_path = Some(save_path);
        let (year, month, day, hour, minute, second) = melon_core_api::utc_now();
        self.nds.set_rtc(year, month, day, hour, minute, second);
        self.nds.boot();
        self.insert_fpga();
        self.audio_tap.clear();
        Ok(())
    }

    /// Whether a game is loaded (see [`Self::placeholder`]).
    pub const fn has_rom(&self) -> bool {
        self.save_path.is_some()
    }

    /// The DS, for the inspectors. Reading its registers goes through the
    /// same code as the CPUs' reads, hence `mut`.
    pub fn core(&mut self) -> &mut Core {
        self.nds.core()
    }

    /// Runs one video frame and plays its audio.
    pub fn emulate_frame(&mut self) {
        if !self.has_rom() {
            return;
        }
        self.nds.set_keys(self.keys);
        self.nds.run_frame();
        loop {
            let read = self.nds.read_audio(&mut self.samples) * 2;
            if read == 0 {
                break;
            }
            let samples = &self.samples[..read];
            let overflow = (self.audio_tap.len() + read).saturating_sub(AUDIO_TAP_LEN);
            self.audio_tap.drain(..overflow);
            self.audio_tap.extend(samples);
            if let Some(audio) = &mut self.audio {
                audio.push(samples);
            }
        }
        if self.last_save.elapsed() >= Duration::from_secs(1) {
            self.flush_save();
        }
    }

    /// Writes the save file if the game has changed it.
    pub fn flush_save(&mut self) {
        self.last_save = Instant::now();
        let Some(path) = &self.save_path else { return };
        let Some(bytes) = self.save.lock().take() else { return };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, bytes));
        if let Err(e) = written {
            log::error!("could not write {}: {e}", path.display());
        }
    }

    /// The most recent output, interleaved stereo at
    /// [`lunaris_audio::SPU_SAMPLE_RATE`], oldest first; does not consume it.
    pub const fn audio_tap(&self) -> &VecDeque<i16> {
        &self.audio_tap
    }

    /// Upper and lower screen of the last frame, `0xAARRGGBB` per pixel;
    /// `None` before the first one.
    pub fn screens(&mut self) -> Option<[&[u32]; 2]> {
        self.nds.framebuffers().map(|(top, bottom)| [top, bottom])
    }

    pub const fn set_key(&mut self, key: Key, down: bool) {
        if down {
            self.keys |= key.mask();
        } else {
            self.keys &= !key.mask();
        }
    }

    /// Where the stylus is (`None`: lifted).
    pub fn set_stylus(&mut self, at: Option<(usize, usize)>) {
        match at {
            Some((x, y)) => self.nds.touch(x as u16, y as u16),
            None => self.nds.release_screen(),
        }
    }

    /// The FPGA in Slot-2, if one is inserted.
    pub fn fpga(&self) -> Option<MutexGuard<'_, FpgaSlot>> {
        self.fpga.as_ref().map(Shared::lock)
    }

    /// Puts `fpga` into Slot-2 (`None` empties it).
    pub fn set_fpga(&mut self, fpga: Option<FpgaSlot>) {
        self.fpga = fpga.map(Shared::new);
        self.insert_fpga();
    }

    fn insert_fpga(&mut self) {
        let cart = self.fpga.as_ref().map(Shared::cart);
        self.nds.core().set_gba_cart(cart);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_in_console_can_be_inspected_and_takes_an_fpga() {
        let mut console = Console::placeholder();
        assert!(!console.has_rom());
        assert!(console.fpga().is_none());

        let mut fpga = FpgaSlot::default();
        fpga.add_spec(ds_fpga::example_timer()).unwrap();
        console.set_fpga(Some(fpga));
        assert_eq!(console.fpga().map(|fpga| fpga.blocks().len()), Some(1));
        assert_eq!(console.core().arm9_read::<u16>(0x0400_0006), 0, "VCOUNT");
    }
}
