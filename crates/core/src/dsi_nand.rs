//! `DSi_NAND.cpp`: the DSi's eMMC image, whose FAT partition is encrypted with
//! keys made from the console ID, and what melonDS reads from it and installs
//! to it.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use melon_fatfs::{AM_RDO, Disk, FA_CREATE_ALWAYS, FA_READ, FA_WRITE, FatFs};

use crate::{
    dsi_aes::{DsiAes, bswap128},
    dsi_tmd::{TITLE_METADATA_SIZE, TitleMetadata},
    fat_storage::utc_fat_time,
    logging::{debug, error, info, warn},
    nds_header::{NDS_HEADER_SIZE, NdsHeader},
    sha1::{Sha1Ctx, sha1},
    tiny_aes::AesCtx,
};

pub const TITLE_DATA_PUBLIC_SAV: u32 = 0;
pub const TITLE_DATA_PRIVATE_SAV: u32 = 1;
pub const TITLE_DATA_BANNER_SAV: u32 = 2;

/// `sizeof(NDSBanner)`
pub const NDS_BANNER_SIZE: usize = 9152;

pub type DsiHardwareInfoN = [u8; 0x9C];
pub type DsiKey = [u8; 16];

/// Where the FAT partition starts in the image.
// TODO: allow selecting other partitions?
const FAT_BASE: u64 = 0x10EE00;

/// The nocash footer of an image, followed by the eMMC CID and the console ID.
const NAND_FOOTER: &[u8; 16] = b"DSi eMMC CID/CPU";

/// `NANDImage`: an image file of the eMMC, and the keys to its partition.
///
/// melonDS's object may hold no file, which `operator bool` tells; here
/// [`NandImage::new`] returns `None` instead.
pub struct NandImage {
    cur_file: File,
    emmc_cid: DsiKey,
    console_id: u64,
    fat_iv: DsiKey,
    fat_key: DsiKey,
    es_key: DsiKey,
    length: u64,
    /// What files written to the partition are dated with: the local time,
    /// as [`melon_fatfs::fat_time`] gives it. melonDS's `get_fattime`.
    pub clock: fn() -> u32,
}

impl NandImage {
    /// The image in `nandfile`, with `es_key_y` the key Y of the ES block
    /// encryption (at 0x8308 in the ARM7i BIOS). `None` if the file lacks the
    /// nocash footer, or cannot be read.
    pub fn new(mut nandfile: File, es_key_y: &DsiKey) -> Option<Self> {
        let length = nandfile.metadata().ok()?.len();

        // read the nocash footer
        let mut nand_footer = [0_u8; 16];
        let footer_at = |file: &mut File, pos: SeekFrom, out: &mut [u8; 16]| {
            file.seek(pos).and_then(|_| file.read_exact(out)).is_ok()
        };
        if !footer_at(&mut nandfile, SeekFrom::End(-0x40), &mut nand_footer)
            || nand_footer != *NAND_FOOTER
        {
            // There is another copy of the footer at 000FF800h for the case
            // that by external tools the image was cut off
            // See https://problemkaputt.de/gbatek.htm#dsisdmmcimages
            if !footer_at(&mut nandfile, SeekFrom::Start(0x000F_F800), &mut nand_footer)
                || nand_footer != *NAND_FOOTER
            {
                error!("ERROR: NAND missing nocash footer");
                return None;
            }
        }

        let mut emmc_cid = [0_u8; 16];
        let mut console_id = [0_u8; 8];
        nandfile.read_exact(&mut emmc_cid).ok()?;
        nandfile.read_exact(&mut console_id).ok()?;
        let console_id = u64::from_le_bytes(console_id);

        // init NAND crypto
        let tmp = sha1(&emmc_cid);
        let fat_iv = bswap128(tmp.first_chunk().expect("a digest is 20 bytes"));

        let lo = console_id as u32;
        let hi = (console_id >> 32) as u32;
        let words = |words: [u32; 4]| {
            let mut key = [0_u8; 16];
            for (bytes, word) in key.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                *bytes = word.to_le_bytes();
            }
            key
        };

        let key_x = words([lo, lo ^ 0x24EE_6906, hi ^ 0xE65B_601D, hi]);
        let key_y = words([0x0AB9_DC76, 0xBD4D_C4D3, 0x202D_DD1D, 0xE1A0_0005]);
        let fat_key = bswap128(&DsiAes::derive_normal_key(&key_x, &key_y));

        let key_x = words([0x4E00_004A, 0x4A00_004E, hi ^ 0xC80C_4B72, lo]);
        let es_key = bswap128(&DsiAes::derive_normal_key(&key_x, es_key_y));

        Some(Self {
            cur_file: nandfile,
            emmc_cid,
            console_id,
            fat_iv,
            fat_key,
            es_key,
            length,
            clock: utc_fat_time,
        })
    }

    pub const fn file(&mut self) -> &mut File {
        &mut self.cur_file
    }

    #[must_use]
    pub const fn emmc_cid(&self) -> &DsiKey {
        &self.emmc_cid
    }

    #[must_use]
    pub const fn console_id(&self) -> u64 {
        self.console_id
    }

    #[must_use]
    pub const fn length(&self) -> u64 {
        self.length
    }

    fn setup_fat_crypto(&self, ctr: u32) -> AesCtx {
        let mut iv = self.fat_iv;

        let mut ctr_value = [0_u8; 16];
        ctr_value[12..].copy_from_slice(&ctr.to_be_bytes());

        let mut carry = 0_u32;
        for j in (0..16).rev() {
            let x = u32::from(iv[j]).wrapping_add(u32::from(ctr_value[j])).wrapping_add(carry);
            carry = u32::from(x >= 0x100);
            iv[j] = x as u8;
        }

        let mut ctx = AesCtx::default();
        ctx.init_iv(&self.fat_key, &iv);
        ctx
    }

    /// Reads and decrypts `buf.len()` bytes at `addr`, returning how many.
    fn read_fat_block(&mut self, addr: u64, buf: &mut [u8]) -> usize {
        let ctr = (addr >> 4) as u32;
        let mut ctx = self.setup_fat_crypto(ctr);

        let res =
            self.cur_file.seek(SeekFrom::Start(addr)).and_then(|_| self.cur_file.read_exact(buf));
        if res.is_err() {
            return 0;
        }

        for block in buf.as_chunks_mut::<16>().0 {
            let mut tmp = bswap128(block);
            ctx.ctr_xcrypt_buffer(&mut tmp);
            *block = bswap128(&tmp);
        }

        buf.len()
    }

    /// Encrypts and writes `buf`, whole sectors, at `addr`, returning how many
    /// bytes.
    fn write_fat_block(&mut self, addr: u64, buf: &[u8]) -> usize {
        let ctr = (addr >> 4) as u32;
        let mut ctx = self.setup_fat_crypto(ctr);

        if self.cur_file.seek(SeekFrom::Start(addr)).is_err() {
            return 0;
        }

        for sector in buf.as_chunks::<0x200>().0 {
            let mut tempbuf = [0_u8; 0x200];

            for (out, block) in
                tempbuf.as_chunks_mut::<16>().0.iter_mut().zip(sector.as_chunks::<16>().0)
            {
                let mut tmp = bswap128(block);
                ctx.ctr_xcrypt_buffer(&mut tmp);
                *out = bswap128(&tmp);
            }

            if self.cur_file.write_all(&tempbuf).is_err() {
                return 0;
            }
        }

        buf.len()
    }

    /// `FF_ReadNAND`, in sectors of the partition.
    fn ff_read_nand(&mut self, buf: &mut [u8], sector: u32) -> usize {
        let blockaddr = FAT_BASE.wrapping_add(u64::from(sector).wrapping_mul(0x200));
        self.read_fat_block(blockaddr, buf) >> 9
    }

    /// `FF_WriteNAND`, in sectors of the partition.
    fn ff_write_nand(&mut self, buf: &[u8], sector: u32) -> usize {
        let blockaddr = FAT_BASE.wrapping_add(u64::from(sector).wrapping_mul(0x200));
        self.write_fat_block(blockaddr, buf) >> 9
    }

    /// The ES block encryption of `len` bytes of `data`, which is followed by
    /// 0x20 bytes: the MAC, then the nonce and the length.
    ///
    /// # Panics
    /// If `data` is shorter than `len + 0x20`.
    #[must_use]
    pub fn es_encrypt(&self, data: &mut [u8], len: u32) -> bool {
        let n = len as usize;
        let at = |offset: usize| n.wrapping_add(offset);
        let mut iv = [0_u8; 16];
        let mut mac = [0_u8; 16];

        iv[0] = 0x02;
        for i in 0..12_usize {
            iv[i.wrapping_add(1)] = data[at(0x1C).wrapping_sub(i)];
        }
        iv[13] = 0x00;
        iv[14] = 0x00;
        iv[15] = 0x01;

        let mut ctx = AesCtx::default();
        ctx.init_iv(&self.es_key, &iv);

        let blklen = len.wrapping_add(0xF) & !0xF;
        mac[0] = 0x3A;
        mac[1..13].copy_from_slice(&iv[1..13]);
        mac[13..].copy_from_slice(&blklen.to_be_bytes()[1..]);

        ctx.ecb_encrypt(&mut mac);

        let coarselen = n & !0xF;
        for block in data[..coarselen].as_chunks_mut::<16>().0 {
            let mut tmp = bswap128(block);

            mac.iter_mut().zip(&tmp).for_each(|(mac, tmp)| *mac ^= tmp);
            ctx.ctr_xcrypt_buffer(&mut tmp);
            ctx.ecb_encrypt(&mut mac);

            *block = bswap128(&tmp);
        }

        let remlen = n.wrapping_sub(coarselen);
        if remlen != 0 {
            let mut rem = [0_u8; 16];
            for i in 0..remlen {
                rem[15_usize.wrapping_sub(i)] = data[coarselen.wrapping_add(i)];
            }

            mac.iter_mut().zip(&rem).for_each(|(mac, rem)| *mac ^= rem);
            ctx.ctr_xcrypt_buffer(&mut rem);
            ctx.ecb_encrypt(&mut mac);

            for i in 0..remlen {
                data[coarselen.wrapping_add(i)] = rem[15_usize.wrapping_sub(i)];
            }
        }

        ctx.iv[13] = 0x00;
        ctx.iv[14] = 0x00;
        ctx.iv[15] = 0x00;
        ctx.ctr_xcrypt_buffer(&mut mac);

        data[n..at(0x10)].copy_from_slice(&bswap128(&mac));

        // Only the bytes that are kept matter: CTR works byte by byte.
        let mut footer = [0_u8; 16];

        iv[0] = 0x00;
        iv[1] = 0x00;
        iv[2] = 0x00;
        for i in 0..12_usize {
            iv[i.wrapping_add(3)] = data[at(0x1C).wrapping_sub(i)];
        }
        iv[15] = 0x00;

        footer[15] = 0x3A;
        footer[2] = (len >> 16) as u8;
        footer[1] = (len >> 8) as u8;
        footer[0] = len as u8;

        ctx.set_iv(&iv);
        ctx.ctr_xcrypt_buffer(&mut footer);

        data[at(0x10)] = footer[15];
        data[at(0x1D)] = footer[2];
        data[at(0x1E)] = footer[1];
        data[at(0x1F)] = footer[0];

        true
    }

    /// Undoes [`Self::es_encrypt`], returning whether the length and the MAC
    /// check out.
    ///
    /// # Panics
    /// If `data` is shorter than `len + 0x20`.
    #[must_use]
    pub fn es_decrypt(&self, data: &mut [u8], len: u32) -> bool {
        let n = len as usize;
        let at = |offset: usize| n.wrapping_add(offset);
        let mut iv = [0_u8; 16];
        let mut mac = [0_u8; 16];

        iv[0] = 0x02;
        for i in 0..12_usize {
            iv[i.wrapping_add(1)] = data[at(0x1C).wrapping_sub(i)];
        }
        iv[13] = 0x00;
        iv[14] = 0x00;
        iv[15] = 0x01;

        let mut ctx = AesCtx::default();
        ctx.init_iv(&self.es_key, &iv);

        let blklen = len.wrapping_add(0xF) & !0xF;
        mac[0] = 0x3A;
        mac[1..13].copy_from_slice(&iv[1..13]);
        mac[13..].copy_from_slice(&blklen.to_be_bytes()[1..]);

        ctx.ecb_encrypt(&mut mac);

        let coarselen = n & !0xF;
        for block in data[..coarselen].as_chunks_mut::<16>().0 {
            let mut tmp = bswap128(block);

            ctx.ctr_xcrypt_buffer(&mut tmp);
            mac.iter_mut().zip(&tmp).for_each(|(mac, tmp)| *mac ^= tmp);
            ctx.ecb_encrypt(&mut mac);

            *block = bswap128(&tmp);
        }

        let remlen = n.wrapping_sub(coarselen);
        if remlen != 0 {
            let mut rem = [0_u8; 16];

            let ivnum = ((coarselen >> 4) as u32).wrapping_add(1);
            iv[13..].copy_from_slice(&ivnum.to_be_bytes()[1..]);

            ctx.set_iv(&iv);
            ctx.ctr_xcrypt_buffer(&mut rem);

            for i in 0..remlen {
                rem[15_usize.wrapping_sub(i)] = data[coarselen.wrapping_add(i)];
            }

            ctx.set_iv(&iv);
            ctx.ctr_xcrypt_buffer(&mut rem);
            mac.iter_mut().zip(&rem).for_each(|(mac, rem)| *mac ^= rem);
            ctx.ecb_encrypt(&mut mac);

            for i in 0..remlen {
                data[coarselen.wrapping_add(i)] = rem[15_usize.wrapping_sub(i)];
            }
        }

        ctx.iv[13] = 0x00;
        ctx.iv[14] = 0x00;
        ctx.iv[15] = 0x00;
        ctx.ctr_xcrypt_buffer(&mut mac);

        iv[0] = 0x00;
        iv[1] = 0x00;
        iv[2] = 0x00;
        for i in 0..12_usize {
            iv[i.wrapping_add(3)] = data[at(0x1C).wrapping_sub(i)];
        }
        iv[15] = 0x00;

        let mut footer = bswap128(data[at(0x10)..].first_chunk().expect("0x20 bytes follow"));

        ctx.set_iv(&iv);
        ctx.ctr_xcrypt_buffer(&mut footer);

        data[at(0x10)] = footer[15];
        data[at(0x1D)] = footer[2];
        data[at(0x1E)] = footer[1];
        data[at(0x1F)] = footer[0];

        let footerlen = u32::from_le_bytes([footer[0], footer[1], footer[2], 0]);
        if footerlen != len {
            error!("ESDecrypt: bad length {len} (expected {footerlen})");
            return false;
        }

        for i in 0..16 {
            if data[at(i)] != mac[15_usize.wrapping_sub(i)] {
                warn!("ESDecrypt: bad MAC");
                return false;
            }
        }

        true
    }
}

impl Disk for NandImage {
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool {
        let num = data.len() >> 9;
        self.ff_read_nand(data, sector) == num
    }

    fn write(&mut self, sector: u32, data: &[u8]) -> bool {
        let num = data.len() >> 9;
        self.ff_write_nand(data, sector) == num
    }

    fn sector_count(&self) -> u32 {
        (self.length >> 9) as u32
    }

    fn time(&self) -> u32 {
        (self.clock)()
    }
}

/// `NANDMount`: the FAT partition of a [`NandImage`], mounted.
///
/// melonDS mounts lazily, so its object exists even if the volume turns out to
/// be bad, and every access then fails; here [`NandMount::new`] returns `None`.
pub struct NandMount<'a> {
    cur_fs: FatFs<&'a mut NandImage>,
}

/// A path of melonDS's, with its drive number, on the one volume here.
fn path_of(path: &str) -> &str {
    path.strip_prefix("0:").unwrap_or(path)
}

impl<'a> NandMount<'a> {
    pub fn new(nand: &'a mut NandImage) -> Option<Self> {
        match FatFs::mount(nand) {
            Ok(cur_fs) => Some(Self { cur_fs }),
            Err(res) => {
                error!("NAND mounting failed: {res:?}");
                None
            }
        }
    }

    fn image(&self) -> &NandImage {
        self.cur_fs.disk()
    }

    /// Up to `out.len()` bytes from the start of the file at `path`.
    fn read_start(&mut self, path: &str, out: &mut [u8]) -> bool {
        let Ok(mut file) = self.cur_fs.open(path_of(path), FA_READ) else {
            return false;
        };
        let _ = self.cur_fs.read(&mut file, out);
        let _ = self.cur_fs.close(file);
        true
    }

    /// `0:/sys/HWINFO_S.dat`
    pub fn read_serial_data(&mut self, data_s: &mut DsiSerialData) -> bool {
        self.read_start("0:/sys/HWINFO_S.dat", &mut data_s.0)
    }

    /// `0:/sys/HWINFO_N.dat`
    pub fn read_hardware_info_n(&mut self, data_n: &mut DsiHardwareInfoN) -> bool {
        self.read_start("0:/sys/HWINFO_N.dat", data_n)
    }

    pub fn read_hardware_info(
        &mut self,
        data_s: &mut DsiSerialData,
        data_n: &mut DsiHardwareInfoN,
    ) {
        self.read_serial_data(data_s);
        self.read_hardware_info_n(data_n);
    }

    /// The newer of `TWLCFG0.dat` and `TWLCFG1.dat`, as their update counters
    /// tell.
    pub fn read_user_data(&mut self, data: &mut DsiFirmwareSystemSettings) -> bool {
        let mut version_of = |path: &str| {
            let mut file = self.cur_fs.open(path, FA_READ).ok()?;
            let mut tmp = [0_u8; 1];
            let _ = self.cur_fs.seek(&mut file, 0x81);
            let _ = self.cur_fs.read(&mut file, &mut tmp);
            Some((file, tmp[0]))
        };
        let f1 = version_of("/shared1/TWLCFG0.dat");
        let f2 = version_of("/shared1/TWLCFG1.dat");

        let v1 = f1.as_ref().map_or(-1, |(_, version)| i32::from(*version));
        let v2 = f2.as_ref().map_or(-1, |(_, version)| i32::from(*version));
        let (file, other) = match (f1, f2) {
            (None, None) => return false,
            (f1, f2) if v2 > v1 => (f2, f1),
            (f1, f2) => (f1, f2),
        };
        if let Some((other, _)) = other {
            let _ = self.cur_fs.close(other);
        }
        let Some((mut file, _)) = file else { return false };

        let _ = self.cur_fs.seek(&mut file, 0);
        let _ = self.cur_fs.read(&mut file, &mut data.0);
        let _ = self.cur_fs.close(file);

        true
    }

    fn save_user_data(&mut self, filename: &str, data: &DsiFirmwareSystemSettings) -> bool {
        let mut file = match self.cur_fs.open(path_of(filename), FA_READ | FA_WRITE) {
            Ok(file) => file,
            Err(res) => {
                error!("NAND: editing file {filename} failed: {res:?}");
                return false;
            }
        };
        // TODO: If the file couldn't be opened, try creating a new one in its place
        // (after all, we have the data for that)

        let res = self.cur_fs.write(&mut file, &data.0);
        let closed = self.cur_fs.close(file);

        match res {
            Ok(written) if written == data.0.len() && closed.is_ok() => true,
            res => {
                error!("NAND: editing file {filename} failed: {res:?}");
                false
            }
        }
    }

    /// Saves the given system settings to the DSi NAND, to both
    /// `TWLCFG0.dat` and `TWLCFG1.dat`.
    pub fn apply_user_data(&mut self, data: &DsiFirmwareSystemSettings) -> bool {
        let ok0 = self.save_user_data("0:/shared1/TWLCFG0.dat", data);
        let ok1 = self.save_user_data("0:/shared1/TWLCFG1.dat", data);

        ok0 && ok1
    }

    /// Logs every file and directory under `path`.
    pub fn debug_listfiles(&mut self, path: &str) {
        let Ok(mut dir) = self.cur_fs.open_dir(path_of(path)) else { return };

        while let Ok(Some(info)) = self.cur_fs.read_dir(&mut dir) {
            let fullname = format!("{path}/{}", info.name);
            debug!("[{}] {fullname}", if info.is_dir() { 'D' } else { 'F' });

            if info.is_dir() {
                self.debug_listfiles(&fullname);
            }
        }
    }

    /// Writes `data` to a new file at `path`.
    pub fn import_file_data(&mut self, path: &str, data: &[u8]) -> bool {
        if data.is_empty() || path.is_empty() {
            return false;
        }

        let Ok(mut file) = self.cur_fs.open(path_of(path), FA_CREATE_ALWAYS | FA_WRITE) else {
            return false;
        };

        // For each block in the file...
        for block in data.chunks(0x1000) {
            let _ = self.cur_fs.write(&mut file, block);
        }

        let _ = self.cur_fs.close(file);
        debug!("Imported file from memory to {path}");

        true
    }

    /// Copies the host file `input` to a new file at `path`.
    pub fn import_file(&mut self, path: &str, input: &Path) -> bool {
        let Ok(mut fin) = File::open(input) else { return false };
        let Ok(len) = fin.metadata().map(|meta| meta.len()) else { return false };

        let Ok(mut file) = self.cur_fs.open(path_of(path), FA_CREATE_ALWAYS | FA_WRITE) else {
            return false;
        };

        let mut buf = [0_u8; 0x1000];
        let mut i = 0_u64;
        while i < len {
            let blocklen = len.wrapping_sub(i).min(0x1000) as usize;
            let block = &mut buf[..blocklen];
            if fin.read_exact(block).is_err() {
                block.fill(0);
            }
            let _ = self.cur_fs.write(&mut file, block);
            i = i.wrapping_add(0x1000);
        }

        let _ = self.cur_fs.close(file);

        debug!("Imported file from {} to {path}", input.display());

        true
    }

    /// Copies the file at `path` to the host file `out`.
    pub fn export_file(&mut self, path: &str, out: &Path) -> bool {
        let Ok(mut file) = self.cur_fs.open(path_of(path), FA_READ) else { return false };

        let len = file.size();

        let Ok(mut fout) = File::create(out) else {
            let _ = self.cur_fs.close(file);
            return false;
        };

        let mut buf = [0_u8; 0x1000];
        let mut i = 0_u32;
        while i < len {
            let blocklen = len.wrapping_sub(i).min(0x1000) as usize;
            let block = &mut buf[..blocklen];
            let _ = self.cur_fs.read(&mut file, block);
            let _ = fout.write_all(block);
            i = i.wrapping_add(0x1000);
        }

        let _ = self.cur_fs.close(file);

        debug!("Exported file from {path} to {}", out.display());

        true
    }

    pub fn remove_file(&mut self, path: &str) {
        let Ok(info) = self.cur_fs.stat(path_of(path)) else { return };

        if info.is_read_only() {
            let _ = self.cur_fs.chmod(path_of(path), 0, AM_RDO);
        }

        let _ = self.cur_fs.unlink(path_of(path));
        debug!("Removed file at {path}");
    }

    pub fn remove_dir(&mut self, path: &str) {
        let Ok(info) = self.cur_fs.stat(path_of(path)) else { return };

        if info.is_read_only() {
            let _ = self.cur_fs.chmod(path_of(path), 0, AM_RDO);
        }

        let Ok(mut dir) = self.cur_fs.open_dir(path_of(path)) else { return };

        let mut dirlist = Vec::new();
        let mut filelist = Vec::new();

        while let Ok(Some(info)) = self.cur_fs.read_dir(&mut dir) {
            let fullname = format!("{path}/{}", info.name);

            // melonDS clears the attribute of the directory here, not of the
            // entry, so a read-only file inside stays.
            if info.is_read_only() {
                let _ = self.cur_fs.chmod(path_of(path), 0, AM_RDO);
            }

            if info.is_dir() {
                dirlist.push(fullname);
            } else {
                filelist.push(fullname);
            }
        }

        for path in &dirlist {
            self.remove_dir(path);
        }

        for path in &filelist {
            let _ = self.cur_fs.unlink(path_of(path));
        }

        let _ = self.cur_fs.unlink(path_of(path));
        debug!("Removed directory at {path}");
    }

    /// The version in the title's TMD, or `0xFFFFFFFF` if there is none.
    fn get_title_version(&mut self, category: u32, titleid: u32) -> u32 {
        let path = format!("/title/{category:08x}/{titleid:08x}/content/title.tmd");
        let Ok(mut file) = self.cur_fs.open(&path, FA_READ) else { return 0xFFFF_FFFF };

        let mut version = [0_u8; 4];
        let _ = self.cur_fs.seek(&mut file, 0x1E4);
        let _ = self.cur_fs.read(&mut file, &mut version);

        let _ = self.cur_fs.close(file);
        u32::from_be_bytes(version)
    }

    /// The titles of `category` whose TMD names an `.app` that is there.
    pub fn list_titles(&mut self, category: u32, titlelist: &mut Vec<u32>) {
        let path = format!("/title/{category:08x}");
        let Ok(mut titledir) = self.cur_fs.open_dir(&path) else {
            warn!("NAND: !! no title dir (0:{path})");
            return;
        };

        while let Ok(Some(info)) = self.cur_fs.read_dir(&mut titledir) {
            if info.name.len() != 8 {
                continue;
            }

            // sscanf's %08x: the hex digits at the start
            let digits = info.name.bytes().take_while(u8::is_ascii_hexdigit).count();
            let Ok(titleid) = u32::from_str_radix(&info.name[..digits], 16) else { continue };

            let version = self.get_title_version(category, titleid);
            if version == 0xFFFF_FFFF {
                continue;
            }

            let path = format!("/title/{category:08x}/{titleid:08x}/content/{version:08x}.app");
            let Ok(appinfo) = self.cur_fs.stat(&path) else { continue };
            if appinfo.is_dir() {
                continue;
            }
            if appinfo.size < 0x4000 {
                continue;
            }

            // title is good, add it to the list
            titlelist.push(titleid);
        }
    }

    pub fn title_exists(&mut self, category: u32, titleid: u32) -> bool {
        let path = format!("/title/{category:08x}/{titleid:08x}/content/title.tmd");
        self.cur_fs.stat(&path).is_ok()
    }

    /// The title's version, its header and, if `want_banner`, its banner
    /// (zeros if it has none). The version is `0xFFFFFFFF`, and the rest
    /// zeros, if the title is not there.
    pub fn get_title_info(
        &mut self,
        category: u32,
        titleid: u32,
        want_banner: bool,
    ) -> (u32, NdsHeader, Option<Box<[u8]>>) {
        let mut header = vec![0_u8; NDS_HEADER_SIZE];
        let mut banner = want_banner.then(|| vec![0_u8; NDS_BANNER_SIZE].into_boxed_slice());

        let version = self.get_title_version(category, titleid);
        if version != 0xFFFF_FFFF {
            let path = format!("/title/{category:08x}/{titleid:08x}/content/{version:08x}.app");
            if let Ok(mut file) = self.cur_fs.open(&path, FA_READ) {
                let _ = self.cur_fs.read(&mut file, &mut header);

                if let Some(banner) = &mut banner {
                    let banneraddr = NdsHeader::new(&header).banner_offset();
                    if banneraddr != 0 {
                        let _ = self.cur_fs.seek(&mut file, banneraddr);
                        let _ = self.cur_fs.read(&mut file, banner);
                    }
                }

                let _ = self.cur_fs.close(file);
            }
        }

        (version, NdsHeader::new(&header), banner)
    }

    fn create_ticket(&mut self, path: &str, titleid0: u32, titleid1: u32, version: u8) -> bool {
        let mut file = match self.cur_fs.open(path_of(path), FA_CREATE_ALWAYS | FA_WRITE) {
            Ok(file) => file,
            Err(res) => {
                error!("CreateTicket: failed to create file ({res:?})");
                return false;
            }
        };

        let mut ticket = [0_u8; 0x2C4];

        // signature, atleast make it look like we tried :P
        ticket[0x000..0x004].copy_from_slice(&0x0100_0100_u32.to_le_bytes());
        let issuer = b"Root-CA00000001-XS00000006";
        ticket[0x140..0x140_usize.wrapping_add(issuer.len())].copy_from_slice(issuer);

        ticket[0x1DC..0x1E0].copy_from_slice(&titleid0.to_le_bytes());
        ticket[0x1E0..0x1E4].copy_from_slice(&titleid1.to_le_bytes());
        ticket[0x1E6] = version;

        ticket[0x222..0x242].fill(0xFF);

        let _ = self.image().es_encrypt(&mut ticket, 0x2A4);

        let _ = self.cur_fs.write(&mut file, &ticket);

        let _ = self.cur_fs.close(file);

        true
    }

    fn create_save_file(&mut self, path: &str, len: u32) -> bool {
        if len == 0 {
            return true;
        }
        if len < 0x200 {
            return false;
        }
        if len > 0x0800_0000 {
            return false;
        }

        // CHECKME!
        // code inspired from https://github.com/Epicpkmn11/NTM/blob/master/arm9/src/sav.c
        let Some(data) = save_file_header(len) else { return false };

        let mut file = match self.cur_fs.open(path_of(path), FA_CREATE_ALWAYS | FA_WRITE) {
            Ok(file) => file,
            Err(res) => {
                error!("CreateSaveFile: failed to create file ({res:?})");
                return false;
            }
        };

        let _ = self.cur_fs.write(&mut file, &data);

        let _ = self.cur_fs.close(file);

        true
    }

    fn chmod_read_only(&mut self, fname: &str, readonly: bool) {
        if readonly {
            let _ = self.cur_fs.chmod(path_of(fname), AM_RDO, AM_RDO);
        }
    }

    fn init_title_file_structure(
        &mut self,
        header: &NdsHeader,
        tmd: &TitleMetadata,
        readonly: bool,
    ) -> bool {
        let titleid0 = tmd.category();
        let titleid1 = tmd.id();
        let bytes = header.bytes();
        let rom_version = bytes[0x1E];
        let public_sav_size = crate::nds_header::read_u32_padded(bytes, 0x238);
        let private_sav_size = crate::nds_header::read_u32_padded(bytes, 0x23C);
        let app_flags = bytes[0x1BF];

        // ticket
        let _ = self.cur_fs.mkdir(&format!("/ticket/{titleid0:08x}"));

        let fname = format!("0:/ticket/{titleid0:08x}/{titleid1:08x}.tik");
        if !self.create_ticket(
            &fname,
            tmd.category_no_byteswap(),
            tmd.id_no_byteswap(),
            rom_version,
        ) {
            return false;
        }

        self.chmod_read_only(&fname, readonly);

        // folder

        let _ = self.cur_fs.mkdir(&format!("/title/{titleid0:08x}"));
        let _ = self.cur_fs.mkdir(&format!("/title/{titleid0:08x}/{titleid1:08x}"));
        let _ = self.cur_fs.mkdir(&format!("/title/{titleid0:08x}/{titleid1:08x}/content"));
        let _ = self.cur_fs.mkdir(&format!("/title/{titleid0:08x}/{titleid1:08x}/data"));

        // data

        let fname = format!("0:/title/{titleid0:08x}/{titleid1:08x}/data/public.sav");
        if !self.create_save_file(&fname, public_sav_size) {
            return false;
        }

        let fname = format!("0:/title/{titleid0:08x}/{titleid1:08x}/data/private.sav");
        if !self.create_save_file(&fname, private_sav_size) {
            return false;
        }

        if app_flags & 0x04 != 0 {
            // custom banner file
            let fname = format!("/title/{titleid0:08x}/{titleid1:08x}/data/banner.sav");
            let mut file = match self.cur_fs.open(&fname, FA_CREATE_ALWAYS | FA_WRITE) {
                Ok(file) => file,
                Err(res) => {
                    error!("ImportTitle: failed to create banner.sav ({res:?})");
                    return false;
                }
            };

            let bannersav = [0_u8; 0x4000];
            let _ = self.cur_fs.write(&mut file, &bannersav);

            let _ = self.cur_fs.close(file);
        }

        // TMD

        let fname = format!("0:/title/{titleid0:08x}/{titleid1:08x}/content/title.tmd");
        let mut file = match self.cur_fs.open(path_of(&fname), FA_CREATE_ALWAYS | FA_WRITE) {
            Ok(file) => file,
            Err(res) => {
                error!("ImportTitle: failed to create TMD ({res:?})");
                return false;
            }
        };

        let _ = self.cur_fs.write(&mut file, &tmd.0[..TITLE_METADATA_SIZE]);

        let _ = self.cur_fs.close(file);

        self.chmod_read_only(&fname, readonly);

        true
    }

    /// Installs the host file `appfile` as the title `tmd` describes.
    pub fn import_title_file(
        &mut self,
        appfile: &Path,
        tmd: &TitleMetadata,
        readonly: bool,
    ) -> bool {
        let mut header = vec![0_u8; NDS_HEADER_SIZE];
        {
            let Ok(mut f) = File::open(appfile) else { return false };
            let _ = f.read(&mut header);
        }
        let header = NdsHeader::new(&header);

        self.import_title_with(&header, tmd, readonly, |mount, fname| {
            mount.import_file(fname, appfile)
        })
    }

    /// Installs `app` as the title `tmd` describes.
    pub fn import_title(&mut self, app: &[u8], tmd: &TitleMetadata, readonly: bool) -> bool {
        if app.len() < NDS_HEADER_SIZE {
            return false;
        }

        let header = NdsHeader::new(app);

        self.import_title_with(&header, tmd, readonly, |mount, fname| {
            mount.import_file_data(fname, app)
        })
    }

    /// The rest of `ImportTitle`, which both versions share.
    fn import_title_with(
        &mut self,
        header: &NdsHeader,
        tmd: &TitleMetadata,
        readonly: bool,
        import: impl FnOnce(&mut Self, &str) -> bool,
    ) -> bool {
        let version = tmd.content_version();
        info!(".app version: {version:08x}");

        let titleid0 = tmd.category();
        let titleid1 = tmd.id();
        info!("Title ID: {titleid0:08x}/{titleid1:08x}");

        if !self.init_title_file_structure(header, tmd, readonly) {
            error!("ImportTitle: failed to initialize file structure for imported title");
            return false;
        }

        // executable

        let fname = format!("0:/title/{titleid0:08x}/{titleid1:08x}/content/{version:08x}.app");
        if !import(self, &fname) {
            error!("ImportTitle: failed to create executable");
            return false;
        }

        self.chmod_read_only(&fname, readonly);

        true
    }

    pub fn delete_title(&mut self, category: u32, titleid: u32) {
        self.remove_file(&format!("0:/ticket/{category:08x}/{titleid:08x}.tik"));

        self.remove_dir(&format!("0:/title/{category:08x}/{titleid:08x}"));
    }

    /// Which `TITLE_DATA_*` files the title has, a bit for each.
    pub fn get_title_data_mask(&mut self, category: u32, titleid: u32) -> u32 {
        let (version, header, _) = self.get_title_info(category, titleid, false);
        if version == 0xFFFF_FFFF {
            return 0;
        }

        let bytes = header.bytes();
        let mut ret = 0;
        if crate::nds_header::read_u32_padded(bytes, 0x238) != 0 {
            ret |= 1 << TITLE_DATA_PUBLIC_SAV;
        }
        if crate::nds_header::read_u32_padded(bytes, 0x23C) != 0 {
            ret |= 1 << TITLE_DATA_PRIVATE_SAV;
        }
        if bytes[0x1BF] & 0x04 != 0 {
            ret |= 1 << TITLE_DATA_BANNER_SAV;
        }

        ret
    }

    fn title_data_path(category: u32, titleid: u32, kind: u32) -> Option<String> {
        let name = match kind {
            TITLE_DATA_PUBLIC_SAV => "public.sav",
            TITLE_DATA_PRIVATE_SAV => "private.sav",
            TITLE_DATA_BANNER_SAV => "banner.sav",
            _ => return None,
        };
        Some(format!("0:/title/{category:08x}/{titleid:08x}/data/{name}"))
    }

    pub fn import_title_data(
        &mut self,
        category: u32,
        titleid: u32,
        kind: u32,
        file: &Path,
    ) -> bool {
        let Some(fname) = Self::title_data_path(category, titleid, kind) else { return false };

        self.remove_file(&fname);
        self.import_file(&fname, file)
    }

    pub fn export_title_data(
        &mut self,
        category: u32,
        titleid: u32,
        kind: u32,
        file: &Path,
    ) -> bool {
        let Some(fname) = Self::title_data_path(category, titleid, kind) else { return false };

        self.export_file(&fname, file)
    }
}

/// The FAT12 boot sector a new title save of `len` bytes starts with, and the
/// zeros of the rest of it.
fn save_file_header(len: u32) -> Option<Vec<u8>> {
    const SECTORSIZE: u16 = 0x200;

    // fit maximum sectors for the size
    let maxsectors = len.checked_div(u32::from(SECTORSIZE))? as u16;
    let mut tracksize = 1_u16;
    let mut headcount = 1_u16;
    let mut totsec16next = 0_u16;
    // Left unset in C when the save is under 4 sectors.
    let mut totsec16 = 0_u16;
    while totsec16next <= maxsectors {
        let heads = headcount.wrapping_add(1);
        totsec16next = tracksize.wrapping_mul(heads).wrapping_mul(heads);
        if totsec16next <= maxsectors {
            headcount = headcount.wrapping_add(1);
            totsec16 = totsec16next;

            tracksize = tracksize.wrapping_add(1);
            totsec16next = tracksize.wrapping_mul(headcount).wrapping_mul(headcount);
            if totsec16next <= maxsectors {
                totsec16 = totsec16next;
            }
        }
    }
    totsec16next = tracksize.wrapping_add(1).wrapping_mul(headcount).wrapping_mul(headcount);
    if totsec16next <= maxsectors {
        tracksize = tracksize.wrapping_add(1);
        totsec16 = totsec16next;
    }

    let maxfiles: u16 = if len < 0x8C000 { 0x20 } else { 0x200 };
    let clustersize: u8 = if totsec16 > (8 << 10) {
        8
    } else if totsec16 > (1 << 10) {
        4
    } else {
        1
    };

    let align = |v: u32, a: u32| {
        let rem = v.checked_rem(a).unwrap_or(0);
        if rem != 0 { v.wrapping_add(a).wrapping_sub(rem) } else { v }
    };
    let totalclusters = align(u32::from(totsec16), u32::from(clustersize))
        .checked_div(u32::from(clustersize))
        .unwrap_or(0) as u16;
    // 2 sectors -> 3 byte
    let fatbytes = align(u32::from(totalclusters), 2).wrapping_div(2).wrapping_mul(3);
    let fatsz16 = align(fatbytes, u32::from(SECTORSIZE)).wrapping_div(0x200) as u16;

    let mut data = vec![0_u8; len as usize];
    let put16 = |data: &mut [u8], at: usize, val: u16| {
        data[at..at.wrapping_add(2)].copy_from_slice(&val.to_le_bytes());
    };

    // create FAT header
    data[0x000] = 0xE9;
    data[0x003..0x00B].copy_from_slice(b"MSWIN4.1");
    put16(&mut data, 0x00B, SECTORSIZE); // bytes per sector
    data[0x00D] = clustersize;
    put16(&mut data, 0x00E, 1); // reserved sectors
    data[0x010] = 2; // num FATs
    put16(&mut data, 0x011, maxfiles);
    put16(&mut data, 0x013, totsec16);
    data[0x015] = 0xF8;
    put16(&mut data, 0x016, fatsz16);
    put16(&mut data, 0x018, tracksize);
    put16(&mut data, 0x01A, headcount);
    data[0x024] = 0x05;
    data[0x026] = 0x29;
    data[0x027..0x02B].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
    data[0x02B..0x036].copy_from_slice(b"VOLUMELABEL");
    data[0x036..0x03E].copy_from_slice(b"FAT12   ");
    put16(&mut data, 0x1FE, 0xAA55);

    Some(data)
}

macro_rules! fields {
    ($($(#[$doc:meta])* $name:ident, $set:ident: $t:ty = $offset:literal;)*) => { $(
        $(#[$doc])*
        #[must_use]
        pub fn $name(&self) -> $t {
            <$t>::from_le_bytes(*self.0[$offset..].first_chunk().expect("inside the data"))
        }

        pub fn $set(&mut self, val: $t) {
            let bytes = val.to_le_bytes();
            self.0[$offset..($offset as usize).wrapping_add(bytes.len())].copy_from_slice(&bytes);
        }
    )* };
}

/// A UTF-16 string of `len` units at `offset`, up to its terminator.
fn utf16_at(bytes: &[u8], offset: usize, len: usize) -> String {
    let units: Vec<u16> = bytes[offset..offset.wrapping_add(len.wrapping_mul(2))]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Writes `text` as UTF-16 into `len` units at `offset`, cut short or padded
/// with zeros.
fn set_utf16_at(bytes: &mut [u8], offset: usize, len: usize, text: &str) {
    let area = &mut bytes[offset..offset.wrapping_add(len.wrapping_mul(2))];
    area.fill(0);
    for (out, unit) in area.as_chunks_mut::<2>().0.iter_mut().zip(text.encode_utf16()) {
        *out = unit.to_le_bytes();
    }
}

/// Firmware settings for the DSi, saved to the NAND as `TWLCFG0.dat` or
/// `TWLCFG1.dat`. The DSi mirrors this information to its own firmware for
/// compatibility with NDS games.
///
/// The file is normally 16KiB, but only the first 432 bytes are used; the rest
/// is FF-padded. This excludes the padding.
///
/// See <https://problemkaputt.de/gbatek.htm#dsisdmmcfirmwaresystemsettingsdatafiles>
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsiFirmwareSystemSettings(pub [u8; 432]);

impl Default for DsiFirmwareSystemSettings {
    fn default() -> Self {
        Self([0; 432])
    }
}

impl DsiFirmwareSystemSettings {
    fields! {
        version, set_version: u8 = 0x80;
        update_counter, set_update_counter: u8 = 0x81;
        below_ram_area_size, set_below_ram_area_size: u32 = 0x84;
        config_flags, set_config_flags: u32 = 0x88;
        country_code, set_country_code: u8 = 0x8D;
        /// `Firmware::Language`
        language, set_language: u8 = 0x8E;
        rtc_year, set_rtc_year: u8 = 0x8F;
        rtc_offset, set_rtc_offset: u32 = 0x90;
        eula_version, set_eula_version: u8 = 0x98;
        alarm_hour, set_alarm_hour: u8 = 0xA2;
        alarm_minute, set_alarm_minute: u8 = 0xA3;
        alarm_enable, set_alarm_enable: u8 = 0xA6;
        system_menu_used_title_slots, set_system_menu_used_title_slots: u8 = 0xA9;
        system_menu_free_title_slots, set_system_menu_free_title_slots: u8 = 0xAA;
        system_menu_most_recent_title_id, set_system_menu_most_recent_title_id: u64 = 0xB0;
        favorite_color, set_favorite_color: u8 = 0xCC;
        birthday_month, set_birthday_month: u8 = 0xCE;
        birthday_day, set_birthday_day: u8 = 0xCF;
        parental_controls_flags, set_parental_controls_flags: u8 = 0x11C;
        parental_controls_region, set_parental_controls_region: u8 = 0x123;
        parental_controls_years_of_age_rating, set_parental_controls_years_of_age_rating: u8 = 0x124;
        parental_controls_secret_question, set_parental_controls_secret_question: u8 = 0x125;
    }

    #[must_use]
    pub fn hash(&self) -> &[u8; 20] {
        self.0.first_chunk().expect("the hash leads")
    }

    /// `TouchCalibrationADC1`, `TouchCalibrationPixel1`, `TouchCalibrationADC2`
    /// and `TouchCalibrationPixel2`, as their 12 bytes.
    #[must_use]
    pub fn touch_calibration(&self) -> &[u8; 12] {
        self.0[0xB8..].first_chunk().expect("inside the data")
    }

    pub fn set_touch_calibration(&mut self, calibration: &[u8; 12]) {
        self.0[0xB8..0xC4].copy_from_slice(calibration);
    }

    #[must_use]
    pub fn nickname(&self) -> String {
        utf16_at(&self.0, 0xD0, 11)
    }

    pub fn set_nickname(&mut self, nickname: &str) {
        set_utf16_at(&mut self.0, 0xD0, 11, nickname);
    }

    #[must_use]
    pub fn message(&self) -> String {
        utf16_at(&self.0, 0xE6, 27)
    }

    pub fn set_message(&mut self, message: &str) {
        set_utf16_at(&mut self.0, 0xE6, 27, message);
    }

    /// `ParentalControlsPIN`, 4 digits and a terminator.
    #[must_use]
    pub fn parental_controls_pin(&self) -> &[u8; 5] {
        self.0[0x129..].first_chunk().expect("inside the data")
    }

    #[must_use]
    pub fn parental_controls_secret_answer(&self) -> String {
        utf16_at(&self.0, 0x12E, 65)
    }

    /// Hashes 0x88..0x1B0 into the first 20 bytes.
    pub fn update_hash(&mut self) {
        let mut sha = Sha1Ctx::new();
        sha.update(&self.0[0x88..0x1B0]);
        self.0[..20].copy_from_slice(&sha.finalize());
    }
}

/// `ConsoleRegion`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConsoleRegion {
    Japan,
    Usa,
    Europe,
    Australia,
    China,
    Korea,
}

/// Languages that the given NAND image supports.
///
/// See <https://problemkaputt.de/gbatek.htm#dsiregions>
pub mod supported_language {
    pub const NO_LANGUAGES_SET: u32 = 0;
    pub const JAPANESE: u32 = 1 << 0;
    pub const ENGLISH: u32 = 1 << 1;
    pub const FRENCH: u32 = 1 << 2;
    pub const GERMAN: u32 = 1 << 3;
    pub const ITALIAN: u32 = 1 << 4;
    pub const SPANISH: u32 = 1 << 5;
    pub const CHINESE: u32 = 1 << 6;
    pub const KOREAN: u32 = 1 << 7;

    pub const JAPAN_LANGUAGES: u32 = JAPANESE;
    pub const AMERICA_LANGUAGES: u32 = ENGLISH | FRENCH | SPANISH;
    pub const EUROPE_LANGUAGES: u32 = ENGLISH | FRENCH | GERMAN | ITALIAN | SPANISH;
    pub const AUSTRALIA_LANGUAGES: u32 = ENGLISH;

    /// "Unknown (supposedly Chinese/Mandarin?, and maybe English or so)"
    pub const CHINA_LANGUAGES: u32 = CHINESE | ENGLISH;
    pub const KOREA_LANGUAGES: u32 = KOREAN;
}

/// Data file saved to `0:/sys/HWINFO_S.dat`.
///
/// The file is normally 16KiB, but only the first 164 bytes are used; the rest
/// is FF-padded. This excludes the padding.
///
/// See <https://problemkaputt.de/gbatek.htm#dsisdmmcfirmwaremiscfiles>
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsiSerialData(pub [u8; 164]);

impl Default for DsiSerialData {
    fn default() -> Self {
        Self([0; 164])
    }
}

impl DsiSerialData {
    fields! {
        version, set_version: u32 = 0x80;
        entry_size, set_entry_size: u32 = 0x84;
        /// The [`supported_language`] bits.
        supported_languages, set_supported_languages: u32 = 0x88;
        /// A [`ConsoleRegion`]
        region, set_region: u8 = 0x90;
    }

    /// The serial number, 11 or 12 characters.
    #[must_use]
    pub fn serial(&self) -> &[u8; 12] {
        self.0[0x91..].first_chunk().expect("inside the data")
    }

    #[must_use]
    pub fn title_id_lsbs(&self) -> &[u8; 4] {
        self.0[0xA0..].first_chunk().expect("inside the data")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A NAND image in a temporary file: nothing but zeros and the footer at
    /// the end.
    fn image_with(cid: &DsiKey, console_id: u64, len: u64) -> File {
        let mut file = tempfile_in_target();
        file.set_len(len).unwrap();
        file.seek(SeekFrom::Start(len.wrapping_sub(0x40))).unwrap();
        file.write_all(NAND_FOOTER).unwrap();
        file.write_all(cid).unwrap();
        file.write_all(&console_id.to_le_bytes()).unwrap();
        file
    }

    fn tempfile_in_target() -> File {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("lunaris-dsi-nand-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("{}-{}.bin", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = dir.join(name);
        let file =
            File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        file
    }

    #[test]
    fn an_image_without_the_footer_is_refused() {
        let file = tempfile_in_target();
        file.set_len(0x10_0000).unwrap();
        assert!(NandImage::new(file, &[0; 16]).is_none());
    }

    #[test]
    fn the_footer_gives_the_cid_and_the_console_id() {
        let cid = *b"0123456789ABCDEF";
        let image =
            NandImage::new(image_with(&cid, 0x0812_3456_789A_BCDE, 0x20_0000), &[7; 16]).unwrap();
        assert_eq!(image.emmc_cid(), &cid);
        assert_eq!(image.console_id(), 0x0812_3456_789A_BCDE);
        assert_eq!(image.length(), 0x20_0000);
        // The IV is the byte-swapped SHA-1 of the CID.
        let digest = sha1(&cid);
        assert_eq!(image.fat_iv, bswap128(digest.first_chunk().unwrap()));
    }

    #[test]
    fn fat_blocks_go_through_the_cipher_and_back() {
        let mut image = NandImage::new(image_with(&[3; 16], 42, 0x20_0000), &[1; 16]).unwrap();
        let data: Vec<u8> = (0..0x400_u32).map(|n| n.to_le_bytes()[0] ^ 0x5A).collect();
        assert!(Disk::write(&mut image, 2, &data));

        let mut raw = vec![0_u8; 0x400];
        image.cur_file.seek(SeekFrom::Start(FAT_BASE.wrapping_add(0x400))).unwrap();
        image.cur_file.read_exact(&mut raw).unwrap();
        assert_ne!(raw, data);

        let mut back = vec![0_u8; 0x400];
        assert!(Disk::read(&mut image, 2, &mut back));
        assert_eq!(back, data);

        // Reading from the middle uses the counter of that place.
        let mut second = vec![0_u8; 0x200];
        assert!(Disk::read(&mut image, 3, &mut second));
        assert_eq!(second, data[0x200..]);
    }

    #[test]
    fn es_blocks_go_through_the_cipher_and_back() {
        let image = NandImage::new(image_with(&[9; 16], 7, 0x20_0000), &[2; 16]).unwrap();
        for len in [0x2A4_u32, 0x40] {
            let n = len as usize;
            let mut data: Vec<u8> =
                (0..n.wrapping_add(0x20)).map(|i| i.wrapping_mul(7) as u8).collect();
            let plain = data[..n].to_vec();
            assert!(image.es_encrypt(&mut data, len));
            assert_ne!(data[..n], plain[..]);
            assert!(image.es_decrypt(&mut data, len), "len {len:#x}");
            assert_eq!(data[..n], plain[..]);
        }

        let mut data = vec![0_u8; 0x60];
        assert!(image.es_encrypt(&mut data, 0x40));
        data[0] ^= 1;
        assert!(!image.es_decrypt(&mut data, 0x40), "a changed byte fails the MAC");
    }

    #[test]
    fn save_file_headers_follow_the_size() {
        let header = save_file_header(0x4000).unwrap();
        assert_eq!(header.len(), 0x4000);
        assert_eq!(&header[0x003..0x00B], b"MSWIN4.1");
        assert_eq!(u16::from_le_bytes([header[0x00B], header[0x00C]]), 0x200);
        // 32 sectors: 2 heads of 4 tracks makes 4 * 2 * 2 = 16, then 3 heads
        // would take 36; one more track makes 5 * 2 * 2 = 20, and 6 * ... stops.
        let totsec = u16::from_le_bytes([header[0x013], header[0x014]]);
        let tracks = u16::from_le_bytes([header[0x018], header[0x019]]);
        let heads = u16::from_le_bytes([header[0x01A], header[0x01B]]);
        assert!(
            totsec <= 32 && totsec == tracks.wrapping_mul(heads).wrapping_mul(heads),
            "{totsec} {tracks} {heads}"
        );
        assert_eq!(header[0x00D], 1);
        assert_eq!(u16::from_le_bytes([header[0x011], header[0x012]]), 0x20);
        assert_eq!(&header[0x1FE..0x200], &[0x55, 0xAA]);

        assert!(save_file_header(0x200).is_some());
    }

    #[test]
    fn settings_fields_and_hash() {
        let mut settings = DsiFirmwareSystemSettings::default();
        settings.set_language(1);
        settings.set_birthday_month(12);
        settings.set_nickname("lunaris");
        settings.set_message("hello");
        assert_eq!(settings.0[0x8E], 1);
        assert_eq!(settings.0[0xCE], 12);
        assert_eq!(settings.nickname(), "lunaris");
        assert_eq!(settings.message(), "hello");
        settings.set_nickname("a name longer than eleven");
        assert_eq!(settings.nickname(), "a name long");

        settings.update_hash();
        assert_eq!(settings.hash(), &sha1(&settings.0[0x88..0x1B0]));
    }

    /// An image of 4 MiB whose partition is a fresh FAT volume.
    fn formatted_image() -> NandImage {
        let mut image = NandImage::new(image_with(&[5; 16], 99, 0x40_0000), &[4; 16]).unwrap();
        image.clock = || melon_fatfs::fat_time(2026, 12, 19, 12, 0, 0);
        let options = melon_fatfs::FormatOptions {
            format: melon_fatfs::FM_FAT | melon_fatfs::FM_SFD,
            ..Default::default()
        };
        melon_fatfs::format(&mut image, &options).unwrap();
        image
    }

    #[test]
    fn user_data_comes_from_the_newer_settings_file() {
        let mut image = formatted_image();
        let mut nand = NandMount::new(&mut image).unwrap();
        let mut data = DsiFirmwareSystemSettings::default();
        assert!(!nand.read_user_data(&mut data), "no settings files yet");

        nand.cur_fs.mkdir("/shared1").unwrap();
        let mut older = DsiFirmwareSystemSettings::default();
        older.set_update_counter(1);
        older.set_nickname("old");
        let mut newer = older.clone();
        newer.set_update_counter(2);
        newer.set_nickname("new");
        assert!(nand.import_file_data("0:/shared1/TWLCFG0.dat", &older.0));
        assert!(nand.import_file_data("0:/shared1/TWLCFG1.dat", &newer.0));

        assert!(nand.read_user_data(&mut data));
        assert_eq!(data.nickname(), "new");

        newer.set_update_counter(3);
        newer.set_nickname("applied");
        assert!(nand.apply_user_data(&newer));
        assert!(nand.read_user_data(&mut data));
        assert_eq!(data, newer);
    }

    #[test]
    fn an_imported_title_is_listed_and_deleted() {
        let mut image = formatted_image();
        let mut nand = NandMount::new(&mut image).unwrap();
        for dir in ["/ticket", "/title"] {
            nand.cur_fs.mkdir(dir).unwrap();
        }

        let mut app = vec![0_u8; 0x8000];
        app[0x1E] = 3; // ROM version
        app[0x238..0x23C].copy_from_slice(&0x4000_u32.to_le_bytes()); // public.sav
        app[0x1BF] = 0x04; // banner.sav
        let mut tmd = TitleMetadata::default();
        tmd.0[0x18C..0x194].copy_from_slice(&[0x00, 0x03, 0x00, 0x04, b'K', b'L', b'N', b'A']);
        tmd.0[0x1E4..0x1E8].copy_from_slice(&[0, 0, 0, 1]);

        assert!(nand.import_title(&app, &tmd, true));
        let (category, id) = (0x0003_0004, tmd.id());
        assert!(nand.title_exists(category, id));
        let mut titles = Vec::new();
        nand.list_titles(category, &mut titles);
        assert_eq!(titles, [id]);

        let (version, header, banner) = nand.get_title_info(category, id, true);
        assert_eq!(version, 1);
        assert_eq!(header.bytes()[0x1E], 3);
        assert!(banner.unwrap().iter().all(|byte| *byte == 0), "the app has no banner");
        assert_eq!(nand.get_title_data_mask(category, id), 0b101);

        // The ticket decrypts with the same key, and holds the title ID.
        let mut ticket = [0_u8; 0x2C4];
        let path = format!("0:/ticket/00030004/{id:08x}.tik");
        assert!(nand.read_start(&path, &mut ticket));
        assert!(nand.image().es_decrypt(&mut ticket, 0x2A4));
        assert_eq!(&ticket[0x1DC..0x1E4], &tmd.0[0x18C..0x194]);
        assert_eq!(ticket[0x1E6], 3);

        let info = nand.cur_fs.stat(&format!("/title/00030004/{id:08x}/data/public.sav")).unwrap();
        assert_eq!(info.size, 0x4000);

        nand.delete_title(category, id);
        assert!(nand.cur_fs.stat(path_of(&path)).is_err(), "read-only, but removed");
        // As in melonDS, RemoveDir clears the attribute of the directory for
        // its read-only entries, so they stay: the TMD and the app.
        assert!(nand.title_exists(category, id));
        let data = format!("/title/00030004/{id:08x}/data/public.sav");
        assert!(nand.cur_fs.stat(&data).is_err(), "writable files go");
    }

    #[test]
    fn paths_lose_the_drive_number() {
        assert_eq!(path_of("0:/sys/HWINFO_S.dat"), "/sys/HWINFO_S.dat");
        assert_eq!(path_of("/title"), "/title");
    }
}
