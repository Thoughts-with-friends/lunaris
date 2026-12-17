//! Files.

use crate::{
    AM_ARC, AM_DIR, AM_RDO, Disk, Error, FatFs, Result, SECTOR_SHIFT, SECTOR_SIZE,
    dir::{Dir, is_found},
    disk_result,
    entry::{DIR_ATTR, DIR_CRT_TIME, DIR_FILE_SIZE, DIR_LST_ACC_DATE, DIR_MOD_TIME},
    ld_dword, st_dword, st_word,
};

pub const FA_READ: u8 = 0x01;
pub const FA_WRITE: u8 = 0x02;
/// Fails if the file exists.
pub const FA_CREATE_NEW: u8 = 0x04;
/// Truncates the file if it exists.
pub const FA_CREATE_ALWAYS: u8 = 0x08;
/// Creates the file if it does not exist.
pub const FA_OPEN_ALWAYS: u8 = 0x10;
/// Like [`FA_OPEN_ALWAYS`], then goes to the end.
pub const FA_OPEN_APPEND: u8 = 0x30;

const FA_SEEKEND: u8 = 0x20;
/// File has been modified
const FA_MODIFIED: u8 = 0x40;
/// `File::buf` needs to be written-back
const FA_DIRTY: u8 = 0x80;

/// An open file, to be used with the volume it is on.
#[derive(Debug)]
pub struct File {
    /// First cluster, 0 if there is none.
    sclust: u32,
    size: u32,
    flag: u8,
    /// Makes any further access fail.
    err: Option<Error>,
    /// File read/write pointer
    fptr: u32,
    /// Current cluster of `fptr` (invalid when that is 0)
    clust: u32,
    /// Sector number appearing in `buf` (0: invalid)
    sect: u32,
    /// Sector number containing the directory entry
    dir_sect: u32,
    /// Where the entry is in that sector
    dir: usize,
    buf: [u8; SECTOR_SIZE],
}

impl File {
    /// `f_size`
    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// The read/write position. It also tells how far an access came that failed.
    #[must_use]
    pub const fn position(&self) -> u32 {
        self.fptr
    }

    /// Writes back the buffer if needed.
    fn flush<D: Disk>(&mut self, disk: &mut D) -> Result<()> {
        if self.flag & FA_DIRTY != 0 {
            disk_result(disk.write(self.sect, &self.buf))?;
            self.flag &= !FA_DIRTY;
        }
        Ok(())
    }
}

/// The part of `data` that is sector `at` of it.
const fn sector_range(at: u32) -> std::ops::Range<usize> {
    let start = (at << SECTOR_SHIFT) as usize;
    start..start.wrapping_add(SECTOR_SIZE)
}

impl<D: Disk> FatFs<D> {
    /// Opens or creates a file; `mode` consists of `FA_*` flags (`f_open`).
    ///
    /// # Errors
    /// [`Error::NoFile`] or [`Error::NoPath`] if it does not exist.
    pub fn open(&mut self, path: &str, mode: u8) -> Result<File> {
        let mut mode = mode & 0x3F;
        if mode & !FA_READ != 0 {
            self.check_writable()?;
        }
        let mut dj = Self::new_dir();
        let found = self.follow_path(&mut dj, path);
        if found.is_ok() && dj.is_origin() {
            return Err(Error::InvalidName);
        }

        if mode & (FA_CREATE_ALWAYS | FA_OPEN_ALWAYS | FA_CREATE_NEW) != 0 {
            if is_found(found)? {
                if dj.attr & (AM_RDO | AM_DIR) != 0 {
                    return Err(Error::Denied); // Cannot overwrite it (R/O or DIR)
                }
                if mode & FA_CREATE_NEW != 0 {
                    return Err(Error::Exists);
                }
            } else {
                self.dir_register(&mut dj)?;
                mode |= FA_CREATE_ALWAYS; // File is created
            }
            if mode & FA_CREATE_ALWAYS != 0 {
                self.reset_file(&dj)?;
                mode |= FA_MODIFIED;
            }
        } else {
            found?;
            if dj.attr & AM_DIR != 0 {
                return Err(Error::NoFile);
            }
            if mode & FA_WRITE != 0 && dj.attr & AM_RDO != 0 {
                return Err(Error::Denied);
            }
        }

        let mut file = File {
            sclust: self.ld_clust(dj.dir),
            size: ld_dword(self.entry(dj.dir), DIR_FILE_SIZE),
            flag: mode,
            err: None,
            fptr: 0,
            clust: 0,
            sect: 0,
            dir_sect: self.winsect,
            dir: dj.dir,
            buf: [0; SECTOR_SIZE],
        };
        if mode & FA_SEEKEND != 0 && file.size > 0 {
            self.seek_end(&mut file)?;
        }
        Ok(file)
    }

    /// Set directory entry initial state, and frees what the file contained.
    fn reset_file(&mut self, dj: &Dir) -> Result<()> {
        let time = self.disk.time();
        let clst = self.ld_clust(dj.dir);
        self.st_clust(dj.dir, 0);
        let entry = self.entry(dj.dir);
        st_dword(entry, DIR_CRT_TIME, time);
        st_dword(entry, DIR_MOD_TIME, time);
        entry[DIR_ATTR] = AM_ARC;
        st_dword(entry, DIR_FILE_SIZE, 0);
        self.win_dirty = true;
        if clst != 0 {
            let sect = self.winsect;
            self.remove_chain(clst, 0)?;
            let res = self.move_window(sect);
            self.last_clst = clst.wrapping_sub(1); // Reuse the cluster hole
            res?;
        }
        Ok(())
    }

    /// Seek to end of file if `FA_OPEN_APPEND` is specified.
    fn seek_end(&mut self, file: &mut File) -> Result<()> {
        file.fptr = file.size;
        let bcs = self.csize << SECTOR_SHIFT;
        file.clust = file.sclust;
        let mut ofs = file.size;
        while ofs > bcs {
            file.clust = self.get_fat(file.clust)?;
            if file.clust == 0 {
                return Err(Error::Internal);
            }
            ofs = ofs.wrapping_sub(bcs);
        }
        if ofs & 0x1FF != 0 {
            file.sect = self.clst2sect(file.clust)?.wrapping_add(ofs >> SECTOR_SHIFT);
            disk_result(self.disk.read(file.sect, &mut file.buf))?;
        }
        Ok(())
    }

    /// Reads to `data`, returning how much there was (`f_read`).
    ///
    /// # Errors
    /// [`Error::Denied`] without [`FA_READ`].
    pub fn read(&mut self, file: &mut File, data: &mut [u8]) -> Result<usize> {
        file.err.map_or(Ok(()), Err)?;
        if file.flag & FA_READ == 0 {
            return Err(Error::Denied);
        }
        let remain = file.size.wrapping_sub(file.fptr) as usize;
        let len = data.len().min(remain);
        let res = self.read_data(file, &mut data[..len]);
        file.err = res.err();
        res.map(|()| len)
    }

    /// Sector of `fptr`, which is at the start of it, in its cluster.
    const fn sector_in_cluster(&self, file: &File) -> u32 {
        (file.fptr >> SECTOR_SHIFT) & self.csize.wrapping_sub(1)
    }

    /// Number of contiguous sectors for `len` bytes, clipped at cluster boundary.
    fn contiguous(&self, csect: u32, len: usize) -> u32 {
        u32::try_from(len >> SECTOR_SHIFT).unwrap_or(u32::MAX).min(self.csize.wrapping_sub(csect))
    }

    fn read_data(&mut self, file: &mut File, mut data: &mut [u8]) -> Result<()> {
        while !data.is_empty() {
            let mut done = 0;
            if file.fptr & 0x1FF == 0 {
                let csect = self.sector_in_cluster(file);
                if csect == 0 {
                    let clst = if file.fptr == 0 { file.sclust } else { self.get_fat(file.clust)? };
                    if clst < 2 {
                        return Err(Error::Internal);
                    }
                    file.clust = clst;
                }
                let sect = self.clst2sect(file.clust)?.wrapping_add(csect);
                let cc = self.contiguous(csect, data.len());
                if cc > 0 {
                    // Read maximum contiguous sectors directly
                    done = (cc << SECTOR_SHIFT) as usize;
                    disk_result(self.disk.read(sect, &mut data[..done]))?;
                    let cached = file.sect.wrapping_sub(sect);
                    if file.flag & FA_DIRTY != 0 && cached < cc {
                        data[sector_range(cached)].copy_from_slice(&file.buf);
                    }
                } else {
                    if file.sect != sect {
                        file.flush(&mut self.disk)?;
                        disk_result(self.disk.read(sect, &mut file.buf))?;
                    }
                    file.sect = sect;
                }
            }
            if done == 0 {
                // Extract partial sector
                let from = &file.buf[(file.fptr & 0x1FF) as usize..];
                done = from.len().min(data.len());
                data[..done].copy_from_slice(&from[..done]);
            }
            file.fptr = file.fptr.wrapping_add(done as u32);
            data = &mut data[done..];
        }
        Ok(())
    }

    /// Writes `data`, returning how much fit on the disk (`f_write`).
    ///
    /// # Errors
    /// [`Error::Denied`] without [`FA_WRITE`].
    pub fn write(&mut self, file: &mut File, data: &[u8]) -> Result<usize> {
        file.err.map_or(Ok(()), Err)?;
        if file.flag & FA_WRITE == 0 {
            return Err(Error::Denied);
        }
        // file size cannot reach 4 GiB at FAT volume
        let len = data.len().min((0xFFFF_FFFF_u32.wrapping_sub(file.fptr)) as usize);
        let res = self.write_data(file, &data[..len]);
        file.err = res.err();
        let left = res?;
        file.flag |= FA_MODIFIED;
        Ok(len.wrapping_sub(left))
    }

    /// Returns how much is left when the disk is full.
    fn write_data(&mut self, file: &mut File, mut data: &[u8]) -> Result<usize> {
        while !data.is_empty() {
            let mut done = 0;
            if file.fptr & 0x1FF == 0 {
                let csect = self.sector_in_cluster(file);
                if csect == 0 {
                    let clst = if file.fptr != 0 {
                        self.create_chain(file.clust)?
                    } else if file.sclust == 0 {
                        self.create_chain(0)?
                    } else {
                        Some(file.sclust)
                    };
                    let Some(clst) = clst else { break };
                    if clst == 1 {
                        return Err(Error::Internal);
                    }
                    file.clust = clst;
                    if file.sclust == 0 {
                        file.sclust = clst;
                    }
                }
                file.flush(&mut self.disk)?;
                let sect = self.clst2sect(file.clust)?.wrapping_add(csect);
                let cc = self.contiguous(csect, data.len());
                if cc > 0 {
                    // Write maximum contiguous sectors directly
                    done = (cc << SECTOR_SHIFT) as usize;
                    disk_result(self.disk.write(sect, &data[..done]))?;
                    let cached = file.sect.wrapping_sub(sect);
                    if cached < cc {
                        // Refill sector cache if it gets invalidated by the direct write
                        file.buf.copy_from_slice(&data[sector_range(cached)]);
                        file.flag &= !FA_DIRTY;
                    }
                } else {
                    if file.sect != sect && file.fptr < file.size {
                        disk_result(self.disk.read(sect, &mut file.buf))?;
                    }
                    file.sect = sect;
                }
            }
            if done == 0 {
                // Fit data to the sector
                let to = &mut file.buf[(file.fptr & 0x1FF) as usize..];
                done = to.len().min(data.len());
                to[..done].copy_from_slice(&data[..done]);
                file.flag |= FA_DIRTY;
            }
            file.fptr = file.fptr.wrapping_add(done as u32);
            file.size = file.size.max(file.fptr);
            data = &data[done..];
        }
        Ok(data.len())
    }

    /// Writes everything that is cached (`f_sync`).
    ///
    /// # Errors
    /// If the disk fails.
    pub fn sync(&mut self, file: &mut File) -> Result<()> {
        if file.flag & FA_MODIFIED == 0 {
            return Ok(());
        }
        file.flush(&mut self.disk)?;
        // Update the directory entry
        let time = self.disk.time();
        self.move_window(file.dir_sect)?;
        self.st_clust(file.dir, file.sclust);
        let entry = self.entry(file.dir);
        entry[DIR_ATTR] |= AM_ARC;
        st_dword(entry, DIR_FILE_SIZE, file.size);
        st_dword(entry, DIR_MOD_TIME, time);
        st_word(entry, DIR_LST_ACC_DATE, 0);
        self.win_dirty = true;
        let res = self.sync_fs();
        file.flag &= !FA_MODIFIED;
        res
    }

    /// [`Self::sync`], and that was it (`f_close`).
    ///
    /// # Errors
    /// If the disk fails.
    pub fn close(&mut self, mut file: File) -> Result<()> {
        self.sync(&mut file)
    }

    /// Moves the read/write position (`f_lseek`). In a file open for writing,
    /// that may extend it.
    ///
    /// # Errors
    /// If the disk cannot be read, or is damaged.
    pub fn seek(&mut self, file: &mut File, ofs: u32) -> Result<()> {
        file.err.map_or(Ok(()), Err)?;
        let res = self.seek_to(file, ofs);
        file.err = res.err();
        res
    }

    fn seek_to(&mut self, file: &mut File, mut ofs: u32) -> Result<()> {
        if ofs > file.size && file.flag & FA_WRITE == 0 {
            ofs = file.size;
        }
        let old = file.fptr;
        file.fptr = 0;
        let mut nsect = 0;
        if ofs > 0 {
            let bcs = self.csize << SECTOR_SHIFT;
            let cluster = |ofs: u32| ofs.wrapping_sub(1) & !bcs.wrapping_sub(1);
            let mut clst;
            if old > 0 && cluster(ofs) >= cluster(old) {
                // When seek to same or following cluster, start from the current one
                file.fptr = cluster(old);
                ofs = ofs.wrapping_sub(file.fptr);
                clst = file.clust;
            } else {
                clst = file.sclust; // start from the first cluster
                if clst == 0 {
                    clst = self.create_chain(0)?.unwrap_or(0);
                    file.sclust = clst;
                }
                file.clust = clst;
            }
            if clst != 0 {
                while ofs > bcs {
                    ofs = ofs.wrapping_sub(bcs);
                    file.fptr = file.fptr.wrapping_add(bcs);
                    if file.flag & FA_WRITE != 0 {
                        // Follow chain with forced stretch
                        let Some(next) = self.create_chain(clst)? else {
                            ofs = 0; // Clip file size in case of disk full
                            break;
                        };
                        clst = next;
                    } else {
                        clst = self.get_fat(clst)?;
                    }
                    if clst <= 1 || clst >= self.n_fatent {
                        return Err(Error::Internal);
                    }
                    file.clust = clst;
                }
                file.fptr = file.fptr.wrapping_add(ofs);
                if ofs & 0x1FF != 0 {
                    nsect = self.clst2sect(clst)?.wrapping_add(ofs >> SECTOR_SHIFT);
                }
            }
        }
        if file.fptr > file.size {
            // Set file change flag if the file size is extended
            file.size = file.fptr;
            file.flag |= FA_MODIFIED;
        }
        if file.fptr & 0x1FF != 0 && nsect != file.sect {
            file.flush(&mut self.disk)?;
            disk_result(self.disk.read(nsect, &mut file.buf))?;
            file.sect = nsect;
        }
        Ok(())
    }

    /// Cuts the file off at the current position (`f_truncate`).
    ///
    /// # Errors
    /// [`Error::Denied`] without [`FA_WRITE`].
    pub fn truncate(&mut self, file: &mut File) -> Result<()> {
        file.err.map_or(Ok(()), Err)?;
        if file.flag & FA_WRITE == 0 {
            return Err(Error::Denied);
        }
        if file.fptr < file.size {
            let res = if file.fptr == 0 {
                // When set file size to zero, remove entire cluster chain
                let clst = std::mem::take(&mut file.sclust);
                self.remove_chain(clst, 0)
            } else {
                self.get_fat(file.clust).and_then(|next| {
                    if next < self.n_fatent { self.remove_chain(next, file.clust) } else { Ok(()) }
                })
            };
            file.size = file.fptr; // Set file size to current read/write point
            file.flag |= FA_MODIFIED;
            file.err = res.and_then(|()| file.flush(&mut self.disk)).err();
        }
        file.err.map_or(Ok(()), Err)
    }
}
