//! The settings dialog's pages (melonDS's Config menu dialogs).
//!
//! Each function takes `tr` from `app.translations` — the one field — rather
//! than calling `app.i18n()`, so the checkboxes can hold `&mut app.<setting>`
//! beside it.

use super::*;

/// System ▸ Console: DS or DSi, and the files a DSi starts from.
pub(super) fn console_settings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    let asked = section(ui, tr.t(K::ConsoleSection), |ui| console_type(ui, tr, &mut app.system));
    if let Some(file) = asked {
        app.ask_for_system_file(file);
    }
}

/// System ▸ SD cards: the DSi's own slot and the homebrew (DLDI) card.
pub(super) fn sd_cards(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    let system = &mut app.system;
    let dsi = section(ui, tr.t(K::ConsoleDsi), |ui| {
        if !system.dsi {
            ui.small(tr.t(K::SdDsiOnly));
        }
        let card = [SystemFile::SdImage, SystemFile::SdFolder];
        sd_card(ui, tr, system, card, (K::DsiSd, K::DsiSdHint))
    });
    let dldi = section(ui, tr.t(K::SdHomebrewSection), |ui| {
        let card = [SystemFile::DldiImage, SystemFile::DldiFolder];
        sd_card(ui, tr, system, card, (K::DsiSd, K::DldiSdHint))
    });
    if let Some(file) = dsi.or(dldi) {
        app.ask_for_system_file(file);
    }
}

/// Emulation ▸ Speed.
pub(super) fn emu_settings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    section(ui, tr.t(K::PacingSection), |ui| {
        ui.checkbox(&mut app.limit_framerate, tr.t(K::LimitFramerate))
            .on_hover_text(tr.t(K::LimitFramerateHint));
        ui.checkbox(&mut app.audio_sync, tr.t(K::AudioSync))
            .on_hover_text(tr.t(K::AudioSyncSpeedHint));
    });
    let title = tr.s(K::EmulationSpeed);
    section(ui, &title, |ui| emulation_speed(app, ui));
}

/// Emulation ▸ Advanced: the JIT and the GDB stub.
pub(super) fn advanced(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    if melon_core_api::JIT_AVAILABLE {
        section(ui, tr.t(K::CpuSection), |ui| {
            ui.checkbox(&mut app.jit, tr.t(K::EnableJit)).on_hover_text(tr.t(K::EnableJitHint));
            ui.add_enabled_ui(app.jit, |ui| {
                ui.indent("jit-options", |ui| {
                    ui.checkbox(&mut app.jit_fast_memory, tr.t(K::JitFastMemory))
                        .on_hover_text(tr.t(K::JitFastMemoryHint));
                });
            });
        });
    }
    section(ui, tr.t(K::GdbSection), |ui| gdb_stub(ui, tr, &mut app.system.gdb, app.jit));
}

/// melonDS's devtools page: the GDB stubs, which the JIT keeps off.
fn gdb_stub(
    ui: &mut egui::Ui,
    tr: &crate::i18n::I18nMap,
    gdb: &mut config::GdbSettings,
    jit: bool,
) {
    ui.add_enabled_ui(!jit || !melon_core_api::JIT_AVAILABLE, |ui| {
        ui.checkbox(&mut gdb.enabled, tr.t(K::EnableGdbStub))
            .on_hover_text(tr.t(K::EnableGdbStubHint));
        ui.add_enabled_ui(gdb.enabled, |ui| {
            egui::Grid::new("gdb-ports").num_columns(3).show(ui, |ui| {
                let cpus = [
                    (K::GdbPortArm9, &mut gdb.port_arm9, &mut gdb.arm9_break_on_startup),
                    (K::GdbPortArm7, &mut gdb.port_arm7, &mut gdb.arm7_break_on_startup),
                ];
                for (label, port, break_on_startup) in cpus {
                    ui.label(tr.t(label));
                    ui.add(egui::DragValue::new(port).range(1..=65535));
                    ui.checkbox(break_on_startup, tr.t(K::GdbBreakOnStartup))
                        .on_hover_text(tr.t(K::GdbBreakOnStartupHint));
                    ui.end_row();
                }
            });
        });
    });
}

/// One of the files the console starts from, as a file dialog was opened for
/// it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SystemFile {
    Bios9,
    Bios7,
    Firmware,
    Nand,
    SdImage,
    SdFolder,
    DldiImage,
    DldiFolder,
}

impl SystemFile {
    /// Where the setting keeps it.
    pub const fn slot(
        self,
        system: &mut config::SystemSettings,
    ) -> &mut Option<std::path::PathBuf> {
        match self {
            Self::Bios9 => &mut system.dsi_bios9,
            Self::Bios7 => &mut system.dsi_bios7,
            Self::Firmware => &mut system.dsi_firmware,
            Self::Nand => &mut system.dsi_nand,
            Self::SdImage => &mut system.dsi_sd.image,
            Self::SdFolder => &mut system.dsi_sd.folder,
            Self::DldiImage => &mut system.dldi.image,
            Self::DldiFolder => &mut system.dldi.folder,
        }
    }

    /// Whether it is a directory rather than a file.
    pub const fn is_folder(self) -> bool {
        matches!(self, Self::SdFolder | Self::DldiFolder)
    }

    /// Whether it is an SD card image, which is made if it is not there.
    pub const fn is_sd_image(self) -> bool {
        matches!(self, Self::SdImage | Self::DldiImage)
    }

    const fn label(self) -> K {
        match self {
            Self::Bios9 => K::DsiBios9,
            Self::Bios7 => K::DsiBios7,
            Self::Firmware => K::DsiFirmware,
            Self::Nand => K::DsiNand,
            Self::SdImage | Self::DldiImage => K::DsiSdImage,
            Self::SdFolder | Self::DldiFolder => K::DsiSdFolder,
        }
    }
}

/// melonDS's console type and its DSi settings; returns the file whose dialog
/// was asked for.
fn console_type(
    ui: &mut egui::Ui,
    tr: &crate::i18n::I18nMap,
    system: &mut config::SystemSettings,
) -> Option<SystemFile> {
    let mut asked = None;
    ui.horizontal(|ui| {
        ui.label(tr.t(K::ConsoleType));
        ui.radio_value(&mut system.dsi, false, tr.t(K::ConsoleDs));
        ui.radio_value(&mut system.dsi, true, tr.t(K::ConsoleDsi));
    });
    ui.small(tr.t(K::ConsoleNextBoot));
    if system.dsi {
        ui.indent("dsi-options", |ui| {
            ui.checkbox(&mut system.dsi_dsp_hle, tr.t(K::DsiDspHle))
                .on_hover_text(tr.t(K::DsiDspHleHint));
            ui.checkbox(&mut system.dsi_external_bios, tr.t(K::DsiExternalBios))
                .on_hover_text(tr.t(K::DsiExternalBiosHint));
            let mut files = vec![SystemFile::Nand];
            if system.dsi_external_bios {
                files.splice(0..0, [SystemFile::Bios9, SystemFile::Bios7, SystemFile::Firmware]);
            }
            asked = asked.or(system_files(ui, tr, system, &files));
        });
    }
    asked
}

/// One SD card's settings: `files` are its image and its folder.
fn sd_card(
    ui: &mut egui::Ui,
    tr: &crate::i18n::I18nMap,
    system: &mut config::SystemSettings,
    [image, folder]: [SystemFile; 2],
    (title, hint): (K, K),
) -> Option<SystemFile> {
    fn card(system: &mut config::SystemSettings, image: SystemFile) -> &mut config::SdCardSettings {
        if image == SystemFile::SdImage { &mut system.dsi_sd } else { &mut system.dldi }
    }
    ui.checkbox(&mut card(system, image).enabled, tr.t(title)).on_hover_text(tr.t(hint));
    if !card(system, image).enabled {
        return None;
    }
    let mut asked = None;
    ui.indent((title, "sd"), |ui| {
        let sd = card(system, image);
        ui.horizontal(|ui| {
            ui.label(tr.t(K::DsiSdSize));
            let size_name = |index: usize| match config::SD_SIZES.get(index) {
                Some(0) | None => tr.s(K::DsiSdSizeAuto),
                Some(bytes) => format!("{} MB", bytes >> 20),
            };
            egui::ComboBox::from_id_salt((title, "sd-size"))
                .selected_text(size_name(sd.size))
                .show_ui(ui, |ui| {
                    for index in 0..config::SD_SIZES.len() {
                        ui.selectable_value(&mut sd.size, index, size_name(index));
                    }
                });
            ui.checkbox(&mut sd.read_only, tr.t(K::DsiSdReadOnly));
        });
        ui.checkbox(&mut sd.folder_sync, tr.t(K::DsiSdFolderSync))
            .on_hover_text(tr.t(K::DsiSdFolderSyncHint));
        let files: &[SystemFile] = if sd.folder_sync { &[image, folder] } else { &[image] };
        asked = system_files(ui, tr, system, files);
    });
    asked
}

/// A row per file: its name, a button for its dialog and one to forget it.
fn system_files(
    ui: &mut egui::Ui,
    tr: &crate::i18n::I18nMap,
    system: &mut config::SystemSettings,
    files: &[SystemFile],
) -> Option<SystemFile> {
    let mut asked = None;
    egui::Grid::new(("system-files", files.first())).num_columns(3).spacing([8.0, 4.0]).show(
        ui,
        |ui| {
            for &file in files {
                let label = ui.label(tr.t(file.label()));
                if file == SystemFile::Nand {
                    label.on_hover_text(tr.t(K::DsiNandHint));
                }
                let slot = file.slot(system);
                let shown = slot.as_ref().map_or_else(
                    || tr.s(K::DsiFileUnset),
                    |path| {
                        path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
                    },
                );
                let text = egui::RichText::new(shown).monospace();
                let name = ui.add(egui::Label::new(text).truncate());
                if let Some(path) = slot.as_ref() {
                    name.on_hover_text(path.display().to_string());
                }
                ui.horizontal(|ui| {
                    if ui.button(tr.t(K::DsiChooseFile)).clicked() {
                        asked = Some(file);
                    }
                    if ui
                        .add_enabled(slot.is_some(), egui::Button::new(tr.t(K::PathReset)))
                        .clicked()
                    {
                        *slot = None;
                    }
                });
                ui.end_row();
            }
        },
    );
    asked
}

/// The Emu settings pane's speed control.
///
/// The same setting the pad's left-stick click steps through, so the slider
/// moves when the pad is clicked and vice versa -- there is one value, and both
/// are views of it. See [`crate::speed`].
fn emulation_speed(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    let mut speed = app.speed;
    let slider = egui::Slider::new(&mut speed, crate::speed::MIN..=crate::speed::MAX)
        .step_by(0.05)
        .text(tr.t(K::Speed))
        .custom_formatter(|v, _| crate::speed::label(v as f32));
    if ui.add(slider).changed() {
        app.set_speed(speed);
    }

    // The steps the pad cycles through, offered as buttons so the two controls
    // cannot disagree about what a "step" is.
    ui.horizontal_wrapped(|ui| {
        for step in crate::speed::STEPS {
            let selected = (app.speed - step).abs() < 0.001;
            if ui.selectable_label(selected, crate::speed::label(step)).clicked() {
                app.set_speed(step);
            }
        }
    });

    let tr = app.translations.get(&app.language);
    if app.speed_locked() {
        ui.colored_label(Severity::Warn.color(ui.visuals().dark_mode), tr.t(K::SpeedHeld));
    }
    ui.label(tr.t(K::SpeedExplained));
}

/// System ▸ Names.
pub(super) fn names(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    let mut changed_instances = Vec::new();
    section(ui, tr.t(K::NamesSection), |ui| {
        egui::Grid::new("console-names").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(tr.t(K::DsUsername));
            username_field(ui, &mut app.username);
            ui.end_row();
            // The first console's window names the others too, so every
            // console's name can be set before any of them is launched.
            if app.active_instance == 1 {
                for instance in &mut app.instances {
                    ui.label(tr.f(K::InstanceUsername, &[&instance.id]));
                    if username_field(ui, &mut instance.settings.username) {
                        changed_instances.push(instance.id);
                    }
                    ui.end_row();
                }
            }
            ui.label(tr.t(K::LanPlayerName));
            ui.add(egui::TextEdit::singleline(&mut app.lan_player_name).desired_width(NAME_WIDTH));
            ui.end_row();
        });
        ui.small(tr.t(K::UsernameHint));
    });
    for id in changed_instances {
        if let Some(instance) = app.instance(id) {
            instance.settings.save_for(id);
        }
    }
}

/// Interface ▸ Window.
pub(super) fn preferences(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    section(ui, tr.t(K::WindowSection), |ui| {
        ui.checkbox(&mut app.pause_when_unfocused, tr.t(K::PauseUnfocused));
        ui.checkbox(&mut app.confirm_on_quit, tr.t(K::ConfirmQuit));
    });
    section(ui, tr.t(K::SettingsWrittenTo), |ui| {
        ui.monospace(config::instance_dir(app.active_instance).display().to_string());
    });
}

/// How wide a name box is: room for the longest name without scrolling.
const NAME_WIDTH: f32 = 260.0;

fn username_field(ui: &mut egui::Ui, name: &mut String) -> bool {
    let response = ui.add(
        egui::TextEdit::singleline(name)
            .hint_text(melon_core_api::DEFAULT_USERNAME)
            .desired_width(NAME_WIDTH),
    );
    if response.changed() {
        name.truncate(melon_core_api::nickname_prefix(name).len());
    }
    response.changed()
}

/// A titled group box: how every page bundles the settings that belong
/// together, so a page reads as a few blocks rather than one long column.
pub(super) fn section<R>(
    ui: &mut egui::Ui,
    title: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let inner = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong(title);
            ui.add_space(2.0);
            add(ui)
        })
        .inner;
    ui.add_space(6.0);
    inner
}

/// melonDS's Video settings dialog, control for control, one heading per
/// function below. The OpenGL choices are disabled (reason on hover) when no
/// usable GL context could be bound; see [`crate::video`].
pub(super) fn video_settings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    // A Remote Desktop client draws no 3D: the host's pictures arrive
    // finished, so only the 2D upscaling below changes what it shows.
    let client = app.mode == crate::app::Mode::RemoteClient;
    if client {
        let tr = app.translations.get(&app.language);
        ui.colored_label(
            Severity::Warn.color(ui.visuals().dark_mode),
            tr.t(K::RdNoInternalResolution),
        );
    }
    ui.add_enabled_ui(!client, |ui| {
        renderer_choice(app, ui);
        ui.separator();
        opengl_options(app, ui);
    });
    ui.separator();
    upscaling_2d(app, ui);
    ui.separator();
    display_scale(app, ui);
    ui.separator();
    display(app, ui);
    ui.separator();
    compositing(app, ui);
    ui.separator();
    aspect_ratio(app, ui);
}

/// The 3D renderer, and the software one's threading.
fn renderer_choice(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let gl_ok = app.gl_available();
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::Renderer3d));
    let compute_ok = gl_ok && melon_core_api::gl_supports_compute();
    for renderer in Renderer::ALL {
        let available = match renderer {
            Renderer::Software => true,
            Renderer::OpenGl => gl_ok,
            Renderer::Compute => compute_ok,
        };
        let button = ui.add_enabled(
            available,
            egui::RadioButton::new(app.video.renderer == renderer, renderer.label(tr)),
        );
        if available && button.clicked() {
            app.video.renderer = renderer;
        }
        if !available {
            // Why an OpenGL renderer cannot be selected on this machine, or
            // why the compute one in particular cannot.
            button.on_disabled_hover_text(tr.t(if gl_ok { K::NoCompute } else { K::NoGl }));
        }
    }
    // Threading is the software 3D rasteriser's own setting, so it is offered
    // with that renderer selected and no other.
    ui.add_enabled_ui(app.video.renderer == Renderer::Software, |ui| {
        ui.checkbox(&mut app.video.threaded_software, tr.t(K::ThreadedSoftware))
            .on_hover_text(tr.t(K::ThreadedSoftwareHint));
    });
}

/// The OpenGL renderers' own options (internal resolution etc.).
fn opengl_options(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let gl_ok = app.gl_available();
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::OpenGlOptions));
    let on_gl = app.video.renderer.is_gl() && gl_ok;
    ui.add_enabled_ui(on_gl, |ui| {
        let mut scale = app.video.scale();
        egui::ComboBox::new("internal-resolution", tr.t(K::InternalResolution))
            .selected_text(format!("{scale}x  ({} x {})", 256 * scale, 192 * scale))
            .show_ui(ui, |ui| {
                for choice in 1..=16u32 {
                    ui.selectable_value(
                        &mut scale,
                        choice,
                        format!("{choice}x  ({} x {})", 256 * choice, 192 * choice),
                    );
                }
            });
        if scale != app.video.internal_scale {
            app.video.internal_scale = scale;
        }
    });
    if !on_gl {
        ui.label(tr.t(K::SelectGlForResolution));
    }
    ui.label(tr.t(K::InternalResolutionExplained));
    // Each of these belongs to one of the two OpenGL renderers, exactly as in
    // melonDS: the core ignores the one its renderer has no use for, and this
    // says which is which instead of letting a dead checkbox look live.
    ui.add_enabled_ui(app.video.renderer == Renderer::OpenGl && gl_ok, |ui| {
        ui.checkbox(&mut app.video.better_polygons, tr.t(K::BetterPolygons))
            .on_hover_text(tr.t(K::BetterPolygonsHint));
    });
    ui.add_enabled_ui(app.video.renderer == Renderer::Compute && gl_ok, |ui| {
        ui.checkbox(&mut app.video.hires_coordinates, tr.t(K::HiresCoordinates))
            .on_hover_text(tr.t(K::HiresCoordinatesHint));
    });
    disabled_checkbox(ui, tr.t(K::GlDisplay), tr.t(K::GlDisplayHint));
}

/// xBRZ for the 2D layers, and which route applies it.
fn upscaling_2d(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::Upscaling2d));
    // The one setting here that can improve a 2D layer: those come from tiles
    // at 256x192 whatever the renderer does, so the internal resolution above
    // cannot touch them.
    ui.horizontal(|ui| {
        for method in upscale::Method::ALL {
            ui.selectable_value(&mut app.video.upscale, method, method.label(tr));
        }
    });
    let mut factor = app.video.upscale_factor();
    let slider = egui::Slider::new(&mut factor, upscale::MIN_FACTOR..=upscale::MAX_FACTOR)
        .text(tr.t(K::Factor))
        .custom_formatter(|v, _| format!("{v}x"));
    let on = app.video.upscale != upscale::Method::None;
    if ui.add_enabled(on, slider).changed() {
        app.video.upscale_factor = factor;
    }
    ui.label(tr.t(K::XbrzExplained));

    if on {
        // Which of the two routes is in use is worth saying: the setting is
        // shared, but what it does — and what it costs — is not.
        if app.video.renderer == Renderer::Software {
            ui.label(tr.f(K::XbrzSoftwareRoute, &[&factor]));
        } else {
            ui.label(tr.t(K::XbrzGlRoute));
            let size = format!("{}x{}", crate::gl_screen::DS_WIDTH, crate::gl_screen::DS_HEIGHT);
            ui.label(tr.f(K::XbrzGlCost, &[&size]));
        }
    }
}

/// Draw at a fixed magnification instead of fitting the window.
fn display_scale(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::DisplayScale));
    // `None` means "fit the window", which is the default and what the Screen
    // size menu entries assume.
    let mut fixed = app.view.display_scale.is_some();
    if ui.checkbox(&mut fixed, tr.t(K::FixedScale)).changed() {
        app.view.display_scale = fixed.then_some(2.0);
    }
    let mut scale = app.view.display_scale.unwrap_or(2.0);
    let slider = egui::Slider::new(&mut scale, 1.0..=8.0)
        .step_by(0.25)
        .text(tr.t(K::Scale))
        .custom_formatter(|v, _| format!("{v:.2}x"));
    if ui.add_enabled(fixed, slider).changed() {
        app.view.display_scale = Some(scale);
    }
    if fixed {
        let (w, h) = (
            (melon_core_api::SCREEN_WIDTH as f32 * scale).round() as u32,
            (melon_core_api::SCREEN_HEIGHT as f32 * scale).round() as u32,
        );
        ui.label(tr.f(K::EachScreenDrawnAt, &[&w, &h]));
        ui.label(tr.t(K::LargerCrops));
    } else {
        ui.label(tr.t(K::FittingWindow));
    }
}

/// The View menu's layout controls, together with the per-screen options.
pub(super) fn screen_settings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    use crate::ui::view::{Rotation, SCREEN_GAPS, ScreenLayout, ScreenSizing};

    let tr = app.translations.get(&app.language);
    ui.horizontal_wrapped(|ui| {
        ui.label(tr.t(K::ScreenSize));
        for scale in 1..=4 {
            if ui.button(format!("{scale}x")).clicked() {
                app.resize_for_scale(ui.ctx(), scale as f32);
            }
        }
    });
    let view = &mut app.view;
    egui::Grid::new("screen-layout").show(ui, |ui| {
        ui.label(tr.t(K::ScreenLayout));
        egui::ComboBox::from_id_salt("layout").selected_text(view.layout.label(tr)).show_ui(
            ui,
            |ui| {
                for layout in ScreenLayout::ALL {
                    ui.selectable_value(&mut view.layout, layout, layout.label(tr));
                }
            },
        );
        ui.end_row();
        ui.label(tr.t(K::ScreenSizing));
        egui::ComboBox::from_id_salt("sizing").selected_text(view.sizing.label(tr)).show_ui(
            ui,
            |ui| {
                for sizing in ScreenSizing::ALL {
                    ui.selectable_value(&mut view.sizing, sizing, sizing.label(tr));
                }
            },
        );
        ui.end_row();
        ui.label(tr.t(K::ScreenRotation));
        egui::ComboBox::from_id_salt("rotation")
            .selected_text(format!("{}°", view.rotation.degrees()))
            .show_ui(ui, |ui| {
                for rotation in Rotation::ALL {
                    ui.selectable_value(
                        &mut view.rotation,
                        rotation,
                        format!("{}°", rotation.degrees()),
                    );
                }
            });
        ui.end_row();
        ui.label(tr.t(K::ScreenGap));
        egui::ComboBox::from_id_salt("gap").selected_text(format!("{} px", view.gap)).show_ui(
            ui,
            |ui| {
                for gap in SCREEN_GAPS {
                    ui.selectable_value(&mut view.gap, gap, format!("{gap} px"));
                }
            },
        );
        ui.end_row();
    });
    ui.checkbox(&mut view.swap, tr.t(K::SwapScreens));
    ui.checkbox(&mut view.integer_scaling, tr.t(K::IntegerScaling));
    ui.checkbox(&mut view.show_osd, tr.t(K::ShowOsd));
    ui.checkbox(&mut view.show_fps, tr.t(K::ShowFps));
    ui.separator();
    display_scale(app, ui);
    ui.separator();
    aspect_ratio(app, ui);
    ui.separator();
    display(app, ui);
}

/// VSync and screen filtering.
fn display(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::Display));
    ui.checkbox(&mut app.video.vsync, "VSync").on_hover_text(tr.t(K::VsyncHint));
    ui.checkbox(&mut app.view.filtering, tr.t(K::ScreenFiltering))
        .on_hover_text(tr.t(K::ScreenFilteringHint));
}

/// "Render frames" and skipping hidden screens.
fn compositing(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::Compositing));
    ui.checkbox(&mut app.video.render, tr.t(K::RenderFrames))
        .on_hover_text(tr.t(K::RenderFramesHint));
    ui.checkbox(&mut app.video.skip_hidden_screens, tr.t(K::SkipHiddenScreens))
        .on_hover_text(tr.t(K::SkipHiddenScreensHint));
}

/// Per-screen aspect ratio.
fn aspect_ratio(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let tr = app.translations.get(&app.language);
    ui.heading(tr.t(K::AspectRatio));
    egui::Grid::new("video-aspect").show(ui, |ui| {
        // The id is the fixed English name, not the label: a language switch
        // must not turn the combo box into a different widget.
        for (id, label, aspect) in [
            ("Top", K::TopScreen, &mut app.view.aspect_top),
            ("Bottom", K::BottomScreen, &mut app.view.aspect_bottom),
        ] {
            ui.label(tr.t(label));
            egui::ComboBox::from_id_salt(id).selected_text(aspect.label(tr)).show_ui(ui, |ui| {
                for choice in AspectRatio::ALL {
                    ui.selectable_value(aspect, choice, choice.label(tr));
                }
            });
            ui.end_row();
        }
    });
}

pub(super) fn audio_settings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    use crate::file::settings::AudioOutput;

    // Listed once and kept, since asking the system is slow; Refresh asks
    // again (a device plugged in since).
    let devices_id = egui::Id::unique("lunaris-audio-devices");
    let devices: Vec<String> = ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_insert_with(devices_id, crate::audio::output_devices).clone()
    });

    let tr = app.translations.get(&app.language);
    let mut output = app.audio_output.clone();
    let mut refresh = false;
    section(ui, tr.t(K::AudioOutputSection), |ui| {
        ui.horizontal(|ui| {
            ui.label(tr.t(K::AudioDevice));
            let label = |output: &AudioOutput| match output {
                AudioOutput::Default => tr.s(K::AudioDefaultDevice),
                AudioOutput::Off => tr.s(K::AudioOffChoice),
                AudioOutput::Device(name) if devices.contains(name) => name.clone(),
                AudioOutput::Device(name) => tr.f(K::NotConnected, &[name]),
            };
            egui::ComboBox::from_id_salt("audio-device")
                .width(280.0)
                .selected_text(label(&output))
                .show_ui(ui, |ui| {
                    let mut choices = vec![AudioOutput::Default];
                    choices.extend(devices.iter().cloned().map(AudioOutput::Device));
                    if let AudioOutput::Device(name) = &output
                        && !devices.contains(name)
                    {
                        choices.push(output.clone());
                    }
                    choices.push(AudioOutput::Off);
                    for choice in choices {
                        let text = label(&choice);
                        ui.selectable_value(&mut output, choice, text);
                    }
                });
            refresh = ui.button(tr.t(K::Refresh)).clicked();
        });
    });
    if refresh {
        ui.ctx().data_mut(|d| d.remove::<Vec<String>>(devices_id));
        // A device that failed to open may be back.
        app.audio_opened = None;
    }
    if output != app.audio_output {
        app.audio_output = output;
        app.ensure_audio();
        app.save_settings();
    }
    app.audio_status().show(ui);
    ui.add_space(6.0);

    let tr = app.translations.get(&app.language);
    let has_audio = app.has_audio();
    let mut volume = app.volume();
    let mut changed = false;
    section(ui, tr.t(K::Volume), |ui| {
        // Past 100% is a boost rather than a normalisation: the DS's own mix
        // sits some way below full scale, so unity is quieter than most other
        // things on the desktop. Loud material will clip up here.
        let slider = egui::Slider::new(&mut volume, 0.0..=2.0)
            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0));
        changed = ui.add(slider).changed();
        if volume > 1.0 {
            ui.label(tr.t(K::VolumeBoost));
        }
        ui.add_enabled(has_audio, egui::Checkbox::new(&mut app.audio_sync, tr.t(K::AudioSync)))
            .on_hover_text(tr.t(K::AudioSyncHint));
    });
    if changed {
        app.set_volume(volume);
    }

    let tr = app.translations.get(&app.language);
    section(ui, tr.t(K::Microphone), |ui| {
        crate::ui::status::mic_level_slider(ui, &mut app.mic_level, tr.t(K::MicWhiteNoise))
            .on_hover_text(tr.t(K::MicWhiteNoiseHint));
    });
    ui.weak(tr.f(K::SourceRate, &[&crate::audio::SPU_SAMPLE_RATE]));
}

/// melonDS's Input dialog: which devices drive this console, then one row
/// per DS button with a keyboard, a controller-button and a stick column, and
/// a click to rebind.
///
/// # How rebinding works
///
/// Clicking a cell arms it; the next key — or the next pad button, or stick
/// push — becomes the binding. While a cell is armed the app stops handing key
/// presses to the console (see `MelonEgui::listening`), so binding `Start` does
/// not also press Start. `Escape` cancels and right-clicking a cell clears it,
/// which is the only way to leave a button deliberately unbound.
pub(super) fn input(app: &mut MelonEgui, ui: &mut egui::Ui) {
    devices(app, ui);
    bindings(app, ui);
}

/// Which keyboard and controller drive this console.
fn devices(app: &mut MelonEgui, ui: &mut egui::Ui) {
    use crate::pad::PadChoice;

    let connected = app.connected_pads();
    let instance = app.active_instance;
    let auto = app.pads.resolved(&PadChoice::Auto, instance).map(str::to_owned);
    let error = app.pads.error().map(str::to_owned);
    let tr = app.translations.get(&app.language);
    let mut changed = false;
    let mut redetect = false;
    section(ui, tr.t(K::InputDevices), |ui| {
        changed |= ui.checkbox(&mut app.keyboard_enabled, tr.t(K::UseKeyboard)).changed();
        changed |= ui.checkbox(&mut app.pad_enabled, tr.t(K::UseController)).changed();
        ui.add_enabled_ui(app.pad_enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr.t(K::Controller));
                let label = |choice: &PadChoice| match choice {
                    PadChoice::None => tr.s(K::PadNone),
                    PadChoice::Auto => {
                        let now = auto.clone().unwrap_or_else(|| tr.s(K::PadNoneConnected));
                        tr.f(K::PadAuto, &[&instance, &now])
                    }
                    PadChoice::Named(name) if connected.contains(name) => name.clone(),
                    PadChoice::Named(name) => tr.f(K::NotConnected, &[name]),
                };
                let mut choice = app.pad_choice.clone();
                egui::ComboBox::from_id_salt("pad-choice")
                    .width(280.0)
                    .selected_text(label(&choice))
                    .show_ui(ui, |ui| {
                        let mut choices = vec![PadChoice::Auto];
                        choices.extend(connected.iter().cloned().map(PadChoice::Named));
                        if let PadChoice::Named(name) = &choice
                            && !connected.contains(name)
                        {
                            choices.push(choice.clone());
                        }
                        choices.push(PadChoice::None);
                        for option in choices {
                            let text = label(&option);
                            ui.selectable_value(&mut choice, option, text);
                        }
                    });
                if choice != app.pad_choice {
                    app.pad_choice = choice;
                    changed = true;
                }
                redetect = ui.button(tr.t(K::Redetect)).clicked();
            });
        });
        ui.add_space(4.0);
        match (&error, connected.is_empty()) {
            (Some(error), _) => {
                ui.label(tr.f(K::NoControllerSupport, &[error]));
            }
            (None, true) => {
                ui.label(tr.t(K::NoControllers));
            }
            (None, false) => {
                for (n, pad) in connected.iter().enumerate() {
                    ui.label(format!("#{}  {pad}", n.saturating_add(1)));
                }
            }
        }
    });
    if redetect {
        app.pads.redetect();
    }
    if changed {
        app.save_settings();
    }
}

/// The DS buttons and what each is bound to, and the presets.
///
/// One row per DS button, its chords in a line PPSSPP-style: click one to
/// record over it, `×` (or a right-click) takes it off, `+` records another.
fn bindings(app: &mut MelonEgui, ui: &mut egui::Ui) {
    use crate::bindings::{DsInput, Target};

    // Collected first and applied after the grid: the closures below borrow
    // `app` for the whole of it.
    let mut arm: Option<(DsInput, Target)> = None;
    let mut remove: Option<(DsInput, usize)> = None;
    let listening = app.listening;
    let tr = app.translations.get(&app.language);
    let recording = if app.capture.parts().is_empty() {
        tr.s(K::PressKey)
    } else {
        let labels: Vec<&str> = app.capture.parts().iter().map(|part| part.label()).collect();
        labels.join(" + ")
    };

    section(ui, tr.t(K::ButtonsSection), |ui| {
        egui::Grid::new("bindings").striped(true).num_columns(2).show(ui, |ui| {
            for input in DsInput::ALL {
                let binding = app.bindings.get(input);
                ui.label(input.label(tr));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for n in 0..binding.chords.len() {
                        let armed = listening == Some((input, Target::Replace(n)));
                        let text = if armed { recording.clone() } else { binding.label(n) };
                        let chip = ui
                            .add(
                                egui::Button::new(text)
                                    .selected(armed)
                                    .min_size(egui::vec2(64.0, 20.0)),
                            )
                            .on_hover_text(tr.t(K::RebindHint));
                        if chip.clicked() {
                            arm = Some((input, Target::Replace(n)));
                        }
                        let cross = ui.small_button("×").on_hover_text(tr.t(K::RemoveBinding));
                        if cross.clicked() || chip.secondary_clicked() {
                            remove = Some((input, n));
                        }
                        ui.add_space(6.0);
                    }
                    if listening == Some((input, Target::Add)) {
                        ui.add(egui::Button::new(recording.as_str()).selected(true));
                    } else if ui.small_button("+").on_hover_text(tr.t(K::AddBinding)).clicked() {
                        arm = Some((input, Target::Add));
                    }
                });
                ui.end_row();
            }

            ui.label(tr.t(K::Touch));
            ui.monospace(tr.t(K::TouchHow));
            ui.end_row();
        });
        if listening.is_some() {
            ui.label(tr.t(K::WaitingForPress));
        }
        ui.label(tr.t(K::StickExplained));
    });

    if let Some(armed) = arm {
        app.listening = Some(armed);
        app.capture.reset();
    }
    if let Some((input, n)) = remove {
        app.bindings.remove(input, n);
        app.listening = None;
        app.save_settings();
    }

    presets(app, ui);
}

/// Swap in a whole map at once, or keep the current one under a name: one
/// file each in the instance's `keybinding_presets` folder.
fn presets(app: &mut MelonEgui, ui: &mut egui::Ui) {
    let instance = app.active_instance;
    if app.binding_presets_of != instance {
        app.binding_presets = crate::bindings::load_presets(instance);
        app.binding_presets_of = instance;
    }
    let tr = app.translations.get(&app.language);
    let builtin = crate::bindings::builtin_presets();
    let mut apply: Option<crate::bindings::Bindings> = None;
    let mut delete: Option<String> = None;
    let mut save = false;

    section(ui, tr.t(K::Presets), |ui| {
        egui::ComboBox::from_id_salt("binding-presets")
            .selected_text(tr.t(K::PresetChoose))
            .width(260.0)
            .show_ui(ui, |ui| {
                for (key, bindings) in &builtin {
                    let current = *bindings == app.bindings;
                    if ui.selectable_label(current, tr.t(*key)).clicked() {
                        apply = Some(bindings.clone());
                    }
                }
                if !app.binding_presets.is_empty() {
                    ui.separator();
                }
                for preset in &app.binding_presets {
                    let current = preset.bindings == app.bindings;
                    if ui.selectable_label(current, &preset.name).clicked() {
                        apply = Some(preset.bindings.clone());
                    }
                }
            });
        ui.horizontal(|ui| {
            ui.label(tr.t(K::PresetName));
            let field =
                ui.add(egui::TextEdit::singleline(&mut app.preset_name).desired_width(160.0));
            let named = !app.preset_name.trim().is_empty();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            save = ui.add_enabled(named, egui::Button::new(tr.t(K::SavePreset))).clicked()
                || (named && enter);
        });
        for preset in &app.binding_presets {
            ui.horizontal(|ui| {
                ui.label(&preset.name);
                if ui.small_button(tr.t(K::DeletePreset)).clicked() {
                    delete = Some(preset.name.clone());
                }
            });
        }
    });

    if let Some(bindings) = apply {
        app.bindings = bindings;
        app.listening = None;
        app.save_settings();
    }
    if save {
        let name = app.preset_name.trim().to_owned();
        let preset = crate::bindings::Preset { name, bindings: app.bindings.clone() };
        crate::bindings::save_preset(instance, &preset);
        app.preset_name.clear();
        app.binding_presets = crate::bindings::load_presets(instance);
    }
    if let Some(name) = delete {
        crate::bindings::delete_preset(instance, &name);
        app.binding_presets = crate::bindings::load_presets(instance);
    }
}
