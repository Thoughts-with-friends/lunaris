//! Reliable, encrypted save transfers over TCP on the stream's port.
//! The guest thread answers between frames. Paths never cross the network.
mod channel;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub use channel::{Channel, new_key};

/// Larger than any DS save (8 MiB NAND).
const MAX_PAYLOAD: usize = 32 * 1024 * 1024;
/// How long the host may take to answer (an import reboots the console).
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the client tries to reach the host.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the listener checks for shutdown.
const POLL: Duration = Duration::from_millis(50);

const OK: u8 = 0;
const ERR: u8 = 1;

/// What the client asks the host to do on the streamed console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Replace its save with this file (`.sav` / `.dsv`); the console
    /// restarts on it.
    ImportSave(Vec<u8>),
    GameInfo,
    StartFresh,
    Recover,
    PollSave(Vec<u8>),
    Finish,
    Confirm(Vec<u8>),
    /// Ask the host to choose a ROM. No path or filename is accepted.
    RequestRom,
    RequestSave,
    TakeSave,
    SwitchRom(Vec<u8>),
    /// Send its save (written out first).
    ExportSave,
    /// Save / load savestate slot `n` (kept on the host).
    SaveState(u8),
    LoadState(u8),
}

impl Request {
    const fn tag(&self) -> u8 {
        match self {
            Self::ImportSave(_) => 1,
            Self::GameInfo => 5,
            Self::StartFresh => 6,
            Self::Recover => 7,
            Self::PollSave(_) => 8,
            Self::Finish => 9,
            Self::Confirm(_) => 10,
            Self::RequestRom => 11,
            Self::RequestSave => 13,
            Self::TakeSave => 14,
            Self::SwitchRom(_) => 12,
            Self::ExportSave => 2,
            Self::SaveState(_) => 3,
            Self::LoadState(_) => 4,
        }
    }

    fn payload(&self) -> &[u8] {
        match self {
            Self::RequestRom | Self::RequestSave | Self::TakeSave => &[],
            Self::SwitchRom(data) => data,
            Self::ImportSave(data) | Self::PollSave(data) | Self::Confirm(data) => data,
            Self::ExportSave | Self::GameInfo | Self::StartFresh | Self::Recover | Self::Finish => {
                &[]
            }
            Self::SaveState(slot) | Self::LoadState(slot) => std::slice::from_ref(slot),
        }
    }

    fn decode(tag: u8, payload: Vec<u8>) -> Option<Self> {
        let slot = || payload.first().copied();
        match tag {
            1 => Some(Self::ImportSave(payload)),
            5 => Some(Self::GameInfo),
            6 => Some(Self::StartFresh),
            7 => Some(Self::Recover),
            8 => Some(Self::PollSave(payload)),
            9 => Some(Self::Finish),
            10 => Some(Self::Confirm(payload)),
            13 if payload.is_empty() => Some(Self::RequestSave),
            14 if payload.is_empty() => Some(Self::TakeSave),
            11 if payload.is_empty() => Some(Self::RequestRom),
            12 if payload.is_empty() || payload.len() == 64 => Some(Self::SwitchRom(payload)),
            2 => Some(Self::ExportSave),
            3 => slot().map(Self::SaveState),
            4 => slot().map(Self::LoadState),
            _ => None,
        }
    }
}

/// A request waiting for the host's answer.
pub struct Pending {
    pub request: Request,
    pub peer: [u8; 32],
    reply: mpsc::Sender<Result<Vec<u8>, String>>,
}

impl Pending {
    /// Answers the client: `Ok` with the save for an export (empty
    /// otherwise), or why it failed.
    pub fn reply(self, result: Result<Vec<u8>, String>) {
        let _ = self.reply.send(result);
    }
}

/// The host's listener and the requests it has taken in.
pub struct ControlServer {
    queue: Arc<Mutex<VecDeque<Pending>>>,
    shutdown: Arc<AtomicBool>,
    active: Arc<Mutex<Option<TcpStream>>>,
    ended: Arc<AtomicBool>,
}

impl ControlServer {
    /// Listens on `bind` for requests from `peer` only.
    ///
    /// # Errors
    /// If the port cannot be bound.
    pub fn start(bind: SocketAddr, peer: IpAddr) -> io::Result<Self> {
        Self::start_with_key(bind, peer, new_key()?)
    }

    pub fn start_with_key(bind: SocketAddr, peer: IpAddr, key: [u8; 32]) -> io::Result<Self> {
        let listener = TcpListener::bind(bind)?;
        listener.set_nonblocking(true)?;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let active = Arc::new(Mutex::new(None));
        let connection = active.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let closed = ended.clone();
        let (q, stop) = (Arc::clone(&queue), Arc::clone(&shutdown));
        std::thread::Builder::new().name("remote-control".to_owned()).spawn(move || {
            // A UDP hello without a successful control handshake must not reserve the host forever.
            let deadline = std::time::Instant::now() + CONNECT_TIMEOUT * 3;
            while !stop.load(Ordering::Relaxed) {
                if std::time::Instant::now() >= deadline {
                    closed.store(true, Ordering::Release);
                    break;
                }
                match listener.accept() {
                    Ok((stream, from)) if from.ip() == peer => {
                        let Ok(channel) = Channel::open(stream, &key, false) else { continue };
                        *connection.lock().unwrap() = channel.socket.try_clone().ok();
                        if let Err(e) = serve(channel, &q, &stop) {
                            log::debug!("Remote Desktop control closed: {e}");
                        }
                        connection.lock().unwrap().take();
                        closed.store(true, Ordering::Release);
                        break;
                    }
                    Ok((_, from)) => log::warn!("Remote Desktop: request from {from} refused"),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
                    Err(e) => {
                        log::warn!("Remote Desktop control: {e}");
                        std::thread::sleep(POLL);
                    }
                }
            }
        })?;
        Ok(Self { queue, shutdown, active, ended })
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
    pub fn connected(&self) -> bool {
        self.active.lock().unwrap().is_some()
    }

    /// The oldest request not taken yet.
    pub fn take(&self) -> Option<Pending> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(socket) = self.active.lock().unwrap().take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        for pending in self.queue.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            pending.reply(Err("the session ended".to_owned()));
        }
    }
}

fn serve(
    mut channel: Channel,
    queue: &Mutex<VecDeque<Pending>>,
    stop: &AtomicBool,
) -> io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        let (tag, payload) = channel.receive()?;
        let Some(request) = Request::decode(tag, payload) else {
            return channel.send(ERR, b"unknown request");
        };
        let (reply, answer) = mpsc::channel();
        queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(Pending {
            request,
            reply,
            peer: channel.peer,
        });
        match answer.recv_timeout(REPLY_TIMEOUT) {
            Ok(Ok(data)) => channel.send(OK, &data)?,
            Ok(Err(error)) => channel.send(ERR, error.as_bytes())?,
            Err(_) => return channel.send(ERR, b"the host did not answer"),
        }
    }
    Ok(())
}

pub fn request(host: SocketAddr, request: &Request) -> io::Result<Result<Vec<u8>, String>> {
    Channel::connect(host, &new_key()?)?.request(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_over_tcp() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let server = ControlServer::start(addr, addr.ip()).unwrap();
        let host = std::thread::spawn(move || {
            let mut answered = 0;
            while answered < 3 {
                if let Some(p) = server.take() {
                    let reply = match &p.request {
                        Request::ImportSave(data) => Ok(vec![data.len() as u8]),
                        Request::ExportSave => Ok(vec![1, 2, 3]),
                        _ => Err("no states".to_owned()),
                    };
                    p.reply(reply);
                    answered += 1;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let mut channel = Channel::connect(addr, &new_key().unwrap()).unwrap();
        assert_eq!(channel.request(&Request::ImportSave(vec![9; 524_295])).unwrap(), Ok(vec![7]));
        assert_eq!(channel.request(&Request::ExportSave).unwrap(), Ok(vec![1, 2, 3]));
        assert_eq!(channel.request(&Request::LoadState(2)).unwrap(), Err("no states".to_owned()));
        host.join().unwrap();
    }
}
