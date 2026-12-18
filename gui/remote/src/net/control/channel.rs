//! One Noise XX session per save connection. The peer key is available before
//! the caller chooses whether to send a save. Never fall back to plaintext.
use super::*;

fn builder() -> snow::Builder<'static> {
    snow::Builder::new("Noise_XX_25519_ChaChaPoly_SHA256".parse().unwrap())
}

pub fn new_key() -> io::Result<[u8; 32]> {
    let key = builder().generate_keypair().map_err(io::Error::other)?;
    key.private.try_into().map_err(|_| io::Error::other("invalid identity length"))
}

pub struct Channel {
    pub(super) socket: TcpStream,
    noise: snow::TransportState,
    pub peer: [u8; 32],
}

fn send_packet(socket: &mut TcpStream, packet: &[u8]) -> io::Result<()> {
    socket.write_all(&(packet.len() as u16).to_le_bytes())?;
    socket.write_all(packet)
}

fn receive_packet<'a>(socket: &mut TcpStream, buf: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let mut len = [0; 2];
    socket.read_exact(&mut len)?;
    let packet = buf
        .get_mut(..u16::from_le_bytes(len) as usize)
        .ok_or_else(|| io::Error::other("oversized handshake"))?;
    socket.read_exact(packet)?;
    Ok(packet)
}

impl Channel {
    pub fn connect(addr: SocketAddr, key: &[u8; 32]) -> io::Result<Self> {
        let socket = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
        Self::open(socket, key, true)
    }

    pub(super) fn open(mut socket: TcpStream, key: &[u8; 32], client: bool) -> io::Result<Self> {
        socket.set_nonblocking(false)?;
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(CONNECT_TIMEOUT))?;
        socket.set_write_timeout(Some(CONNECT_TIMEOUT))?;
        let builder = builder().local_private_key(key).map_err(io::Error::other)?;
        let mut state = if client { builder.build_initiator() } else { builder.build_responder() }
            .map_err(io::Error::other)?;
        let mut packet = [0; 256];
        while !state.is_handshake_finished() {
            if state.is_my_turn() {
                let n = state.write_message(&[], &mut packet).map_err(io::Error::other)?;
                send_packet(&mut socket, &packet[..n])?;
            } else {
                let input = receive_packet(&mut socket, &mut packet)?;
                state.read_message(input, &mut []).map_err(io::Error::other)?;
            }
        }
        let peer = state
            .get_remote_static()
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| io::Error::other("missing peer key"))?;
        socket.set_read_timeout(Some(REPLY_TIMEOUT + CONNECT_TIMEOUT))?;
        Ok(Self { socket, peer, noise: state.into_transport_mode().map_err(io::Error::other)? })
    }

    pub(super) fn send(&mut self, tag: u8, payload: &[u8]) -> io::Result<()> {
        if payload.len() > MAX_PAYLOAD {
            return Err(io::Error::other("save too large"));
        }
        let mut header = [tag; 5];
        header[1..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        let mut buf = vec![0; 65535];
        for chunk in std::iter::once(header.as_slice()).chain(payload.chunks(65535 - 16)) {
            let n = self.noise.write_message(chunk, &mut buf).map_err(io::Error::other)?;
            send_packet(&mut self.socket, &buf[..n])?;
        }
        Ok(())
    }

    pub(super) fn receive(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let mut buf = vec![0; 65535];
        let mut header = [0; 5];
        let input = receive_packet(&mut self.socket, &mut buf)?;
        if self.noise.read_message(input, &mut header).map_err(io::Error::other)? != 5 {
            return Err(io::Error::other("bad control header"));
        }
        let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
        if len > MAX_PAYLOAD {
            return Err(io::Error::other("save too large"));
        }
        let mut payload = vec![0; len];
        for chunk in payload.chunks_mut(65535 - 16) {
            let input = receive_packet(&mut self.socket, &mut buf)?;
            if self.noise.read_message(input, chunk).map_err(io::Error::other)? != chunk.len() {
                return Err(io::Error::other("short save packet"));
            }
        }
        Ok((header[0], payload))
    }

    pub fn request(&mut self, request: &Request) -> io::Result<Result<Vec<u8>, String>> {
        self.send(request.tag(), request.payload())?;
        let (tag, data) = self.receive()?;
        Ok(if tag == OK { Ok(data) } else { Err(String::from_utf8_lossy(&data).into_owned()) })
    }
}
