use super::{
    client::{Command, Event, Source},
    *,
};
use crate::{
    app::{DialogPurpose, MelonEgui},
    file::picker::Request,
    i18n::I18nKey as K,
};

impl MelonEgui {
    pub(crate) fn request_remote_rom(&mut self) {
        if !self.save_sync.ready_for_rom() {
            return;
        }
        if let Some(tx) = &self.save_sync.tx
            && tx.send(Command::RequestRom).is_ok()
        {
            self.save_sync.requesting = true;
            self.post(self.i18n().s(K::RomRequested));
        }
    }

    pub(crate) fn set_rom_switch(&self, state: crate::guest::RomSwitch) {
        if let Some(guest) = self.guest_of(crate::app::REMOTE_INSTANCE)
            && let Ok(mut out) = guest.output.lock()
        {
            out.switch = state;
        }
    }

    /// Ask for a cart for instance `id`'s console.
    pub(crate) fn pick_guest_rom(&mut self, id: u32) {
        if self.dialog.is_some() {
            return;
        }
        let Some(instance) = self.instance(id) else { return };
        let directory = instance.guest.as_ref().and_then(|g| g.rom.parent().map(Path::to_owned));
        let generation = instance.generation;
        self.ask(
            DialogPurpose::GuestOpenRom(id, generation),
            Request::open(self.i18n().s(K::PickOpenRom))
                .filter(self.i18n().t(K::FilterDsRom), &["nds", "dsi", "srl"])
                .directory(directory),
        );
        if self.remote_host.is_some() && self.dialog.is_some() {
            self.set_rom_switch(crate::guest::RomSwitch::Picking);
        }
    }

    /// The stream can request a picker, but only a local click opens it.
    pub(crate) fn rom_request_bar(&mut self, ui: &mut egui::Ui) {
        use crate::guest::RomSwitch;
        let id = crate::app::REMOTE_INSTANCE;
        let Some(instance) = self.instance(id) else { return };
        let generation = instance.generation;
        let Some(guest) = &instance.guest else { return };
        let choices = {
            let Ok(mut out) = guest.output.lock() else { return };
            if let RomSwitch::SaveRequested(game) = &out.switch {
                out.switch = self
                    .find_host_saves(&guest.rom, game.clone())
                    .map_or_else(|_| RomSwitch::SaveChoices(vec![]), RomSwitch::SaveSearching);
            }
            if let RomSwitch::SaveSearching(rx) = &out.switch {
                match rx.try_recv() {
                    Ok(paths) => out.switch = RomSwitch::SaveChoices(paths),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        out.switch = RomSwitch::SaveChoices(vec![])
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            match &out.switch {
                RomSwitch::Requested => None,
                RomSwitch::SaveChoices(paths) => Some(paths.clone()),
                RomSwitch::SaveSearching(_) => Some(vec![]),
                _ => return,
            }
        };
        let save = choices.is_some();
        egui::Panel::bottom("rom-request").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(self.i18n().t(if save { K::RemoteSaveShare } else { K::RomRequestHost }));
                if let Some(paths) = choices {
                    for path in paths {
                        if ui
                            .button(path.file_name().unwrap().to_string_lossy())
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            self.set_rom_switch(RomSwitch::SaveSelected(path));
                        }
                    }
                }
                if ui
                    .add_enabled(
                        self.dialog.is_none(),
                        egui::Button::new(self.i18n().t(if save {
                            K::PickImportSave
                        } else {
                            K::PickOpenRom
                        })),
                    )
                    .clicked()
                {
                    if save {
                        self.ask(
                            DialogPurpose::ShareSave(generation),
                            Request::open(self.i18n().s(K::RemoteSaveShare))
                                .filter(self.i18n().t(K::FilterSaveFile), &["sav", "dsv"])
                                .directory(self.dialog_dir("saves")),
                        );
                        if self.dialog.is_some() {
                            self.set_rom_switch(RomSwitch::SavePicking);
                        }
                    } else {
                        self.pick_guest_rom(id);
                    }
                }
                if ui.button(self.i18n().t(K::DeclineRom)).clicked() {
                    self.set_rom_switch(RomSwitch::Declined);
                }
            });
        });
    }
    pub(crate) fn quit_after_sync(&mut self, ctx: &egui::Context) {
        if self.begin_final_sync() {
            self.save_sync.close_window = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    pub(crate) fn pick_remote_save(&mut self, export: bool) {
        let id = self.save_sync.generation;
        let tr = self.i18n();
        if export {
            let Some(game) = &self.save_sync.game else { return };
            self.ask(
                DialogPurpose::RemoteExport(id),
                Request::save(tr.s(K::PickExportSave))
                    .filter(tr.t(K::FilterSaveFile), &["sav"])
                    .file_name(format!("{}-remote.sav", game.code))
                    .directory(Some(root())),
            );
        } else {
            self.ask(
                DialogPurpose::RemoteImport(id),
                Request::open(tr.s(K::PickImportSave))
                    .filter(tr.t(K::FilterSaveFile), &["sav", "dsv", "bin"])
                    .directory(self.dialog_dir("saves")),
            );
        }
    }
    pub(crate) fn remote_file(&mut self, id: u64, path: PathBuf, export: bool) {
        if id != self.save_sync.generation || self.save_sync.ending {
            return;
        }
        let cmd = if export {
            Command::Export(path)
        } else {
            Command::Start(Source::File(path), self.save_sync.trust)
        };
        self.save_sync.send(cmd);
    }

    pub(crate) fn begin_final_sync(&mut self) -> bool {
        if self.save_sync.ending {
            return true;
        }
        if self.save_sync.game.is_some() || self.save_sync.busy {
            self.save_sync.send(Command::Finish);
        } else if let Some(host) = &self.remote_host
            && host.control_connected()
        {
            host.request_finish();
        } else {
            return false;
        }
        self.save_sync.ending = true;
        true
    }

    pub(crate) fn poll_save_sync(&mut self) {
        if self.remote_host.as_ref().is_some_and(|host| host.control_ended()) {
            let listen = !self.save_sync.ending && !self.save_sync.close_window && self.is_loaded();
            self.end_remote();
            if listen {
                self.start_remote(true);
            }
            return;
        }
        while let Some(rx) = &self.save_sync.rx {
            let event = match rx.try_recv() {
                Ok(event) => event,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => Event::End(Err("remote save worker stopped".to_owned())),
            };
            match event {
                Event::Switching => {
                    self.save_sync.generation = self.save_sync.generation.wrapping_add(1);
                    self.save_sync.choose = None;
                    self.save_sync.game = None;
                    self.save_sync.requesting = false;
                    self.save_sync.busy = false;
                    self.save_sync.trust = false;
                    self.save_sync.status.clear();
                }
                Event::Declined => {
                    self.save_sync.requesting = false;
                    self.save_sync.status = self.i18n().s(if self.save_sync.busy {
                        K::RemoteSaveDeclined
                    } else {
                        K::RomRequestDeclined
                    });
                    self.save_sync.busy = false;
                    self.post_warn(self.save_sync.status.clone());
                }
                Event::Choose(game, key, trusted, warning, copy) => {
                    self.save_sync.choose = Some((game, key, trusted, warning, copy));
                    self.save_sync.trust = trusted;
                }
                Event::Ready(game) => {
                    self.save_sync.choose = None;
                    self.save_sync.game = Some(game);
                    self.save_sync.busy = false;
                }
                Event::Saved(time) => {
                    let status = self.i18n().f(K::RemoteSaveSaved, &[&time]);
                    if self.save_sync.busy {
                        self.post_ok(status.clone());
                    }
                    self.save_sync.status = status;
                    self.save_sync.busy = false;
                }
                Event::Error(error) => {
                    self.save_sync.status = error.clone();
                    self.save_sync.busy = false;
                    self.post_error(error);
                }
                Event::End(result) => {
                    self.end_remote();
                    if let Err(e) = result {
                        self.save_sync.close_window = false;
                        self.post_error(format!("Remote Desktop (TCP): {e}"));
                    }
                    break;
                }
            }
        }
    }

    pub(crate) fn save_sync_window(&mut self, ctx: &egui::Context) {
        if self.save_sync.close_window && !self.remote_running() {
            self.save_sync.close_window = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.begin_final_sync() {
            self.save_sync.close_window = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.save_sync.ending {
            egui::Window::new(self.i18n().s(K::RemoteSaveTitle)).collapsible(false).show(
                ctx,
                |ui| {
                    ui.spinner();
                    ui.label(self.i18n().t(K::RemoteSaveWait));
                    if ui.button(self.i18n().t(K::RemoteSaveStop)).clicked() {
                        self.end_remote();
                    }
                },
            );
            return;
        }
        let Some((game, key, trusted, warning, copy)) = self.save_sync.choose.clone() else {
            return;
        };
        let dir = game.directory();
        let path = dir.join("save.sav");
        let mut source = None;
        let mut pick = false;
        let mut cancel = false;
        let tr = self.translations.get(&self.language);
        egui::Window::new(tr.t(K::RemoteSaveChoose))
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(390.0)
            .show(ctx, |ui| {
                ui.heading(format!("{} ({})", game.title, game.code));
                ui.monospace(format!("Host SHA-256: {}…", &key[..24])).on_hover_text(&key);
                ui.small(tr.t(K::RemoteSaveNoBackup));
                if warning {
                    ui.colored_label(ui.visuals().warn_fg_color, tr.t(K::RemoteSaveWarning));
                }
                ui.separator();
                ui.add_enabled_ui(self.save_sync.ready_for_rom() && self.dialog.is_none(), |ui| {
                    if !trusted {
                        ui.checkbox(&mut self.save_sync.trust, tr.t(K::RemoteSaveTrust));
                    }
                    if game.recovery.is_some() && ui.button(tr.t(K::RemoteSaveRecover)).clicked() {
                        source = Some(Source::Recover);
                    }
                    if path.exists() && ui.button(tr.t(K::RemoteSaveResume)).clicked() {
                        source = Some(Source::File(path));
                    }
                    if game.size > 0 {
                        for local in copy {
                            let name = local.file_name().unwrap().to_string_lossy();
                            if ui
                                .button(format!("{} ({name})", tr.t(K::RemoteSaveCopy)))
                                .on_hover_text(local.display().to_string())
                                .clicked()
                            {
                                source = Some(Source::File(local));
                            }
                        }
                        if ui.button(tr.t(K::RemoteSaveAsk)).clicked() {
                            self.save_sync.status = tr.s(K::RemoteSavePending);
                            self.save_sync.send(Command::RequestSave(self.save_sync.trust));
                        }
                        if ui.button(tr.t(K::ImportSavefile)).clicked() {
                            pick = true;
                        }
                    }
                    if ui.button(tr.t(K::RemoteSaveFresh)).clicked() {
                        source = Some(Source::Fresh);
                    }
                    if ui.button(tr.t(K::RequestRom)).clicked() {
                        self.save_sync.requesting = true;
                        self.save_sync.status = tr.s(K::RomRequested);
                        if let Some(tx) = &self.save_sync.tx {
                            let _ = tx.send(Command::RequestRom);
                        }
                    }
                });
                if self.save_sync.busy {
                    ui.spinner();
                }
                if !self.save_sync.status.is_empty() {
                    ui.label(&self.save_sync.status);
                }
                ui.separator();
                cancel = ui.button(tr.t(K::StopRemoteDesktop)).clicked();
            });
        if cancel {
            self.end_remote();
        } else if pick {
            self.pick_remote_save(false);
        } else if let Some(s) = source {
            self.save_sync.send(Command::Start(s, self.save_sync.trust));
        }
    }

    pub(crate) fn save_sync_settings(&mut self, ui: &mut egui::Ui) {
        let tr = self.translations.get(&self.language);
        let sync = &mut self.save_sync;
        let mut reveal = false;
        let mut error = None;
        ui.collapsing(tr.t(K::RemoteSaveTitle), |ui| {
            let before = sync.options;
            ui.checkbox(&mut sync.options.auto_import, tr.t(K::RemoteSaveImport));
            ui.checkbox(&mut sync.options.auto_sync, tr.t(K::RemoteSaveSync));
            ui.checkbox(&mut sync.options.final_sync, tr.t(K::RemoteSaveFinal));
            ui.add(
                egui::Slider::new(&mut sync.options.backups, 0..=30)
                    .text(tr.t(K::RemoteSaveBackups)),
            );
            if before != sync.options {
                if let Err(e) = json(&root().join("settings.json"), &sync.options) {
                    error = Some(e);
                }
                if let Some(tx) = &sync.tx {
                    let _ = tx.send(Command::Options(sync.options));
                }
            }
            if sync.busy {
                ui.label(tr.t(K::RemoteSaveWait));
            }
            ui.label(&sync.status);
            if let Some(game) = sync.game.clone()
                && game.size > 0
            {
                ui.add_enabled_ui(sync.ready(), |ui| {
                    if ui.button(tr.t(K::RemoteSaveNow)).clicked() {
                        sync.send(Command::Sync);
                    }
                    ui.collapsing(tr.t(K::RemoteSaveRestore), |ui| {
                        for file in backups(&game.directory().join("backups"))
                            .unwrap_or_default()
                            .into_iter()
                            .rev()
                        {
                            if ui.button(file.file_name().unwrap().to_string_lossy()).clicked() {
                                sync.send(Command::Start(Source::File(file), false));
                            }
                        }
                    });
                });
            }
            reveal = ui.button(tr.t(K::RemoteSaveFolder)).clicked();
            if ui.button(tr.t(K::RemoteSaveForget)).clicked() {
                sync.trust = false;
                if let Err(e) = json(&root().join("hosts.json"), &Vec::<String>::new()) {
                    error = Some(e);
                }
            }
        });
        if reveal {
            self.reveal(&root().join("saves"));
        }
        if let Some(e) = error {
            self.post_error(e.to_string());
        }
    }
}
