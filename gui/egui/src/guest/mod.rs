//! The second console, running on a thread of its own.
//!
//! # Why a thread of its own
//!
//! DS local wireless is a round per frame: the host sends a CMD, the client
//! answers within microseconds of emulated time, and the host's reply
//! collection **blocks** until the answer arrives. Two consoles taking turns
//! on one thread cannot do that — the host closes the round before the client
//! has run at all (a measured session: 10515 CMDs, 281 replies collected, and
//! a communication error). So the second console runs concurrently, paced by
//! the same wall clock, and [`crate::mp`]'s blocking receives bridge the gap.
//!
//! # What crosses between the threads
//!
//! ```text
//!  UI thread (app)                       guest thread (run_loop.rs)
//!  ───────────────                       ─────────────────────────
//!  Guest::set_input ──── Input ────────→ keys + stylus for the next frames
//!  Guest::send ───────── Command queue ─→ perform_commands (orders.rs)
//!  Guest::set_paused ─── AtomicBool ────→ hold / run
//!  Guest::take_screens ←─ Output ─────── newest picture
//!  Guest::take_note ←──── Output ─────── "state saved", "stopped", ...
//!  drop(Guest) ───────── quit flag ─────→ flush save, exit
//! ```
//!
//! The console itself — every core call — stays on its own thread.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use ::remote::RemoteHost;
use melon_core_api::{Cheat, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::{emu::Emu, i18n::I18nKey as K, mp::Client};

mod command;
mod handle;
mod orders;
mod run_loop;

pub use command::{Command, Tuning};
pub(crate) use handle::{CartStatus, Shared};
pub use handle::{Guest, Note};
pub(crate) use orders::perform_commands;
pub(crate) use run_loop::{Outcome, RunConfig, finish, run};

#[derive(Default)]
pub(crate) enum RomSwitch {
    #[default]
    Idle,
    Requested,
    SaveRequested(crate::remote_save::Game),
    SaveSearching(std::sync::mpsc::Receiver<Vec<PathBuf>>),
    SaveChoices(Vec<PathBuf>),
    SavePicking,
    SaveSelected(PathBuf),
    Picking,
    Declined,
    Selected(Cart),
}

/// Everything that changes when the second window opens a different ROM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cart {
    pub rom: PathBuf,
    pub save_dir: PathBuf,
    pub state_dir: PathBuf,
    pub username: String,
    /// The console it boots on.
    pub system: melon_core_api::System,
    pub cheats_enabled: bool,
    /// Which instance it is: names its cheat directory and its console number
    /// on the airwaves (`instance - 1`; the first console is 0).
    pub instance: u32,
}

impl Cart {
    pub(crate) fn boot(&self, mp: Client) -> Result<Emu, String> {
        let mut emu = Emu::boot_mp(
            &self.rom,
            Some(&self.save_dir),
            Some(&self.state_dir),
            self.instance.saturating_sub(1),
            mp,
            &self.username,
            &self.system,
        )?;
        if self.cheats_enabled {
            run_loop::load_cheats(&mut emu, &self.rom, self.instance);
        }
        Ok(emu)
    }
}

#[cfg(test)]
mod tests {
    use melon_core_api::System;

    use super::*;

    #[test]
    fn local_guest_can_switch_rom_and_uses_its_own_save() {
        let (Some(first), Some(second)) =
            (std::env::var_os("MELON_TEST_ROM"), std::env::var_os("MELON_TEST_SECOND_ROM"))
        else {
            return;
        };
        let (first, second) = (PathBuf::from(first), PathBuf::from(second));
        let tmp = tempfile::tempdir().unwrap();
        let host_dir = tmp.path().join("instance1/saves");
        let dir = tmp.path().join("instance2/saves");
        std::fs::create_dir_all(&host_dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let air = crate::mp::Airwaves::new();
        let mut host =
            Emu::boot_mp(&first, Some(&host_dir), None, 0, air.client(0), "First", &System::DS)
                .unwrap();
        let original = vec![0x31; host.nds.save_memory().len()];
        host.import_save(&original).unwrap();
        let cart = Cart {
            rom: first.clone(),
            save_dir: dir.clone(),
            state_dir: dir.clone(),
            username: "Second".to_owned(),
            system: System::DS,
            cheats_enabled: false,
            instance: 2,
        };
        let guest = Guest::spawn(cart.clone(), air.client(1), 0, None, None);
        guest.set_paused(true);
        let before = tmp.path().join("before.sav");
        let after = tmp.path().join("after.sav");
        guest.send(Command::ExportSave(before.clone()));
        let mut probe = Emu::boot_with(&second, Some(&dir), None).unwrap();
        let data = vec![0x42; probe.nds.save_memory().len()];
        probe.import_save(&data).unwrap();
        drop(probe);
        guest.send(Command::OpenRom(Box::new(Cart { rom: second.clone(), ..cart })));
        guest.send(Command::ExportSave(after.clone()));
        let deadline = Instant::now() + Duration::from_secs(20);
        while !after.is_file() {
            assert!(Instant::now() < deadline && !guest.finished());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(guest.output.lock().unwrap().opened.as_ref(), Some(&second));
        drop(guest);
        assert!(std::fs::read(before).unwrap() != original);
        assert!(std::fs::read(after).unwrap() == data);
        assert_eq!(host.rom_path, first);
        assert!(host.nds.save_memory() == original);
    }
}
