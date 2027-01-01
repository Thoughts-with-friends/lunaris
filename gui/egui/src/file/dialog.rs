//! Opening a system file dialog, and acting on its answer.
//!
//! ```text
//!  menu click → ask(purpose, request)    the dialog opens on its own thread
//!  every repaint → poll_dialog()          nothing yet → keep running
//!                                         answered → dispatch on `purpose`
//!                                         (load ROM, import save, ...)
//! ```
//!
//! The [`DialogPurpose`] travels with the dialog, so an answer arriving
//! several repaints later can never be applied to the wrong command. Why the
//! dialog cannot simply block: see [`crate::file::picker`].

use crate::app::*;

impl MelonEgui {
    /// Open a system file dialog, off the UI thread.
    ///
    /// Refuses while one is already open rather than stacking two unparented
    /// dialogs the user cannot tell apart. See [`crate::file::picker`] for why this is not
    /// a blocking call.
    pub(crate) fn ask(&mut self, purpose: DialogPurpose, request: crate::file::picker::Request) {
        if self.dialog.is_some() {
            self.post_warn(self.i18n().s(K::DialogAlreadyOpen));
            return;
        }
        match crate::file::picker::Pending::spawn(purpose, request) {
            Ok(pending) => self.dialog = Some(pending),
            // Reported rather than swallowed: from the user's side a dialog
            // that never appears is a menu entry that was ignored.
            Err(error) => self.post_error(self.i18n().f(K::CannotOpenDialog, &[&error])),
        }
    }

    /// Act on a dialog the user has finished with.
    ///
    /// Called once per repaint from [`Self::advance`], which is what keeps the
    /// window drawing and the console running while a dialog is on screen.
    pub(crate) fn poll_dialog(&mut self) {
        let Some((purpose, path)) = crate::file::picker::Pending::take_answer(&mut self.dialog)
        else {
            return;
        };
        if let DialogPurpose::GuestOpenRom(instance, generation) = purpose {
            if self.instance(instance).is_some_and(|it| it.generation == generation) {
                match path {
                    Some(path) => self.open_guest_rom(instance, &path),
                    None => self.set_rom_switch(crate::guest::RomSwitch::Declined),
                }
            }
            return;
        }
        if let DialogPurpose::ShareSave(generation) = purpose {
            use crate::guest::RomSwitch;
            if self.instance(REMOTE_INSTANCE).is_some_and(|it| it.generation == generation)
                && let Some(guest) = self.guest_of(REMOTE_INSTANCE)
                && let Ok(mut out) = guest.output.lock()
                && matches!(out.switch, RomSwitch::SavePicking)
            {
                out.switch = path.map_or(RomSwitch::Declined, RomSwitch::SaveSelected);
            }
            return;
        }
        // Cancelled. Not worth an OSD message: the user knows they cancelled.
        let Some(path) = path else { return };
        match purpose {
            DialogPurpose::OpenRom => self.load(&path),
            DialogPurpose::GuestOpenRom(..) | DialogPurpose::ShareSave(_) => unreachable!(),
            DialogPurpose::ImportSave => self.import_savefile_from(&path),
            DialogPurpose::ExportSave => self.export_savefile_to(&path),
            DialogPurpose::RemoteImport(id) => self.remote_file(id, path, false),
            DialogPurpose::RemoteExport(id) => self.remote_file(id, path, true),
            DialogPurpose::SaveState => self.write_state_to(&path),
            DialogPurpose::LoadState => self.read_state_from(&path),
            DialogPurpose::ImportCheats => self.import_cheats(&path),
            DialogPurpose::GuestImportCheats(instance) => {
                // Into that instance's list, through the same code as the
                // first console's: its state goes in place for the duration.
                if let Some(index) = self.instances.iter().position(|it| it.id == instance) {
                    let host = self.enter_instance(index);
                    self.import_cheats(&path);
                    self.leave_instance(index, &host);
                }
            }
            DialogPurpose::GuestImportSave(instance) => match std::fs::read(&path) {
                Ok(data) => self.command_guest(instance, crate::guest::Command::ImportSave(data)),
                Err(error) => {
                    self.post_error(self.i18n().f(K::CannotRead, &[&path.display(), &error]));
                }
            },
            DialogPurpose::GuestExportSave(instance) => {
                self.command_guest(instance, crate::guest::Command::ExportSave(path));
            }
            DialogPurpose::GuestSaveState(instance) => {
                self.command_guest(instance, crate::guest::Command::SaveState(None, Some(path)));
            }
            DialogPurpose::GuestLoadState(instance) => {
                self.command_guest(instance, crate::guest::Command::LoadState(None, Some(path)));
            }
            DialogPurpose::DsiFile(file) => {
                *file.slot(&mut self.system) = Some(path);
                self.persist();
            }
            DialogPurpose::Directory(1, setting) => {
                setting.set(self, path);
                self.persist();
            }
            DialogPurpose::Directory(instance, setting) => {
                if let Some(it) = self.instance_mut(instance) {
                    match setting {
                        crate::ui::panes::PathSetting::Saves => it.settings.save_dir = Some(path),
                        crate::ui::panes::PathSetting::States => it.settings.state_dir = Some(path),
                    }
                    it.settings.save_for(instance);
                }
            }
        }
    }

    /// Where a dialog for `extension` should open: this instance's own
    /// directory when there is one, so a savestate dialog lands in `states`
    /// rather than wherever the system last was.
    pub(crate) fn dialog_dir(&self, kind: &str) -> Option<PathBuf> {
        match kind {
            "saves" => self.save_dir.clone(),
            "states" => self.state_dir.clone(),
            _ => Some(crate::file::settings::instance_data_dir(self.active_instance, kind)),
        }
    }

    /// Ask for one of the files a DSi starts from.
    pub fn ask_for_dsi_file(&mut self, file: crate::ui::panes::DsiFile) {
        use crate::{file::picker::Request, ui::panes::DsiFile};
        let current = file.slot(&mut self.system).clone();
        let directory = current.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let title = self.i18n().s(K::PickDsiFile);
        let request = match file {
            DsiFile::SdFolder => Request::folder(title).directory(current),
            // A new image is made where the user names it.
            DsiFile::SdImage => Request::save(title)
                .any_file(&self.i18n().s(K::AllFiles))
                .file_name("dsisd.bin")
                .directory(directory),
            _ => Request::open(title).any_file(&self.i18n().s(K::AllFiles)).directory(directory),
        };
        self.ask(DialogPurpose::DsiFile(file), request);
    }

    /// Ask for a directory for one of the Path settings.
    pub fn ask_for_directory(&mut self, setting: crate::ui::panes::PathSetting) {
        self.ask(
            DialogPurpose::Directory(self.active_instance, setting),
            crate::file::picker::Request::folder(self.i18n().s(K::PickDirectory))
                .directory(Some(crate::file::settings::instances_dir())),
        );
    }
}
