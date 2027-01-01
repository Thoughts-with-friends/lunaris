//! LAN mode: melonDS's own LAN transport (`melon_net::Lan`, ENet on port
//! 7064), so a game here plays with melonDS on another machine as well.
//!
//! # Flow
//!
//! ```text
//!  Multiplayer ▸ Host / Join LAN game
//!    start_lan(host)
//!      host:  Lan::start_host (at once; beacons go out on port 7063)
//!      guest: worker thread: Lan::start_client (up to 5 s)
//!  every repaint: poll_lan
//!      handshake done → boot the running cart with the session as its wifi
//!      failed         → report, back to "offline"
//!  every frame: the console's `mp_clock` → Lan::process (melonDS's
//!               MPInterface::Process)
//!  Wireless pane ▸ Search: a discovery-only Lan lists the games on the LAN
//! ```

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use melon_net::{Lan, MpInterface};

use super::*;

/// The session a console's wireless runs on, shared with the UI's player
/// list.
pub(crate) type LanSession = Arc<Mutex<Lan>>;

fn lock(lan: &LanSession) -> MutexGuard<'_, Lan> {
    lan.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The console's wireless hooks, handed to [`melon_net::Lan`] (instance 0).
struct LanLink(LanSession);

impl melon_core_api::Host for LanLink {
    fn mp_begin(&self) {
        lock(&self.0).begin(0);
    }

    fn mp_end(&self) {
        lock(&self.0).end(0);
    }

    fn mp_send_packet(&self, data: &[u8], timestamp: u64) -> i32 {
        lock(&self.0).send_packet(0, data, timestamp)
    }

    fn mp_recv_packet(&self, data: &mut [u8], _now: u64, timestamp: &mut u64) -> Option<i32> {
        Some(lock(&self.0).recv_packet(0, data, timestamp))
    }

    fn mp_send_cmd(&self, data: &[u8], timestamp: u64) -> i32 {
        lock(&self.0).send_cmd(0, data, timestamp)
    }

    fn mp_send_reply(&self, data: &[u8], timestamp: u64, aid: u16) -> i32 {
        lock(&self.0).send_reply(0, data, timestamp, aid)
    }

    fn mp_send_ack(&self, data: &[u8], timestamp: u64) -> i32 {
        lock(&self.0).send_ack(0, data, timestamp)
    }

    /// `None` when the host is gone.
    fn mp_recv_host_packet(&self, data: &mut [u8], _now: u64, timestamp: &mut u64) -> Option<i32> {
        let len = lock(&self.0).recv_host_packet(0, data, timestamp);
        (len >= 0).then_some(len)
    }

    fn mp_recv_replies(&self, data: &mut [u8], _now: u64, timestamp: u64, aidmask: u16) -> u16 {
        lock(&self.0).recv_replies(0, data, timestamp, aidmask)
    }

    /// Once a frame, before it runs: melonDS's `MPInterface::Process`.
    fn mp_clock(&self, _now: u64) {
        lock(&self.0).process();
    }
}

/// What `start_client` takes: a host name or IP, any port dropped (melonDS's
/// is always 7064).
fn host_name(address: &str) -> String {
    let address = address.trim();
    match address.parse::<std::net::SocketAddr>() {
        Ok(socket) => socket.ip().to_string(),
        Err(_) => address.rsplit_once(':').map_or(address, |(host, _)| host).to_owned(),
    }
}

impl MelonEgui {
    /// The players of the live session, for the Wireless pane.
    #[must_use]
    pub fn lan_players(&self) -> Option<Vec<melon_net::lan::Player>> {
        self.lan.as_ref().map(|lan| lock(lan).player_list())
    }

    /// The games found by [`Self::search_lan`], by IP address.
    #[must_use]
    pub fn lan_games(&self) -> Vec<(std::net::Ipv4Addr, melon_net::lan::DiscoveryData)> {
        let Some(discovery) = &self.lan_discovery else { return Vec::new() };
        discovery.discovery_list().into_iter().map(|(ip, data)| (ip.into(), data)).collect()
    }

    /// Start (or stop) listening for the games hosts announce on the LAN.
    pub(crate) fn search_lan(&mut self, on: bool) {
        self.lan_discovery = None;
        if !on {
            return;
        }
        let mut discovery = Lan::new();
        if discovery.start_discovery() {
            self.lan_discovery = Some(discovery);
        } else {
            let port = melon_net::lan::DISCOVERY_PORT;
            self.post_error(
                self.i18n().f(K::LanCannotStart, &[&format!("UDP port {port} is busy")]),
            );
        }
    }

    /// Start hosting (`host`) or joining a LAN game, without blocking the UI.
    pub(crate) fn start_lan(&mut self, host: bool) {
        if self.lan_pending.is_some() {
            return self.post_warn(self.i18n().s(K::LanAlreadyPending));
        }
        let Some(rom) = self.emu.as_ref().map(|console| console.cart.rom.clone()) else {
            return self.post_warn(self.i18n().s(K::LoadCartFirst));
        };
        let name = self.lan_player_name.clone();
        let address = host_name(&self.lan_guest_address);
        self.search_lan(false);
        self.unload_cart();
        self.lan_rom = Some(rom);

        if host {
            let mut lan = Lan::new();
            let players = i32::from(self.lan_max_players);
            let started = if lan.start_host(&name, players) {
                Ok(lan)
            } else {
                Err(format!("UDP port {} is busy", melon_net::lan::LAN_PORT))
            };
            let (sender, receiver) = std::sync::mpsc::channel();
            let _ = sender.send(started);
            self.lan_pending = Some(receiver);
        } else {
            let job_address = address.clone();
            let spawned = worker::spawn("melon-egui-lan-client", move || {
                let mut lan = Lan::new();
                if lan.start_client(&name, &job_address) {
                    Ok(lan)
                } else {
                    Err(format!("no LAN game answered at {job_address}"))
                }
            });
            match spawned {
                Ok(receiver) => self.lan_pending = Some(receiver),
                Err(error) => {
                    self.lan_rom = None;
                    return self.post_error(self.i18n().f(K::LanCannotStart, &[&error]));
                }
            }
        }
        // Saved on the attempt, so a retry does not mean typing it again.
        self.persist();
        let tr = self.translations.get(&self.language);
        self.lan_room = tr.s(if host { K::LanRoomHosting } else { K::LanRoomJoining });
        let message = if host {
            tr.f(K::LanWaitingGuest, &[&melon_net::lan::LAN_PORT])
        } else {
            tr.f(K::LanConnectingHost, &[&address])
        };
        self.lan_status = Notice::quiet(Severity::Info, message.clone());
        self.post(message);
    }

    /// Forget the LAN session the last console was on. The session ends when
    /// the console holding it goes too.
    pub(crate) fn drop_link(&mut self) {
        self.lan = None;
    }

    /// Finish a session the worker established, and boot the cart on it.
    pub(crate) fn poll_lan(&mut self) {
        // Keep ENet alive while the DS radio is off or emulation is paused.
        if let Some(session) = &self.lan
            && let Ok(mut lan) = session.try_lock()
        {
            lan.process();
        }
        if let Some(discovery) = &mut self.lan_discovery {
            discovery.process();
        }
        let Some(result) = worker::take(&mut self.lan_pending) else { return };
        let Some(result) = result else {
            return self.post_error(self.i18n().s(K::LanWorkerStopped));
        };
        let Some(rom) = self.lan_rom.take() else {
            return self.post_warn(self.i18n().s(K::LanNoCart));
        };
        let booted = result.and_then(|lan| {
            let session: LanSession = Arc::new(Mutex::new(lan));
            let link = Box::new(LanLink(Arc::clone(&session)));
            Emu::boot_lan(
                &rom,
                self.save_dir.as_ref(),
                self.state_dir.as_ref(),
                link,
                &self.username,
                &self.system.system(),
            )
            .map(|emu| (emu, session))
        });
        match booted {
            Ok((emu, session)) => {
                let host = lock(&session).is_host();
                self.emu = Some(Console::spawn(emu, self.console_gl()));
                self.lan = Some(session);
                self.reload_cheats(&rom);
                self.resume_fresh();
                let room = if host { K::LanRoomHosting } else { K::LanRoomConnected };
                self.lan_room = self.i18n().s(room);
                let status = self.i18n().f(K::LanGameConnected, &[&rom.display()]);
                self.lan_status = Notice::quiet(Severity::Success, status.clone());
                self.post_ok(status);
            }
            Err(error) => {
                self.drop_link();
                let status = self.i18n().f(K::LanCheckFailed, &[&error]);
                self.lan_status = Notice::quiet(Severity::Error, status);
                self.lan_room = self.i18n().s(K::LanRoomOffline);
                self.post_error(self.i18n().f(K::LanGameFailed, &[&error]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::host_name;

    #[test]
    fn the_port_is_melonds() {
        assert_eq!(host_name("192.168.1.20:8000"), "192.168.1.20");
        assert_eq!(host_name(" 10.0.0.2 "), "10.0.0.2");
        assert_eq!(host_name("box.local:7064"), "box.local");
        assert_eq!(host_name("box.local"), "box.local");
    }
}
