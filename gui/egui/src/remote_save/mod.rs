//! Remote saves belong to the client. Only the encrypted stream carries bytes.
//! The host uses a separate directory for every streamed console.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::file::settings::instance_data_dir;

mod client;
mod host;
mod lookup;
pub(crate) use lookup::LocalSaves;
#[cfg(test)]
mod tests;
mod ui;
pub(crate) use client::Sync;
pub(crate) use host::{HostSave, session_dir};

fn root() -> PathBuf {
    instance_data_dir(1, "remote")
}
fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| io::Error::other("missing parent"))?;
    fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    f.persist(path).map_err(|e| e.error)?;
    Ok(())
}
fn json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write(path, &serde_json::to_vec_pretty(value)?)
}
fn read<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub(crate) fn identity() -> io::Result<[u8; 32]> {
    let path = root().join("identity.key");
    if !path.try_exists()? {
        write(&path, &remote::control::new_key()?)?;
    }
    fs::read(path)?.try_into().map_err(|_| io::Error::other("invalid remote identity"))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Game {
    code: String,
    title: String,
    revision: u8,
    rom_sha256: String,
    size: usize,
    recovery: Option<String>,
}
impl Game {
    fn validate(&self) -> io::Result<()> {
        if self.code.len() != 4
            || !self.code.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            || self.rom_sha256.len() != 64
            || !self.rom_sha256.bytes().all(|c| c.is_ascii_hexdigit())
            || self.size > 32 * 1024 * 1024
            || self.title.len() > 64
        {
            return Err(io::Error::other("invalid remote game information"));
        }
        Ok(())
    }
    fn directory(&self) -> PathBuf {
        root().join("saves").join(&self.code).join(&self.rom_sha256)
    }
    fn check(&self, bytes: &[u8]) -> io::Result<()> {
        if self.size != bytes.len() || bytes.is_empty() {
            return Err(io::Error::other(format!(
                "wrong save size for {}: expected {} bytes, received {}",
                self.code,
                self.size,
                bytes.len()
            )));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    game: Game,
    save_sha256: String,
    host_key: String,
    last_sync: String,
    clean_disconnect: bool,
    local_path: PathBuf,
}
impl Metadata {
    fn bound_path(&self, dir: &Path, digest: &str) -> Option<PathBuf> {
        let path = &self.local_path;
        (self.game.rom_sha256 == digest
            && path.parent() == Some(dir)
            && path.extension()?.eq_ignore_ascii_case("sav")
            && fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && m.len() == self.game.size as u64))
        .then(|| path.clone())
    }
}

/// Reuse a save selected during remote play even when the ROM was renamed.
pub(crate) fn shared_save(rom: &[u8], dir: &Path) -> Option<PathBuf> {
    let code = std::str::from_utf8(rom.get(12..16)?).ok()?;
    if !code.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        return None;
    }
    let games = root().join("saves").join(code);
    if !games.is_dir() {
        return None;
    }
    let digest = hash(rom);
    let meta: Metadata = read(&games.join(&digest).join("metadata.json")).ok()?;
    meta.bound_path(dir, &digest)
}

fn timestamp() -> String {
    let c = crate::emu::utc_clock();
    format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}Z",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Options {
    auto_import: bool,
    auto_sync: bool,
    final_sync: bool,
    backups: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self { auto_import: true, auto_sync: true, final_sync: true, backups: 5 }
    }
}

fn backups(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let p = entry?.path();
            if p.extension().is_some_and(|x| x == "sav")
                && p.file_name().is_some_and(|n| {
                    let name = n.to_string_lossy();
                    name.starts_with("sync-")
                })
            {
                files.push(p);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn store(
    dir: &Path,
    meta: &Metadata,
    bytes: &[u8],
    keep: usize,
    expected: Option<&str>,
) -> io::Result<()> {
    meta.game.check(bytes)?;
    if hash(bytes) != meta.save_sha256 {
        return Err(io::Error::other("save checksum mismatch"));
    }
    let path = &meta.local_path;
    let history = dir.join("backups");
    let old = match fs::read(path) {
        Ok(data) => Some(data),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if old.as_deref() != Some(bytes) {
        if let Some(expected) = expected
            && !old.as_ref().is_some_and(|data| hash(data) == expected)
        {
            return Err(io::Error::other("local save changed during remote play"));
        }
        if let Some(old) = old
            && keep > 0
        {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos();
            let name = format!("sync-{}-{nanos:09}-{}.sav", timestamp(), &hash(&old)[..16]);
            write(&history.join(name), &old)?;
        }
        write(path, bytes)?;
        if keep > 0 {
            for file in backups(&history)?.into_iter().rev().skip(keep) {
                fs::remove_file(file)?;
            }
        }
    }
    json(&dir.join("metadata.json"), meta)
}
