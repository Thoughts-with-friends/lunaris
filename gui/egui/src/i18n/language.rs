//! Which translation the UI is drawn in.

/// Which translation the UI is drawn in: a locale's id, which is the stem of
/// its file in `locales/` (`ja-JP` for `locales/ja-JP.json`),
/// [`Language::ENGLISH`] for the built-in text, or [`Language::SYSTEM`] for
/// whichever of those the OS asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Language(String);

impl Language {
    /// The id of the built-in English, which no file is needed for.
    pub const ENGLISH: &'static str = "en-US";

    /// The id that follows the OS's language (see
    /// [`super::Translations::resolve`]). What a new settings file starts with.
    pub const SYSTEM: &'static str = "system";

    /// Follow the OS's language.
    #[must_use]
    pub fn system() -> Self {
        Self(Self::SYSTEM.to_owned())
    }

    /// The id, as the settings file and the locale's file name spell it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is the built-in English.
    #[must_use]
    pub fn is_english(&self) -> bool {
        self.0 == Self::ENGLISH
    }

    /// Whether this follows the OS's language.
    #[must_use]
    pub fn is_system(&self) -> bool {
        self.0 == Self::SYSTEM
    }
}

impl Default for Language {
    fn default() -> Self {
        Self(Self::ENGLISH.to_owned())
    }
}

impl From<String> for Language {
    /// Settings written before locales were files name the language in words;
    /// those two words still mean what they meant.
    fn from(id: String) -> Self {
        match id.as_str() {
            "english" | "" => Self::default(),
            "japanese" => Self("ja-JP".to_owned()),
            _ => Self(id),
        }
    }
}

impl From<Language> for String {
    fn from(language: Language) -> Self {
        language.0
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
