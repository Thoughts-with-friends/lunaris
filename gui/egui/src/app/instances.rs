//! The second console: opening it, closing it, and giving it orders.
//!
//! # Launch ([`MelonEgui::launch_instance`])
//!
//! 1. Use only the second console's save directory, or a private remote session.
//! 2. Start it at the first console's frame count — the wifi clock's epoch —
//!    so the two read each other's traffic as current.
//! 3. Spawn it on its own thread ([`crate::guest::Guest::spawn`]), on seat 1
//!    of the shared airwaves; in Remote Desktop mode its picture and sound go
//!    to the remote player.

use super::*;

impl MelonEgui {
    /// Hand a command to the second console, if there is one.
    pub fn command_guest(&mut self, command: crate::guest::Command) {
        match &self.guest {
            Some(guest) => guest.send(command),
            None => self.post_warn(self.i18n().s(K::NoSecondConsole)),
        }
    }

    /// Close the second console, if one is open.
    pub(crate) fn close_guest(&mut self) {
        self.guest_generation = self.guest_generation.wrapping_add(1);
        self.guest = None;
        self.guest_textures = None;
        self.guest_touch = None;
    }

    fn guest_cart(&self, rom: &Path) -> Result<crate::guest::Cart, String> {
        use crate::file::settings::instance_data_dir;
        let profile = &self.instance2_settings;
        let remote = self.remote_host.is_some();
        let (save_dir, state_dir) = if remote {
            let dir = crate::remote_save::session_dir().map_err(|e| e.to_string())?;
            (dir.clone(), dir)
        } else {
            let save = profile.save_dir.clone().unwrap_or_else(|| instance_data_dir(2, "saves"));
            let state = profile.state_dir.clone().unwrap_or_else(|| instance_data_dir(2, "states"));
            for (dir, first) in [(&save, self.save_dir.as_ref()), (&state, self.state_dir.as_ref())]
            {
                std::fs::create_dir_all(dir)
                    .map_err(|e| self.i18n().f(K::GuestSaveDirFailed, &[&dir.display(), &e]))?;
                let first = first.map(PathBuf::as_path).or_else(|| rom.parent());
                if let Some(first) = first
                    && (first == dir
                        || first
                            .canonicalize()
                            .is_ok_and(|p| dir.canonicalize().is_ok_and(|d| d == p)))
                {
                    return Err(self.i18n().f(K::GuestDirectoryConflict, &[&dir.display()]));
                }
            }
            (save, state)
        };
        Ok(crate::guest::Cart {
            rom: rom.to_owned(),
            save_dir,
            state_dir,
            username: profile.username.clone(),
            cheats_enabled: !remote && profile.cheats_enabled,
        })
    }

    pub(crate) fn open_guest_rom(&mut self, rom: &Path) {
        if self.guest.is_none() {
            return;
        }
        match self.guest_cart(rom) {
            Ok(cart) if self.remote_host.is_some() => {
                self.set_rom_switch(crate::guest::RomSwitch::Selected(cart))
            }
            Ok(cart) => self.command_guest(crate::guest::Command::OpenRom(cart)),
            Err(e) => {
                self.set_rom_switch(crate::guest::RomSwitch::Declined);
                self.post_error(e);
            }
        }
    }

    /// Open a second console on the same cart and airwaves — or close it if
    /// one is open. (melonDS launches a second process for this.)
    pub(crate) fn launch_instance(&mut self) {
        if self.guest.is_some() {
            self.close_guest();
            return self.post(self.i18n().s(K::SecondConsoleClosed));
        }
        let Some(rom) = self.emu.as_ref().map(|emu| emu.rom_path.clone()) else {
            return self.post_warn(self.i18n().s(K::LoadCartFirst));
        };
        let cart = match self.guest_cart(&rom) {
            Ok(cart) => cart,
            Err(e) => {
                if self.remote_host.is_some() {
                    self.end_remote();
                }
                return self.post_error(e);
            }
        };
        // melonDS starts a wifi clock at `frames * 16716`, so a console booted
        // mid-session must start from the first console's frame count.
        let start_frame = self.emu.as_mut().map_or(0, |host| host.nds.frame_count());
        let stream = self.remote_host.clone();
        let streamed = stream.is_some();
        if !streamed {
            self.load_guest_cheats(&rom);
        }
        self.guest =
            Some(crate::guest::Guest::spawn(cart, self.airwaves.client(1), start_frame, stream));
        let said = if streamed { K::SecondConsoleStreamed } else { K::SecondConsoleLaunched };
        self.post(self.i18n().s(said));
    }

    /// Show the first console's instance directory in the file manager.
    pub(crate) fn open_directory(&mut self) {
        self.open_instance_directory(1);
    }

    /// Show `instanceN/` (saves, states, cheats) in the file manager.
    pub(crate) fn open_instance_directory(&mut self, instance: u32) {
        self.reveal(&crate::file::settings::instance_dir(instance));
    }
}
