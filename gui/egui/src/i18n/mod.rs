//! The UI's text: English built in, every other language read from a file.
//!
//! # Where the text comes from
//!
//! Every translatable string is a variant of [`I18nKey`], declared with its
//! English in one `i18n_keys!` list, so the English costs no allocation and
//! cannot drift out of sync with the key list.
//!
//! Every other language is a JSON file in `locales/` beside the executable
//! (`locales/ja-JP.json`, …), read at startup and again when the picker's
//! reload button is pressed. The file's stem is the locale's id, its optional
//! `language_name` is what the picker shows, and every other field is a key's
//! snake-case name mapped to its text:
//!
//! ```json
//! { "language_name": "日本語", "file_label": "ファイル" }
//! ```
//!
//! # When a file is wrong
//!
//! A key the file omits shows its English, and a key it does not know is read
//! as [`I18nKey::Invalid`] and ignored, so a file from another version still
//! loads. A file that cannot be read or parsed is reported and left out of the
//! list, and a locale the settings name but `locales/` lacks is reported and
//! drawn in English. A translation must never stop the emulator starting.
//!
//! [`Translations::write_custom`] writes `locales/custom.json`, every key with
//! its English as the starting value, for someone starting a new translation.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use indexmap::IndexMap;
use snafu::ResultExt as _;

mod keys;
mod language;
mod map;

pub use keys::I18nKey;
pub use language::Language;
pub use map::{I18nMap, Translations, fill};

#[cfg(test)]
mod tests {
    use super::{I18nKey, I18nMap, Language, Translations};

    /// A scratch `locales/` directory, removed when dropped.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("lunaris-i18n-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The English must answer for every key, or part of the UI would be blank
    /// whatever language is picked.
    #[test]
    fn every_key_has_english() {
        for key in I18nKey::ALL {
            assert!(!key.eng().is_empty(), "{key:?} has no English");
        }
        assert!(!I18nKey::ALL.contains(&I18nKey::Invalid));
    }

    /// The shipped Japanese must load, name itself, and cover every key: it is
    /// the one translation this repository maintains.
    #[test]
    fn the_shipped_japanese_is_complete() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let (translations, errors) = Translations::scan(&dir);
        assert!(errors.is_empty(), "{errors:?}");
        let japanese = Language::from("ja-JP".to_owned());
        let locale = translations.locale(&japanese).expect("ja-JP is shipped");
        assert_eq!(locale.name, "日本語");
        let missing: Vec<_> = I18nKey::ALL.iter().filter(|key| !locale.map.has(**key)).collect();
        assert!(missing.is_empty(), "ja-JP.json lacks {missing:?}");
        assert_eq!(translations.get(&japanese).t(I18nKey::FileLabel), "ファイル");
        assert_eq!(translations.get(&Language::default()).t(I18nKey::FileLabel), "File");
    }

    /// A missing locale draws in English; a broken file is reported and not
    /// listed; a good one is listed under its own name.
    #[test]
    fn a_bad_or_missing_locale_falls_back_to_english() {
        let dir = Dir::new("fallback");
        std::fs::write(dir.0.join("xx.json"), r#"{"language_name": "X", "quit": "Q"}"#).unwrap();
        std::fs::write(dir.0.join("broken.json"), "{ not json").unwrap();
        std::fs::write(dir.0.join("notes.txt"), "ignored").unwrap();

        let (translations, errors) = Translations::scan(&dir.0);
        assert_eq!(errors.len(), 1, "{errors:?}");
        let ids: Vec<_> = translations.locales().iter().map(|it| it.id.as_str()).collect();
        assert_eq!(ids, ["en-US", "xx"]);

        let xx = Language::from("xx".to_owned());
        assert_eq!(translations.get(&xx).t(I18nKey::Quit), "Q");
        assert_eq!(translations.get(&xx).t(I18nKey::FileLabel), "File", "an omitted key");
        let gone = Language::from("broken".to_owned());
        assert_eq!(translations.get(&gone).t(I18nKey::Quit), I18nKey::Quit.eng());
        assert!(translations.locale(&gone).is_none());

        // An empty or absent directory is just English.
        let (only_english, errors) = Translations::scan(&dir.0.join("absent"));
        assert!(errors.is_empty());
        assert_eq!(only_english.locales().len(), 1);
    }

    /// The custom template is every key in English, reads back as a locale,
    /// and is never written over someone's work.
    #[test]
    fn the_custom_template_holds_every_english_string() {
        let dir = Dir::new("custom");
        let path = Translations::write_custom(&dir.0).unwrap();
        assert_eq!(path.file_name().unwrap(), "custom.json");
        let map = I18nMap::load(&path).unwrap();
        for key in I18nKey::ALL {
            assert_eq!(map.t(*key), key.eng());
            assert!(map.has(*key));
        }
        assert!(Translations::write_custom(&dir.0).is_err(), "an existing file is kept");

        let (translations, errors) = Translations::scan(&dir.0);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(translations.locale(&Language::from("custom".to_owned())).is_some());
    }

    /// `system` takes the OS's tag as it is, or its language, or the English.
    #[test]
    fn system_follows_the_os_language() {
        let dir = Dir::new("system");
        std::fs::write(dir.0.join("ja-JP.json"), r#"{"language_name": "日本語"}"#).unwrap();
        std::fs::write(dir.0.join("fr-FR.json"), r#"{"language_name": "Français"}"#).unwrap();
        let (translations, errors) = Translations::scan(&dir.0);
        assert!(errors.is_empty(), "{errors:?}");
        let best = |wanted: &[&str]| {
            let wanted = wanted.iter().map(|tag| (*tag).to_owned());
            Translations::best_match(translations.locales(), wanted).as_str().to_owned()
        };
        assert_eq!(best(&["ja-JP"]), "ja-JP");
        assert_eq!(best(&["ja"]), "ja-JP", "the language alone");
        assert_eq!(best(&["ja_JP.UTF-8"]), "ja-JP", "as POSIX spells it");
        assert_eq!(best(&["en-GB"]), "en-US");
        assert_eq!(best(&["de-DE", "fr-CA"]), "fr-FR", "the first the files speak");
        assert_eq!(best(&["de-DE"]), "en-US", "none: the English");
        assert_eq!(best(&[]), "en-US");

        // Whatever the OS of the test machine is, `system` lands on a locale.
        let system = Language::system();
        assert!(translations.locale(&system).is_some());
        assert!(!translations.resolve(&system).is_system());
    }

    /// Settings written before locales were files name the language in words.
    #[test]
    fn an_old_language_setting_still_reads() {
        let old: Language = serde_json::from_str(r#""japanese""#).unwrap();
        assert_eq!(old.as_str(), "ja-JP");
        let old: Language = serde_json::from_str(r#""english""#).unwrap();
        assert_eq!(old, Language::default());
        assert_eq!(serde_json::to_string(&old).unwrap(), r#""en-US""#);
    }

    /// Japanese moves the value; the template has to be able to follow it.
    #[test]
    fn placeholders_are_filled_by_position() {
        assert_eq!(super::fill("{1} から {0}", &[&"a", &3]), "3 から a");
        assert_eq!(super::fill("{0} and {0}", &[&"x"]), "x and x");
        assert_eq!(super::fill("left {1}", &[&"x"]), "left {1}", "an unfilled slot stays visible");
        assert_eq!(
            super::fill("{0} then {1}", &[&"C:/a{1}b", &"z"]),
            "C:/a{1}b then z",
            "a brace inside a value is the value's, not a placeholder"
        );
        assert_eq!(super::fill("{x} {} {0", &[&"v"]), "{x} {} {0", "non-slots pass through");
    }

    /// A file from another version must not stop the emulator starting, and an
    /// unknown key in it must not become visible text.
    #[test]
    fn an_unknown_key_deserialises_to_invalid() {
        let map: I18nMap =
            serde_json::from_str(r#"{"file_label": "書類", "no_such_key": "x"}"#).unwrap();
        assert_eq!(map.t(I18nKey::FileLabel), "書類");
        assert_eq!(map.t(I18nKey::Quit), I18nKey::Quit.eng());
        assert!(!map.has(I18nKey::Invalid));
    }
}
