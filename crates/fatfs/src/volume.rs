//! The volume: mounting it, its disk access window, and its allocation table.

use crate::{
    Disk, Error, Result, SECTOR_SHIFT, SECTOR_SIZE, disk_result, entry::SZDIRE, ld_dword, ld_word,
    st_dword, st_word,
};

// Max number of clusters. They differ from the specs, but are right for real
// DOS/Windows behavior; that of FAT32 is a practical limit.
pub const MAX_FAT12: u32 = 0xFF5;
pub const MAX_FAT16: u32 = 0xFFF5;
pub const MAX_FAT32: u32 = 0x0FFF_FFF5;

// The boot sector.
pub const BS_JMP_BOOT: usize = 0;
pub const BPB_BYTS_PER_SEC: usize = 11;
pub const BPB_SEC_PER_CLUS: usize = 13;
pub const BPB_RSVD_SEC_CNT: usize = 14;
pub const BPB_NUM_FATS: usize = 16;
pub const BPB_ROOT_ENT_CNT: usize = 17;
pub const BPB_TOT_SEC16: usize = 19;
pub const BPB_MEDIA: usize = 21;
pub const BPB_FAT_SZ16: usize = 22;
pub const BPB_SEC_PER_TRK: usize = 24;
pub const BPB_NUM_HEADS: usize = 26;
pub const BPB_HIDD_SEC: usize = 28;
pub const BPB_TOT_SEC32: usize = 32;
pub const BS_55AA: usize = 510;
// of FAT32
pub const BPB_FAT_SZ32: usize = 36;
pub const BPB_FS_VER32: usize = 42;
pub const BPB_ROOT_CLUS32: usize = 44;
pub const BPB_FS_INFO32: usize = 48;
pub const BS_FIL_SYS_TYPE32: usize = 82;

// The FSINFO sector.
pub const FSI_LEAD_SIG: usize = 0;
pub const FSI_STRUC_SIG: usize = 484;
pub const FSI_FREE_COUNT: usize = 488;
pub const FSI_NXT_FREE: usize = 492;

// The partition table.
pub const MBR_TABLE: usize = 446;
pub const SZ_PTE: usize = 16;
pub const PTE_ST_LBA: usize = 8;

/// The end of a chain in the allocation table.
const END_OF_CHAIN: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FatType {
    Fat12,
    Fat16,
    Fat32,
}

/// A mounted volume.
pub struct FatFs<D> {
    pub(crate) disk: D,
    pub(crate) fat_type: FatType,
    /// Number of allocation tables, 1 or 2.
    n_fats: u8,
    /// Number of entries in the root directory, except on FAT32.
    pub(crate) n_rootdir: u16,
    /// Sectors per cluster, a power of 2.
    pub(crate) csize: u32,
    pub(crate) lfnbuf: [u16; 256],

    pub(crate) last_clst: u32,
    /// Invalid if there are not that many clusters.
    pub(crate) free_clst: u32,
    /// Whether the FSINFO sector is updated at all, and needs to be.
    fsinfo_enabled: bool,
    pub(crate) fsinfo_dirty: bool,

    /// Number of clusters + 2.
    pub(crate) n_fatent: u32,
    /// Sectors of an allocation table.
    fsize: u32,
    volbase: u32,
    pub(crate) fatbase: u32,
    /// Sector of the root directory, or its cluster on FAT32.
    pub(crate) dirbase: u32,
    database: u32,

    /// The sector in `win`.
    pub(crate) winsect: u32,
    /// Whether it needs to be written back.
    pub(crate) win_dirty: bool,
    pub(crate) win: [u8; SECTOR_SIZE],
}

/// What a sector is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BootSector {
    Fat,
    /// Maybe with a partition table.
    Other,
    Invalid,
    DiskError,
}

impl<D: Disk> FatFs<D> {
    /// # Errors
    /// [`Error::Disk`], or [`Error::NoFilesystem`] if neither `disk` nor any
    /// of its partitions is a valid FAT volume.
    pub fn mount(disk: D) -> Result<Self> {
        let mut fs = Self {
            disk,
            fat_type: FatType::Fat12,
            n_fats: 0,
            n_rootdir: 0,
            csize: 0,
            lfnbuf: [0; 256],
            last_clst: 0xFFFF_FFFF,
            free_clst: 0xFFFF_FFFF,
            fsinfo_enabled: false,
            fsinfo_dirty: false,
            n_fatent: 0,
            fsize: 0,
            volbase: 0,
            fatbase: 0,
            dirbase: 0,
            database: 0,
            winsect: 0,
            win_dirty: false,
            win: [0; SECTOR_SIZE],
        };
        match fs.find_volume() {
            BootSector::Fat => {}
            BootSector::DiskError => return Err(Error::Disk),
            BootSector::Other | BootSector::Invalid => return Err(Error::NoFilesystem),
        }
        fs.read_boot_sector().ok_or(Error::NoFilesystem)?;
        if fs.fat_type == FatType::Fat32 {
            fs.read_fsinfo();
        }
        Ok(fs)
    }

    /// The disk; whatever was not synced is lost.
    pub fn into_disk(self) -> D {
        self.disk
    }

    /// The disk, to look at while the volume is mounted.
    pub const fn disk(&self) -> &D {
        &self.disk
    }

    /// Sectors per cluster.
    pub const fn cluster_sectors(&self) -> u32 {
        self.csize
    }

    /// Load a sector and check if it is an FAT VBR.
    fn check_fs(&mut self, sect: u32) -> BootSector {
        self.win_dirty = false;
        self.winsect = 0xFFFF_FFFF;
        if self.move_window(sect).is_err() {
            return BootSector::DiskError;
        }
        let win = &self.win;
        let signed = ld_word(win, BS_55AA) == 0xAA55;
        if matches!(win[BS_JMP_BOOT], 0xEB | 0xE9 | 0xE8) {
            if signed && win[BS_FIL_SYS_TYPE32..].starts_with(b"FAT32   ") {
                return BootSector::Fat;
            }
            // FAT volumes formatted with early MS-DOS lack BS_55AA and
            // BS_FilSysType, so FAT VBR needs to be identified without them.
            if usize::from(ld_word(win, BPB_BYTS_PER_SEC)) == SECTOR_SIZE
                && win[BPB_SEC_PER_CLUS].is_power_of_two()
                && ld_word(win, BPB_RSVD_SEC_CNT) != 0
                && matches!(win[BPB_NUM_FATS], 1 | 2)
                && ld_word(win, BPB_ROOT_ENT_CNT) != 0
                && (ld_word(win, BPB_TOT_SEC16) >= 128 || ld_dword(win, BPB_TOT_SEC32) >= 0x10000)
                && ld_word(win, BPB_FAT_SZ16) != 0
            {
                return BootSector::Fat;
            }
        }
        if signed { BootSector::Other } else { BootSector::Invalid }
    }

    /// Goes to the first sector of a volume: the disk is one, or has partitions.
    fn find_volume(&mut self) -> BootSector {
        let mut found = self.check_fs(0);
        if found == BootSector::Other {
            let partitions: [u32; 4] = std::array::from_fn(|i| {
                ld_dword(&self.win, MBR_TABLE.wrapping_add(i << 4).wrapping_add(PTE_ST_LBA))
            });
            for start in partitions {
                found = if start != 0 { self.check_fs(start) } else { BootSector::Invalid };
                if found == BootSector::Fat {
                    break;
                }
            }
        }
        found
    }

    /// Initializes the rest from the boot sector in the window; `None` if it is
    /// none of a FAT volume.
    fn read_boot_sector(&mut self) -> Option<()> {
        let valid = |condition: bool| condition.then_some(());
        let bsect = self.winsect;
        let win = &self.win;
        valid(usize::from(ld_word(win, BPB_BYTS_PER_SEC)) == SECTOR_SIZE)?;

        let mut fasize = u32::from(ld_word(win, BPB_FAT_SZ16));
        if fasize == 0 {
            fasize = ld_dword(win, BPB_FAT_SZ32);
        }
        self.fsize = fasize;
        self.n_fats = win[BPB_NUM_FATS];
        valid(matches!(self.n_fats, 1 | 2))?;
        fasize = fasize.wrapping_mul(u32::from(self.n_fats)); // of all

        valid(win[BPB_SEC_PER_CLUS].is_power_of_two())?;
        self.csize = u32::from(win[BPB_SEC_PER_CLUS]);

        self.n_rootdir = ld_word(win, BPB_ROOT_ENT_CNT);
        valid(self.n_rootdir & 0xF == 0)?; // Must be sector aligned

        let mut tsect = u32::from(ld_word(win, BPB_TOT_SEC16));
        if tsect == 0 {
            tsect = ld_dword(win, BPB_TOT_SEC32);
        }
        let nrsv = u32::from(ld_word(win, BPB_RSVD_SEC_CNT));
        valid(nrsv != 0)?;

        // Determine the FAT sub type
        let sysect = nrsv.wrapping_add(fasize).wrapping_add(u32::from(self.n_rootdir) >> 4);
        let nclst = tsect.checked_sub(sysect)? >> self.csize.trailing_zeros();
        self.fat_type = if nclst == 0 || nclst > MAX_FAT32 {
            return None;
        } else if nclst > MAX_FAT16 {
            FatType::Fat32
        } else if nclst > MAX_FAT12 {
            FatType::Fat16
        } else {
            FatType::Fat12
        };

        // Boundaries and Limits
        self.n_fatent = nclst.wrapping_add(2);
        self.volbase = bsect;
        self.fatbase = bsect.wrapping_add(nrsv);
        self.database = bsect.wrapping_add(sysect);
        valid((self.n_rootdir == 0) == (self.fat_type == FatType::Fat32))?;
        self.dirbase = self.fatbase.wrapping_add(fasize);
        let needed = match self.fat_type {
            FatType::Fat32 => {
                valid(ld_word(win, BPB_FS_VER32) == 0)?;
                self.dirbase = ld_dword(win, BPB_ROOT_CLUS32);
                self.n_fatent << 2
            }
            FatType::Fat16 => self.n_fatent << 1,
            FatType::Fat12 => (self.n_fatent.wrapping_mul(3) >> 1).wrapping_add(self.n_fatent & 1),
        };
        valid(self.fsize >= needed.wrapping_add(0x1FF) >> SECTOR_SHIFT)
    }

    /// Get FSInfo if available
    fn read_fsinfo(&mut self) {
        let next = self.volbase.wrapping_add(1);
        if ld_word(&self.win, BPB_FS_INFO32) != 1 || self.move_window(next).is_err() {
            return;
        }
        self.fsinfo_enabled = true;
        if ld_word(&self.win, BS_55AA) == 0xAA55
            && ld_dword(&self.win, FSI_LEAD_SIG) == 0x4161_5252
            && ld_dword(&self.win, FSI_STRUC_SIG) == 0x6141_7272
        {
            self.free_clst = ld_dword(&self.win, FSI_FREE_COUNT);
            self.last_clst = ld_dword(&self.win, FSI_NXT_FREE);
        }
    }

    /// Refuses write access to a write-protected disk.
    pub(crate) fn check_writable(&self) -> Result<()> {
        if self.disk.is_write_protected() { Err(Error::WriteProtected) } else { Ok(()) }
    }

    pub(crate) fn sync_window(&mut self) -> Result<()> {
        if self.win_dirty {
            disk_result(self.disk.write(self.winsect, &self.win))?;
            self.win_dirty = false;
            // Reflect the 1st FAT to the 2nd if needed
            if self.winsect.wrapping_sub(self.fatbase) < self.fsize && self.n_fats == 2 {
                self.disk.write(self.winsect.wrapping_add(self.fsize), &self.win);
            }
        }
        Ok(())
    }

    /// Makes the window show a sector.
    pub(crate) fn move_window(&mut self, sect: u32) -> Result<()> {
        if sect != self.winsect {
            self.sync_window()?;
            let ok = self.disk.read(sect, &mut self.win);
            // Invalidate window if read data is not valid
            self.winsect = if ok { sect } else { 0xFFFF_FFFF };
            disk_result(ok)?;
        }
        Ok(())
    }

    /// Synchronize filesystem and data on the storage.
    pub(crate) fn sync_fs(&mut self) -> Result<()> {
        self.sync_window()?;
        if self.fat_type == FatType::Fat32 && self.fsinfo_enabled && self.fsinfo_dirty {
            self.win.fill(0);
            st_word(&mut self.win, BS_55AA, 0xAA55);
            st_dword(&mut self.win, FSI_LEAD_SIG, 0x4161_5252);
            st_dword(&mut self.win, FSI_STRUC_SIG, 0x6141_7272);
            st_dword(&mut self.win, FSI_FREE_COUNT, self.free_clst);
            st_dword(&mut self.win, FSI_NXT_FREE, self.last_clst);
            self.winsect = self.volbase.wrapping_add(1);
            self.disk.write(self.winsect, &self.win);
            self.fsinfo_dirty = false;
        }
        Ok(())
    }

    /// The first sector of a cluster.
    pub(crate) const fn clst2sect(&self, clst: u32) -> Result<u32> {
        let clst = clst.wrapping_sub(2); // Cluster number is origin from 2
        if clst >= self.n_fatent.wrapping_sub(2) {
            return Err(Error::Internal);
        }
        Ok(self.database.wrapping_add(self.csize.wrapping_mul(clst)))
    }

    /// Goes to the byte `at` of the allocation table, returning where it is in
    /// the window.
    fn move_to_fat(&mut self, at: u32) -> Result<usize> {
        self.move_window(self.fatbase.wrapping_add(at >> SECTOR_SHIFT))?;
        Ok((at & 0x1FF) as usize)
    }

    const fn is_cluster(&self, clst: u32) -> bool {
        clst >= 2 && clst < self.n_fatent
    }

    /// Reads a FAT entry: 0 if the cluster is free, else the one after it, which
    /// is past the end for the last one.
    pub(crate) fn get_fat(&mut self, clst: u32) -> Result<u32> {
        if !self.is_cluster(clst) {
            return Err(Error::Internal);
        }
        let val = match self.fat_type {
            FatType::Fat12 => {
                let bc = clst.wrapping_add(clst >> 1);
                let at = self.move_to_fat(bc)?;
                let low = self.win[at];
                let at = self.move_to_fat(bc.wrapping_add(1))?;
                let wc = u32::from(u16::from_le_bytes([low, self.win[at]]));
                if clst & 1 != 0 { wc >> 4 } else { wc & 0xFFF }
            }
            FatType::Fat16 => {
                let at = self.move_to_fat(clst << 1)?;
                ld_word(&self.win, at).into()
            }
            FatType::Fat32 => {
                let at = self.move_to_fat(clst << 2)?;
                ld_dword(&self.win, at) & 0x0FFF_FFFF
            }
        };
        if val == 1 { Err(Error::Internal) } else { Ok(val) }
    }

    /// Changes a FAT entry.
    fn put_fat(&mut self, clst: u32, val: u32) -> Result<()> {
        if !self.is_cluster(clst) {
            return Err(Error::Internal);
        }
        match self.fat_type {
            FatType::Fat12 => {
                let bc = clst.wrapping_add(clst >> 1);
                let odd = clst & 1 != 0;
                let at = self.move_to_fat(bc)?;
                let byte = &mut self.win[at];
                *byte = if odd { *byte & 0x0F | (val << 4) as u8 } else { val as u8 };
                self.win_dirty = true;
                let at = self.move_to_fat(bc.wrapping_add(1))?;
                let (byte, high) = (&mut self.win[at], (val >> 8) as u8);
                *byte = if odd { (val >> 4) as u8 } else { *byte & 0xF0 | high & 0x0F };
            }
            FatType::Fat16 => {
                let at = self.move_to_fat(clst << 1)?;
                st_word(&mut self.win, at, val as u16);
            }
            FatType::Fat32 => {
                let at = self.move_to_fat(clst << 2)?;
                let kept = ld_dword(&self.win, at) & 0xF000_0000;
                st_dword(&mut self.win, at, val & 0x0FFF_FFFF | kept);
            }
        }
        self.win_dirty = true;
        Ok(())
    }

    /// Frees the clusters from `clst` on, which come after `prev` if that is
    /// not 0.
    pub(crate) fn remove_chain(&mut self, mut clst: u32, prev: u32) -> Result<()> {
        if !self.is_cluster(clst) {
            return Err(Error::Internal);
        }
        if prev != 0 {
            self.put_fat(prev, END_OF_CHAIN)?;
        }
        while clst < self.n_fatent {
            let next = self.get_fat(clst)?;
            if next == 0 {
                break; // Empty cluster?
            }
            self.put_fat(clst, 0)?;
            if self.free_clst < self.n_fatent.wrapping_sub(2) {
                self.free_clst = self.free_clst.wrapping_add(1);
                self.fsinfo_dirty = true;
            }
            clst = next;
        }
        Ok(())
    }

    /// The cluster after `clst`, or the first one of a new chain if that is 0.
    /// It is allocated if needed; `None` if the disk is full.
    pub(crate) fn create_chain(&mut self, clst: u32) -> Result<Option<u32>> {
        let mut start = clst;
        if clst == 0 {
            start = self.last_clst; // Suggested cluster to start to find
            if start == 0 || start >= self.n_fatent {
                start = 1;
            }
        } else {
            match self.get_fat(clst)? {
                0 => return Err(Error::Internal),
                next if next < self.n_fatent => return Ok(Some(next)),
                _ => {}
            }
        }
        if self.free_clst == 0 {
            return Ok(None);
        }

        let mut new = 0;
        if start == clst {
            // Test if next cluster is free
            new = start.wrapping_add(1);
            if new >= self.n_fatent {
                new = 2;
            }
            if self.get_fat(new)? != 0 {
                if self.is_cluster(self.last_clst) {
                    start = self.last_clst;
                }
                new = 0;
            }
        }
        if new == 0 {
            // The new cluster cannot be contiguous and find another fragment
            new = start;
            loop {
                new = new.wrapping_add(1);
                if new >= self.n_fatent {
                    new = 2;
                    if new > start {
                        return Ok(None);
                    }
                }
                if self.get_fat(new)? == 0 {
                    break;
                }
                if new == start {
                    return Ok(None);
                }
            }
        }
        self.put_fat(new, END_OF_CHAIN)?;
        if clst != 0 {
            self.put_fat(clst, new)?; // Link it from the previous one
        }

        self.last_clst = new;
        if self.free_clst <= self.n_fatent.wrapping_sub(2) {
            self.free_clst = self.free_clst.wrapping_sub(1);
        }
        self.fsinfo_dirty = true;
        Ok(Some(new))
    }

    /// Number of free clusters.
    ///
    /// # Errors
    /// If the allocation table is damaged or cannot be read.
    pub fn free_clusters(&mut self) -> Result<u32> {
        // If free_clst is valid, return it without full FAT scan
        if self.free_clst <= self.n_fatent.wrapping_sub(2) {
            return Ok(self.free_clst);
        }
        let mut free = 0_u32;
        if self.fat_type == FatType::Fat12 {
            for clst in 2..self.n_fatent {
                if self.get_fat(clst)? == 0 {
                    free = free.wrapping_add(1);
                }
            }
        } else {
            let wide = self.fat_type == FatType::Fat32;
            for i in 0..self.n_fatent {
                let at = self.move_to_fat(if wide { i << 2 } else { i << 1 })?;
                let used = if wide {
                    ld_dword(&self.win, at) & 0x0FFF_FFFF != 0
                } else {
                    ld_word(&self.win, at) != 0
                };
                free = free.wrapping_add(u32::from(!used));
            }
        }
        self.free_clst = free;
        self.fsinfo_dirty = true;
        Ok(free)
    }

    /// Fills a cluster with zeros; its first sector then is in the window.
    pub(crate) fn dir_clear(&mut self, clst: u32) -> Result<()> {
        self.sync_window()?;
        let sect = self.clst2sect(clst)?;
        self.winsect = sect;
        self.win.fill(0);
        for n in 0..self.csize {
            disk_result(self.disk.write(sect.wrapping_add(n), &self.win))?;
        }
        Ok(())
    }

    /// Cluster of a directory entry in the window.
    pub(crate) fn ld_clust(&self, entry: usize) -> u32 {
        let low = u32::from(ld_word(&self.win, entry.wrapping_add(crate::entry::DIR_FST_CLUS_LO)));
        if self.fat_type != FatType::Fat32 {
            return low;
        }
        let high = ld_word(&self.win, entry.wrapping_add(crate::entry::DIR_FST_CLUS_HI));
        low | (u32::from(high) << 16)
    }

    pub(crate) fn st_clust(&mut self, entry: usize, clst: u32) {
        let at = entry.wrapping_add(crate::entry::DIR_FST_CLUS_LO);
        st_word(&mut self.win, at, clst as u16);
        if self.fat_type == FatType::Fat32 {
            let at = entry.wrapping_add(crate::entry::DIR_FST_CLUS_HI);
            st_word(&mut self.win, at, (clst >> 16) as u16);
        }
    }

    /// A directory entry in the window.
    pub(crate) fn entry(&mut self, at: usize) -> &mut [u8; SZDIRE] {
        self.win[at..].first_chunk_mut().expect("entries are aligned")
    }
}
