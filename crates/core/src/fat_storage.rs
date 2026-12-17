//! `FATStorage.cpp`: an SD card in an image file, with a FAT volume whose files
//! may be kept in sync with a directory of the host.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use melon_fatfs::{
    AM_RDO, Disk, Error, FA_CREATE_ALWAYS, FA_READ, FA_WRITE, FM_FAT, FM_FAT32, FatFs,
    FormatOptions, fat_time, format,
};

use crate::{
    logging::{error, warn},
    nds_cart::sd::{SECTOR_SIZE, SdCard},
};

/// What is needed to load an SD card image.
#[derive(Debug, Clone)]
pub struct FatStorageArgs {
    /// The image, which is created if needed. Its index gets the same name with
    /// `.idx` appended.
    pub filename: PathBuf,
    /// Size of the desired SD card in bytes, or 0 for auto-detect.
    pub size: u64,
    pub read_only: bool,
    /// The directory to keep in sync with the volume.
    pub source_dir: Option<PathBuf>,
    /// What files in the volume are dated with: the local time, as [`fat_time`]
    /// gives it. [`utc_fat_time`] if that is unknown.
    pub clock: fn() -> u32,
}

/// Now, in UTC.
#[must_use]
pub fn utc_fat_time() -> u32 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    utc_to_fat_time(secs)
}

fn utc_to_fat_time(secs: u64) -> u32 {
    let div = |val: u64, by: u64| {
        let quotient = val.checked_div(by).unwrap_or(0);
        (quotient, val.wrapping_sub(quotient.wrapping_mul(by)))
    };
    let (mut day, second) = div(secs, 86400);
    let (minute, second) = div(second, 60);
    let (hour, minute) = div(minute, 60);

    let mut year = 1970_u64;
    let is_leap = |year: u64| {
        let divides = |by| year.is_multiple_of(by);
        divides(4) && (!divides(100) || divides(400))
    };
    loop {
        let days = if is_leap(year) { 366 } else { 365 };
        let Some(rest) = day.checked_sub(days) else { break };
        (year, day) = (year.wrapping_add(1), rest);
    }
    let february = if is_leap(year) { 29 } else { 28 };
    let mut month = 1_u32;
    for days in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        let Some(rest) = day.checked_sub(days) else { break };
        (month, day) = (month.wrapping_add(1), rest);
    }
    let day = day.wrapping_add(1) as u32;
    fat_time(year as u32, month, day, hour as u32, minute as u32, second as u32)
}

/// The image file. It may be shorter than the volume; the rest is zero.
struct Image {
    file: File,
    size: u64,
    clock: fn() -> u32,
}

impl Image {
    /// Goes to a sector, returning how many of the `len` bytes are in the image.
    fn seek(&mut self, sector: u32, len: usize) -> Option<usize> {
        let addr = u64::from(sector) << 9;
        let left = self.size.checked_sub(addr).filter(|left| *left != 0)?;
        self.file.seek(SeekFrom::Start(addr)).ok()?;
        let len = usize::try_from(left).map_or(len, |left| left.min(len));
        Some(len & !SECTOR_SIZE.wrapping_sub(1))
    }

    /// Returns the number of sectors read.
    fn read_sectors(&mut self, start: u32, data: &mut [u8]) -> u32 {
        let Some(len) = self.seek(start, data.len()) else { return 0 };
        let mut left = &mut data[..len];
        while !left.is_empty() {
            match self.file.read(left) {
                Ok(0) => left = left.split_at_mut(0).0, // all that the file has
                Ok(count) => left = &mut left[count..],
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return 0,
            }
        }
        (len >> 9) as u32
    }

    /// Returns the number of sectors written.
    fn write_sectors(&mut self, start: u32, data: &[u8]) -> u32 {
        let Some(len) = self.seek(start, data.len()) else { return 0 };
        if self.file.write_all(&data[..len]).is_ok() { (len >> 9) as u32 } else { 0 }
    }
}

/// `FATIO.cpp`
impl Disk for Image {
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool {
        data.fill(0);
        self.read_sectors(sector, data) as usize == data.len() >> 9
    }

    fn write(&mut self, sector: u32, data: &[u8]) -> bool {
        self.write_sectors(sector, data) as usize == data.len() >> 9
    }

    fn sector_count(&self) -> u32 {
        (self.size >> 9) as u32
    }

    fn time(&self) -> u32 {
        (self.clock)()
    }
}

type Volume<'a> = FatFs<&'a mut Image>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct FileEntry {
    read_only: bool,
    size: u64,
    /// On the host, in seconds
    last_modified: i64,
    /// In the volume
    last_modified_internal: u32,
}

/// The files and directories that are both in the volume and on the host, as
/// they were when they were last synced. Paths have no leading slash.
#[derive(Debug, Default)]
struct Index {
    path: PathBuf,
    /// Whether they are read-only.
    dirs: BTreeMap<String, bool>,
    files: BTreeMap<String, FileEntry>,
}

/// The path of `inner` on the host.
fn host_path(base: &Path, inner: &str) -> PathBuf {
    let mut path = base.as_os_str().to_owned();
    path.push("/");
    path.push(inner);
    path.into()
}

/// Splits off a number.
fn number<T: std::str::FromStr>(text: &mut &str) -> Option<T> {
    let trimmed = text.trim_start();
    let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let (number, rest) = trimmed.split_at(end);
    *text = rest;
    number.parse().ok()
}

/// The rest of a line.
fn path_field(text: &str) -> Option<String> {
    let path = text.trim_start().split(['\t', '\r', '\n']).next()?;
    (!path.is_empty()).then(|| path.replace('\\', "/"))
}

fn last_modified(metadata: &fs::Metadata) -> i64 {
    let secs = |time: SystemTime| match time.duration_since(UNIX_EPOCH) {
        Ok(time) => time.as_secs().cast_signed(),
        Err(before) => before.duration().as_secs().cast_signed().wrapping_neg(),
    };
    metadata.modified().map_or(0, secs)
}

/// Makes it accessible for its owner, or not.
fn set_accessible(path: &Path, accessible: bool) {
    let Ok(metadata) = fs::metadata(path) else { return };
    let mut permissions = metadata.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = permissions.mode();
        permissions.set_mode(if accessible { mode | 0o600 } else { mode & !0o200 });
    }
    #[cfg(not(unix))]
    permissions.set_readonly(!accessible);
    if let Err(err) = fs::set_permissions(path, permissions) {
        warn!("SD: cannot change the permissions of {}: {err}", path.display());
    }
}

/// Something in a directory of the host.
struct HostEntry {
    path: PathBuf,
    /// Relative to the synced directory.
    inner: String,
    metadata: fs::Metadata,
}

/// Everything in a directory of the host, each directory before its contents.
fn walk(dir: &Path, prefix: &str, entries: &mut Vec<HostEntry>) {
    let Ok(dir) = fs::read_dir(dir) else { return };
    for entry in dir.flatten() {
        let path = entry.path();
        let (Ok(metadata), Ok(file_type)) = (fs::metadata(&path), entry.file_type()) else {
            continue;
        };
        let inner = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let below = file_type.is_dir().then(|| (path.clone(), format!("{inner}/")));
        entries.push(HostEntry { path, inner, metadata });
        if let Some((path, prefix)) = below {
            walk(&path, &prefix, entries);
        }
    }
}

/// Names in a directory of the volume: files, and directories.
fn list(fs: &mut Volume<'_>, path: &str) -> Option<[Vec<String>; 2]> {
    let mut dir = fs.open_dir(path).ok()?;
    let [mut files, mut dirs] = [const { Vec::new() }; 2];
    while let Ok(Some(info)) = fs.read_dir(&mut dir) {
        let inner = format!("{path}{}", info.name);
        if info.is_dir() { dirs.push(inner) } else { files.push(inner) }
    }
    Some([files, dirs])
}

fn delete_file(fs: &mut Volume<'_>, path: &str) -> Result<(), Error> {
    let _ = fs.chmod(path, 0, AM_RDO);
    fs.unlink(path)
}

/// Deletes a directory of the volume, whose path ends with a slash, and all in
/// it.
fn delete_directory(fs: &mut Volume<'_>, path: &str, level: u32) -> bool {
    if level >= 32 || path.is_empty() {
        return false;
    }
    let _ = fs.chmod(path, 0, AM_RDO);
    let Some([files, dirs]) = list(fs, path) else { return false };
    files.iter().all(|file| delete_file(fs, file).is_ok())
        && dirs.iter().all(|dir| delete_directory(fs, &format!("{dir}/"), level.wrapping_add(1)))
        && fs.unlink(path).is_ok()
}

fn can_fit_file(fs: &mut Volume<'_>, len: u32) -> bool {
    let shift = fs.cluster_sectors().trailing_zeros().wrapping_add(9);
    let clusters = len.div_ceil(1 << shift);
    fs.free_clusters().is_ok_and(|free| free >= clusters)
}

/// Copies a file of the host to the volume, returning whether it was created.
fn import_file(fs: &mut Volume<'_>, path: &str, from: &Path) -> bool {
    let Ok(mut input) = File::open(from) else { return false };
    let len = input.metadata().map_or(0, |metadata| metadata.len());
    if !u32::try_from(len).is_ok_and(|len| can_fit_file(fs, len)) {
        warn!("SD: no space for {}", from.display());
        return false;
    }
    let Ok(mut output) = fs.open(path, FA_CREATE_ALWAYS | FA_WRITE) else { return false };
    let mut buf = [0; 0x1000];
    while let Ok(count @ 1..) = input.read(&mut buf) {
        if fs.write(&mut output, &buf[..count]).is_err() {
            break;
        }
    }
    let _ = fs.close(output);
    true
}

/// Copies a file of the volume to the host.
fn export_file(fs: &mut Volume<'_>, path: &str, to: &Path) -> bool {
    let Ok(mut input) = fs.open(path, FA_READ) else { return false };
    if to.exists() {
        set_accessible(to, true);
    }
    let Ok(mut output) = File::create(to) else { return false };
    let mut buf = [0; 0x1000];
    while let Ok(count @ 1..) = fs.read(&mut input, &mut buf) {
        if output.write_all(&buf[..count]).is_err() {
            break;
        }
    }
    true
}

impl Index {
    /// Returns the size of the volume, if that is known.
    fn load(&mut self) -> Option<u64> {
        self.dirs.clear();
        self.files.clear();
        let data = fs::read(&self.path).ok()?;
        let mut volume_size = None;
        for line in String::from_utf8_lossy(&data).lines() {
            self.load_line(line, &mut volume_size);
        }

        // ensure the indexes are sane
        let is_sane = |path: &str, dirs: &BTreeMap<String, bool>| {
            let parent = path.rsplit_once('/').map(|(parent, _)| parent);
            !path.split('/').any(|name| matches!(name, "." | ".."))
                && parent.is_none_or(|parent| dirs.contains_key(parent))
        };
        let dirs = self.dirs.clone();
        self.dirs.retain(|path, _| is_sane(path, &dirs));
        self.files.retain(|path, _| is_sane(path, &self.dirs));
        volume_size
    }

    /// `None` if that is malformed.
    fn load_line(&mut self, line: &str, volume_size: &mut Option<u64>) -> Option<()> {
        if let Some(mut rest) = line.strip_prefix("SIZE ") {
            *volume_size = Some(number(&mut rest)?);
        } else if let Some(mut rest) = line.strip_prefix("DIR ") {
            let read_only = number::<u32>(&mut rest)? != 0;
            self.dirs.insert(path_field(rest)?, read_only);
        } else if let Some(mut rest) = line.strip_prefix("FILE ") {
            let entry = FileEntry {
                read_only: number::<u32>(&mut rest)? != 0,
                size: number(&mut rest)?,
                last_modified: number(&mut rest)?,
                last_modified_internal: number(&mut rest)?,
            };
            self.files.insert(path_field(rest)?, entry);
        }
        Some(())
    }

    fn save(&self, volume_size: u64) {
        let mut text = format!("SIZE {volume_size}\n");
        for (path, read_only) in &self.dirs {
            let _ = writeln!(text, "DIR {} {path}", u8::from(*read_only));
        }
        for (path, file) in &self.files {
            let FileEntry { read_only, size, last_modified, last_modified_internal } = file;
            let read_only = u8::from(*read_only);
            let _ = writeln!(
                text,
                "FILE {read_only} {size} {last_modified} {last_modified_internal} {path}"
            );
        }
        if let Err(err) = fs::write(&self.path, text) {
            error!("SD: cannot write {}: {err}", self.path.display());
        }
    }

    /// Copies what changed in a directory of the volume to the host.
    fn export_directory(&mut self, fs: &mut Volume<'_>, path: &str, outbase: &Path, level: u32) {
        if level >= 32 {
            return;
        }
        let Ok(mut dir) = fs.open_dir(path) else { return };
        let mut subdirs = Vec::new();
        while let Ok(Some(info)) = fs.read_dir(&mut dir) {
            let inner = format!("{path}{}", info.name);
            let outpath = host_path(outbase, &inner);
            let read_only = info.is_read_only();
            if info.is_dir() {
                if !self.dirs.contains_key(&inner) {
                    if let Err(err) = fs::create_dir(&outpath) {
                        warn!("SD: cannot create {}: {err}", outpath.display());
                    }
                    self.dirs.insert(inner.clone(), read_only);
                }
                subdirs.push(inner);
            } else {
                let old = self.files.get(&inner);
                let size = u64::from(info.size);
                let changed = old
                    .is_none_or(|old| (old.size, old.last_modified_internal) != (size, info.time));
                let mut entry = FileEntry {
                    read_only: old.map_or(read_only, |old| old.read_only),
                    size,
                    last_modified: old.map_or(0, |old| old.last_modified),
                    last_modified_internal: info.time,
                };
                if changed {
                    if export_file(fs, &inner, &outpath) {
                        entry.last_modified =
                            fs::metadata(&outpath).map_or(0, |metadata| last_modified(&metadata));
                    } else {
                        error!("SD: cannot export {inner}");
                    }
                }
                self.files.insert(inner, entry);
            }
            set_accessible(&outpath, !read_only);
        }
        for dir in subdirs {
            self.export_directory(fs, &format!("{dir}/"), outbase, level.wrapping_add(1));
        }
    }

    /// Deletes a directory of the host, and all in it.
    fn delete_host_directory(&mut self, path: &str, outbase: &Path, level: u32) -> bool {
        if level >= 32 {
            return false;
        }
        let dirpath = host_path(outbase, path);
        let Ok(dir) = fs::read_dir(&dirpath) else {
            return true; // already deleted? oh well
        };
        let mut subdirs = Vec::new();
        for entry in dir.flatten() {
            let inner = format!("{path}/{}", entry.file_name().to_string_lossy());
            // Unlike upstream, this does not follow links out of the directory.
            if entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                subdirs.push(inner);
                continue;
            }
            set_accessible(&entry.path(), true);
            if fs::remove_file(entry.path()).is_err() {
                return false;
            }
            self.files.remove(&inner);
        }
        if !subdirs
            .iter()
            .all(|dir| self.delete_host_directory(dir, outbase, level.wrapping_add(1)))
        {
            return false;
        }
        set_accessible(&dirpath, true);
        if fs::remove_dir(&dirpath).is_err() {
            return false;
        }
        self.dirs.remove(path);
        true
    }

    /// Reflects changes in the FAT volume to the host filesystem:
    /// * delete directories and files that exist in the index but not in the volume
    /// * copy files to the host FS if they exist within the index and their size or
    ///   internal last-modified time is different
    /// * index and copy directories and files that exist in the volume but not in
    ///   the index
    fn export_changes(&mut self, fs: &mut Volume<'_>, outbase: &Path) {
        let mut is_gone = |path: &str, dir: bool| match fs.stat(path) {
            Ok(info) => info.is_dir() != dir,
            Err(err) => matches!(err, Error::NoFile | Error::NoPath),
        };
        let mut files: Vec<_> = self.files.keys().cloned().collect();
        files.retain(|path| is_gone(path, false));
        for path in files {
            let outpath = host_path(outbase, &path);
            set_accessible(&outpath, true);
            if let Err(err) = fs::remove_file(&outpath) {
                warn!("SD: cannot delete {}: {err}", outpath.display());
            }
            self.files.remove(&path);
        }

        let mut dirs: Vec<_> = self.dirs.keys().cloned().collect();
        dirs.retain(|path| is_gone(path, true));
        for path in dirs {
            self.delete_host_directory(&path, outbase, 0);
        }

        self.export_directory(fs, "", outbase, 0);
    }

    /// Removes what isn't in the index, or not on the host anymore, from a
    /// directory of the volume.
    fn cleanup_directory(&mut self, fs: &mut Volume<'_>, sourcedir: &Path, path: &str, level: u32) {
        if level >= 32 {
            return;
        }
        let Some([files, dirs]) = list(fs, path) else { return };
        for file in files {
            if self.files.contains_key(&file) && host_path(sourcedir, &file).is_file() {
                continue;
            }
            self.files.remove(&file);
            let _ = delete_file(fs, &file);
        }
        let (kept, deleted): (Vec<_>, Vec<_>) = dirs
            .into_iter()
            .partition(|dir| self.dirs.contains_key(dir) && host_path(sourcedir, dir).is_dir());
        for dir in deleted {
            self.dirs.remove(&dir);
            delete_directory(fs, &format!("{dir}/"), level.wrapping_add(1));
        }
        for dir in kept {
            self.cleanup_directory(fs, sourcedir, &format!("{dir}/"), level.wrapping_add(1));
        }
    }

    /// Reflects changes in a directory of the host to the volume.
    fn import_directory(&mut self, fs: &mut Volume<'_>, sourcedir: &Path) {
        // remove whatever isn't in the index
        self.cleanup_directory(fs, sourcedir, "", 0);

        // iterate through the host directory:
        // * directories will be added if they aren't in the index
        // * files will be added if they aren't in the index, or if the size or
        //   last-modified-date don't match
        let mut entries = Vec::new();
        walk(sourcedir, "", &mut entries);
        for HostEntry { path, inner, metadata } in entries {
            let read_only = metadata.permissions().readonly();
            if metadata.is_dir() {
                if !self.dirs.contains_key(&inner) && fs.mkdir(&inner).is_ok() {
                    self.dirs.insert(inner.clone(), read_only);
                }
            } else if metadata.is_file() {
                let (size, last_modified) = (metadata.len(), last_modified(&metadata));
                let known = self.files.get(&inner);
                let changed =
                    known.is_none_or(|old| (old.size, old.last_modified) != (size, last_modified));
                if changed && import_file(fs, &inner, &path) {
                    let last_modified_internal = fs.stat(&inner).map_or(0, |info| info.time);
                    let entry =
                        FileEntry { read_only, size, last_modified, last_modified_internal };
                    self.files.insert(inner.clone(), entry);
                }
            }
            let _ = fs.chmod(&inner, if read_only { AM_RDO } else { 0 }, AM_RDO);
        }
    }
}

fn directory_size(dir: &Path) -> u64 {
    const CLUSTER: u64 = 0x1000; // this is an estimate
    let mut entries = Vec::new();
    walk(dir, "", &mut entries);
    entries.iter().fold(0, |size: u64, HostEntry { metadata, .. }| {
        let len = if metadata.is_file() { metadata.len() } else { CLUSTER };
        size.saturating_add(len.wrapping_add(CLUSTER - 1) & !(CLUSTER - 1))
    })
}

/// An SD card. Dropping it reflects the changes to its source directory.
pub struct FatStorage {
    image: Image,
    index: Index,
    source_dir: Option<PathBuf>,
    read_only: bool,
}

impl FatStorage {
    /// Opens the image, formatting it if it has no valid volume of that size, and
    /// imports the changes in the source directory.
    ///
    /// # Errors
    /// If the image cannot be opened or created.
    pub fn new(args: FatStorageArgs) -> io::Result<Self> {
        let FatStorageArgs { filename, size, read_only, source_dir, clock } = args;
        let source_dir = source_dir.filter(|dir| dir.is_dir());

        // 'auto' size management: (size=0)
        // * if an index exists: the size from the index is used
        // * if no index, and an image file exists: the file size is used
        // * if no image: if sourcing from a directory, size is calculated from that
        //   with a minimum 128MB extra, otherwise size is defaulted to 512MB
        let is_new = !filename.exists();
        let mut open = OpenOptions::new();
        let file = open.read(true).write(true).create(true).truncate(false).open(&filename)?;
        let mut index_path = filename.into_os_string();
        index_path.push(".idx");
        let index = Index { path: index_path.into(), ..Index::default() };
        let mut storage = Self { image: Image { file, size, clock }, index, source_dir, read_only };

        if is_new {
            storage.index.save(size);
        } else {
            if let Some(size) = storage.index.load() {
                storage.image.size = size;
            }
            if storage.image.size == 0 {
                storage.image.size = storage.image.file.metadata()?.len();
            }
        }

        let image = &mut storage.image;
        let is_right_size = size == 0 || size == image.size;
        if image.size == 0 || FatFs::mount(&mut *image).is_err() || !is_right_size {
            storage.format(size);
        }
        if let Some(dir) = &storage.source_dir
            && let Ok(mut fs) = FatFs::mount(&mut storage.image)
        {
            storage.index.import_directory(&mut fs, dir);
            storage.index.save(storage.image.size);
        }
        Ok(storage)
    }

    fn format(&mut self, size: u64) {
        self.image.size = match (size, &self.source_dir) {
            (0, Some(dir)) => {
                // with 128MB leeway; make it a power of two
                let size = directory_size(dir).saturating_add(0x800_0000);
                size.saturating_add(1).checked_next_power_of_two().unwrap_or(1 << 40)
            }
            (0, None) => 0x2000_0000, // 512MB
            _ => size,
        };
        self.index.dirs.clear();
        self.index.files.clear();
        self.index.save(self.image.size);

        // FAT type: we force it to FAT32 for any volume that is 1GB or more
        // libfat attempts to determine the FAT type from the volume size and other parameters
        // which can lead to it trying to interpret a FAT16 volume as FAT32
        let options = FormatOptions {
            format: if self.image.size >= 0x4000_0000 { FM_FAT32 } else { FM_FAT },
            n_fat: 1,
            align: 1,
            n_root: 512,
            cluster_size: 0,
        };
        if let Err(err) = format(&mut self.image, &options) {
            error!("SD: cannot format the image: {err}");
        }
    }

    /// Reflects changes in the volume to the source directory, if there is one.
    /// Dropping the card does that as well, unless it is read-only.
    ///
    /// # Errors
    /// If the volume is damaged.
    pub fn save(&mut self) -> Result<(), Error> {
        let Some(dir) = &self.source_dir else { return Ok(()) };
        let mut fs = FatFs::mount(&mut self.image)?;
        self.index.export_changes(&mut fs, dir);
        self.index.save(self.image.size);
        Ok(())
    }
}

impl Drop for FatStorage {
    fn drop(&mut self) {
        if !self.read_only
            && let Err(err) = self.save()
        {
            error!("SD: cannot save the changes: {err}");
        }
    }
}

impl SdCard for FatStorage {
    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn sector_count(&self) -> u64 {
        self.image.size >> 9
    }

    fn read_sectors(&mut self, start: u32, data: &mut [u8]) -> u32 {
        let available = self.image.size.saturating_sub(u64::from(start) << 9);
        let len = usize::try_from(available).map_or(data.len(), |len| len.min(data.len()));
        data[..len].fill(0); // what the file does not have yet
        self.image.read_sectors(start, data)
    }

    fn write_sectors(&mut self, start: u32, data: &[u8]) -> u32 {
        if self.read_only { 0 } else { self.image.write_sectors(start, data) }
    }

    fn inject_file(&mut self, path: &str, data: &[u8]) -> bool {
        let mut write = || {
            let mut fs = FatFs::mount(&mut self.image)?;
            let mut file = fs.open(path, FA_CREATE_ALWAYS | FA_WRITE)?;
            let count = fs.write(&mut file, data);
            fs.close(file)?;
            count
        };
        write() == Ok(data.len())
    }

    fn read_file(&mut self, path: &str, start: u32, data: &mut [u8]) -> u32 {
        let mut read = || {
            let mut fs = FatFs::mount(&mut self.image)?;
            let mut file = fs.open(path, FA_READ)?;
            fs.seek(&mut file, start)?;
            fs.read(&mut file, data)
        };
        read().map_or(0, |count| count as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory that is deleted at the end.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = format!("melon_core_{}_{name}", std::process::id());
            let dir = std::env::temp_dir().join(dir);
            fs::create_dir_all(dir.join("files/sub")).expect("temporary directories work");
            Self(dir)
        }

        fn files(&self) -> PathBuf {
            self.0.join("files")
        }

        fn args(&self, size: u64, source_dir: bool) -> FatStorageArgs {
            FatStorageArgs {
                filename: self.0.join("card.img"),
                size,
                read_only: false,
                source_dir: source_dir.then(|| self.files()),
                clock: || fat_time(2026, 12, 18, 12, 0, 0),
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(card: &mut FatStorage, path: &str) -> Vec<u8> {
        let mut data = vec![0; 0x4000];
        let len = card.read_file(path, 0, &mut data);
        data.truncate(len as usize);
        data
    }

    #[test]
    fn new_cards_are_formatted() {
        let dir = TempDir::new("new");
        let mut card = FatStorage::new(dir.args(0, false)).expect("opens");
        assert_eq!(card.sector_count(), 0x10_0000);
        assert!(!card.inject_file("a/b", b"x") && card.inject_file("rom.nds", b"data"));
        let mut part = [0; 8];
        assert_eq!((card.read_file("ROM.NDS", 1, &mut part), &part[..4]), (3, &b"ata\0"[..]));
        drop(card);

        // The size is in the index, the file is shorter.
        let mut card = FatStorage::new(dir.args(0, false)).expect("opens");
        assert_eq!(read(&mut card, "rom.nds"), b"data");
        let mut sectors = [1; 1024];
        assert_eq!(card.read_sectors(0xF_FFFF, &mut sectors), 1);
        assert!(sectors[..512].iter().all(|byte| *byte == 0) && sectors[512] == 1);
        assert_eq!(card.read_sectors(0x10_0000, &mut sectors), 0);
        drop(card);

        // Another size formats it.
        let mut card = FatStorage::new(dir.args(0x100_0000, false)).expect("opens");
        assert_eq!((card.sector_count(), read(&mut card, "rom.nds").len()), (0x8000, 0));
    }

    #[test]
    fn syncs_with_a_directory() {
        let dir = TempDir::new("sync");
        let files = dir.files();
        let big: Vec<_> = (0..9000_u32).map(|i| (i >> 3) as u8).collect();
        fs::write(files.join("sub/セーブ.sav"), &big).expect("writable");
        fs::write(files.join("gone.txt"), "gone").expect("writable");
        fs::write(files.join("kept.txt"), "kept").expect("writable");

        let mut card = FatStorage::new(dir.args(0x200_0000, true)).expect("opens");
        assert_eq!(read(&mut card, "sub/セーブ.sav"), big);
        assert!(card.inject_file("sub/new file.txt", b"new"));
        {
            let mut fs = FatFs::mount(&mut card.image).expect("formatted");
            fs.unlink("gone.txt").expect("exists");
            fs.mkdir("made").expect("is new");
            fs.chmod("sub/new file.txt", AM_RDO, AM_RDO).expect("exists");
        }
        drop(card);

        let new = files.join("sub/new file.txt");
        assert_eq!(fs::read(&new).expect("exported"), b"new");
        assert!(fs::metadata(&new).expect("exported").permissions().readonly());
        assert!(files.join("made").is_dir() && !files.join("gone.txt").exists());

        // Now the other way.
        fs::remove_dir(files.join("made")).expect("exists");
        fs::write(files.join("kept.txt"), "changed").expect("writable");
        fs::remove_file(files.join("sub/セーブ.sav")).expect("exists");
        let mut card = FatStorage::new(dir.args(0, true)).expect("opens");
        assert_eq!(read(&mut card, "kept.txt"), b"changed");
        assert_eq!(read(&mut card, "sub/new file.txt"), b"new");
        assert_eq!(read(&mut card, "sub/セーブ.sav"), b"");
        let mut fs = FatFs::mount(&mut card.image).expect("formatted");
        assert_eq!(fs.stat("made"), Err(Error::NoFile));
        drop(card);
        set_accessible(&new, true);
    }

    #[test]
    fn insane_index_entries_are_dropped() {
        let dir = TempDir::new("index");
        let path = dir.0.join("test.idx");
        let text = "SIZE 4096\nDIR 0 a\nDIR 1 a\\b c\nDIR 0 x/y\nDIR 0 a/../..\n\
                    FILE 1 5 -6 7 a/b c/d\nFILE 0 5 6 7 x/y/z\nFILE 0 5 6 nothing\n";
        fs::write(&path, text).expect("writable");
        let mut index = Index { path, ..Index::default() };
        assert_eq!(index.load(), Some(4096));
        let dirs: Vec<_> = index.dirs.iter().map(|(path, flag)| (&**path, *flag)).collect();
        assert_eq!(dirs, [("a", false), ("a/b c", true)]);
        let entry =
            FileEntry { read_only: true, size: 5, last_modified: -6, last_modified_internal: 7 };
        assert_eq!(index.files, BTreeMap::from([("a/b c/d".into(), entry)]));
        index.save(4096);
        let saved = fs::read_to_string(&index.path).expect("written");
        assert_eq!(saved, "SIZE 4096\nDIR 0 a\nDIR 1 a/b c\nFILE 1 5 -6 7 a/b c/d\n");
    }

    #[test]
    fn utc_dates() {
        assert_eq!(utc_to_fat_time(951_782_399), fat_time(2000, 2, 28, 23, 59, 59));
        assert_eq!(utc_to_fat_time(951_782_400), fat_time(2000, 2, 29, 0, 0, 0));
        assert_eq!(utc_to_fat_time(1_798_761_599), fat_time(2026, 12, 31, 23, 59, 59));
    }
}
