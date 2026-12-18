//! The **Emulation** menu: running the console, its power and clock, and the
//! settings dialog (where Azahar keeps its "Configure...").

use egui::Ui;

use super::{Action, Picked};
use crate::{
    app::{MelonEgui, Pane},
    i18n::I18nKey as K,
};

pub(super) fn emulation_menu(app: &mut MelonEgui, ui: &mut Ui) -> Option<Action> {
    let mut m = Picked::default();
    ui.menu_button(app.i18n().s(K::EmulationLabel), |ui| {
        let loaded = app.is_loaded();

        // Pause is a checkbox in melonDS, and reads as one here too.
        let mut paused = app.is_paused();
        let pause_label = app.i18n().s(K::Pause);
        if ui.add_enabled(loaded, egui::Checkbox::new(&mut paused, pause_label)).clicked() {
            ui.close();
            m.0 = Some(Action::TogglePause);
        }
        m.item(app, ui, loaded, K::Reset, Action::Reset);
        m.item(app, ui, loaded, K::Stop, Action::Stop);
        m.item(app, ui, loaded, K::FrameStep, Action::FrameStep);
        ui.separator();

        m.pane(app, ui, loaded, K::PowerManagement, Pane::Power);
        m.pane(app, ui, loaded, K::DateAndTime, Pane::DateTime);
        ui.separator();

        let (limit, sync) = (app.i18n().s(K::LimitFramerate), app.i18n().s(K::AudioSync));
        ui.checkbox(&mut app.limit_framerate, limit);
        let has_audio = app.has_audio();
        ui.add_enabled(has_audio, egui::Checkbox::new(&mut app.audio_sync, sync))
            .on_disabled_hover_text(app.i18n().t(K::NoAudioDevice));
        ui.separator();

        m.item(app, ui, true, K::OpenSettings, Action::OpenSettings);
    });
    m.0
}
