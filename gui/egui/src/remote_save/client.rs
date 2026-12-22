use std::{
    net::SocketAddr,
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

use remote::{Request, control::Channel};

use super::*;

pub(super) enum Command {
    RequestRom,
    RequestSave(bool),
    Start(Source, bool),
    Export(PathBuf),
    Sync,
    Finish,
    Options(Options),
}
pub(super) enum Source {
    Fresh,
    Host,
    File(PathBuf),
    Recover,
}
pub(super) enum Event {
    Switching,
    Declined,
    Choose(Game, String, bool, bool, Option<PathBuf>),
    Ready(Game),
    Saved(String),
    Error(String),
    End(Result<(), String>),
}

pub(crate) struct Sync {
    pub(super) options: Options,
    pub(super) tx: Option<Sender<Command>>,
    pub(super) rx: Option<Receiver<Event>>,
    pub(super) choose: Option<(Game, String, bool, bool, Option<PathBuf>)>,
    pub(super) game: Option<Game>,
    pub(super) trust: bool,
    pub(super) status: String,
    pub(super) busy: bool,
    pub(super) requesting: bool,
    pub(super) ending: bool,
    pub(super) generation: u64,
    pub(super) close_window: bool,
}
impl Default for Sync {
    fn default() -> Self {
        let mut options: Options = read(&root().join("settings.json")).unwrap_or_default();
        options.backups = options.backups.min(30);
        Self {
            options,
            tx: None,
            rx: None,
            choose: None,
            game: None,
            trust: false,
            status: String::new(),
            busy: false,
            requesting: false,
            ending: false,
            generation: 0,
            close_window: false,
        }
    }
}
impl Sync {
    pub(crate) fn connect(&mut self, addr: SocketAddr, local: Vec<(PathBuf, PathBuf)>) {
        self.reset();
        let (send, commands) = mpsc::channel();
        let (events, receive) = mpsc::channel();
        self.tx = Some(send);
        self.rx = Some(receive);
        let options = self.options;
        std::thread::spawn(move || {
            let result = run(addr, options, commands, &events, local);
            let _ = events.send(Event::End(result.map_err(|e| e.to_string())));
        });
    }
    pub(crate) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.tx = None;
        self.rx = None;
        self.choose = None;
        self.game = None;
        self.busy = false;
        self.requesting = false;
        self.ending = false;
        self.trust = false;
        self.status.clear();
    }
    pub(crate) fn ready(&self) -> bool {
        self.game.as_ref().is_some_and(|g| g.size > 0) && self.ready_for_rom()
    }
    pub(crate) fn ready_for_rom(&self) -> bool {
        (self.game.is_some() || self.choose.is_some())
            && !self.busy
            && !self.ending
            && !self.requesting
    }
    pub(super) fn send(&mut self, cmd: Command) {
        if let Some(tx) = &self.tx
            && tx.send(cmd).is_ok()
        {
            self.busy = true;
        }
    }
}

fn run(
    addr: SocketAddr,
    options: Options,
    commands: Receiver<Command>,
    events: &Sender<Event>,
    local: Vec<(PathBuf, PathBuf)>,
) -> io::Result<()> {
    let identity = identity()?;
    // The UDP welcome can precede the TCP listen call by a few milliseconds.
    let mut retries = 10;
    let mut link = loop {
        match Channel::connect(addr, &identity) {
            Ok(c) => break c,
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && retries > 0 => {
                retries -= 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e),
        }
    };
    let mut options = options;
    while play(&mut link, &mut options, &commands, events, &local)? {
        let _ = events.send(Event::Switching);
    }
    Ok(())
}

fn play(
    link: &mut Channel,
    options: &mut Options,
    commands: &Receiver<Command>,
    events: &Sender<Event>,
    local: &[(PathBuf, PathBuf)],
) -> io::Result<bool> {
    let key = hash(&link.peer);
    let game: Game =
        serde_json::from_slice(&link.request(&Request::GameInfo)?.map_err(io::Error::other)?)?;
    game.validate()?;
    let dir = game.directory();
    let previous = read::<Metadata>(&dir.join("metadata.json")).ok();
    let path = dir.join("save.sav");
    let verified = previous.as_ref().is_some_and(|m| {
        m.game.rom_sha256 == game.rom_sha256
            && m.game.code == game.code
            && fs::read(&path)
                .is_ok_and(|data| data.len() == game.size && hash(&data) == m.save_sha256)
    });
    let trusted =
        read::<Vec<String>>(&root().join("hosts.json")).unwrap_or_default().contains(&key);
    let mut session =
        Session { link, game, dir, key, options: *options, events, digest: String::new() };
    let safe =
        verified && previous.is_some_and(|m| m.clean_disconnect) && session.game.recovery.is_none();
    let auto = options.auto_import && trusted && safe;
    if auto {
        session.start(Source::File(path), false)?;
    } else {
        let copy = local.iter().find_map(|(rom, save)| {
            if !save.is_file() {
                return None;
            }
            let mut f = fs::File::open(rom).ok()?;
            let mut head = [0u8; 16];
            io::Read::read_exact(&mut f, &mut head).ok()?;
            if &head[12..] != session.game.code.as_bytes() {
                return None;
            }
            // A modified ROM can have the very same game code.
            let mut digest = Sha256::new();
            digest.update(head);
            let mut block = [0; 65536];
            loop {
                let n = io::Read::read(&mut f, &mut block).ok()?;
                if n == 0 {
                    break;
                }
                digest.update(&block[..n]);
            }
            (hex(&digest.finalize()) == session.game.rom_sha256).then(|| save.clone())
        });
        let warning = session.game.recovery.is_some() || (path.exists() && !safe);
        let _ = events.send(Event::Choose(
            session.game.clone(),
            session.key.clone(),
            trusted,
            warning,
            copy,
        ));
    }
    let mut waiting_save = None;
    loop {
        let cmd = match commands.recv_timeout(Duration::from_secs(2)) {
            Ok(cmd) => cmd,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("session closed"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let digest = if session.options.auto_sync {
                    session.digest.as_bytes().to_vec()
                } else {
                    vec![]
                };
                let data = session.request(Request::PollSave(digest))?;
                if data == [1] {
                    return session.finish().map(|_| false);
                }
                if data == [2] {
                    if !session.digest.is_empty() {
                        let bytes = session.request(Request::Finish)?;
                        if session.game.size > 0 {
                            session.commit(&bytes, true)?;
                        }
                    }
                    let reply =
                        session.request(Request::SwitchRom(session.digest.as_bytes().to_vec()))?;
                    if reply.is_empty() {
                        return Ok(true);
                    }
                    let _ = events.send(Event::Declined);
                    continue;
                }
                if data == [4] {
                    if let Some(trust) = waiting_save.take()
                        && let Err(e) = session.start(Source::Host, trust)
                    {
                        let _ = events.send(Event::Error(e.to_string()));
                    }
                    continue;
                }
                if data == [3] {
                    waiting_save = None;
                    let _ = events.send(Event::Declined);
                    continue;
                }
                if !data.is_empty() {
                    session.commit(&data, false)?;
                }
                continue;
            }
        };
        match cmd {
            Command::RequestSave(trust) => {
                session.request(Request::RequestSave)?;
                waiting_save = Some(trust);
            }
            Command::RequestRom => {
                session.request(Request::RequestRom)?;
            }
            Command::Options(updated) => {
                *options = updated;
                session.options = updated;
            }
            Command::Start(source, trust) => {
                if let Err(e) = session.start(source, trust) {
                    let _ = events.send(Event::Error(e.to_string()));
                }
            }
            Command::Export(path) => {
                let data = session.request(Request::ExportSave)?;
                session.game.check(&data)?;
                if let Err(e) = write(&path, &data) {
                    let _ = events.send(Event::Error(e.to_string()));
                    continue;
                }
                session.commit(&data, false)?;
            }
            Command::Sync => {
                let data = session.request(Request::ExportSave)?;
                session.commit(&data, false)?;
            }
            Command::Finish => return session.finish().map(|_| false),
        }
    }
}

struct Session<'a> {
    link: &'a mut Channel,
    game: Game,
    dir: PathBuf,
    key: String,
    options: Options,
    events: &'a Sender<Event>,
    digest: String,
}
impl Session<'_> {
    fn request(&mut self, cmd: Request) -> io::Result<Vec<u8>> {
        self.link.request(&cmd)?.map_err(io::Error::other)
    }
    fn start(&mut self, source: Source, trust: bool) -> io::Result<()> {
        let data = match source {
            Source::File(path) => {
                if fs::metadata(&path)?.len() > 33 * 1024 * 1024 {
                    return Err(io::Error::other("save too large"));
                }
                let data = fs::read(path)?;
                let (raw, _) = crate::file::save::raw_save(&data);
                self.game.check(raw)?;
                let checksum = hash(raw);
                let reply = self.request(Request::ImportSave(raw.to_vec()))?;
                if reply != checksum.as_bytes() {
                    return Err(io::Error::other("import checksum mismatch"));
                }
                raw.to_vec()
            }
            Source::Recover => {
                let data = self.request(Request::Recover)?;
                if Some(hash(&data)) != self.game.recovery {
                    return Err(io::Error::other("recovery checksum mismatch"));
                }
                data
            }
            Source::Host => self.request(Request::TakeSave)?,
            Source::Fresh => self.request(Request::StartFresh)?,
        };
        if self.game.size == 0 {
            self.digest = hash(&[]);
        } else {
            self.commit(&data, false)?;
        }
        if trust {
            let path = root().join("hosts.json");
            let mut hosts: Vec<String> = read(&path).unwrap_or_default();
            if !hosts.contains(&self.key) {
                hosts.push(self.key.clone());
                json(&path, &hosts)?;
            }
        }
        let _ = self.events.send(Event::Ready(self.game.clone()));
        Ok(())
    }
    fn commit(&mut self, data: &[u8], clean: bool) -> io::Result<()> {
        let meta = Metadata {
            game: self.game.clone(),
            save_sha256: hash(data),
            host_key: self.key.clone(),
            last_sync: timestamp(),
            clean_disconnect: clean,
        };
        store(&self.dir, &meta, data, self.options.backups)?;
        self.digest = meta.save_sha256;
        let _ = self.events.send(Event::Saved(meta.last_sync));
        Ok(())
    }
    fn finish(&mut self) -> io::Result<()> {
        if self.digest.is_empty() {
            // The host stopped while the save picker was still open.
            return Ok(());
        }
        let data = self.request(Request::Finish)?;
        if self.game.size != 0 {
            if !self.options.final_sync && hash(&data) != self.digest {
                return Err(io::Error::other("final sync disabled; recovery retained on host"));
            }
            self.commit(&data, true)?;
        }
        self.request(Request::Confirm(hash(&data).into_bytes()))?;
        Ok(())
    }
}
