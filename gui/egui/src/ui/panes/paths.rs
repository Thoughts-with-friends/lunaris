//! Where saves, savestates and cheats are kept.

use super::*;

pub(super) fn paths(app: &mut MelonEgui, ui: &mut egui::Ui) {
    ui.label(app.i18n().t(K::PathsExplained));
    ui.separator();
    // What each row does, gathered first: the buttons need `&mut app` and the
    // labels need to read the directories, which cannot both borrow at once.
    let mut asked = None;
    let mut reset = None;
    for setting in [PathSetting::Saves, PathSetting::States] {
        let dir = match setting {
            PathSetting::Saves => app.save_dir.clone(),
            PathSetting::States => app.state_dir.clone(),
        };
        let tr = app.i18n();
        ui.horizontal(|ui| {
            ui.label(tr.t(setting.label()));
            let shown =
                dir.as_ref().map_or_else(|| tr.s(K::BesideRom), |d| d.display().to_string());
            ui.add(egui::Label::new(egui::RichText::new(shown).monospace()).truncate());
        });
        ui.horizontal(|ui| {
            if ui.button(tr.t(setting.choose())).clicked() {
                asked = Some(setting);
            }
            if ui.add_enabled(dir.is_some(), egui::Button::new(tr.t(K::PathReset))).clicked() {
                reset = Some(setting);
            }
        });
        ui.separator();
    }
    if let Some(setting) = asked {
        app.ask_for_directory(setting);
    }
    if let Some(setting) = reset {
        match setting {
            PathSetting::Saves => app.save_dir = None,
            PathSetting::States => app.state_dir = None,
        }
    }

    ui.separator();
    ui.heading(app.i18n().t(K::PerInstanceDirs));
    ui.label(app.i18n().t(K::PerInstanceExplained));
    for instance in 1..=config::INSTANCE_COUNT {
        let dir = config::instance_dir(instance);
        ui.add(
            egui::Label::new(egui::RichText::new(dir.display().to_string()).monospace()).truncate(),
        );
        ui.horizontal_wrapped(|ui| {
            for kind in ["saves", "states", "cheats"] {
                ui.monospace(format!("{kind}/"))
                    .on_hover_text(dir.join(kind).display().to_string());
            }
        });
    }
    if ui.button(app.i18n().t(K::OpenInstancesFolder)).clicked() {
        app.reveal(&config::instances_dir());
    }
    ui.separator();
    ui.label(app.i18n().t(K::PathsNextCart));
}

/// Which directory a folder dialog was opened for.
///
/// The dialog is answered several repaints after the button was clicked, so
/// "which box did this belong to" has to be carried along with it rather than
/// inferred from what happens to be on screen when the answer arrives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum PathSetting {
    Saves,
    States,
}

impl PathSetting {
    /// Point the setting at `dir`.
    pub fn set(self, app: &mut MelonEgui, dir: std::path::PathBuf) {
        match self {
            Self::Saves => app.save_dir = Some(dir),
            Self::States => app.state_dir = Some(dir),
        }
    }

    /// The label the settings row is drawn under.
    const fn label(self) -> K {
        match self {
            Self::Saves => K::SaveFiles,
            Self::States => K::Savestates,
        }
    }

    /// The button that opens its folder dialog.
    const fn choose(self) -> K {
        match self {
            Self::Saves => K::ChooseSaveFolder,
            Self::States => K::ChooseStateFolder,
        }
    }
}
