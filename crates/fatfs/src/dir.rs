//! Directories, and everything that only changes them.

use crate::{
    AM_ARC, AM_DIR, AM_HID, AM_LFN, AM_MASK, AM_RDO, AM_SYS, AM_VOL, Disk, Error, FatFs, Result,
    SECTOR_SHIFT,
    entry::{
        DDEM, DIR_ATTR, DIR_FILE_SIZE, DIR_MOD_TIME, DIR_NAME, DIR_NT_RES, LDIR_CHKSUM, LLEF,
        SZDIRE, cmp_lfn, gen_numname, pick_lfn, put_lfn, sfn_chars, sum_sfn,
    },
    ld_dword,
    name::{
        NS_BODY, NS_EXT, NS_LAST, NS_LFN, NS_LOSS, NS_NOLFN, NS_NONAME, NSFLAG, Path, ShortName,
        create_name, to_utf8,
    },
    st_dword,
    unicode::oem_to_uni,
    volume::FatType,
};

/// Max size of a directory
const MAX_DIR: u32 = 0x20_0000;
/// For [`Dir::blk_ofs`]: there is no long name.
const NO_LFN: u32 = 0xFFFF_FFFF;

/// A directory object.
#[derive(Debug, Clone)]
pub struct Dir {
    /// Attribute of the object that was found.
    pub(crate) attr: u8,
    /// First cluster of the directory; 0 for the root.
    pub(crate) sclust: u32,
    /// Current read/write offset
    dptr: u32,
    /// Current cluster
    clust: u32,
    /// Current sector (0: Read operation has terminated)
    sect: u32,
    /// Where the entry is in the window.
    pub(crate) dir: usize,
    pub(crate) name: ShortName,
    /// Offset of the first entry of the object.
    blk_ofs: u32,
}

/// `FILINFO`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// The long name if there is a valid one, or else the short one. `?` if
    /// neither is valid; such an object is inaccessible.
    pub name: String,
    /// The short name, empty if `name` is the same.
    pub alt_name: String,
    pub size: u32,
    /// When it was modified, as [`fat_time`](crate::fat_time) gives it.
    pub time: u32,
    /// `AM_*` flags
    pub attributes: u8,
}

impl FileInfo {
    #[must_use]
    pub const fn is_dir(&self) -> bool {
        self.attributes & AM_DIR != 0
    }

    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.attributes & AM_RDO != 0
    }
}

impl Dir {
    /// One whose entries start at `sclust`.
    const fn at(sclust: u32) -> Self {
        Self { attr: 0, sclust, dptr: 0, clust: 0, sect: 0, dir: 0, name: [0; 12], blk_ofs: NO_LFN }
    }

    /// The path led to the root directory, not to an entry.
    pub(crate) const fn is_origin(&self) -> bool {
        self.name[NSFLAG] & NS_NONAME != 0
    }
}

/// What is expected when something is to be found, if it may be missing.
pub fn is_found(res: Result<()>) -> Result<bool> {
    match res {
        Ok(()) => Ok(true),
        Err(Error::NoFile) => Ok(false),
        Err(err) => Err(err),
    }
}

impl<D: Disk> FatFs<D> {
    /// Set directory index.
    fn dir_sdi(&mut self, dp: &mut Dir, mut ofs: u32) -> Result<()> {
        if ofs >= MAX_DIR || ofs & 0x1F != 0 {
            return Err(Error::Internal);
        }
        dp.dptr = ofs;
        let mut clst = dp.sclust;
        if clst == 0 && self.fat_type == FatType::Fat32 {
            clst = self.dirbase;
        }

        if clst == 0 {
            // Static table (root-directory on the FAT volume)
            if ofs >> 5 >= self.n_rootdir.into() {
                return Err(Error::Internal);
            }
            dp.sect = self.dirbase;
        } else {
            // Dynamic table (sub-directory or root-directory on the FAT32 volume)
            let csz = self.csize << SECTOR_SHIFT;
            while ofs >= csz {
                clst = self.get_fat(clst)?;
                if clst < 2 || clst >= self.n_fatent {
                    return Err(Error::Internal);
                }
                ofs = ofs.wrapping_sub(csz);
            }
            dp.sect = self.clst2sect(clst).unwrap_or(0);
        }
        dp.clust = clst;
        if dp.sect == 0 {
            return Err(Error::Internal);
        }
        dp.sect = dp.sect.wrapping_add(ofs >> SECTOR_SHIFT);
        dp.dir = (ofs & 0x1FF) as usize;
        Ok(())
    }

    /// Move directory table index next; [`Error::NoFile`] at the end, unless the
    /// directory is to be stretched.
    fn dir_next(&mut self, dp: &mut Dir, stretch: bool) -> Result<()> {
        let ofs = dp.dptr.wrapping_add(SZDIRE as u32);
        if ofs >= MAX_DIR {
            dp.sect = 0;
        }
        if dp.sect == 0 {
            return Err(Error::NoFile);
        }

        if ofs & 0x1FF == 0 {
            dp.sect = dp.sect.wrapping_add(1);
            if dp.clust == 0 {
                if ofs >> 5 >= self.n_rootdir.into() {
                    dp.sect = 0;
                    return Err(Error::NoFile);
                }
            } else if (ofs >> SECTOR_SHIFT) & self.csize.wrapping_sub(1) == 0 {
                let mut clst = self.get_fat(dp.clust)?;
                if clst == 0 {
                    return Err(Error::Internal);
                }
                if clst >= self.n_fatent {
                    if !stretch {
                        dp.sect = 0;
                        return Err(Error::NoFile);
                    }
                    clst = self.create_chain(dp.clust)?.ok_or(Error::Denied)?;
                    self.dir_clear(clst).map_err(|_| Error::Disk)?;
                }
                dp.clust = clst;
                dp.sect = self.clst2sect(clst).unwrap_or(0);
            }
        }
        dp.dptr = ofs;
        dp.dir = (ofs & 0x1FF) as usize;
        Ok(())
    }

    /// Reserve a block of directory entries; the last one is current then.
    fn dir_alloc(&mut self, dp: &mut Dir, n_ent: u32) -> Result<()> {
        let mut alloc = || -> Result<()> {
            self.dir_sdi(dp, 0)?;
            let mut n = 0_u32;
            loop {
                self.move_window(dp.sect)?;
                if matches!(self.entry(dp.dir)[DIR_NAME], DDEM | 0) {
                    n = n.wrapping_add(1);
                    if n == n_ent {
                        return Ok(());
                    }
                } else {
                    n = 0; // Not a free entry, restart to search
                }
                self.dir_next(dp, true)?;
            }
        };
        match alloc() {
            Err(Error::NoFile) => Err(Error::Denied), // No directory entry to allocate
            res => res,
        }
    }

    /// Goes to the next file, or directory.
    fn dir_read(&mut self, dp: &mut Dir) -> Result<()> {
        let mut ord = 0xFF;
        let mut sum = 0xFF;
        let mut read = || -> Result<()> {
            while dp.sect != 0 {
                self.move_window(dp.sect)?;
                let entry = *self.entry(dp.dir);
                let mut first = entry[DIR_NAME];
                if first == 0 {
                    break; // Reached to end of the directory
                }
                dp.attr = entry[DIR_ATTR] & AM_MASK;
                if first == DDEM || first == b'.' || dp.attr & !AM_ARC == AM_VOL {
                    ord = 0xFF; // An entry without valid data
                } else if dp.attr == AM_LFN {
                    if first & LLEF != 0 {
                        // Start of an LFN sequence
                        sum = entry[LDIR_CHKSUM];
                        first &= !LLEF;
                        ord = first;
                        dp.blk_ofs = dp.dptr;
                    }
                    let valid = first == ord
                        && sum == entry[LDIR_CHKSUM]
                        && pick_lfn(&mut self.lfnbuf, &entry);
                    ord = if valid { ord.wrapping_sub(1) } else { 0xFF };
                } else {
                    if ord != 0 || sum != sum_sfn(&entry) {
                        dp.blk_ofs = NO_LFN;
                    }
                    return Ok(());
                }
                self.dir_next(dp, false)?;
            }
            Err(Error::NoFile)
        };
        let res = read();
        if res.is_err() {
            dp.sect = 0; // Terminate the read operation on error or EOT
        }
        res
    }

    /// Finds the object named `dp.name` or like the LFN buffer.
    fn dir_find(&mut self, dp: &mut Dir) -> Result<()> {
        self.dir_sdi(dp, 0)?;
        let mut ord = 0xFF;
        let mut sum = 0xFF;
        dp.blk_ofs = NO_LFN;
        loop {
            self.move_window(dp.sect)?;
            let entry = *self.entry(dp.dir);
            let mut first = entry[DIR_NAME];
            if first == 0 {
                return Err(Error::NoFile);
            }
            dp.attr = entry[DIR_ATTR] & AM_MASK;
            if first == DDEM || (dp.attr & AM_VOL != 0 && dp.attr != AM_LFN) {
                // An entry without valid data
                ord = 0xFF;
                dp.blk_ofs = NO_LFN;
            } else if dp.attr == AM_LFN {
                if dp.name[NSFLAG] & NS_NOLFN == 0 {
                    if first & LLEF != 0 {
                        // Start of LFN sequence
                        sum = entry[LDIR_CHKSUM];
                        first &= !LLEF;
                        ord = first;
                        dp.blk_ofs = dp.dptr;
                    }
                    let valid =
                        first == ord && sum == entry[LDIR_CHKSUM] && cmp_lfn(&self.lfnbuf, &entry);
                    ord = if valid { ord.wrapping_sub(1) } else { 0xFF };
                }
            } else {
                if ord == 0 && sum == sum_sfn(&entry) {
                    return Ok(()); // LFN matched
                }
                if dp.name[NSFLAG] & NS_LOSS == 0 && entry[..11] == dp.name[..11] {
                    return Ok(()); // SFN matched
                }
                ord = 0xFF;
                dp.blk_ofs = NO_LFN;
            }
            self.dir_next(dp, false)?;
        }
    }

    /// Register an object to the directory. Its entry is in the window then.
    pub(crate) fn dir_register(&mut self, dp: &mut Dir) -> Result<()> {
        if dp.is_origin() {
            return Err(Error::InvalidName);
        }
        let len = self.lfnbuf.iter().take_while(|chr| **chr != 0).count() as u32;

        let sn = dp.name;
        if sn[NSFLAG] & NS_LOSS != 0 {
            // When LFN is out of 8.3 format, generate a numbered name
            let mut n = 1_u32;
            loop {
                dp.name = gen_numname(&sn, &self.lfnbuf, n);
                dp.name[NSFLAG] = NS_NOLFN; // Find only SFN
                if !is_found(self.dir_find(dp))? {
                    break;
                }
                n = n.wrapping_add(1);
                if n == 100 {
                    return Err(Error::Denied); // Abort if too many collisions
                }
            }
            dp.name[NSFLAG] = sn[NSFLAG];
        }

        // Create an SFN with/without LFNs.
        let n_lfn = if sn[NSFLAG] & NS_LFN != 0 { len.div_ceil(13) } else { 0 };
        self.dir_alloc(dp, n_lfn.wrapping_add(1))?;
        if n_lfn != 0 {
            self.dir_sdi(dp, dp.dptr.wrapping_sub(n_lfn << 5))?;
            let sum = sum_sfn(&dp.name);
            for ord in (1..=n_lfn).rev() {
                // Store LFN entries in bottom first
                self.move_window(dp.sect)?;
                let entry = self.win[dp.dir..].first_chunk_mut().expect("entries are aligned");
                put_lfn(&self.lfnbuf, entry, ord as u8, sum);
                self.win_dirty = true;
                self.dir_next(dp, false)?;
            }
        }

        // Set SFN entry
        self.move_window(dp.sect)?;
        let entry = self.entry(dp.dir);
        entry.fill(0);
        entry[..11].copy_from_slice(&dp.name[..11]);
        entry[DIR_NT_RES] = dp.name[NSFLAG] & (NS_BODY | NS_EXT);
        self.win_dirty = true;
        Ok(())
    }

    /// Remove an object from the directory.
    fn dir_remove(&mut self, dp: &mut Dir) -> Result<()> {
        let last = dp.dptr;
        if dp.blk_ofs != NO_LFN {
            // Goto top of the entry block if LFN is exist
            self.dir_sdi(dp, dp.blk_ofs)?;
        }
        loop {
            self.move_window(dp.sect)?;
            self.entry(dp.dir)[DIR_NAME] = DDEM;
            self.win_dirty = true;
            if dp.dptr >= last {
                return Ok(());
            }
            if !is_found(self.dir_next(dp, false))? {
                return Err(Error::Internal);
            }
        }
    }

    /// Get file information from directory entry.
    fn get_fileinfo(&mut self, dp: &Dir) -> FileInfo {
        let entry = *self.entry(dp.dir);
        let mut name = None;
        if dp.blk_ofs != NO_LFN {
            name = to_utf8(self.lfnbuf.iter().copied().take_while(|chr| *chr != 0), 255);
        }

        // Wrong characters become unpaired surrogates, which are invalid as well
        let chars = sfn_chars(entry.first_chunk().expect("11 of 32")).map(|chr| {
            let chr = oem_to_uni(chr);
            if chr == 0 { 0xD800 } else { chr }
        });
        let mut alt_name = to_utf8(chars, 12).unwrap_or_default();

        let name = name.filter(|name| !name.is_empty()).unwrap_or_else(|| {
            if alt_name.is_empty() {
                // If LFN and SFN both are invalid, this object is inaccessible
                return "?".into();
            }
            let case = entry[DIR_NT_RES];
            let mut flag = NS_BODY;
            let with_case = |chr: char| {
                if chr == '.' {
                    flag = NS_EXT;
                }
                if case & flag != 0 { chr.to_ascii_lowercase() } else { chr }
            };
            let name = alt_name.chars().map(with_case).collect();
            if case == 0 {
                alt_name.clear(); // not needed if neither LFN nor case info is exist
            }
            name
        });

        FileInfo {
            name,
            alt_name,
            size: ld_dword(&entry, DIR_FILE_SIZE),
            time: ld_dword(&entry, DIR_MOD_TIME),
            attributes: entry[DIR_ATTR] & AM_MASK,
        }
    }

    /// Finds the object at the path. [`Error::NoFile`] if only that is missing,
    /// not a directory before it; then `dp` is where it would be.
    pub(crate) fn follow_path(&mut self, dp: &mut Dir, path: &str) -> Result<()> {
        let mut path = Path(path.as_bytes());
        path.skip_separators();
        dp.sclust = 0; // Start from the root directory

        if path.is_end() {
            // Null path name is the origin directory itself
            dp.name[NSFLAG] = NS_NONAME;
            return self.dir_sdi(dp, 0);
        }
        loop {
            dp.name = create_name(&mut self.lfnbuf, &mut path)?;
            let last = dp.name[NSFLAG] & NS_LAST != 0;
            match self.dir_find(dp) {
                // Adjust error code if not last segment
                Err(Error::NoFile) if !last => return Err(Error::NoPath),
                res => res?,
            }
            if last {
                return Ok(());
            }
            // Get into the sub-directory
            if dp.attr & AM_DIR == 0 {
                return Err(Error::NoPath);
            }
            dp.sclust = self.ld_clust(dp.dir);
        }
    }

    pub(crate) const fn new_dir() -> Dir {
        Dir::at(0)
    }

    /// [`Self::follow_path`] to something other than the root directory.
    fn find(&mut self, path: &str) -> Result<Dir> {
        let mut dj = Self::new_dir();
        self.follow_path(&mut dj, path)?;
        if dj.is_origin() { Err(Error::InvalidName) } else { Ok(dj) }
    }

    /// Opens a directory for [`read_dir`](Self::read_dir) (`f_opendir`).
    ///
    /// # Errors
    /// [`Error::NoPath`] if there is none.
    pub fn open_dir(&mut self, path: &str) -> Result<Dir> {
        let mut dp = Self::new_dir();
        match self.follow_path(&mut dp, path) {
            Err(Error::NoFile) => return Err(Error::NoPath),
            res => res?,
        }
        if !dp.is_origin() {
            if dp.attr & AM_DIR == 0 {
                return Err(Error::NoPath); // This object is a file
            }
            dp.sclust = self.ld_clust(dp.dir);
        }
        match self.dir_sdi(&mut dp, 0) {
            Err(Error::NoFile) => Err(Error::NoPath),
            res => res.map(|()| dp),
        }
    }

    /// The next entry of a directory, `None` at its end (`f_readdir`).
    ///
    /// # Errors
    /// If the disk cannot be read, or is damaged.
    pub fn read_dir(&mut self, dir: &mut Dir) -> Result<Option<FileInfo>> {
        if !is_found(self.dir_read(dir))? {
            return Ok(None);
        }
        let info = self.get_fileinfo(dir);
        is_found(self.dir_next(dir, false))?;
        Ok(Some(info))
    }

    /// Starts over (`f_readdir` without a `FILINFO`).
    ///
    /// # Errors
    /// If the directory is invalid.
    pub fn rewind_dir(&mut self, dir: &mut Dir) -> Result<()> {
        self.dir_sdi(dir, 0)
    }

    /// Information about a file or directory (`f_stat`).
    ///
    /// # Errors
    /// [`Error::NoFile`] or [`Error::NoPath`] if it does not exist.
    pub fn stat(&mut self, path: &str) -> Result<FileInfo> {
        let dj = self.find(path)?;
        Ok(self.get_fileinfo(&dj))
    }

    /// Deletes a file or an empty directory (`f_unlink`).
    ///
    /// # Errors
    /// [`Error::Denied`] if it is read-only, or not empty.
    pub fn unlink(&mut self, path: &str) -> Result<()> {
        self.check_writable()?;
        let mut dj = self.find(path)?;
        if dj.attr & AM_RDO != 0 {
            return Err(Error::Denied);
        }
        let dclst = self.ld_clust(dj.dir);
        if dj.attr & AM_DIR != 0 {
            let mut sdj = Dir::at(dclst);
            self.dir_sdi(&mut sdj, 0)?;
            if is_found(self.dir_read(&mut sdj))? {
                return Err(Error::Denied); // Not empty
            }
        }
        self.dir_remove(&mut dj)?;
        if dclst != 0 {
            self.remove_chain(dclst, 0)?;
        }
        self.sync_fs()
    }

    /// Creates a directory (`f_mkdir`).
    ///
    /// # Errors
    /// [`Error::Exists`] if there is something like that already.
    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        self.check_writable()?;
        let mut dj = Self::new_dir();
        if is_found(self.follow_path(&mut dj, path))? {
            return Err(Error::Exists);
        }
        let dcl = self.create_chain(0)?.ok_or(Error::Denied)?;
        let time = self.disk.time();
        if let Err(err) = self.fill_new_dir(&mut dj, dcl, time) {
            let _ = self.remove_chain(dcl, 0);
            return Err(err);
        }
        st_dword(self.entry(dj.dir), DIR_MOD_TIME, time);
        self.st_clust(dj.dir, dcl);
        self.entry(dj.dir)[DIR_ATTR] = AM_DIR;
        self.win_dirty = true;
        self.sync_fs()
    }

    /// Creates the dot entries, and registers the directory to its parent.
    fn fill_new_dir(&mut self, dj: &mut Dir, dcl: u32, time: u32) -> Result<()> {
        self.dir_clear(dcl).map_err(|_| Error::Disk)?;
        for (at, name, clst) in [(0, b".          ", dcl), (SZDIRE, b"..         ", dj.sclust)] {
            let entry = self.entry(at);
            entry[..11].copy_from_slice(name);
            entry[DIR_ATTR] = AM_DIR;
            st_dword(entry, DIR_MOD_TIME, time);
            self.st_clust(at, clst);
        }
        self.win_dirty = true;
        self.dir_register(dj)
    }

    /// Renames or moves a file or directory (`f_rename`).
    ///
    /// # Errors
    /// [`Error::Exists`] if there is something at the new path.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<()> {
        self.check_writable()?;
        let mut djo = self.find(old)?;
        let saved = *self.entry(djo.dir);
        let mut djn = djo.clone();
        if is_found(self.follow_path(&mut djn, new))?
            && (djn.sclust, djn.dptr) != (djo.sclust, djo.dptr)
        {
            return Err(Error::Exists);
        }
        self.dir_register(&mut djn)?;

        // Copy directory entry of the object except name
        let entry = self.entry(djn.dir);
        entry[13..].copy_from_slice(&saved[13..]);
        entry[DIR_ATTR] = saved[DIR_ATTR];
        let is_dir = saved[DIR_ATTR] & AM_DIR != 0;
        if !is_dir {
            entry[DIR_ATTR] |= AM_ARC;
        }
        self.win_dirty = true;
        if is_dir && djo.sclust != djn.sclust {
            // Update .. entry in the sub-directory if needed
            let sect = self.clst2sect(self.ld_clust(djn.dir))?;
            self.move_window(sect)?;
            if self.entry(SZDIRE)[1] == b'.' {
                self.st_clust(SZDIRE, djn.sclust);
                self.win_dirty = true;
            }
        }
        self.dir_remove(&mut djo)?;
        self.sync_fs()
    }

    /// Changes those attributes that are in `mask` (`f_chmod`).
    ///
    /// # Errors
    /// [`Error::NoFile`] or [`Error::NoPath`] if it does not exist.
    pub fn chmod(&mut self, path: &str, attributes: u8, mask: u8) -> Result<()> {
        self.check_writable()?;
        let dj = self.find(path)?;
        let mask = mask & (AM_RDO | AM_HID | AM_SYS | AM_ARC);
        let entry = self.entry(dj.dir);
        entry[DIR_ATTR] = attributes & mask | entry[DIR_ATTR] & !mask;
        self.win_dirty = true;
        self.sync_fs()
    }

    /// Changes when it was modified (`f_utime`).
    ///
    /// # Errors
    /// [`Error::NoFile`] or [`Error::NoPath`] if it does not exist.
    pub fn set_time(&mut self, path: &str, time: u32) -> Result<()> {
        self.check_writable()?;
        let dj = self.find(path)?;
        st_dword(self.entry(dj.dir), DIR_MOD_TIME, time);
        self.win_dirty = true;
        self.sync_fs()
    }
}
