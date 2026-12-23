//! Find possible saves without turning a peer-supplied title into a path.
use std::io::Read;

use super::*;
use crate::app::MelonEgui;

#[derive(Default)]
pub(crate) struct LocalSaves {
    pub(crate) recent: Vec<PathBuf>,
    library: Option<PathBuf>,
    directory: Option<PathBuf>,
}

impl MelonEgui {
    pub(crate) fn local_saves(&self) -> LocalSaves {
        LocalSaves {
            recent: self.recents.clone(),
            library: self.rom_dir.clone(),
            directory: self.save_dir.clone(),
        }
    }
}

fn normalized(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

// Only hash ROMs with a matching header. Modified copies can have the same
// game code, so a code alone cannot establish a ROM-to-save association.
fn same_rom(path: &Path, game: &Game) -> io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let mut header = [0; 16];
    file.read_exact(&mut header)?;
    if &header[12..] != game.code.as_bytes() {
        return Ok(false);
    }
    let mut digest = Sha256::new();
    digest.update(header);
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(hex(&digest.finalize()) == game.rom_sha256)
}

impl LocalSaves {
    pub(super) fn directory(&self) -> PathBuf {
        self.directory.clone().unwrap_or_else(|| instance_data_dir(1, "saves"))
    }

    // Prefer the filename normal play would create for a matching ROM.
    // Without a local ROM use the validated DS code, never a remote title.
    pub(super) fn new_path(&self, game: &Game) -> io::Result<PathBuf> {
        let dir = self.directory();
        for rom in
            self.recent.iter().cloned().chain(
                self.library.as_deref().map(lunaris_rom_library::list_dir).unwrap_or_default(),
            )
        {
            if same_rom(&rom, game).unwrap_or(false)
                && let Some(name) = rom.file_name()
            {
                let path = dir.join(name).with_extension("sav");
                if !path.try_exists()? {
                    return Ok(path);
                }
            }
        }
        let mut path = dir.join(format!("{}.sav", game.code));
        for index in 1.. {
            if !path.try_exists()? {
                return Ok(path);
            }
            path = dir.join(format!("{}-{index}.sav", game.code));
        }
        unreachable!()
    }

    pub(crate) fn find(&self, game: &Game) -> Vec<PathBuf> {
        if game.size == 0 {
            return vec![];
        }
        let mut roms = self.recent.clone();
        if let Some(dir) = &self.library {
            for path in lunaris_rom_library::list_dir(dir) {
                if !roms.contains(&path) {
                    roms.push(path);
                }
            }
        }
        let mut dirs = vec![self.directory()];
        if self.directory.is_none() {
            for rom in &roms {
                if let Some(dir) = rom.parent()
                    && !dirs.contains(&dir.to_owned())
                {
                    dirs.push(dir.to_owned());
                }
            }
        }
        let title = normalized(&game.title);
        let code = normalized(&game.code);
        let mut matches = Vec::new();
        for dir in dirs {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sav"))
                    || !entry.file_type().is_ok_and(|t| t.is_file())
                    || !entry.metadata().is_ok_and(|m| m.len() == game.size as u64)
                {
                    continue;
                }
                let Some(stem) = path.file_stem() else { continue };
                let name = normalized(&stem.to_string_lossy());
                let mut paired = false;
                let mut exact = false;
                for rom in &roms {
                    if rom.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(stem))
                        && (self.directory.is_some() || rom.parent() == Some(&dir))
                        && rom.is_file()
                    {
                        paired = true;
                        if same_rom(rom, game).unwrap_or(false) {
                            exact = true;
                            break;
                        }
                    }
                }
                // Standalone saves can be named TITLE, CODE or TITLE_CODE01_00.
                // These are suggestions only, never automatic imports.
                let named = name == code
                    || (!title.is_empty()
                        && (name == title
                            || name
                                .strip_prefix(&title)
                                .and_then(|tail| tail.strip_prefix(&code))
                                .is_some_and(|tail| {
                                    matches!(tail.len(), 0 | 2 | 4) && tail.is_ascii()
                                })));
                if exact || (!paired && named) {
                    matches.push((!exact, path));
                }
            }
        }
        if let Ok(meta) = read::<Metadata>(&game.directory().join("metadata.json"))
            && let Some(path) = meta.bound_path(&self.directory(), &game.rom_sha256)
            && !matches.iter().any(|(_, p)| p == &path)
        {
            matches.push((false, path));
        }
        matches.sort();
        matches.into_iter().map(|(_, path)| path).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_product_and_code_names_without_a_local_rom() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let local = LocalSaves { directory: Some(dir.into()), ..Default::default() };
        let mut game = super::super::tests::demo();
        game.title = "MARIOKARTDS".into();
        game.code = "AMCJ".into();
        for name in [
            "Mario Kart DS.SAV",
            "AMCJ.sav",
            "MARIOKARTDS_AMCJ01_00.sav",
            "MARIOKARTDS_AMCE01_00.sav",
            "Other.sav",
            "AMCJ.txt",
        ] {
            fs::write(dir.join(name), vec![0; game.size]).unwrap();
        }
        fs::write(dir.join("MARIOKARTDS.sav"), [0; 4]).unwrap();
        let found = local.find(&game);
        assert_eq!(found.len(), 3);
        for name in ["Mario Kart DS.SAV", "AMCJ.sav", "MARIOKARTDS_AMCJ01_00.sav"] {
            assert!(found.contains(&dir.join(name)));
        }
    }

    #[test]
    fn library_matches_renamed_rom_and_rejects_a_modified_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let local = LocalSaves {
            directory: Some(dir.into()),
            library: Some(dir.into()),
            ..Default::default()
        };
        let mut game = super::super::tests::demo();
        let rom = b"Test        ABCDdata";
        game.rom_sha256 = hash(rom);
        fs::write(dir.join("another name.nds"), rom).unwrap();
        fs::write(dir.join("another name.sav"), vec![0; game.size]).unwrap();
        fs::write(dir.join("Test.nds"), b"Test        ABCDmodified").unwrap();
        fs::write(dir.join("Test.sav"), vec![0; game.size]).unwrap();
        assert_eq!(local.find(&game), vec![dir.join("another name.sav")]);
    }
}
