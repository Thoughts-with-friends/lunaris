//! The **Multiplayer** menu (Azahar's place for it): the second console, LAN
//! play, and Remote Desktop.

use egui::Ui;

use super::{Action, Picked};
use crate::{
    app::{MelonEgui, Pane},
    i18n::I18nKey as K,
};

pub(super) fn multiplayer_menu(app: &MelonEgui, ui: &mut Ui) -> Option<Action> {
    let mut m = Picked::default();
    ui.menu_button(app.i18n().s(K::Multiplayer), |ui| {
        local_menu(app, ui, &mut m);
        ui.separator();
        // A menu of its own: it is a different arrangement of the machines,
        // not another way to carry the wireless.
        ui.menu_button(app.i18n().s(K::RemoteDesktop), |ui| remote_menu(app, ui, &mut m));
    });
    m.0
}

/// The second console, and LAN play with its live status.
fn local_menu(app: &MelonEgui, ui: &mut Ui, m: &mut Picked) {
    let loaded = app.is_loaded();
    let label = if app.has_guest() { K::CloseInstance } else { K::LaunchInstance };
    m.item(app, ui, loaded, label, Action::LaunchInstance);
    m.pane(app, ui, true, K::WirelessStatus, Pane::Wireless);
    ui.separator();
    ui.label(app.i18n().t(K::LanRoom));
    ui.monospace(&app.lan_room);
    ui.label(format!("{}: {}", app.i18n().t(K::HostBind), app.lan_bind_address));
    ui.label(format!("{}: {}", app.i18n().t(K::GuestIp), app.lan_guest_address));
    ui.small(&app.lan_status.text);
    for player in app.lan_players().unwrap_or_default() {
        ui.small(format!("{}  {} ms", player.name(), player.ping));
    }
    ui.separator();
    m.item(app, ui, loaded, K::HostLanGame, Action::HostLanGame);
    m.item(app, ui, loaded, K::GuestLanGame, Action::GuestLanGame);
}

/// **Remote Desktop**: host, join or stop, with the live session's numbers.
fn remote_menu(app: &MelonEgui, ui: &mut Ui, m: &mut Picked) {
    ui.small(app.i18n().t(K::RemoteDesktopExplained));
    ui.separator();
    // Whether the other machine is ready, red or green: the thing to look at
    // before pressing either of the entries below.
    ui.horizontal_wrapped(|ui| {
        ui.strong(app.i18n().t(K::PartnerLabel));
        app.remote_readiness.show(ui);
    });
    ui.separator();
    let (loaded, running) = (app.is_loaded(), app.remote_running());
    m.item(app, ui, loaded && !running, K::HostRemoteDesktop, Action::HostRemoteDesktop);
    m.item(app, ui, !running, K::JoinRemoteDesktop, Action::JoinRemoteDesktop);
    // Also while one is still being set up: Stop is how a host gives up
    // waiting, or a client gives up knocking.
    m.item(app, ui, running, K::StopRemoteDesktop, Action::StopRemoteDesktop);
    ui.separator();
    // The addresses, the port and the stream's settings are all on that page.
    m.item(app, ui, true, K::RdNetworkSettings, Action::OpenPage(Pane::Wireless));
    if let Some(stats) = app.remote_stats {
        ui.separator();
        ui.small(format!(
            "{}: {:.0} ms   {}: {:.0} fps, {:.2} Mbit/s",
            app.i18n().t(K::InputLatency),
            stats.rtt_ms,
            app.i18n().t(K::Video),
            stats.video_fps,
            stats.video_megabits_per_second() + stats.audio_megabits_per_second(),
        ));
    }
}
