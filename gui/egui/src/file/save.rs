//! The File menu's save-data commands for the first console.
//!
//! * **Import savefile** — pick a file → strip a DeSmuME `.dsv` footer if
//!   present → write it as the cart's `.sav` → reboot the console on it.
//! * **Export savefile** — pick a file → write the cart's backup memory to it
//!   as a raw `.sav`.
//! * **Save / Load state** — a numbered slot (`<rom>.mlN`) acts at once;
//!   "File..." opens a dialog first and acts when it answers
//!   ([`crate::file::dialog`]).
//! * **Undo state load** — loading keeps the previous state in memory.
//!
//! The second console's versions of these run on its own thread
//! (`crate::guest::orders`); both use the same [`Emu`] helpers.

use crate::app::*;

impl MelonEgui {
    /// Ask for a save file to write into the cart's backup memory.
    pub(crate) fn import_savefile(&mut self) {
        self.ask(
            DialogPurpose::ImportSave,
            crate::file::picker::Request::open(self.i18n().s(K::PickImportSave))
                .filter(
                    self.i18n().t(K::FilterSaveFile),
                    &["sav", "dsv", "bin", "dat", "duc", "sa1"],
                )
                // A save carried over from another emulator has whatever name
                // that emulator gave it, and one the dialog will not show is one
                // that cannot be imported at all.
                .any_file(self.i18n().t(K::AllFiles))
                .directory(self.dialog_dir("saves")),
        );
    }

    /// Ask where to write the cart's backup memory.
    pub(crate) fn export_savefile(&mut self) {
        let Some(console) = &self.emu else {
            return self.post_error(self.i18n().s(K::ExportNoCart));
        };
        let name = console
            .cart
            .rom
            .file_stem()
            .map_or_else(|| "save".to_owned(), |stem| stem.to_string_lossy().into_owned());
        self.ask(
            DialogPurpose::ExportSave,
            crate::file::picker::Request::save(self.i18n().s(K::PickExportSave))
                .filter(self.i18n().t(K::FilterSaveFile), &["sav"])
                .file_name(format!("{name}.sav"))
                .directory(self.dialog_dir("saves")),
        );
    }

    /// Perform the export the dialog asked about.
    pub(crate) fn export_savefile_to(&mut self, path: &Path) {
        let Some(exported) = self.with_emu(|emu| emu.export_save_to(path)) else {
            return self.post_error(self.i18n().s(K::ExportNoCart));
        };
        match exported {
            Ok(bytes) => self.post_ok(self.i18n().f(K::Exported, &[&path.display(), &bytes])),
            Err(e) => self.post_error(self.i18n().f(K::ExportFailed, &[&e])),
        }
    }

    /// Perform the import the dialog asked about.
    ///
    /// Says what it did in enough detail to explain a disappointing result:
    /// which file, how big it was, and how big the cart's own backup memory is.
    /// A save of the wrong size still goes in -- melonDS pads or truncates to
    /// the cart's size -- but a game that then shows no data is explained by
    /// that line and by nothing else.
    pub(crate) fn import_savefile_from(&mut self, path: &Path) {
        if self.emu.is_none() {
            return self.post_error(self.i18n().s(K::ImportNoCart));
        }
        let data = match std::fs::read(path) {
            Ok(data) if data.is_empty() => {
                return self.post_error(self.i18n().f(K::ImportEmpty, &[&path.display()]));
            }
            Ok(data) => data,
            Err(e) => return self.post_error(self.i18n().f(K::CannotRead, &[&path.display(), &e])),
        };

        // Foreign formats first: what is on disk is not always the raw image
        // the cart wants, and handing a footer to the console is how an import
        // that "worked" leaves a game with no save in it.
        let (raw, note) = raw_save(&data);
        let raw = raw.to_vec();
        let wanted = self.with_emu(|emu| emu.nds.save_memory().len()).unwrap_or(0);
        log::info!(
            "importing {}: {} bytes on disk, {} raw, cart holds {wanted}",
            path.display(),
            data.len(),
            raw.len(),
        );
        if let Some(note) = note {
            self.post_warn(self.i18n().s(note));
        }

        let Some(imported) = self.with_emu(|emu| emu.import_save(&raw)) else { return };
        match imported {
            // Importing restarts the console, so nothing from before survives.
            Ok(()) => {
                self.undo_state = None;
                self.frames_run = 0;
                // It is a new core, with the default renderer, no JIT and no
                // cheats: everything is pushed into it again.
                self.applied_render = None;
                self.applied_cheats = None;
                self.applied_renderer = None;
                self.applied_jit = None;
                let fit = describe_fit(self.i18n(), raw.len(), wanted);
                self.post_ok(self.i18n().f(K::Imported, &[&path.display(), &fit]));
            }
            Err(e) => self.post_error(self.i18n().f(K::ImportFailed, &[&e])),
        }
    }

    /// A numbered slot writes straight away; "File..." asks first and lands in
    /// [`Self::write_state_to`] once the dialog is answered.
    pub(crate) fn save_state(&mut self, slot: Option<u8>) {
        let Some(console) = &self.emu else { return };
        let Some(slot) = slot else {
            // Pre-filled with the cart's own name, so "File..." does not open
            // on an empty name box beside eight slots that are named for you.
            let suggestion = console
                .cart
                .rom
                .file_stem()
                .map_or_else(|| "state".to_owned(), |stem| stem.to_string_lossy().into_owned());
            let directory = self.dialog_dir("states");
            return self.ask(
                DialogPurpose::SaveState,
                crate::file::picker::Request::save(self.i18n().s(K::SaveState))
                    .filter(self.i18n().t(K::FilterSavestate), &[crate::backend::STATE_EXT1])
                    .file_name(format!("{suggestion}.{}", crate::backend::STATE_EXT1))
                    .directory(directory),
            );
        };
        let Some(path) = self.with_emu(|emu| emu.state_path(slot)) else { return };
        self.write_state_to(&path);
    }

    pub(crate) fn write_state_to(&mut self, path: &Path) {
        let Some(saved) = self.with_emu(|emu| emu.save_state_to(path)) else { return };
        match saved {
            Ok(bytes) => {
                let mib = bytes as f64 / (1024.0 * 1024.0);
                let size = format!("{mib:.1}");
                self.post_ok(self.i18n().f(K::StateSaved, &[&path.display(), &size]));
            }
            Err(e) => self.post_error(self.i18n().f(K::StateSaveFailed, &[&e])),
        }
    }

    /// As [`Self::save_state`]: a slot acts at once, "File..." asks first.
    pub(crate) fn load_state(&mut self, slot: Option<u8>) {
        if self.emu.is_none() {
            return;
        }
        let Some(slot) = slot else {
            return self.ask(
                DialogPurpose::LoadState,
                crate::file::picker::Request::open(self.i18n().s(K::LoadState))
                    .filter(self.i18n().t(K::FilterSavestate), &[crate::backend::STATE_EXT1])
                    .directory(self.dialog_dir("states")),
            );
        };
        let Some(path) = self.with_emu(|emu| emu.state_path(slot)) else { return };
        self.read_state_from(&path);
    }

    /// Load a state, keeping the previous one for "Undo state load".
    pub(crate) fn read_state_from(&mut self, path: &Path) {
        let Some(loaded) = self.with_emu(|emu| emu.load_state_from(path)) else { return };
        match loaded {
            Ok(before) => {
                self.undo_state = before;
                self.post_ok(self.i18n().f(K::StateLoaded, &[&path.display()]));
            }
            Err(e) => self.post_error(self.i18n().f(K::StateLoadFailed, &[&e])),
        }
    }

    pub(crate) fn undo_state_load(&mut self) {
        if self.emu.is_none() {
            return;
        }
        let Some(before) = self.undo_state.take() else {
            return;
        };
        let Some(undone) = self.with_emu(|emu| emu.nds.load_state(&before)) else { return };
        match undone {
            Ok(()) => self.post_ok(self.i18n().s(K::StateLoadUndone)),
            Err(e) => self.post_error(self.i18n().f(K::UndoFailed, &[&e])),
        }
    }
}

/// The trailer DeSmuME appends to a `.dsv`, and the line at the head of it that
/// says what to do about it.
///
/// Everything from that line on is DeSmuME's bookkeeping, not save data: a
/// `.dsv` handed to a cart whole is a save with a hundred-odd bytes of English
/// on the end of it, which is a save no game recognises. This is the "snip" the
/// file itself asks for, in as many words.
const DESMUME_COOKIE: &[u8] = b"|-DESMUME SAVE-|";
const DESMUME_SNIP: &[u8] =
    b"|<--Snip above here to create a raw sav by excluding this DeSmuME savedata footer:";

/// The raw backup image inside `data`, and what had to be done to get it.
///
/// Only DeSmuME's `.dsv` is recognised, because it is the one common foreign
/// format that is *raw data plus a marked trailer*. Anything else -- a `.duc`'s
/// header, a compressed state -- would be a converter rather than a trim, and
/// guessing at one is how a save gets quietly corrupted.
pub(crate) fn raw_save(data: &[u8]) -> (&[u8], Option<K>) {
    if !data.ends_with(DESMUME_COOKIE) {
        return (data, None);
    }
    match find_last(data, DESMUME_SNIP) {
        Some(at) => (&data[..at], Some(K::DsvTrimmed)),
        // The cookie is there but the line above it is not, so this is a
        // version of the format this does not know. Left alone rather than cut
        // by a guessed length: a save cut in the wrong place is worse than one
        // that is visibly too long.
        None => (data, Some(K::DsvUnknownFooter)),
    }
}

/// Where `needle` last starts inside `haystack`.
fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|window| window == needle)
}

/// How an imported image compares with the cart's own backup memory, for the
/// message that says the import happened.
fn describe_fit(tr: &crate::i18n::I18nMap, imported: usize, cart: usize) -> String {
    let kib = |bytes: usize| format!("{:.0} KiB", bytes as f64 / 1024.0);
    if cart == 0 {
        return tr.f(K::FitNoBackup, &[&kib(imported)]);
    }
    match imported.cmp(&cart) {
        std::cmp::Ordering::Equal => kib(imported),
        std::cmp::Ordering::Less => tr.f(K::FitPadded, &[&kib(imported), &kib(cart)]),
        std::cmp::Ordering::Greater => tr.f(K::FitTruncated, &[&kib(imported), &kib(cart)]),
    }
}

#[cfg(test)]
mod tests {
    use super::{DESMUME_COOKIE, DESMUME_SNIP, describe_fit, find_last, raw_save};

    /// A `.dsv` as DeSmuME writes one: the raw image, the snip line, its
    /// fields, then the cookie.
    fn desmume_save(raw: &[u8]) -> Vec<u8> {
        let mut file = raw.to_vec();
        file.extend_from_slice(DESMUME_SNIP);
        file.extend_from_slice(&[0u8; 24]);
        file.extend_from_slice(DESMUME_COOKIE);
        file
    }

    #[test]
    fn a_desmume_save_is_trimmed_back_to_its_raw_image() {
        let raw = vec![0xA5u8; 512];
        let file = desmume_save(&raw);
        let (image, note) = raw_save(&file);
        assert_eq!(image, &raw[..], "the footer is not part of the save");
        assert!(note.is_some(), "a trim nobody asked for has to be said out loud");
    }

    #[test]
    fn an_ordinary_save_is_passed_through_untouched() {
        let raw = vec![0x5Au8; 512];
        let (image, note) = raw_save(&raw);
        assert_eq!(image, &raw[..]);
        assert!(note.is_none());
    }

    /// The cookie without the line above it is a format this does not know, and
    /// a guessed trim would corrupt the save.
    #[test]
    fn an_unknown_desmume_footer_is_left_alone_and_reported() {
        let mut file = vec![0u8; 64];
        file.extend_from_slice(DESMUME_COOKIE);
        let (image, note) = raw_save(&file);
        assert_eq!(image.len(), file.len(), "nothing is cut off on a guess");
        assert!(note.is_some());
    }

    #[test]
    fn the_last_occurrence_is_the_one_found() {
        assert_eq!(find_last(b"ab-ab-ab", b"ab"), Some(6));
        assert_eq!(find_last(b"abc", b"z"), None);
        assert_eq!(find_last(b"a", b"abc"), None, "a needle longer than the hay");
    }

    #[test]
    fn a_mismatched_size_is_described_rather_than_hidden() {
        let tr = crate::i18n::I18nMap::english();
        assert_eq!(describe_fit(&tr, 524_288, 524_288), "512 KiB");
        assert!(describe_fit(&tr, 65_536, 524_288).contains("padded"));
        assert!(describe_fit(&tr, 1_048_576, 524_288).contains("truncated"));
    }
}
