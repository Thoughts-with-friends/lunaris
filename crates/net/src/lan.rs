//! `LAN.cpp`: local wireless between machines, over ENet.
//!
//! ```text
//!   host:   ENet on port 7064, discovery beacons broadcast on 7063 every second
//!   client: ENet to the host (5 s to connect), then to the other clients
//!   channel 0: control commands (client init, player info/list, connect/disconnect)
//!   channel 1: MP frames, each an MPPacketHeader ("NIFI") + the frame
//! ```
//!
//! The player list and the discovery beacons go over the wire as melonDS lays
//! out its structs on x86, so this talks to melonDS itself. ENet is
//! `rusty_enet`, a translation of ENet 1.3.18.
//!
//! melonDS waits in `enet_host_service` with a timeout; `rusty_enet` only
//! polls, so [`service`] waits on the socket itself in between.
//!
//! Deviations, each where melonDS reads or writes out of bounds: a frame is
//! cut to what arrived, and a reply with an AID outside the reply buffer is
//! dropped.

use std::{
    collections::{BTreeMap, VecDeque},
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket},
    sync::OnceLock,
    time::{Duration, Instant},
};

use rusty_enet::{EventNoRef, Host, HostSettings, Packet, PeerID};

use crate::{
    logging::{error, info},
    mp_interface::{MpInterface, MpPacketHeader},
};

const DISCOVERY_MAGIC: u32 = 0x444E_414C; // LAND
const LAN_MAGIC: u32 = 0x504E_414C; // LANP
const PACKET_MAGIC: u32 = 0x4946_494E; // NIFI

const PROTOCOL_VERSION: u32 = 1;

const LOCALHOST: u32 = 0x0100_007F;

/// channel 0 -- control commands
const CHAN_CMD: u8 = 0;
/// channel 1 -- MP data exchange
const CHAN_MP: u8 = 1;

/// 01 -- host->client -- init new client and assign ID
const CMD_CLIENT_INIT: u8 = 1;
/// 02 -- client->host -- send client player info to host
const CMD_PLAYER_INFO: u8 = 2;
/// 03 -- host->client -- broadcast updated player list
const CMD_PLAYER_LIST: u8 = 3;
/// 04 -- both -- signal connected state (ready to receive MP frames)
const CMD_PLAYER_CONNECT: u8 = 4;
/// 05 -- both -- signal disconnected state (not receiving MP frames)
const CMD_PLAYER_DISCONNECT: u8 = 5;

pub const DISCOVERY_PORT: u16 = 7063;
pub const LAN_PORT: u16 = 7064;

/// `Platform::GetMSCount`
fn ms_count() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u32
}

/// `1 << id` as melonDS keeps it in a `u16`.
fn bit(id: u32) -> u16 {
    1_u32.checked_shl(id).unwrap_or(0) as u16
}

/// An ENet address as melonDS keeps it: the IPv4 bytes in memory order.
fn enet_host(address: SocketAddr) -> u32 {
    match address {
        SocketAddr::V4(v4) => u32::from_le_bytes(v4.ip().octets()),
        SocketAddr::V6(_) => 0,
    }
}

fn enet_address(host: u32, port: u16) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(host.to_le_bytes()), port))
}

/// Writes `magic` and `version` after a command byte, as the handshake does.
fn magic_and_version(cmd: &mut [u8]) {
    cmd[1..5].copy_from_slice(&LAN_MAGIC.to_le_bytes());
    cmd[5..9].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
}

fn read_u32(data: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&data[at..][..4]);
    u32::from_le_bytes(word)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PlayerStatus {
    /// no player in this entry
    #[default]
    None = 0,
    /// game client
    Client,
    /// game host
    Host,
    /// player still connecting
    Connecting,
    /// player disconnected
    Disconnected,
}

impl PlayerStatus {
    const fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::Client,
            2 => Self::Host,
            3 => Self::Connecting,
            4 => Self::Disconnected,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Player {
    pub id: i32,
    pub name: [u8; 32],
    pub status: PlayerStatus,
    /// IPv4, the bytes in memory order.
    pub address: u32,

    pub is_local_player: bool,
    pub ping: u32,
}

impl Player {
    /// `sizeof(Player)` on x86: the bool is padded to 4 bytes.
    pub const SIZE: usize = 52;

    pub fn name(&self) -> String {
        let end = self.name.iter().position(|&c| c == 0).unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..end]).into_owned()
    }

    /// `strncpy(Name, name, 31)`
    fn set_name(&mut self, name: &str) {
        self.name = [0; 32];
        for (to, from) in self.name.iter_mut().zip(name.bytes().take(31)) {
            *to = from;
        }
    }

    /// The IP address, as text.
    pub fn address(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.address.to_le_bytes())
    }

    fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[0..4].copy_from_slice(&self.id.to_le_bytes());
        bytes[4..36].copy_from_slice(&self.name);
        bytes[36..40].copy_from_slice(&(self.status as u32).to_le_bytes());
        bytes[40..44].copy_from_slice(&self.address.to_le_bytes());
        bytes[44] = self.is_local_player.into();
        bytes[48..52].copy_from_slice(&self.ping.to_le_bytes());
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Self {
        let mut name = [0; 32];
        name.copy_from_slice(&bytes[4..36]);
        Self {
            id: read_u32(bytes, 0).cast_signed(),
            name,
            status: PlayerStatus::from_u32(read_u32(bytes, 36)),
            address: read_u32(bytes, 40),
            is_local_player: bytes[44] != 0,
            ping: read_u32(bytes, 48),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DiscoveryData {
    /// When listed: the tick it was last heard of.
    pub magic: u32,
    pub version: u32,
    pub tick: u32,
    pub session_name: [u8; 64],
    pub num_players: u8,
    pub max_players: u8,
    /// 0=idle 1=playing
    pub status: u8,
}

impl DiscoveryData {
    /// `sizeof(DiscoveryData)`: padded to 4 bytes.
    const SIZE: usize = 80;

    pub fn session_name(&self) -> String {
        let end = self.session_name.iter().position(|&c| c == 0).unwrap_or(64);
        String::from_utf8_lossy(&self.session_name[..end]).into_owned()
    }

    fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[0..4].copy_from_slice(&self.magic.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.version.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.tick.to_le_bytes());
        bytes[12..76].copy_from_slice(&self.session_name);
        bytes[76] = self.num_players;
        bytes[77] = self.max_players;
        bytes[78] = self.status;
        bytes
    }

    fn from_bytes(bytes: &[u8; Self::SIZE]) -> Self {
        let mut session_name = [0; 64];
        session_name.copy_from_slice(&bytes[12..76]);
        Self {
            magic: read_u32(bytes, 0),
            version: read_u32(bytes, 4),
            tick: read_u32(bytes, 8),
            session_name,
            num_players: bytes[76],
            max_players: bytes[77],
            status: bytes[78],
        }
    }
}

/// `enet_host_service` with a timeout in ms: polls, then waits on the socket
/// for what is left of it.
fn service(host: &mut Host<UdpSocket>, timeout: i32) -> Option<EventNoRef> {
    let start = Instant::now();
    let timeout = Duration::from_millis(timeout.max(0).cast_unsigned().into());
    loop {
        match host.service() {
            Ok(Some(event)) => return Some(event.no_ref()),
            Ok(None) => {}
            Err(_) => return None,
        }
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return None;
        }
        wait_readable(host.socket(), left);
    }
}

/// `enet_socket_wait`: until something can be read, or `timeout`.
fn wait_readable(socket: &UdpSocket, timeout: Duration) {
    if socket.set_nonblocking(false).is_err() {
        return;
    }
    if socket.set_read_timeout(Some(timeout)).is_ok() {
        // whatever the answer (Windows reports a datagram longer than the
        // buffer as an error), there is something to read or time is up
        let _ = socket.peek_from(&mut [0; 1]);
    }
    let _ = socket.set_nonblocking(true);
}

/// A frame waiting for the core: the data with the time it arrived in the
/// header's magic, and who sent it.
struct RxPacket {
    data: Vec<u8>,
    peer: PeerID,
}

impl RxPacket {
    fn header(&self) -> MpPacketHeader {
        MpPacketHeader::from_bytes(&self.data).unwrap_or_default()
    }

    /// The frame after the header, `len` bytes at most.
    fn payload(&self, len: usize) -> &[u8] {
        let payload = self.data.get(MpPacketHeader::SIZE..).unwrap_or_default();
        &payload[..len.min(payload.len())]
    }
}

pub struct Lan {
    active: bool,
    is_host: bool,

    host: Option<Host<UdpSocket>>,
    remote_peers: [Option<PeerID>; 16],
    /// `peer->data`: the player entry of each peer.
    peer_players: [Option<usize>; 16],

    discovery_socket: Option<UdpSocket>,
    discovery_last_tick: u32,
    discovery_list: BTreeMap<u32, DiscoveryData>,

    players: [Player; 16],
    num_players: i32,
    max_players: i32,

    my_player: Player,
    host_address: u32,

    connected_bitmask: u16,

    mp_recv_timeout: i32,
    last_host_id: i32,
    last_host_peer: Option<PeerID>,
    rx_queue: VecDeque<RxPacket>,

    frame_count: u32,
    /// `MPInterface::RecvTimeout`, which this transport does not use.
    recv_timeout: i32,
}

impl Default for Lan {
    fn default() -> Self {
        Self::new()
    }
}

impl Lan {
    pub fn new() -> Self {
        info!("LAN: enet initialized");
        Self {
            active: false,
            is_host: false,
            host: None,
            remote_peers: [None; 16],
            peer_players: [None; 16],
            discovery_socket: None,
            discovery_last_tick: 0,
            discovery_list: BTreeMap::new(),
            players: [Player::default(); 16],
            num_players: 0,
            max_players: 0,
            my_player: Player::default(),
            host_address: 0,
            connected_bitmask: 0,
            mp_recv_timeout: 25,
            last_host_id: -1,
            last_host_peer: None,
            rx_queue: VecDeque::new(),
            frame_count: 0,
            recv_timeout: 25,
        }
    }

    pub fn discovery_list(&self) -> BTreeMap<u32, DiscoveryData> {
        self.discovery_list.clone()
    }

    pub fn player_list(&self) -> Vec<Player> {
        let mut ret = Vec::new();
        for player in &self.players {
            if player.status == PlayerStatus::None {
                continue;
            }

            // make a copy of the player entry, fix up the address field
            let mut newp = *player;
            if newp.id == self.my_player.id {
                newp.is_local_player = true;
                newp.address = LOCALHOST;
            } else {
                newp.is_local_player = false;
                if newp.status == PlayerStatus::Host {
                    newp.address = self.host_address;
                }
            }

            ret.push(newp);
        }
        ret
    }

    pub const fn num_players(&self) -> i32 {
        self.num_players
    }

    pub const fn max_players(&self) -> i32 {
        self.max_players
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }

    pub const fn is_host(&self) -> bool {
        self.is_host
    }

    pub fn start_discovery(&mut self) -> bool {
        let bound = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT));
        let Ok(socket) = bound else {
            return false;
        };
        if socket.set_broadcast(true).is_err() || socket.set_nonblocking(true).is_err() {
            return false;
        }
        self.discovery_socket = Some(socket);

        self.discovery_last_tick = ms_count();
        self.discovery_list.clear();

        self.active = true;
        true
    }

    pub fn end_discovery(&mut self) {
        self.discovery_socket = None;

        if !self.is_host {
            self.active = false;
        }
    }

    fn create_host(address: SocketAddr) -> Option<Host<UdpSocket>> {
        let socket = UdpSocket::bind(address).ok()?;
        let settings = HostSettings { peer_limit: 16, channel_limit: 2, ..HostSettings::default() };
        Host::new(socket, settings).ok()
    }

    pub fn start_host(&mut self, player_name: &str, num_players: i32) -> bool {
        if num_players > 16 {
            return false;
        }

        let Some(host) = Self::create_host(SocketAddr::from((Ipv4Addr::UNSPECIFIED, LAN_PORT)))
        else {
            return false;
        };
        self.host = Some(host);

        let player = &mut self.players[0];
        *player = Player::default();
        player.id = 0;
        player.set_name(player_name);
        player.status = PlayerStatus::Host;
        player.address = LOCALHOST;
        self.num_players = 1;
        self.max_players = num_players;
        self.my_player = *player;

        self.host_address = LOCALHOST;
        self.last_host_id = -1;
        self.last_host_peer = None;

        self.active = true;
        self.is_host = true;

        self.start_discovery();
        true
    }

    /// Blocks up to 5 seconds for the host to take this client in.
    pub fn start_client(&mut self, player_name: &str, host_name: &str) -> bool {
        let Some(mut host) = Self::create_host(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))) else {
            return false;
        };

        // enet_address_set_host
        let resolved = (host_name, LAN_PORT)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addresses| addresses.find(SocketAddr::is_ipv4));
        let Some(addr) = resolved else {
            return false;
        };
        let Ok(peer) = host.connect(addr, 2, 0).map(|peer| peer.id()) else {
            return false;
        };

        let player = &mut self.my_player;
        *player = Player::default();
        player.id = 0;
        player.set_name(player_name);
        player.status = PlayerStatus::Connecting;

        let mut conn = 0;
        let starttick = ms_count();
        const CONN_TIMEOUT: i32 = 5000;
        loop {
            let curtick = ms_count();
            if curtick < starttick {
                break;
            }
            let timeout = CONN_TIMEOUT.wrapping_sub(curtick.wrapping_sub(starttick).cast_signed());
            if timeout < 0 {
                break;
            }
            match service(&mut host, timeout) {
                Some(EventNoRef::Connect { .. }) if conn == 0 => conn = 1,
                Some(EventNoRef::Receive { peer: from, channel_id, packet }) if conn == 1 => {
                    let data = packet.data();
                    if channel_id != CHAN_CMD {
                        continue;
                    }
                    if data.first() != Some(&CMD_CLIENT_INIT) {
                        continue;
                    }
                    if data.len() != 11 {
                        continue;
                    }

                    let magic = read_u32(data, 1);
                    let version = read_u32(data, 5);
                    if magic != LAN_MAGIC {
                        continue;
                    }
                    if version != PROTOCOL_VERSION {
                        continue;
                    }
                    if data[10] > 16 {
                        continue;
                    }

                    self.max_players = data[10].into();

                    // send player information
                    self.my_player.id = data[9].into();
                    let mut cmd = [0; 9 + Player::SIZE];
                    cmd[0] = CMD_PLAYER_INFO;
                    magic_and_version(&mut cmd);
                    cmd[9..].copy_from_slice(&self.my_player.to_bytes());
                    let pkt = Packet::reliable(&cmd[..]);
                    let _ = host.peer_mut(from).send(CHAN_CMD, &pkt);

                    conn = 2;
                    break;
                }
                Some(EventNoRef::Disconnect { .. }) => {
                    conn = 0;
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }

        if conn != 2 {
            host.peer_mut(peer).reset();
            return false;
        }

        self.host = Some(host);
        self.host_address = enet_host(addr);
        self.last_host_id = -1;
        self.last_host_peer = None;
        self.remote_peers[0] = Some(peer);
        self.peer_players[peer.0 & 15] = Some(0);

        self.active = true;
        self.is_host = false;
        true
    }

    pub fn end_session(&mut self) {
        if !self.active {
            return;
        }
        if self.is_host {
            self.end_discovery();
        }

        self.active = false;

        self.rx_queue.clear();

        for i in 0..16 {
            if i == self.my_player.id {
                continue;
            }

            if let (Some(peer), Some(host)) = (self.remote_peers[i as usize], &mut self.host) {
                host.peer_mut(peer).disconnect_now(0);
            }

            self.remote_peers[i as usize] = None;
        }

        self.host = None;
        self.players.fill(Player::default());
        self.peer_players.fill(None);
        self.connected_bitmask = 0;
        self.is_host = false;
    }

    fn process_discovery(&mut self) {
        let Some(socket) = &self.discovery_socket else {
            return;
        };

        let tick = ms_count();
        if tick.wrapping_sub(self.discovery_last_tick) < 1000 {
            return;
        }

        self.discovery_last_tick = tick;

        if self.is_host {
            // advertise this LAN session over the network

            let mut beacon = DiscoveryData {
                magic: DISCOVERY_MAGIC,
                version: PROTOCOL_VERSION,
                tick,
                session_name: [0; 64],
                num_players: self.num_players as u8,
                max_players: self.max_players as u8,
                status: 0, // TODO
            };
            let name = format!("{}'s game", self.my_player.name());
            for (to, from) in beacon.session_name.iter_mut().zip(name.bytes().take(63)) {
                *to = from;
            }

            let broadcast = SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT));
            let _ = socket.send_to(&beacon.to_bytes(), broadcast);
        } else {
            // listen for LAN sessions

            loop {
                let mut bytes = [0; DiscoveryData::SIZE];
                let (rlen, raddr) = match socket.recv_from(&mut bytes) {
                    Ok(received) => received,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => continue,
                };
                if rlen < DiscoveryData::SIZE {
                    continue;
                }
                let mut beacon = DiscoveryData::from_bytes(&bytes);
                if beacon.magic != DISCOVERY_MAGIC {
                    continue;
                }
                if beacon.version != PROTOCOL_VERSION {
                    continue;
                }
                if beacon.max_players > 16 {
                    continue;
                }
                if beacon.num_players > beacon.max_players {
                    continue;
                }

                let key = match raddr {
                    SocketAddr::V4(v4) => u32::from(*v4.ip()),
                    SocketAddr::V6(_) => continue,
                };

                if let Some(known) = self.discovery_list.get(&key)
                    && beacon.tick <= known.tick
                {
                    continue;
                }

                beacon.magic = tick;
                beacon.session_name[63] = 0;
                self.discovery_list.insert(key, beacon);
            }

            // cleanup: remove hosts that haven't given a sign of life in the last 5 seconds
            self.discovery_list.retain(|_, data| tick.wrapping_sub(data.magic) < 5000);
        }
    }

    fn host_update_player_list(&mut self) {
        let mut cmd = vec![CMD_PLAYER_LIST, self.num_players as u8];
        for player in &self.players {
            cmd.extend_from_slice(&player.to_bytes());
        }
        if let Some(host) = &mut self.host {
            host.broadcast(CHAN_CMD, &Packet::reliable(cmd));
        }
    }

    const fn client_update_player_list(&self) {}

    fn send_cmd_to(&mut self, peer: PeerID, data: &[u8]) {
        if let Some(host) = &mut self.host {
            let _ = host.peer_mut(peer).send(CHAN_CMD, &Packet::reliable(data));
        }
    }

    fn disconnect(&mut self, peer: PeerID) {
        if let Some(host) = &mut self.host {
            host.peer_mut(peer).disconnect(0);
        }
    }

    fn peer_player(&self, peer: PeerID) -> Option<usize> {
        self.peer_players[peer.0 & 15]
    }

    fn peer_address(&self, peer: PeerID) -> u32 {
        let address = self.host.as_ref().and_then(|host| host.peer(peer).address());
        address.map_or(0, enet_host)
    }

    /// Connected or disconnected, as a player tells with a one-byte command.
    fn set_connected(&mut self, peer: PeerID, data: &[u8], connected: bool) {
        if data.len() != 1 {
            return;
        }
        let Some(player) = self.peer_player(peer) else {
            return;
        };
        let bit = bit(self.players[player].id.cast_unsigned());
        if connected {
            self.connected_bitmask |= bit;
        } else {
            self.connected_bitmask &= !bit;
        }
    }

    fn process_host_event(&mut self, event: EventNoRef) {
        match event {
            EventNoRef::Connect { peer, .. } => {
                if self.num_players >= self.max_players || self.num_players >= 16 {
                    // game is full, reject connection
                    self.disconnect(peer);
                    return;
                }

                // client connected; assign player number

                let mut id: i32 = 0;
                while id < 16 {
                    if self.players[id as usize].status == PlayerStatus::None {
                        break;
                    }
                    id = id.wrapping_add(1);
                }

                if id < 16 {
                    let mut cmd = [0; 11];
                    cmd[0] = CMD_CLIENT_INIT;
                    magic_and_version(&mut cmd);
                    cmd[9] = id as u8;
                    cmd[10] = self.max_players as u8;
                    self.send_cmd_to(peer, &cmd);

                    let address = self.peer_address(peer);
                    let player = &mut self.players[id as usize];
                    player.id = id;
                    player.status = PlayerStatus::Connecting;
                    player.address = address;
                    self.peer_players[peer.0 & 15] = Some(id as usize);
                    self.num_players = self.num_players.wrapping_add(1);

                    self.remote_peers[id as usize] = Some(peer);
                } else {
                    // ???
                    self.disconnect(peer);
                }
            }

            EventNoRef::Disconnect { peer, .. } => {
                let Some(index) = self.peer_players[peer.0 & 15].take() else {
                    return;
                };
                let player = &mut self.players[index];

                self.connected_bitmask &= !bit(player.id.cast_unsigned());

                let id = player.id;
                if let Some(slot) = self.remote_peers.get_mut(id as usize) {
                    *slot = None;
                }

                player.id = 0;
                player.status = PlayerStatus::None;
                self.num_players = self.num_players.wrapping_sub(1);

                // broadcast updated player list
                self.host_update_player_list();
            }

            EventNoRef::Receive { peer, packet, .. } => {
                let data = packet.data();
                match data.first().copied() {
                    // client sending player info
                    Some(CMD_PLAYER_INFO) => {
                        if data.len() != 9 + Player::SIZE {
                            return;
                        }

                        let magic = read_u32(data, 1);
                        let version = read_u32(data, 5);
                        if magic != LAN_MAGIC || version != PROTOCOL_VERSION {
                            self.disconnect(peer);
                            return;
                        }

                        let mut player = Player::from_bytes(&data[9..]);
                        player.name[31] = 0;

                        let Some(hostside) = self.peer_player(peer) else {
                            return;
                        };
                        if player.id != self.players[hostside].id {
                            self.disconnect(peer);
                            return;
                        }

                        player.status = PlayerStatus::Client;
                        player.address = self.peer_address(peer);
                        self.players[hostside] = player;

                        // A joining player missed our earlier wireless announcement.
                        self.host_update_player_list();
                        if self.connected_bitmask & bit(self.my_player.id.cast_unsigned()) != 0 {
                            self.send_cmd_to(peer, &[CMD_PLAYER_CONNECT]);
                        }
                    }

                    // player connected
                    Some(CMD_PLAYER_CONNECT) => self.set_connected(peer, data, true),

                    // player disconnected
                    Some(CMD_PLAYER_DISCONNECT) => self.set_connected(peer, data, false),

                    _ => {}
                }
            }
        }
    }

    fn process_client_event(&mut self, event: EventNoRef) {
        match event {
            EventNoRef::Connect { peer, .. } => {
                // another client is establishing a direct connection to us

                let address = self.peer_address(peer);
                let playerid = (0..16).find(|&i| {
                    let player = &self.players[i];
                    i as i32 != self.my_player.id
                        && player.status == PlayerStatus::Client
                        && player.address == address
                });

                let Some(playerid) = playerid else {
                    self.disconnect(peer);
                    return;
                };

                self.remote_peers[playerid] = Some(peer);
                self.peer_players[peer.0 & 15] = Some(playerid);
            }

            EventNoRef::Disconnect { peer, .. } => {
                let Some(index) = self.peer_players[peer.0 & 15].take() else {
                    return;
                };
                let player = &mut self.players[index];

                self.connected_bitmask &= !bit(player.id.cast_unsigned());

                let id = player.id;
                if let Some(slot) = self.remote_peers.get_mut(id as usize) {
                    *slot = None;
                }

                player.status = PlayerStatus::Disconnected;

                self.client_update_player_list();
            }

            EventNoRef::Receive { peer, packet, .. } => {
                let data = packet.data();
                match data.first().copied() {
                    // host sending player list
                    Some(CMD_PLAYER_LIST) => {
                        if data.len() != 2 + 16 * Player::SIZE {
                            return;
                        }
                        if data[1] > 16 {
                            return;
                        }

                        self.num_players = data[1].into();
                        for (player, bytes) in
                            self.players.iter_mut().zip(data[2..].as_chunks::<{ Player::SIZE }>().0)
                        {
                            *player = Player::from_bytes(bytes.as_slice());
                            player.name[31] = 0;
                        }

                        // establish connections to any new clients
                        for i in 0..16 {
                            let player = &self.players[i];
                            if i as i32 == self.my_player.id {
                                continue;
                            }
                            if player.status != PlayerStatus::Client {
                                continue;
                            }

                            if self.remote_peers[i].is_none() {
                                let peeraddr = enet_address(player.address, LAN_PORT);
                                if let Some(host) = &mut self.host {
                                    // TODO deal with this
                                    let _ = host.connect(peeraddr, 2, 0);
                                }
                            }
                        }
                    }

                    // player connected
                    Some(CMD_PLAYER_CONNECT) => self.set_connected(peer, data, true),

                    // player disconnected
                    Some(CMD_PLAYER_DISCONNECT) => self.set_connected(peer, data, false),

                    _ => {}
                }
            }
        }
    }

    fn process_event(&mut self, event: EventNoRef) {
        if self.is_host {
            self.process_host_event(event);
        } else {
            self.process_client_event(event);
        }
    }

    /// 0 = per-frame processing of events and eventual misc. frame
    /// 1 = checking if a misc. frame has arrived
    /// 2 = waiting for a MP frame
    fn process_lan(&mut self, kind: i32) {
        if self.host.is_none() {
            return;
        }

        let mut time_last = ms_count();

        // see if we have queued packets already, get rid of the stale ones
        // any incoming packet should be consumed by the core quickly, so if
        // they've been sitting in the queue for more than one frame's time,
        // we can assume they're stale
        while let Some(packet) = self.rx_queue.front() {
            let header = packet.header();
            let packettime = header.magic;

            if packettime > time_last || packettime < time_last.wrapping_sub(16) {
                self.rx_queue.pop_front();
            } else {
                // we got a packet, depending on what the caller wants we might be able to return now
                if kind == 2 {
                    return;
                }
                if kind == 1 {
                    // if looking for a misc. frame, we shouldn't be receiving a MP frame
                    if header.kind == 0 {
                        return;
                    }

                    self.rx_queue.pop_front();
                }

                break;
            }
        }

        let mut timeout = if kind == 2 { self.mp_recv_timeout } else { 0 };
        time_last = ms_count();

        loop {
            let Some(host) = &mut self.host else { return };
            let Some(event) = service(host, timeout) else { return };
            match event {
                EventNoRef::Receive { peer, channel_id: CHAN_MP, packet } => {
                    let data = packet.data();
                    let header = MpPacketHeader::from_bytes(data);

                    let good = header.is_some_and(|header| {
                        header.magic == PACKET_MAGIC
                            && header.sender_id != self.my_player.id.cast_unsigned()
                    });

                    if good {
                        // mark this packet with the time it was received
                        let mut data = data.to_vec();
                        data[0..4].copy_from_slice(&ms_count().to_le_bytes());

                        self.rx_queue.push_back(RxPacket { data, peer });

                        // return now -- if we are receiving MP frames, if we keep going
                        // we'll consume too many even if we have no timeout set
                        return;
                    }
                }
                event => self.process_event(event),
            }

            if kind == 2 {
                let time = ms_count();
                if time < time_last {
                    return;
                }
                timeout = timeout.wrapping_sub(time.wrapping_sub(time_last).cast_signed());
                if timeout <= 0 {
                    return;
                }
                time_last = time;
            }
        }
    }

    fn send_packet_generic(&mut self, kind: u32, packet: &[u8], timestamp: u64) -> i32 {
        let Some(host) = &mut self.host else {
            return 0;
        };

        let len = packet.len();
        let header = MpPacketHeader {
            magic: PACKET_MAGIC,
            sender_id: self.my_player.id.cast_unsigned(),
            kind,
            length: len as u32,
            timestamp,
        };
        let mut data = Vec::with_capacity(MpPacketHeader::SIZE.wrapping_add(len));
        data.extend_from_slice(&header.to_bytes());
        data.extend_from_slice(packet);

        // TODO make the reliable part optional?
        let enetpacket = Packet::unreliable_unsequenced(data);

        match self.last_host_peer {
            Some(peer) if kind & 0xFFFF == 2 => {
                let _ = host.peer_mut(peer).send(CHAN_MP, &enetpacket);
            }
            _ => host.broadcast(CHAN_MP, &enetpacket),
        }
        host.flush();

        len as i32
    }

    fn recv_packet_generic(&mut self, packet: &mut [u8], block: bool, timestamp: &mut u64) -> i32 {
        if self.host.is_none() {
            return 0;
        }

        self.process_lan(if block { 2 } else { 1 });
        let Some(enetpacket) = self.rx_queue.pop_front() else {
            return 0;
        };
        let header = enetpacket.header();

        let mut len = header.length;
        if len != 0 {
            len = len.min(2048);

            let payload = enetpacket.payload(len as usize);
            let copied = payload.len().min(packet.len());
            packet[..copied].copy_from_slice(&payload[..copied]);

            if header.kind == 1 {
                self.last_host_id = header.sender_id.cast_signed();
                self.last_host_peer = Some(enetpacket.peer);
            }
        }

        *timestamp = header.timestamp;
        len as i32
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        self.end_session();
        info!("LAN: enet deinitialized");
    }
}

impl MpInterface for Lan {
    fn recv_timeout(&self) -> i32 {
        self.recv_timeout
    }

    fn set_recv_timeout(&mut self, timeout: i32) {
        self.recv_timeout = timeout;
    }

    fn process(&mut self) {
        if !self.active {
            return;
        }

        self.process_discovery();
        self.process_lan(0);

        self.frame_count = self.frame_count.wrapping_add(1);
        if self.frame_count >= 60 {
            self.frame_count = 0;

            for i in 0..16 {
                if self.players[i].status == PlayerStatus::None {
                    continue;
                }
                if i as i32 == self.my_player.id {
                    continue;
                }
                let (Some(peer), Some(host)) = (self.remote_peers[i], &self.host) else {
                    continue;
                };

                self.players[i].ping = host.peer(peer).round_trip_time().as_millis() as u32;
            }
        }
    }

    fn begin(&mut self, _inst: i32) {
        let Some(host) = &mut self.host else {
            return;
        };

        self.connected_bitmask |= bit(self.my_player.id.cast_unsigned());
        self.last_host_id = -1;
        self.last_host_peer = None;

        host.broadcast(CHAN_CMD, &Packet::reliable(&[CMD_PLAYER_CONNECT][..]));
    }

    fn end(&mut self, _inst: i32) {
        let Some(host) = &mut self.host else {
            return;
        };

        self.connected_bitmask &= !bit(self.my_player.id.cast_unsigned());

        self.rx_queue.clear();
        self.last_host_id = -1;
        self.last_host_peer = None;
        host.broadcast(CHAN_CMD, &Packet::reliable(&[CMD_PLAYER_DISCONNECT][..]));
    }

    fn send_packet(&mut self, _inst: i32, data: &[u8], timestamp: u64) -> i32 {
        self.send_packet_generic(0, data, timestamp)
    }

    fn recv_packet(&mut self, _inst: i32, data: &mut [u8], timestamp: &mut u64) -> i32 {
        self.recv_packet_generic(data, false, timestamp)
    }

    fn send_cmd(&mut self, _inst: i32, data: &[u8], timestamp: u64) -> i32 {
        self.send_packet_generic(1, data, timestamp)
    }

    fn send_reply(&mut self, _inst: i32, data: &[u8], timestamp: u64, aid: u16) -> i32 {
        self.send_packet_generic(2 | (u32::from(aid) << 16), data, timestamp)
    }

    fn send_ack(&mut self, _inst: i32, data: &[u8], timestamp: u64) -> i32 {
        self.send_packet_generic(3, data, timestamp)
    }

    fn recv_host_packet(&mut self, _inst: i32, data: &mut [u8], timestamp: &mut u64) -> i32 {
        if self.last_host_id != -1 {
            // check if the host is still connected

            if self.connected_bitmask & bit(self.last_host_id.cast_unsigned()) == 0 {
                return -1;
            }
        }

        self.recv_packet_generic(data, true, timestamp)
    }

    fn recv_replies(
        &mut self,
        _inst: i32,
        packets: &mut [u8],
        timestamp: u64,
        aidmask: u16,
    ) -> u16 {
        if self.host.is_none() {
            return 0;
        }

        let mut ret = 0;
        let mut myinstmask = bit(self.my_player.id.cast_unsigned());

        if myinstmask & self.connected_bitmask == self.connected_bitmask {
            return 0;
        }

        loop {
            self.process_lan(2);
            let Some(enetpacket) = self.rx_queue.pop_front() else {
                // no more replies available
                return ret;
            };
            let header = enetpacket.header();
            let good = header.kind & 0xFFFF == 2 && header.timestamp >= timestamp.wrapping_sub(32);

            if good {
                let len = header.length;
                if len != 0 {
                    let len = len.min(1024);

                    let aid = header.kind >> 16;
                    let at = (aid.wrapping_sub(1) as usize).wrapping_mul(1024);
                    let payload = enetpacket.payload(len as usize);
                    if aid != 0
                        && let Some(to) =
                            packets.get_mut(at..).and_then(|to| to.get_mut(..payload.len()))
                    {
                        to.copy_from_slice(payload);
                        ret |= bit(aid);
                    } else {
                        error!("LAN: reply with AID {aid} dropped");
                    }
                }

                myinstmask |= bit(header.sender_id);
                if myinstmask & self.connected_bitmask == self.connected_bitmask
                    || ret & aidmask == aidmask
                {
                    // all the clients have sent their reply
                    return ret;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structs_go_over_the_wire_as_melonds_lays_them_out() {
        let mut player = Player {
            id: 2,
            status: PlayerStatus::Client,
            address: LOCALHOST,
            ping: 9,
            ..Player::default()
        };
        player.set_name("a name longer than thirty-one characters");
        let bytes = player.to_bytes();
        assert_eq!(bytes[36], 1);
        assert_eq!(&bytes[40..44], &[127, 0, 0, 1]);
        assert_eq!(bytes[35], 0, "the name keeps its terminator");
        assert_eq!(Player::from_bytes(&bytes), player);
        assert_eq!(player.address().to_string(), "127.0.0.1");

        let beacon = DiscoveryData {
            magic: DISCOVERY_MAGIC,
            version: 1,
            tick: 3,
            session_name: [b'x'; 64],
            num_players: 1,
            max_players: 4,
            status: 0,
        };
        let bytes = beacon.to_bytes();
        assert_eq!(&bytes[..4], b"LAND");
        assert_eq!(DiscoveryData::from_bytes(&bytes), beacon);
    }

    #[test]
    fn addresses_keep_enets_byte_order() {
        let address = enet_address(LOCALHOST, LAN_PORT);
        assert_eq!(address.to_string(), "127.0.0.1:7064");
        assert_eq!(enet_host(address), LOCALHOST);
    }

    /// A host and a client on this machine: the handshake, the player list,
    /// then one CMD and its reply. Uses the real ports 7063 and 7064.
    #[test]
    fn a_client_joins_and_answers_a_cmd() {
        let mut host = Lan::new();
        assert!(host.start_host("host", 2), "port 7064 is free");
        let serving = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = std::sync::Arc::clone(&serving);
        let host_thread = std::thread::spawn(move || {
            while flag.load(std::sync::atomic::Ordering::Relaxed) {
                host.process();
                std::thread::sleep(Duration::from_millis(5));
            }
            host
        });

        let mut client = Lan::new();
        assert!(client.start_client("client", "127.0.0.1"));
        // the player list comes back
        for _ in 0..200 {
            client.process();
            if client.player_list().len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        serving.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut host = host_thread.join().unwrap();

        let names: Vec<String> = client.player_list().iter().map(Player::name).collect();
        assert_eq!(names, ["host", "client"]);
        assert_eq!(client.player_list()[1].id, 1);
        assert!(client.player_list()[1].is_local_player);

        host.begin(0);
        client.begin(0);
        for _ in 0..50 {
            host.process();
            client.process();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(host.connected_bitmask, 0b11);
        assert_eq!(client.connected_bitmask, 0b11);

        client.end(0);
        for _ in 0..50 {
            client.process();
            host.process();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(host.connected_bitmask, 1);
        assert_eq!(host.player_list().len(), 2);
        client.begin(0);
        for _ in 0..50 {
            client.process();
            host.process();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(host.connected_bitmask, 3);
        host.send_cmd(0, b"cmd", 1000);
        let mut frame = [0; 2048];
        let mut timestamp = 0;
        let mut len = 0;
        for _ in 0..20 {
            len = client.recv_host_packet(0, &mut frame, &mut timestamp);
            if len != 0 {
                break;
            }
        }
        assert_eq!((len, &frame[..3], timestamp), (3, &b"cmd"[..], 1000));

        client.send_reply(0, b"reply", 1010, 1);
        let mut replies = [0; 1024 * 15];
        let mut answered = 0;
        for _ in 0..20 {
            answered = host.recv_replies(0, &mut replies, 1000, 0b10);
            if answered != 0 {
                break;
            }
        }
        assert_eq!(answered, 0b10);
        assert_eq!(&replies[..5], b"reply");

        client.end_session();
        for _ in 0..100 {
            host.process();
            if host.player_list().len() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(host.player_list().len(), 1);
        assert_eq!(host.connected_bitmask, 1);
        let joining = std::thread::spawn(move || {
            assert!(client.start_client("returning", "127.0.0.1"));
            client
        });
        while !joining.is_finished() {
            host.process();
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut client = joining.join().unwrap();
        for _ in 0..100 {
            client.process();
            host.process();
            if client.connected_bitmask == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(client.connected_bitmask, 1);
        assert_eq!(host.player_list()[1].name(), "returning");
    }
}
