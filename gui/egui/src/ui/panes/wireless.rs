//! The **Wireless status** dialog, top to bottom:
//!
//! 1. LAN room — status and the two address boxes;
//! 2. [`lan_setup`] — player name, game size, and the games found on the LAN;
//! 3. [`lan_players`] — the live session's players (if one is up);
//! 4. Remote Desktop — its numbers and settings (`remote.rs`);
//! 5. [`air_status`] — the verdict: is anyone on the air, are rounds running;
//! 6. [`per_console`] — counters per console;
//! 7. [`traffic`] — the rolling frame log.
//!
//! The headline number is the CMD count: DS local play only starts when the
//! host sends CMD frames, and "associated, but no CMD ever sent" is exactly
//! where lunaris's own wireless stops (`docs/design/review_mp_local2.md` §4).

use super::*;

/// Draw the whole dialog.
pub(super) fn wireless(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::LanRoom));
    ui.monospace(&app.lan_room);
    app.lan_status.show(ui);
    ui.horizontal(|ui| {
        ui.label(tr.t(K::HostBind));
        ui.text_edit_singleline(&mut app.lan_bind_address);
    });
    ui.horizontal(|ui| {
        ui.label(tr.t(K::GuestIp));
        // Persisted on connect, so the last address typed here comes back next
        // session — see `MelonEgui::settings`.
        ui.text_edit_singleline(&mut app.lan_guest_address);
    });
    lan_setup(app, ui);
    lan_players(app, ui);
    super::remote::remote_desktop(app, ui);
    ui.separator();

    air_status(app, ui);
    ui.separator();
    per_console(app, ui);
    ui.separator();
    traffic(app, ui);
}

/// The headline verdict: is anyone on the air, and are MP rounds running?
fn air_status(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let counters = app.airwaves.counters();
    let connected = app.airwaves.connected();
    let live: Vec<usize> =
        connected.iter().enumerate().filter_map(|(i, on)| on.then_some(i)).collect();

    let cmds: u64 = counters.iter().map(|c| c.sent_cmd).sum();
    let replies: u64 = counters.iter().map(|c| c.sent_reply).sum();
    let acks: u64 = counters.iter().map(|c| c.sent_ack).sum();
    let generic: u64 = counters.iter().map(|c| c.sent_generic).sum();

    let tr = app.i18n();
    ui.heading(tr.t(K::Status));
    // The other consoles run on threads of their own, so these climbing is
    // what says they run *concurrently* with this one -- which is what makes a
    // wireless round's reply arrive while the host is still asking for it. See
    // `crate::guest`.
    let frames = app.guest_frames();
    if frames.is_empty() {
        ui.label(tr.t(K::NoSecondConsoleHint));
    }
    for (id, frames) in frames {
        ui.label(tr.f(K::InstanceRunning, &[&id, &frames]));
    }
    if live.is_empty() {
        ui.label(tr.t(K::NobodyOnAir));
    } else if cmds == 0 {
        ui.colored_label(
            egui::Color32::from_rgb(0xE0, 0xA0, 0x40),
            tr.f(K::OnAirNoCmd, &[&live.len(), &generic]),
        );
        ui.label(tr.t(K::OnAirNoCmdExplained));
    } else {
        ui.colored_label(
            egui::Color32::from_rgb(0x60, 0xC0, 0x60),
            tr.f(K::RoundsRunning, &[&cmds, &replies, &acks]),
        );
        if replies == 0 {
            ui.colored_label(egui::Color32::from_rgb(0xE0, 0xA0, 0x40), tr.t(K::NoClientAnswered));
        }
    }
}

/// One row of counters per console that has been on the air.
fn per_console(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let counters = app.airwaves.counters();
    let connected = app.airwaves.connected();
    let tr = app.i18n();
    ui.heading(tr.t(K::PerConsole));
    egui::ScrollArea::horizontal().id_salt("mp-counters").show(ui, |ui| {
        egui::Grid::new("mp-grid").striped(true).show(ui, |ui| {
            for heading in [
                "#",
                tr.t(K::ColOnAir),
                tr.t(K::ColWifiClock),
                tr.t(K::ColSentPkt),
                "CMD",
                tr.t(K::ColReply),
                "ACK",
                tr.t(K::ColRecvPkt),
                tr.t(K::ColRecvCmd),
                tr.t(K::ColRecvReply),
                tr.t(K::ColStale),
                tr.t(K::ColAidMask),
            ] {
                ui.strong(heading);
            }
            ui.end_row();

            for (i, c) in counters.iter().enumerate() {
                // Consoles that never joined and never sent anything are noise.
                if !connected[i] && c.sent_generic == 0 && c.recv_generic == 0 {
                    continue;
                }
                ui.monospace(i.to_string());
                ui.monospace(tr.t(if connected[i] { K::Yes } else { K::No }));
                ui.monospace(c.clock.to_string());
                ui.monospace(c.sent_generic.to_string());
                ui.monospace(c.sent_cmd.to_string());
                ui.monospace(c.sent_reply.to_string());
                ui.monospace(c.sent_ack.to_string());
                ui.monospace(c.recv_generic.to_string());
                ui.monospace(c.recv_cmd.to_string());
                ui.monospace(c.recv_reply.to_string());
                ui.monospace(c.stale_replies.to_string());
                ui.monospace(format!("{:04b}", c.last_reply_mask));
                ui.end_row();
            }
        });
    });
    ui.label(tr.t(K::PerConsoleExplained));
}

/// The rolling log of every frame sent, newest last.
fn traffic(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.horizontal(|ui| {
        ui.heading(tr.t(K::Traffic));
        if ui.button(tr.t(K::Clear)).clicked() {
            app.airwaves.clear_log();
        }
    });
    let log = app.airwaves.log();
    if log.is_empty() {
        ui.label(tr.t(K::NothingYet));
        return;
    }
    // Newest last, scrolled to the bottom, so it reads like a trace.
    egui::ScrollArea::vertical().id_salt("mp-log").max_height(220.0).stick_to_bottom(true).show(
        ui,
        |ui| {
            for event in &log {
                let kind = match event.kind {
                    Kind::Reply(aid) => format!("{} aid={aid}", tr.t(K::ColReply)),
                    Kind::Generic => tr.s(K::KindPacket),
                    other => other.label().to_owned(),
                };
                // Padded here rather than in the template, which is data and
                // knows nothing of widths.
                let (stamp, kind) = (format!("{:<12}", event.timestamp), format!("{kind:<12}"));
                ui.monospace(tr.f(K::TrafficLine, &[&event.sender, &stamp, &kind, &event.len]));
            }
        },
    );
}

/// The live LAN session's players, as melonDS's LAN dialog lists them.
pub(super) fn lan_players(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let Some(players) = app.lan_players() else {
        return;
    };
    let tr = app.i18n();
    ui.separator();
    ui.heading(tr.t(K::LanPlayers));
    egui::Grid::new("lan-players").striped(true).show(ui, |ui| {
        for heading in ["#", tr.t(K::ColName), tr.t(K::ColPlayerStatus), "IP", "Ping"] {
            ui.strong(heading);
        }
        ui.end_row();
        for player in players {
            use melon_net::lan::PlayerStatus;
            let status = match player.status {
                PlayerStatus::Host => K::PlayerHost,
                PlayerStatus::Client => K::PlayerClient,
                PlayerStatus::Connecting => K::PlayerConnecting,
                PlayerStatus::Disconnected | PlayerStatus::None => K::PlayerDisconnected,
            };
            ui.monospace(player.id.wrapping_add(1).to_string());
            ui.label(player.name());
            ui.label(tr.t(status));
            ui.monospace(player.address().to_string());
            ui.monospace(if player.is_local_player {
                "-".to_owned()
            } else {
                format!("{} ms", player.ping)
            });
            ui.end_row();
        }
    });
}

/// Who this player is, and the games hosts announce on the LAN.
pub(super) fn lan_setup(app: &mut MelonEgui, ui: &mut egui::Ui) {
    ui.separator();
    let tr = app.translations.get(&app.language);
    ui.label(tr.t(K::LanMelonCompatible));
    ui.horizontal(|ui| {
        ui.label(tr.t(K::LanPlayerName));
        ui.text_edit_singleline(&mut app.lan_player_name);
    });
    ui.horizontal(|ui| {
        ui.add(egui::DragValue::new(&mut app.lan_max_players).range(2..=16));
        ui.label(tr.t(K::LanMaxPlayers));
    });

    let mut searching = app.lan_discovery.is_some();
    if ui.checkbox(&mut searching, tr.t(K::LanSearch)).changed() {
        app.search_lan(searching);
    }
    if !searching {
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    let games = app.lan_games();
    let tr = app.translations.get(&app.language);
    if games.is_empty() {
        ui.label(tr.t(K::LanNoGames));
    }
    let mut join = None;
    for (ip, game) in games {
        ui.horizontal(|ui| {
            ui.label(format!(
                "{}  {}  {}/{}",
                game.session_name(),
                ip,
                game.num_players,
                game.max_players
            ));
            if ui.button(tr.t(K::LanJoin)).clicked() {
                join = Some(ip);
            }
        });
    }
    if let Some(ip) = join {
        app.lan_guest_address = ip.to_string();
        app.start_lan(false);
    }
}
