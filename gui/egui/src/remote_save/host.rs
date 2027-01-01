use remote::{RemoteHost, Request};

use super::*;
use crate::emu::Emu;

pub(crate) fn session_dir() -> io::Result<PathBuf> {
    let root = instance_data_dir(2, "remote").join("sessions");
    fs::create_dir_all(&root)?;
    Ok(tempfile::Builder::new().prefix("session-").tempdir_in(root)?.keep())
}

// Only a reconnecting owner of the same key and ROM can recover this session.
#[derive(Serialize, Deserialize)]
struct Owner {
    client: String,
    rom: String,
}

#[derive(Default)]
pub(crate) struct HostSave {
    peer: Option<[u8; 32]>,
    game: Option<Game>,
    recovery: Option<PathBuf>,
    started: bool,
    frozen: bool,
    confirmed: bool,
    candidate: Option<String>,
}

impl HostSave {
    pub(crate) fn held(&self) -> bool {
        self.frozen || !self.started
    }
    pub(crate) fn service(
        &mut self,
        stream: &RemoteHost,
        emu: &mut Emu,
        shared: &crate::guest::Shared,
    ) -> bool {
        use crate::guest::RomSwitch;
        let Some(pending) = stream.take_request() else { return false };
        if self.peer == Some(pending.peer) && !self.confirmed {
            let mut out = shared.output.lock().unwrap();
            match &pending.request {
                Request::RequestSave if !self.started => {
                    if matches!(out.switch, RomSwitch::Idle | RomSwitch::Declined) {
                        out.switch =
                            RomSwitch::SaveRequested(self.game.clone().expect("identified peer"));
                    }
                    pending.reply(Ok(vec![]));
                    return false;
                }
                Request::TakeSave if !self.started && !stream.finishing() => {
                    let RomSwitch::SaveSelected(path) = &out.switch else {
                        pending.reply(Err("no save selected".into()));
                        return false;
                    };
                    let path = path.clone();
                    out.switch = RomSwitch::Idle;
                    drop(out);
                    let result = self.share(emu, pending.peer, &path);
                    let reboot = result.is_ok();
                    pending.reply(result.map_err(|e| e.to_string()));
                    return reboot;
                }
                Request::RequestRom => {
                    if matches!(out.switch, RomSwitch::Idle | RomSwitch::Declined) {
                        out.switch = RomSwitch::Requested;
                    }
                    pending.reply(Ok(vec![]));
                    return false;
                }
                Request::PollSave(_) if stream.finishing() && !self.started => {
                    pending.reply(Ok(vec![1]));
                    return false;
                }
                Request::PollSave(_) if !stream.finishing() => {
                    let signal = match out.switch {
                        RomSwitch::Selected(_) => Some(2),
                        RomSwitch::SaveSelected(_) => Some(4),
                        RomSwitch::Declined => {
                            out.switch = RomSwitch::Idle;
                            Some(3)
                        }
                        _ => None,
                    };
                    if let Some(signal) = signal {
                        pending.reply(Ok(vec![signal]));
                        return false;
                    }
                    if !self.started {
                        pending.reply(Ok(vec![]));
                        return false;
                    }
                }
                Request::SwitchRom(digest) => {
                    let RomSwitch::Selected(cart) = &out.switch else {
                        pending.reply(Err("no ROM selected".into()));
                        return false;
                    };
                    let cart = cart.clone();
                    out.switch = RomSwitch::Idle;
                    drop(out);
                    if let Err(error) = self.switch(emu, &cart, pending.peer, digest) {
                        self.frozen = false;
                        shared.say(crate::guest::Note::new(
                            crate::i18n::I18nKey::RomLoadFailed,
                            &[&cart.rom.display(), &error],
                        ));
                        pending.reply(Ok(vec![3]));
                    } else {
                        shared.output.lock().unwrap().opened = Some(cart.rom);
                        pending.reply(Ok(vec![]));
                    }
                    return false;
                }
                _ => {}
            }
        }
        let importing = matches!(pending.request, Request::ImportSave(_) | Request::Recover);
        let result = self.answer(emu, pending.peer, &pending.request, stream.finishing());
        let reboot = importing && result.is_ok();
        pending.reply(result.map_err(|e| e.to_string()));
        reboot
    }

    fn share(&mut self, emu: &mut Emu, peer: [u8; 32], path: &Path) -> io::Result<Vec<u8>> {
        let file = fs::File::open(path)?;
        let mut bytes = Vec::new();
        use std::io::Read;
        file.take(33 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        let (raw, _) = crate::file::save::raw_save(&bytes);
        self.game.as_ref().ok_or_else(|| io::Error::other("no game"))?.check(raw)?;
        self.answer(emu, peer, &Request::ImportSave(raw.to_vec()), false)?;
        Ok(emu.nds.save_memory())
    }

    fn switch(
        &mut self,
        emu: &mut Emu,
        cart: &crate::guest::Cart,
        peer: [u8; 32],
        digest: &[u8],
    ) -> io::Result<()> {
        let (_, mp) = emu.seat.clone().ok_or_else(|| io::Error::other("no wireless seat"))?;
        let mut next = cart.boot(mp).map_err(io::Error::other)?;
        if self.started {
            self.answer(emu, peer, &Request::Confirm(digest.to_vec()), false)?;
        } else if let Some(dir) = emu.saves.path.parent() {
            let _ = fs::remove_file(dir.join("session.json"));
            let _ = fs::remove_dir(dir);
        }
        next.nds.set_frame_count(emu.nds.frame_count());
        if let Some(tuning) = emu.tuning {
            next.tune(tuning);
        }
        *emu = next;
        *self = Self::default();
        Ok(())
    }

    fn identify(&mut self, emu: &mut Emu, peer: [u8; 32]) -> io::Result<Vec<u8>> {
        if self.game.is_none() {
            let rom = fs::read(&emu.rom_path)?;
            let path = &emu.saves.path;
            let dir = path.parent().ok_or_else(|| io::Error::other("no session directory"))?;
            let mut game = Game {
                code: emu.info.gamecode.clone(),
                title: emu.info.title.clone(),
                revision: rom.get(30).copied().unwrap_or_default(),
                rom_sha256: hash(&rom),
                size: emu.nds.save_memory().len(),
                recovery: None,
            };
            game.validate()?;
            let owner = Owner { client: hash(&peer), rom: game.rom_sha256.clone() };
            let mut candidates = Vec::new();
            for entry in fs::read_dir(dir.parent().unwrap())? {
                let entry = entry?;
                let other = entry.path();
                if other == dir || !entry.file_type()?.is_dir() {
                    continue;
                }
                if let Ok(prior) = read::<Owner>(&other.join("session.json"))
                    && prior.client == owner.client
                    && prior.rom == owner.rom
                {
                    let file = other.join(path.file_name().unwrap());
                    if let Ok(m) = fs::symlink_metadata(&file)
                        && m.is_file()
                        && m.len() == game.size as u64
                    {
                        candidates.push((m.modified()?, file));
                    }
                }
            }
            if let Some((_, file)) = candidates.into_iter().max() {
                game.recovery = Some(hash(&fs::read(&file)?));
                self.recovery = Some(file);
            }
            json(&dir.join("session.json"), &owner)?;
            self.game = Some(game);
            self.peer = Some(peer);
        }
        Ok(serde_json::to_vec(self.game.as_ref().unwrap())?)
    }

    pub(super) fn answer(
        &mut self,
        emu: &mut Emu,
        peer: [u8; 32],
        request: &Request,
        ending: bool,
    ) -> io::Result<Vec<u8>> {
        if self.confirmed || self.peer.is_some_and(|k| k != peer) {
            return Err(io::Error::other("session unavailable"));
        }
        if matches!(request, Request::GameInfo) {
            if ending {
                return Err(io::Error::other("host ended the session"));
            }
            return self.identify(emu, peer);
        }
        let game = self.game.as_ref().ok_or_else(|| io::Error::other("no game selected"))?;
        match request {
            Request::StartFresh if !self.started => {
                self.started = true;
                Ok(emu.nds.save_memory().to_vec())
            }
            Request::ImportSave(_) | Request::Recover if !self.frozen => {
                let recovered;
                let bytes = if let Request::ImportSave(data) = request {
                    data
                } else {
                    recovered = fs::read(
                        self.recovery.as_ref().ok_or_else(|| io::Error::other("no recovery"))?,
                    )?;
                    if Some(hash(&recovered)) != game.recovery {
                        return Err(io::Error::other("recovery changed"));
                    }
                    &recovered
                };
                game.check(bytes)?;
                let frame = emu.nds.frame_count();
                emu.import_save(bytes).map_err(io::Error::other)?;
                emu.nds.set_frame_count(frame);
                self.started = true;
                let save = emu.nds.save_memory();
                if matches!(request, Request::Recover) {
                    Ok(save.to_vec())
                } else {
                    Ok(hash(&save).into_bytes())
                }
            }
            Request::PollSave(_) | Request::ExportSave | Request::Finish if self.started => {
                if matches!(request, Request::Finish) {
                    self.frozen = true;
                }
                if ending && matches!(request, Request::PollSave(_)) {
                    return Ok(vec![1]);
                }
                let save = emu.nds.save_memory();
                if let Request::PollSave(last) = request {
                    // Wait for two matching snapshots during multi-block game saves.
                    let digest = hash(&save);
                    if last.is_empty() || *last == digest.as_bytes() {
                        self.candidate = None;
                        return Ok(vec![]);
                    }
                    if self.candidate.as_ref() != Some(&digest) {
                        self.candidate = Some(digest);
                        return Ok(vec![]);
                    }
                }
                Ok(save)
            }
            Request::Confirm(digest)
                if self.frozen && digest == hash(&emu.nds.save_memory()).as_bytes() =>
            {
                emu.flush_save();
                let path = &emu.saves.path;
                let dir = path.parent().unwrap();
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
                fs::remove_file(dir.join("session.json"))?;
                let _ = fs::remove_dir(dir);
                if let Some(old) = self.recovery.take() {
                    // Keep the older bytes but don't prompt for them every session.
                    let marker = old.parent().unwrap().join("session.json");
                    let _ = fs::rename(&marker, marker.with_extension("archived"));
                }
                self.confirmed = true;
                Ok(vec![])
            }
            _ => Err(io::Error::other("invalid remote save operation")),
        }
    }
}
