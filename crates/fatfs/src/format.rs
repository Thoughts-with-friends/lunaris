//! Creating a volume.

use crate::{
    Disk, Error, Result, SECTOR_SIZE, disk_result,
    entry::SZDIRE,
    st_dword, st_word,
    volume::{
        BPB_BYTS_PER_SEC, BPB_FAT_SZ16, BPB_FAT_SZ32, BPB_FS_INFO32, BPB_HIDD_SEC, BPB_MEDIA,
        BPB_NUM_FATS, BPB_NUM_HEADS, BPB_ROOT_CLUS32, BPB_ROOT_ENT_CNT, BPB_RSVD_SEC_CNT,
        BPB_SEC_PER_CLUS, BPB_SEC_PER_TRK, BPB_TOT_SEC16, BPB_TOT_SEC32, BS_55AA, BS_JMP_BOOT,
        FSI_FREE_COUNT, FSI_LEAD_SIG, FSI_NXT_FREE, FSI_STRUC_SIG, FatType, MAX_FAT12, MAX_FAT16,
        MAX_FAT32, MBR_TABLE, SZ_PTE,
    },
};

/// FAT12 or FAT16
pub const FM_FAT: u8 = 0x01;
pub const FM_FAT32: u8 = 0x02;
pub const FM_ANY: u8 = 0x07;
/// Without a partition table.
pub const FM_SFD: u8 = 0x08;

/// Sectors per track for determination of drive CHS
const N_SEC_TRACK: u32 = 63;

// of boot sectors, beyond what mounting needs
const BPB_BK_BOOT_SEC32: usize = 50;
/// Physical drive number and what follows it; on FAT32 that is later.
const BS_DRV_NUM: usize = 36;
const BS_DRV_NUM32: usize = 64;

/// `MKFS_PARM`; what is 0 gets a default value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FormatOptions {
    /// `FM_*` flags
    pub format: u8,
    /// Number of allocation tables, 1 or 2.
    pub n_fat: u8,
    /// Alignment of the data area in sectors
    pub align: u32,
    /// Number of root directory entries
    pub n_root: u32,
    /// Bytes per cluster
    pub cluster_size: u32,
}

/// Where everything is, in sectors.
struct Layout {
    fat_type: FatType,
    /// Cluster size
    pau: u32,
    n_clst: u32,
    sz_rsv: u32,
    sz_fat: u32,
    sz_dir: u32,
}

/// Determines the layout of a volume of `sz_vol` sectors.
fn layout(
    options: &FormatOptions,
    sz_vol: u32,
    b_vol: u32,
    n_fat: u32,
    n_root: u32,
) -> Result<Layout> {
    let mut sz_blk = options.align;
    if sz_blk > 0x8000 || !sz_blk.is_power_of_two() {
        sz_blk = 1;
    }
    let mut sz_au = options.cluster_size;
    if sz_au > 0x100_0000 || !sz_au.is_power_of_two() {
        sz_au = 0;
    }
    sz_au = (sz_au >> 9).min(128); // Byte --> Sector

    // Pre-determine the FAT type
    let mut fat_type = match options.format & (FM_FAT | FM_FAT32) {
        FM_FAT32 => FatType::Fat32,
        0 => return Err(Error::InvalidParameter),
        _ => FatType::Fat16,
    };
    // Cluster size from the volume size, if that is not given
    let auto = |limits: [u32; 6], n: u32| 1 << limits.iter().take_while(|max| **max <= n).count();

    loop {
        let mut pau = sz_au;
        // Pre-determine number of clusters and FAT sub-type
        let mut n_clst;
        let mut sz_fat;
        let mut sz_rsv;
        let sz_dir;
        if fat_type == FatType::Fat32 {
            if pau == 0 {
                pau = auto([1, 2, 4, 8, 16, 32], sz_vol >> 17);
            }
            n_clst = sz_vol >> pau.trailing_zeros();
            sz_fat = (n_clst << 2).wrapping_add(8 + 0x1FF) >> 9;
            sz_rsv = 32;
            sz_dir = 0; // No static directory
            if n_clst <= MAX_FAT16 || n_clst > MAX_FAT32 {
                return Err(Error::FormatAborted);
            }
        } else {
            if pau == 0 {
                pau = auto([1, 4, 16, 64, 256, 512], sz_vol >> 12);
            }
            n_clst = sz_vol >> pau.trailing_zeros();
            let size = if n_clst > MAX_FAT12 {
                (n_clst << 1).wrapping_add(4)
            } else {
                fat_type = FatType::Fat12;
                (n_clst.wrapping_mul(3).wrapping_add(1) >> 1).wrapping_add(3)
            };
            sz_fat = size.wrapping_add(0x1FF) >> 9;
            sz_rsv = 1_u32;
            sz_dir = n_root >> 4;
        }
        let b_fat = b_vol.wrapping_add(sz_rsv);
        let b_data = b_fat.wrapping_add(sz_fat.wrapping_mul(n_fat)).wrapping_add(sz_dir);

        // Align data area to erase block boundary (for flash memory media)
        let mask = sz_blk.wrapping_sub(1);
        let mut n = (b_data.wrapping_add(mask) & !mask).wrapping_sub(b_data);
        if fat_type == FatType::Fat32 {
            sz_rsv = sz_rsv.wrapping_add(n); // Move FAT
        } else {
            // Expand FAT
            let half = n_fat.wrapping_sub(1);
            if n & half != 0 {
                // Adjust fractional error if needed
                n = n.wrapping_sub(1);
                sz_rsv = sz_rsv.wrapping_add(1);
            }
            sz_fat = sz_fat.wrapping_add(n >> half);
        }

        // Determine number of clusters and final check of validity of the FAT sub-type
        if sz_vol < b_data.wrapping_add(pau << 4).wrapping_sub(b_vol) {
            return Err(Error::FormatAborted); // Too small volume
        }
        n_clst = sz_vol
            .wrapping_sub(sz_rsv)
            .wrapping_sub(sz_fat.wrapping_mul(n_fat))
            .wrapping_sub(sz_dir)
            >> pau.trailing_zeros();
        let auto_au = sz_au == 0;
        match fat_type {
            FatType::Fat32 if n_clst <= MAX_FAT16 => {
                // Too few clusters for FAT32
                if !auto_au || pau == 1 {
                    return Err(Error::FormatAborted);
                }
                sz_au = pau >> 1; // Adjust cluster size and retry
            }
            FatType::Fat16 if n_clst > MAX_FAT16 => {
                // Too many clusters for FAT16
                if auto_au && pau <= 32 {
                    sz_au = pau << 1;
                } else if options.format & FM_FAT32 != 0 {
                    fat_type = FatType::Fat32; // Switch type to FAT32 and retry
                } else if auto_au && pau <= 64 {
                    sz_au = pau << 1;
                } else {
                    return Err(Error::FormatAborted);
                }
            }
            FatType::Fat16 if n_clst <= MAX_FAT12 => {
                // Too few clusters for FAT16
                if !auto_au || pau > 64 {
                    return Err(Error::FormatAborted);
                }
                sz_au = pau << 1;
            }
            FatType::Fat12 if n_clst > MAX_FAT12 => return Err(Error::FormatAborted),
            _ => return Ok(Layout { fat_type, pau, n_clst, sz_rsv, sz_fat, sz_dir }),
        }
    }
}

/// Creates a FAT volume on the disk, in a partition unless [`FM_SFD`] is given
/// (`f_mkfs`).
///
/// # Errors
/// [`Error::FormatAborted`] if the size of the disk does not allow for it.
pub fn format<D: Disk>(mut disk: D, options: &FormatOptions) -> Result<()> {
    if disk.is_write_protected() {
        return Err(Error::WriteProtected);
    }
    let partitioned = options.format & FM_SFD == 0;
    let n_fat = u32::from(if matches!(options.n_fat, 1 | 2) { options.n_fat } else { 1 });
    let n_root = match options.n_root {
        n @ 1..=32768 if n & 0xF == 0 => n,
        _ => 512,
    };

    // Determine where the volume to be located
    let mut sz_vol = disk.sector_count();
    let mut b_vol = 0;
    if partitioned && sz_vol > N_SEC_TRACK {
        b_vol = N_SEC_TRACK;
        sz_vol = sz_vol.wrapping_sub(b_vol);
    }
    if sz_vol < 128 {
        return Err(Error::FormatAborted);
    }
    let layout = layout(options, sz_vol, b_vol, n_fat, n_root)?;
    let fat32 = layout.fat_type == FatType::Fat32;

    // Create FAT VBR
    let vsn = sz_vol.wrapping_add(disk.time()); // from current time and partition size
    let mut buf = [0; SECTOR_SIZE];
    buf[BS_JMP_BOOT..][..11].copy_from_slice(b"\xEB\xFE\x90MSDOS5.0");
    st_word(&mut buf, BPB_BYTS_PER_SEC, SECTOR_SIZE as u16);
    buf[BPB_SEC_PER_CLUS] = layout.pau as u8;
    st_word(&mut buf, BPB_RSVD_SEC_CNT, layout.sz_rsv as u16);
    buf[BPB_NUM_FATS] = n_fat as u8;
    st_word(&mut buf, BPB_ROOT_ENT_CNT, if fat32 { 0 } else { n_root as u16 });
    if let Ok(size) = u16::try_from(sz_vol) {
        st_word(&mut buf, BPB_TOT_SEC16, size);
    } else {
        st_dword(&mut buf, BPB_TOT_SEC32, sz_vol);
    }
    buf[BPB_MEDIA] = 0xF8;
    st_word(&mut buf, BPB_SEC_PER_TRK, 63);
    st_word(&mut buf, BPB_NUM_HEADS, 255);
    st_dword(&mut buf, BPB_HIDD_SEC, b_vol);
    if fat32 {
        st_dword(&mut buf, BPB_FAT_SZ32, layout.sz_fat);
        st_dword(&mut buf, BPB_ROOT_CLUS32, 2);
        st_word(&mut buf, BPB_FS_INFO32, 1); // VBR + 1
        st_word(&mut buf, BPB_BK_BOOT_SEC32, 6); // VBR + 6
    } else {
        st_word(&mut buf, BPB_FAT_SZ16, layout.sz_fat as u16);
    }
    let last = &mut buf[if fat32 { BS_DRV_NUM32 } else { BS_DRV_NUM }..];
    last[0] = 0x80; // Drive number (for int13)
    last[2] = 0x29; // Extended boot signature
    st_dword(last, 3, vsn);
    last[7..18].copy_from_slice(b"NO NAME    ");
    last[18..26].copy_from_slice(if fat32 { b"FAT32   " } else { b"FAT     " });
    st_word(&mut buf, BS_55AA, 0xAA55);
    disk_result(disk.write(b_vol, &buf))?;

    // Create FSINFO record if needed
    if fat32 {
        disk.write(b_vol.wrapping_add(6), &buf); // Write backup VBR
        buf.fill(0);
        st_dword(&mut buf, FSI_LEAD_SIG, 0x4161_5252);
        st_dword(&mut buf, FSI_STRUC_SIG, 0x6141_7272);
        st_dword(&mut buf, FSI_FREE_COUNT, layout.n_clst.wrapping_sub(1));
        st_dword(&mut buf, FSI_NXT_FREE, 2);
        st_word(&mut buf, BS_55AA, 0xAA55);
        disk.write(b_vol.wrapping_add(7), &buf); // Write backup FSINFO
        disk.write(b_vol.wrapping_add(1), &buf); // Write original FSINFO
    }

    // Initialize FAT area
    let mut sect = b_vol.wrapping_add(layout.sz_rsv);
    let mut write = |buf: &[u8; SECTOR_SIZE]| {
        let ok = disk.write(sect, buf);
        sect = sect.wrapping_add(1);
        disk_result(ok)
    };
    for _ in 0..n_fat {
        buf.fill(0);
        match layout.fat_type {
            FatType::Fat32 => {
                st_dword(&mut buf, 0, 0xFFFF_FFF8);
                st_dword(&mut buf, 4, 0xFFFF_FFFF);
                st_dword(&mut buf, 8, 0x0FFF_FFFF); // root directory
            }
            FatType::Fat16 => st_dword(&mut buf, 0, 0xFFFF_FFF8),
            FatType::Fat12 => st_dword(&mut buf, 0, 0x00FF_FFF8),
        }
        write(&buf)?;
        buf.fill(0);
        for _ in 1..layout.sz_fat {
            write(&buf)?;
        }
    }
    // Initialize root directory
    for _ in 0..if fat32 { layout.pau } else { layout.sz_dir } {
        write(&buf)?;
    }

    if partitioned {
        let system = match layout.fat_type {
            FatType::Fat32 => 0x0C,
            _ if sz_vol >= 0x10000 => 0x06,
            FatType::Fat16 => 0x04,
            FatType::Fat12 => 0x01,
        };
        create_partition(&mut disk, sz_vol, system)?;
    }
    Ok(())
}

/// Creates a partition table with one partition on the whole disk.
fn create_partition<D: Disk>(disk: &mut D, size: u32, system: u8) -> Result<()> {
    let sz_drv = disk.sector_count();
    // Determine drive CHS without any consideration of the drive geometry
    let div = |val: u32, by: u32| val.checked_div(by).unwrap_or(0);
    let heads = [8, 16, 32, 64, 128];
    let n_hd = heads.into_iter().find(|n| div(div(sz_drv, *n), N_SEC_TRACK) <= 1024).unwrap_or(255);

    let mut buf = [0; SECTOR_SIZE];
    if N_SEC_TRACK < sz_drv {
        let start = N_SEC_TRACK;
        let end = start.wrapping_add(size).wrapping_sub(1);
        let chs = |sector: u32| {
            let track = div(sector, N_SEC_TRACK);
            let cylinder = div(track, n_hd);
            let head = track.checked_rem(n_hd).unwrap_or(0);
            let sector = sector.checked_rem(N_SEC_TRACK).unwrap_or(0).wrapping_add(1);
            [head as u8, (cylinder >> 2 & 0xC0 | sector) as u8, cylinder as u8]
        };
        let pte = &mut buf[MBR_TABLE..][..SZ_PTE];
        pte[1..4].copy_from_slice(&chs(start));
        pte[4] = system;
        pte[5..8].copy_from_slice(&chs(end));
        st_dword(pte, 8, start);
        st_dword(pte, 12, size);
    }
    st_word(&mut buf, BS_55AA, 0xAA55);
    disk_result(disk.write(0, &buf))
}

const _: () = assert!(SECTOR_SIZE == SZDIRE * 16);
