//! The other consoles (instance 2 onwards): opening them, closing them, and
//! giving them orders.
//!
//! # Launch ([`MelonEgui::launch_instance`])
//!
//! 1. Use only that instance's own save directory, or a private remote session.
//! 2. Start it at the first console's frame count — the wifi clock's epoch —
//!    so the two read each other's traffic as current.
//! 3. Spawn it on its own thread ([`crate::guest::Guest::spawn`]), on seat 1
//!    of the shared airwaves; in Remote Desktop mode its picture and sound go
//!    to the remote player.

use super::*;

impl MelonEgui {
    /// Hand a command to the console of instance `id`, if it runs.
    pub fn command_guest(&mut self, id: u32, command: crate::guest::Command) {
        match self.guest_of(id) {
            Some(guest) => guest.send(command),
            None => self.post_warn(self.i18n().s(K::NoSecondConsole)),
        }
    }

    /// Close the console of instance `id`, if it runs.
    pub(crate) fn close_guest(&mut self, id: u32) {
        if let Some(instance) = self.instance_mut(id) {
            instance.close();
        }
    }

    /// The cart instance `id` boots `rom` as: its own save and state
    /// directories (which must not be the first console's), its own name.
    fn guest_cart(&self, id: u32, rom: &Path) -> Result<crate::guest::Cart, String> {
        use crate::file::settings::instance_data_dir;
        let Some(profile) = self.instance(id).map(|instance| &instance.settings) else {
            return Err(self.i18n().s(K::NoSecondConsole));
        };
        // Remote Desktop streams instance 2, whose saves stay in a private
        // session directory.
        let remote = self.remote_host.is_some() && id == REMOTE_INSTANCE;
        let (save_dir, state_dir) = if remote {
            let dir = crate::remote_save::session_dir().map_err(|e| e.to_string())?;
            (dir.clone(), dir)
        } else {
            let save = profile.save_dir.clone().unwrap_or_else(|| instance_data_dir(id, "saves"));
            let state =
                profile.state_dir.clone().unwrap_or_else(|| instance_data_dir(id, "states"));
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
            system: profile.system.system(),
            cheats_enabled: !remote && profile.cheats_enabled,
            instance: id,
        })
    }

    pub(crate) fn open_guest_rom(&mut self, id: u32, rom: &Path) {
        if self.guest_of(id).is_none() {
            return;
        }
        match self.guest_cart(id, rom) {
            Ok(cart) if self.remote_host.is_some() && id == REMOTE_INSTANCE => {
                self.set_rom_switch(crate::guest::RomSwitch::Selected(cart))
            }
            Ok(cart) => self.command_guest(id, crate::guest::Command::OpenRom(Box::new(cart))),
            Err(e) => {
                self.set_rom_switch(crate::guest::RomSwitch::Declined);
                self.post_error(e);
            }
        }
    }

    /// Open another console on the same cart and airwaves, in the first free
    /// instance — or, with every instance running, close the last one.
    /// (melonDS launches a further process for this.)
    pub(crate) fn launch_instance(&mut self) {
        let Some(id) = self.instances.iter().find(|it| it.guest.is_none()).map(|it| it.id) else {
            if let Some(last) = self.instances.last().map(|it| it.id) {
                self.close_guest(last);
            }
            return self.post(self.i18n().s(K::SecondConsoleClosed));
        };
        let Some(rom) = self.emu.as_ref().map(|console| console.cart.rom.clone()) else {
            return self.post_warn(self.i18n().s(K::LoadCartFirst));
        };
        let cart = match self.guest_cart(id, &rom) {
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
        let start_frame = self.with_emu(|host| host.nds.frame_count()).unwrap_or(0);
        let stream = if id == REMOTE_INSTANCE { self.remote_host.clone() } else { None };
        let streamed = stream.is_some();
        if !streamed {
            self.load_instance_cheats(id, &rom);
        }
        // Seat `id - 1`: the first console has seat 0.
        let seat = self.airwaves.client(usize::try_from(id.saturating_sub(1)).unwrap_or(1));
        let clock = self.emu.as_ref().map(crate::app::Console::frame_clock);
        // A streamed console draws at what its client asks, which takes an
        // OpenGL context of its own.
        let gl = if streamed && self.gl_available() {
            self.gl_share.as_ref().and_then(crate::gl_share::GlShare::context)
        } else {
            None
        };
        let guest = crate::guest::Guest::spawn_with_gl(cart, seat, start_frame, stream, clock, gl);
        if let Some(instance) = self.instance_mut(id) {
            instance.fps_window = (start_frame, Instant::now());
            instance.screens =
                Some(crate::ui::screen_worker::ScreenWorker::spawn(format!("lunaris-screens{id}")));
            instance.guest = Some(guest);
            instance.tuned = None;
            // Opened where it was last closed.
            instance.opened_at = instance.window.clone();
        }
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

/// The instance Remote Desktop streams to the remote player.
pub(crate) const REMOTE_INSTANCE: u32 = 2;
