//! How the front end itself looks and reads: theme, scale, and language.

use super::*;

pub(super) fn interface(app: &mut MelonEgui, ui: &mut egui::Ui) {
    if app.active_instance != 1 {
        let label = app.i18n().s(K::FollowMainLanguage);
        ui.checkbox(&mut app.follow_main_language, label);
    }
    language_picker(app, ui);
    ui.separator();
    let tr = app.translations.get(&app.language);
    app.font_note().show(ui).on_hover_text(tr.t(K::FontHint));
    ui.separator();
    let mut dark = app.dark_theme;
    if ui.checkbox(&mut dark, tr.t(K::DarkTheme)).changed() {
        app.set_theme(ui.ctx(), dark);
    }
    let tr = app.translations.get(&app.language);
    ui.separator();
    ui.add(
        egui::Slider::new(&mut app.ui_scale, 0.75..=2.0)
            .text(tr.t(K::UiScale))
            .custom_formatter(|value, _| format!("{value:.2}x")),
    );
    if ui.button(tr.t(K::ApplyUiScale)).clicked() {
        ui.ctx().set_zoom_factor(app.ui_scale);
    }
    ui.separator();
    // The background only: the DS screens stay opaque.
    let opacity = egui::Slider::new(
        &mut app.window_opacity,
        crate::app::OPACITY_MIN..=crate::app::OPACITY_MAX,
    )
    .text(tr.t(K::WindowOpacity))
    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0));
    if ui.add(opacity).on_hover_text(tr.t(K::WindowOpacityHint)).drag_stopped() {
        app.persist();
    }
    ui.separator();
    ui.checkbox(&mut app.view.show_osd, tr.t(K::ShowOsd));
}

/// Choose the language the UI is drawn in.
///
/// The English is built in; every other entry is a file in `locales/` beside
/// the executable, offered under its own name, which is how a language picker
/// has to read: someone looking for Japanese is looking for 日本語, not for a
/// word they may not read. See [`crate::i18n`].
pub(super) fn language_picker(app: &mut MelonEgui, ui: &mut egui::Ui) {
    use crate::i18n::{I18nKey, Translations};
    let mut chosen = None;
    let mut reload = false;
    ui.horizontal(|ui| {
        let tr = app.i18n();
        ui.label(tr.t(I18nKey::LanguageLabel));
        let name_of = |language: &crate::i18n::Language| {
            app.translations
                .locale(language)
                .map_or_else(|| language.to_string(), |locale| locale.name.clone())
        };
        // What the OS asks for, named, so the entry says what it will give.
        let system = tr.f(I18nKey::LanguageSystem, &[&name_of(&crate::i18n::Language::system())]);
        let current =
            if app.language.is_system() { system.clone() } else { name_of(&app.language) };
        egui::ComboBox::from_id_salt("language").selected_text(current).show_ui(ui, |ui| {
            if ui.selectable_label(app.language.is_system(), system).clicked() {
                chosen = Some(crate::i18n::Language::system());
            }
            for locale in app.translations.locales() {
                if ui.selectable_label(locale.id == app.language, &locale.name).clicked() {
                    chosen = Some(locale.id.clone());
                }
            }
        });
        reload = ui
            .button(tr.t(I18nKey::ReloadLocales))
            .on_hover_text(tr.t(I18nKey::ReloadLocalesHint))
            .clicked();
    });
    if reload {
        app.reload_translations();
    }
    if let Some(language) = chosen.filter(|language| *language != app.language) {
        if app.active_instance != 1 {
            app.follow_main_language = false;
        }
        app.set_language(&language);
        app.retranslate_idle_status();
        app.save_settings();
    }
    if ui
        .button(app.i18n().t(I18nKey::WriteTemplates))
        .on_hover_text(app.i18n().t(I18nKey::WriteTemplatesHint))
        .clicked()
    {
        match Translations::write_custom(&Translations::dir()) {
            Ok(path) => {
                let said = app.i18n().f(I18nKey::Wrote, &[&path.display()]);
                app.post_message(Severity::Success, said);
                app.reload_translations();
            }
            Err(error) => app.post_message(Severity::Error, error.to_string()),
        }
    }
    // A key the file lacks shows in English; saying how many is better than
    // leaving a half-translated screen to be noticed.
    if let Some(locale) = app.translations.locale(&app.language) {
        let all = I18nKey::ALL.len();
        if locale.translated < all {
            let said = app.i18n().f(I18nKey::TranslationCoverage, &[&locale.translated, &all]);
            ui.small(said);
        }
    }
}

pub(super) fn about(app: &MelonEgui, ui: &mut egui::Ui) {
    let tr = app.i18n();
    ui.label(crate::backend::APP_NAME);
    ui.label(tr.f(K::Version, &[&env!("CARGO_PKG_VERSION")]));
    ui.separator();
    ui.label(tr.t(K::AboutText));
    ui.separator();
    ui.label(tr.t(K::License));
}
