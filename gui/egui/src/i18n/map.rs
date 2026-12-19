//! The strings themselves: the built-in English, and the locale files that
//! translate it.

use super::*;

/// The text the UI draws, for one language.
///
/// Always complete: a locale file is laid over the English, so [`I18nMap::t`]
/// never has to fall back at draw time.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct I18nMap {
    /// What the language picker calls this locale, in that language: someone
    /// looking for Japanese is looking for 日本語, not for a word they may not
    /// read. Absent, the file's stem stands in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) language_name: Option<String>,
    #[serde(flatten)]
    pub(crate) strings: IndexMap<I18nKey, Cow<'static, str>>,
}

impl I18nMap {
    /// The complete built-in English.
    #[must_use]
    pub fn english() -> Self {
        let strings = I18nKey::ALL.iter().map(|key| (*key, Cow::Borrowed(key.eng()))).collect();
        Self { language_name: Some("English".to_owned()), strings }
    }

    /// Translate `key`, falling back to the built-in English for a key the map
    /// lacks.
    #[must_use]
    pub fn t(&self, key: I18nKey) -> &str {
        self.strings.get(&key).map_or_else(|| key.eng(), AsRef::as_ref)
    }

    /// Whether the map has its own text for `key`.
    #[cfg(test)]
    #[must_use]
    pub fn has(&self, key: I18nKey) -> bool {
        key != I18nKey::Invalid && self.strings.contains_key(&key)
    }

    /// Translate `key` into an owned string, for the many call sites that
    /// build a label with [`format!`] and cannot hold a borrow of `self` while
    /// they also borrow it mutably.
    #[must_use]
    pub fn s(&self, key: I18nKey) -> String {
        self.t(key).to_owned()
    }

    /// Translate `key` and fill its `{0}`, `{1}`, … placeholders with `args`.
    ///
    /// Positional rather than `format!`, because the template is data — a
    /// locale file — and because Japanese puts the values in a different place
    /// in the sentence than English does, which concatenating a translated
    /// prefix onto a value cannot express.
    #[must_use]
    pub fn f(&self, key: I18nKey, args: &[&dyn std::fmt::Display]) -> String {
        fill(self.t(key), args)
    }

    /// Load `path` as a locale file, exactly as written: keys it omits are
    /// absent, and an unknown key is dropped.
    ///
    /// # Errors
    /// If the file cannot be read or is not a JSON object of strings.
    pub fn load<P>(path: P) -> Result<Self, Error>
    where
        P: AsRef<Path>,
    {
        let path = path.as_ref();
        let content = std::fs::read_to_string(path).with_context(|_| ReadFileSnafu { path })?;
        let mut map: Self =
            serde_json::from_str(&content).with_context(|_| ParseJsonSnafu { path })?;
        map.strings.shift_remove(&I18nKey::Invalid);
        Ok(map)
    }
}

/// Replace each `{n}` in `template` with `args[n]`.
///
/// A placeholder with no matching argument is left as written, so a template
/// from an override file with one placeholder too many shows the slip instead
/// of panicking.
///
/// One pass over the template, copying each argument through untouched: a
/// value that itself contains `{1}` — a path, a user's cheat name — must not be
/// mistaken for a placeholder.
#[must_use]
pub fn fill(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let slot = after
            .find('}')
            .and_then(|close| Some((after[..close].parse::<usize>().ok()?, close)))
            .and_then(|(index, close)| Some((args.get(index)?, close)));
        match slot {
            Some((arg, close)) => {
                out.push_str(&arg.to_string());
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// One language the picker offers.
#[derive(Debug)]
pub struct Locale {
    /// The id the settings store.
    pub id: Language,
    /// What the picker shows.
    pub name: String,
    /// The text, complete: the file over the English.
    pub map: I18nMap,
    /// How many keys the file itself translates.
    pub translated: usize,
}

/// Every language `locales/` holds, read once, with the English first.
///
/// # Why they are all loaded up front
///
/// The two consoles have settings of their own, and may be set to different
/// languages. The front end applies each console's settings as it draws that
/// console's window, so a language switch happens *twice per repaint* whenever
/// the second window is open. Reading a file that often would be absurd;
/// reading the directory once and looking up is not.
#[derive(Debug)]
pub struct Translations {
    /// Never empty: the English is always the first.
    locales: Vec<Locale>,
    /// The locale [`Language::SYSTEM`] stands for: the best of `locales` for
    /// the languages the OS asks for, or the English.
    system: Language,
    /// What the last scan could not read, said once and then taken.
    problems: Vec<Error>,
}

impl Default for Translations {
    fn default() -> Self {
        Self::load()
    }
}

impl Translations {
    /// Where the locale files live: `locales/` beside the executable, or the
    /// workspace root's for a build inside `target/`.
    #[must_use]
    pub fn dir() -> PathBuf {
        crate::file::settings::app_root().join("locales")
    }

    /// Read [`Self::dir`]. What cannot be read waits in
    /// [`Self::take_problems`] to be reported.
    #[must_use]
    pub fn load() -> Self {
        let (mut translations, problems) = Self::scan(&Self::dir());
        translations.problems = problems;
        translations
    }

    /// Read every `*.json` in `dir`, in name order, after the English.
    ///
    /// A file that cannot be read is returned as an error and left out; a
    /// directory that does not exist is no error, only no translations.
    #[must_use]
    pub fn scan(dir: &Path) -> (Self, Vec<Error>) {
        let english = Locale {
            id: Language::default(),
            name: "English".to_owned(),
            map: I18nMap::english(),
            translated: I18nKey::ALL.len(),
        };
        let mut locales = vec![english];
        let mut problems = Vec::new();
        let mut paths: Vec<PathBuf> = match std::fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => {
                problems.push(Error::ReadFile { path: dir.to_path_buf(), source });
                Vec::new()
            }
        };
        paths.sort();
        for path in paths {
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
            let id = Language::from(stem.to_owned());
            if id.is_english() {
                // The English is built in; a file of that name would shadow it
                // with something the picker could no longer tell apart.
                continue;
            }
            match I18nMap::load(&path) {
                Ok(file) => {
                    let translated = file.strings.len();
                    let name = file.language_name.clone().unwrap_or_else(|| stem.to_owned());
                    let mut map = I18nMap::english();
                    map.language_name = file.language_name;
                    // Key by key rather than replacing the map: a file that
                    // omits a key must not blank it.
                    map.strings.extend(file.strings);
                    locales.push(Locale { id, name, map, translated });
                }
                Err(error) => problems.push(error),
            }
        }
        let system = Self::best_match(&locales, sys_locale::get_locales());
        (Self { locales, system, problems: Vec::new() }, problems)
    }

    /// The first of `wanted` (BCP 47 tags such as `ja-JP`, best first, as the
    /// OS lists them) that one of `locales` speaks: the same tag if there is
    /// one, otherwise the same language (`ja` for `ja-JP`, `en-GB` for the
    /// built-in `en-US`). The English when none is.
    pub(super) fn best_match(
        locales: &[Locale],
        wanted: impl IntoIterator<Item = String>,
    ) -> Language {
        // POSIX spells `ja_JP.UTF-8`; the ids are `ja-JP`.
        let tag = |id: &str| id.split(['.', '@']).next().unwrap_or("").replace('_', "-");
        let language = |id: &str| id.split('-').next().unwrap_or("").to_ascii_lowercase();
        for wanted in wanted {
            let wanted = tag(&wanted);
            let exact =
                locales.iter().find(|locale| locale.id.as_str().eq_ignore_ascii_case(&wanted));
            let same_language = || {
                let wanted = language(&wanted);
                locales
                    .iter()
                    .find(|locale| !wanted.is_empty() && language(locale.id.as_str()) == wanted)
            };
            if let Some(locale) = exact.or_else(same_language) {
                return locale.id.clone();
            }
        }
        Language::default()
    }

    /// The locale `language` means: itself, or for [`Language::SYSTEM`] the
    /// one the OS asks for.
    #[must_use]
    pub fn resolve<'a>(&'a self, language: &'a Language) -> &'a Language {
        if language.is_system() { &self.system } else { language }
    }

    /// Every language on offer, the English first.
    #[must_use]
    pub fn locales(&self) -> &[Locale] {
        &self.locales
    }

    /// The locale `language` names, if `locales/` had it.
    #[must_use]
    pub fn locale(&self, language: &Language) -> Option<&Locale> {
        let language = self.resolve(language);
        self.locales.iter().find(|locale| locale.id == *language)
    }

    /// The strings for `language`, or the English when there is no such
    /// locale.
    #[must_use]
    pub fn get(&self, language: &Language) -> &I18nMap {
        match self.locale(language) {
            Some(locale) => &locale.map,
            None => &self.locales[0].map,
        }
    }

    /// What the last [`Self::load`] could not read, once.
    pub fn take_problems(&mut self) -> Vec<Error> {
        std::mem::take(&mut self.problems)
    }

    /// Write `custom.json` in `dir`: every key with its English as the
    /// starting text, for a new translation.
    ///
    /// # Errors
    /// If the file already exists — it may be someone's half-done
    /// translation — or the directory or file cannot be written.
    pub fn write_custom(dir: &Path) -> Result<PathBuf, Error> {
        let path = dir.join("custom.json");
        if path.exists() {
            return Err(Error::AlreadyExists { path });
        }
        std::fs::create_dir_all(dir).with_context(|_| WriteFileSnafu { path: path.clone() })?;
        let mut map = I18nMap::english();
        map.language_name = Some("Custom".to_owned());
        let mut text = serde_json::to_string_pretty(&map)
            .with_context(|_| SerializeJsonSnafu { path: path.clone() })?;
        text.push('\n');
        std::fs::write(&path, text).with_context(|_| WriteFileSnafu { path: path.clone() })?;
        Ok(path)
    }
}

#[derive(Debug, snafu::Snafu)]
pub enum Error {
    #[snafu(display("cannot read {}: {source}", path.display()))]
    ReadFile { path: PathBuf, source: std::io::Error },

    #[snafu(display("cannot write {}: {source}", path.display()))]
    WriteFile { path: PathBuf, source: std::io::Error },

    #[snafu(display("{} is not a translation file: {source}", path.display()))]
    ParseJson { path: PathBuf, source: serde_json::Error },

    #[snafu(display("cannot serialise {}: {source}", path.display()))]
    SerializeJson { path: PathBuf, source: serde_json::Error },

    #[snafu(display("{} already exists; it was left as it is", path.display()))]
    AlreadyExists { path: PathBuf },
}
