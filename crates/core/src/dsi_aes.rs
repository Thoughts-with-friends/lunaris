//! `DSi_AES.cpp`: the DSi's AES engine (0x04004400), CCM and CTR over FIFOs
//! the NDMAs feed and drain, and the key slots with their key scrambler.
//!
//! What is marked TODO(port) below waits for the DSi component it names.

use crate::{
    dsi_nand::NandImage,
    fifo::Fifo,
    logging::{debug, warn},
    nds::{IRQ2_DSI_AES, NdsPtr},
    savestate::Savestate,
    tiny_aes::AesCtx,
};

/// `Bswap128`: `src` with its 16 bytes in the opposite order.
#[must_use]
pub fn bswap128(src: &[u8; 16]) -> [u8; 16] {
    let mut dst = *src;
    dst.reverse();
    dst
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&bytes[offset..offset.wrapping_add(4)]);
    u32::from_le_bytes(word)
}

fn write_u32(bytes: &mut [u8], offset: usize, val: u32) {
    bytes[offset..offset.wrapping_add(4)].copy_from_slice(&val.to_le_bytes());
}

/// `*(u32*)&bytes[offset] = (old & ~mask) | (val & mask)`
fn write_masked(bytes: &mut [u8], offset: u32, val: u32, mask: u32) {
    let offset = (offset & 0xC) as usize;
    let old = read_u32(bytes, offset);
    write_u32(bytes, offset, (old & !mask) | (val & mask));
}

pub struct DsiAes {
    nds: NdsPtr,
    cnt: u32,

    blk_cnt: u32,
    rem_extra: u32,
    rem_blocks: u32,

    output_flush: bool,

    input_dma_size: u32,
    output_dma_size: u32,
    aes_mode: u32,

    input_fifo: Fifo<u32, 16>,
    output_fifo: Fifo<u32, 16>,

    iv: [u8; 16],

    mac: [u8; 16],

    key_normal: [[u8; 16]; 4],
    key_x: [[u8; 16]; 4],
    key_y: [[u8; 16]; 4],

    cur_key: [u8; 16],
    cur_mac: [u8; 16],

    /// output MAC for CCM encrypt
    output_mac: [u8; 16],
    output_mac_due: bool,

    ctx: AesCtx,
}

impl DsiAes {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        let mut ctx = AesCtx::default();
        ctx.init_iv(&[0; 16], &[0; 16]);
        Self {
            nds,
            cnt: 0,
            blk_cnt: 0,
            rem_extra: 0,
            rem_blocks: 0,
            output_flush: false,
            input_dma_size: 0,
            output_dma_size: 0,
            aes_mode: 0,
            input_fifo: Fifo::default(),
            output_fifo: Fifo::default(),
            iv: [0; 16],
            mac: [0; 16],
            key_normal: [[0; 16]; 4],
            key_x: [[0; 16]; 4],
            key_y: [[0; 16]; 4],
            cur_key: [0; 16],
            cur_mac: [0; 16],
            output_mac: [0; 16],
            output_mac_due: false,
            ctx,
        }
    }

    pub fn reset(&mut self) {
        self.cnt = 0;

        self.blk_cnt = 0;
        self.rem_extra = 0;
        self.rem_blocks = 0;

        self.output_flush = false;

        self.input_dma_size = 0;
        self.output_dma_size = 0;
        self.aes_mode = 0;

        self.input_fifo.clear();
        self.output_fifo.clear();

        self.iv = [0; 16];

        self.mac = [0; 16];

        self.key_normal = [[0; 16]; 4];
        self.key_x = [[0; 16]; 4];
        self.key_y = [[0; 16]; 4];

        self.cur_key = [0; 16];
        self.cur_mac = [0; 16];

        self.output_mac = [0; 16];
        self.output_mac_due = false;

        // initialize keys
        let consoleid = self.nds.sdmmc.nand().map_or(0, NandImage::console_id);
        let (lo, hi) = (consoleid as u32, (consoleid >> 32) as u32);

        // slot 0: modcrypt
        write_u32(&mut self.key_x[0], 0, 0x746E_694E);
        write_u32(&mut self.key_x[0], 4, 0x6F64_6E65);

        // slot 1: 'Tad'/dev.kp
        write_u32(&mut self.key_x[1], 0, 0x4E00_004A);
        write_u32(&mut self.key_x[1], 4, 0x4A00_004E);
        write_u32(&mut self.key_x[1], 8, hi ^ 0xC80C_4B72);
        write_u32(&mut self.key_x[1], 12, lo);

        // slot 2: For 'Tad'
        // TODO(port): std::memcpy(KeyX[2], &DSi.ARM9iBIOS[0x8B8C], 0x10), the DSi BIOS

        // slot 3: console-unique eMMC crypto
        write_u32(&mut self.key_x[3], 0, lo);
        write_u32(&mut self.key_x[3], 4, lo ^ 0x24EE_6906);
        write_u32(&mut self.key_x[3], 8, hi ^ 0xE65B_601D);
        write_u32(&mut self.key_x[3], 12, hi);
        write_u32(&mut self.key_y[3], 0, 0x0AB9_DC76);
        write_u32(&mut self.key_y[3], 4, 0xBD4D_C4D3);
        write_u32(&mut self.key_y[3], 8, 0x202D_DD1D);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"AESi");

        file.var(&mut self.cnt);

        file.var(&mut self.blk_cnt);
        file.var(&mut self.rem_extra);
        file.var(&mut self.rem_blocks);

        file.bool32(&mut self.output_flush);

        file.var(&mut self.input_dma_size);
        file.var(&mut self.output_dma_size);
        file.var(&mut self.aes_mode);

        self.input_fifo.do_savestate(file);
        self.output_fifo.do_savestate(file);

        file.var_array(&mut self.iv);

        file.var_array(&mut self.mac);

        file.var_array(self.key_normal.as_flattened_mut());
        file.var_array(self.key_x.as_flattened_mut());
        file.var_array(self.key_y.as_flattened_mut());

        file.var_array(&mut self.cur_key);
        file.var_array(&mut self.cur_mac);

        file.var_array(&mut self.output_mac);
        file.bool32(&mut self.output_mac_due);

        file.var_array(&mut self.ctx.round_key);
        file.var_array(&mut self.ctx.iv);
    }

    /// Four words from the input FIFO, as the byte-reversed block the AES
    /// sees.
    fn read_block(&mut self) -> [u8; 16] {
        let mut data = [0; 16];
        for offset in [0, 4, 8, 12] {
            write_u32(&mut data, offset, self.input_fifo.read());
        }
        bswap128(&data)
    }

    /// A processed block back into the output FIFO, in the FIFO's byte order.
    fn write_block(&mut self, data_rev: &[u8; 16]) {
        let data = bswap128(data_rev);
        self.write_words(&data);
    }

    fn write_words(&mut self, data: &[u8; 16]) {
        for offset in [0, 4, 8, 12] {
            self.output_fifo.write(read_u32(data, offset));
        }
    }

    fn process_block_ccm_extra(&mut self) {
        let data_rev = self.read_block();

        for (mac, byte) in self.cur_mac.iter_mut().zip(data_rev) {
            *mac ^= byte;
        }
        self.ctx.ecb_encrypt(&mut self.cur_mac);
    }

    fn process_block_ccm_decrypt(&mut self) {
        let mut data_rev = self.read_block();

        self.ctx.ctr_xcrypt_buffer(&mut data_rev);
        for (mac, byte) in self.cur_mac.iter_mut().zip(data_rev) {
            *mac ^= byte;
        }
        self.ctx.ecb_encrypt(&mut self.cur_mac);

        self.write_block(&data_rev);
    }

    fn process_block_ccm_encrypt(&mut self) {
        let mut data_rev = self.read_block();

        for (mac, byte) in self.cur_mac.iter_mut().zip(data_rev) {
            *mac ^= byte;
        }
        self.ctx.ctr_xcrypt_buffer(&mut data_rev);
        self.ctx.ecb_encrypt(&mut self.cur_mac);

        self.write_block(&data_rev);
    }

    fn process_block_ctr(&mut self) {
        let mut data_rev = self.read_block();
        self.ctx.ctr_xcrypt_buffer(&mut data_rev);
        self.write_block(&data_rev);
    }

    #[must_use]
    pub fn read_cnt(&self) -> u32 {
        let mut ret = self.cnt;

        ret |= self.input_fifo.level();
        ret |= self.output_fifo.level() << 5;

        ret
    }

    pub fn write_cnt(&mut self, val: u32) {
        let oldcnt = self.cnt;
        self.cnt = val & 0xFC1F_F000;

        const DMASIZE_IN: [u32; 4] = [0, 4, 8, 12];
        const DMASIZE_OUT: [u32; 4] = [4, 8, 12, 16];
        self.input_dma_size = DMASIZE_IN[((val >> 12) & 0x3) as usize];
        self.output_dma_size = DMASIZE_OUT[((val >> 14) & 0x3) as usize];

        self.aes_mode = (val >> 28) & 0x3;

        if val & (1 << 24) != 0 {
            let slot = ((val >> 26) & 0x3) as usize;
            self.cur_key = self.key_normal[slot];
        }

        if oldcnt & (1 << 31) == 0 && val & (1 << 31) != 0 {
            // transfer start (checkme)
            self.rem_extra = if self.aes_mode < 2 { self.blk_cnt & 0xFFFF } else { 0 };
            self.rem_blocks = self.blk_cnt >> 16;

            self.output_mac_due = false;

            if self.aes_mode == 0 && val & (1 << 20) == 0 {
                debug!("AES: CCM-DECRYPT MAC FROM WRFIFO, TODO");
            }

            if self.rem_blocks > 0 || self.rem_extra > 0 {
                let key = bswap128(&self.cur_key);
                let mut iv = bswap128(&self.iv);

                if self.aes_mode < 2 {
                    let maclen = ((val >> 16) & 0x7).max(1);

                    iv[0] = 0x02;
                    iv.copy_within(4..16, 1);
                    iv[13] = 0x00;
                    iv[14] = 0x00;
                    iv[15] = 0x01;

                    self.ctx.init_iv(&key, &iv);

                    iv[0] |=
                        ((maclen << 3) as u8) | if self.blk_cnt & 0xFFFF != 0 { 1 << 6 } else { 0 };
                    iv[13] = (self.rem_blocks >> 12) as u8;
                    iv[14] = (self.rem_blocks >> 4) as u8;
                    iv[15] = (self.rem_blocks << 4) as u8;

                    self.cur_mac = iv;
                    self.ctx.ecb_encrypt(&mut self.cur_mac);
                } else {
                    self.ctx.init_iv(&key, &iv);
                }

                self.nds.check_ndmas(1, 0x2A);
            } else {
                // no blocks to process? oh well. mark it finished
                // CHECKME: does this trigger any IRQ or shit?

                self.cnt &= !(1 << 31);
            }
        }
    }

    pub const fn write_blk_cnt(&mut self, val: u32) {
        self.blk_cnt = val;
    }

    pub fn read_output_fifo(&mut self) -> u32 {
        if self.output_fifo.is_empty() {
            warn!("!!! AES OUTPUT FIFO EMPTY");
        }

        let ret = self.output_fifo.read();

        if self.cnt & (1 << 31) != 0 {
            self.check_input_dma();
            self.check_output_dma();
        } else {
            if self.output_fifo.level() > 0 {
                self.nds.check_ndmas(1, 0x2B);
            } else {
                self.nds.stop_ndmas(1, 0x2B);
            }

            if self.output_mac_due && self.output_fifo.level() <= 12 {
                let mac = self.output_mac;
                self.write_words(&mac);
                self.output_mac_due = false;
            }
        }

        ret
    }

    pub fn write_input_fifo(&mut self, val: u32) {
        // TODO: add some delay to processing

        if self.input_fifo.is_full() {
            warn!("!!! AES INPUT FIFO FULL");
        }

        self.input_fifo.write(val);

        if self.cnt & (1 << 31) == 0 {
            return;
        }

        self.update();
    }

    pub fn check_input_dma(&mut self) {
        if self.rem_blocks == 0 && self.rem_extra == 0 {
            return;
        }

        if self.input_fifo.level() <= self.input_dma_size {
            // trigger input DMA
            self.nds.check_ndmas(1, 0x2A);
        }

        self.update();
    }

    pub fn check_output_dma(&mut self) {
        if self.output_fifo.level() >= self.output_dma_size {
            // trigger output DMA
            self.nds.check_ndmas(1, 0x2B);
        }
    }

    pub fn update(&mut self) {
        while self.input_fifo.level() >= 4 && self.rem_extra > 0 {
            self.process_block_ccm_extra();
            self.rem_extra = self.rem_extra.wrapping_sub(1);
        }

        if self.rem_extra == 0 {
            while self.input_fifo.level() >= 4
                && self.output_fifo.level() <= 12
                && self.rem_blocks > 0
            {
                match self.aes_mode {
                    0 => self.process_block_ccm_decrypt(),
                    1 => self.process_block_ccm_encrypt(),
                    _ => self.process_block_ctr(),
                }

                self.rem_blocks = self.rem_blocks.wrapping_sub(1);
            }
        }

        self.check_output_dma();

        if self.rem_blocks == 0 && self.rem_extra == 0 {
            if self.aes_mode == 0 {
                self.ctx.iv[13] = 0x00;
                self.ctx.iv[14] = 0x00;
                self.ctx.iv[15] = 0x00;
                self.ctx.ctr_xcrypt_buffer(&mut self.cur_mac);

                self.cnt |= 1 << 21;
                if bswap128(&self.cur_mac) != self.mac {
                    self.cnt &= !(1 << 21);
                }
            } else if self.aes_mode == 1 {
                self.ctx.iv[13] = 0x00;
                self.ctx.iv[14] = 0x00;
                self.ctx.iv[15] = 0x00;
                self.ctx.ctr_xcrypt_buffer(&mut self.cur_mac);

                self.output_mac = bswap128(&self.cur_mac);

                if self.output_fifo.level() <= 12 {
                    let mac = self.output_mac;
                    self.write_words(&mac);
                } else {
                    self.output_mac_due = true;
                }

                // CHECKME
                self.cnt &= !(1 << 21);
            } else {
                // CHECKME
                self.cnt &= !(1 << 21);
            }

            let mut nds = self.nds;
            self.cnt &= !(1 << 31);
            if self.cnt & (1 << 30) != 0 {
                nds.set_irq2(IRQ2_DSI_AES);
            }
            nds.stop_ndmas(1, 0x2A);

            if self.output_fifo.is_empty() {
                nds.stop_ndmas(1, 0x2B);
            } else {
                nds.check_ndmas(1, 0x2B);
            }
            self.output_flush = false;
        }
    }

    pub fn write_iv(&mut self, offset: u32, val: u32, mask: u32) {
        write_masked(&mut self.iv, offset, val, mask);
    }

    pub fn write_mac(&mut self, offset: u32, val: u32, mask: u32) {
        write_masked(&mut self.mac, offset, val, mask);
    }

    /// `ROL16`: rotate a 128-bit little-endian value left by `n` bits.
    pub fn rol16(val: &mut [u8; 16], n: u32) {
        let n_coarse = (n >> 3) as usize;
        let n_fine = n & 7;
        let mut tmp = [0_u8; 16];

        for (i, t) in tmp.iter_mut().enumerate() {
            *t = val[i.wrapping_sub(n_coarse) & 0xF];
        }

        for (i, v) in val.iter_mut().enumerate() {
            // `>> 8` of a u8 is 0, as the C++'s promotion to int makes it.
            let carry =
                u32::from(tmp[i.wrapping_sub(1) & 0xF]).wrapping_shr(8_u32.wrapping_sub(n_fine));
            *v = (u32::from(tmp[i]).wrapping_shl(n_fine) | carry) as u8;
        }
    }

    /// `DeriveNormalKey`: the key scrambler.
    #[must_use]
    pub fn derive_normal_key(key_x: &[u8; 16], key_y: &[u8; 16]) -> [u8; 16] {
        const KEY_CONST: [u8; 16] = [
            0xFF, 0xFE, 0xFB, 0x4E, 0x29, 0x59, 0x02, 0x58, 0x2A, 0x68, 0x0F, 0x5F, 0x1A, 0x4F,
            0x3E, 0x79,
        ];
        let mut tmp = [0_u8; 16];

        for (t, (x, y)) in tmp.iter_mut().zip(key_x.iter().zip(key_y)) {
            *t = x ^ y;
        }

        let mut carry = 0_u32;
        for (t, k) in tmp.iter_mut().zip(KEY_CONST.iter().rev()) {
            let res = u32::from(*t).wrapping_add(u32::from(*k)).wrapping_add(carry);
            *t = (res & 0xFF) as u8;
            carry = res >> 8;
        }

        Self::rol16(&mut tmp, 42);

        tmp
    }

    pub fn write_key_normal(&mut self, slot: u32, offset: u32, val: u32, mask: u32) {
        write_masked(&mut self.key_normal[(slot & 3) as usize], offset, val, mask);
    }

    pub fn write_key_x(&mut self, slot: u32, offset: u32, val: u32, mask: u32) {
        write_masked(&mut self.key_x[(slot & 3) as usize], offset, val, mask);
    }

    pub fn write_key_y(&mut self, slot: u32, offset: u32, val: u32, mask: u32) {
        let slot = (slot & 3) as usize;
        write_masked(&mut self.key_y[slot], offset, val, mask);

        if offset >= 0xC {
            self.key_normal[slot] = Self::derive_normal_key(&self.key_x[slot], &self.key_y[slot]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn aes(nds: &mut Nds) -> DsiAes {
        let mut aes = DsiAes::new(nds.test_ptr());
        aes.reset();
        aes
    }

    #[test]
    fn rol16_rotates_across_byte_boundaries() {
        let mut val = [0_u8; 16];
        val[15] = 0x80;
        DsiAes::rol16(&mut val, 1);
        assert_eq!(val[0], 0x01, "the top bit wraps to the bottom");
        assert!(val[1..].iter().all(|&b| b == 0));

        let mut val = [0_u8; 16];
        val[0] = 0x01;
        DsiAes::rol16(&mut val, 42);
        assert_eq!(val[5], 0x04, "42 = 5 bytes and 2 bits");
    }

    /// Writing the last word of key Y runs the scrambler into the normal key.
    #[test]
    fn the_last_key_y_word_derives_the_normal_key() {
        let mut nds = Nds::new_for_test();
        let mut aes = aes(&mut nds);
        aes.write_key_y(0, 0, 0x1234_5678, 0xFFFF_FFFF);
        assert_eq!(aes.key_normal[0], [0; 16], "not yet");
        aes.write_key_y(0, 0xC, 0x9ABC_DEF0, 0xFFFF_FFFF);
        assert_eq!(aes.key_normal[0], DsiAes::derive_normal_key(&aes.key_x[0], &aes.key_y[0]));
        assert_ne!(aes.key_normal[0], [0; 16]);
    }

    /// A CTR transfer through the FIFOs, checked against tiny-AES directly.
    #[test]
    fn a_ctr_transfer_matches_the_cipher() {
        let mut nds = Nds::new_for_test();
        let mut aes = aes(&mut nds);
        let words = [0x0102_0304_u32, 0x0506_0708, 0x090A_0B0C, 0x0D0E_0F10];
        aes.write_key_normal(1, 0, 0xDEAD_BEEF, 0xFFFF_FFFF);
        aes.write_iv(0, 0x1111_1111, 0xFFFF_FFFF);

        aes.write_blk_cnt(1 << 16);
        // CTR, key slot 1 selected
        aes.write_cnt((1 << 31) | (2 << 28) | (1 << 26) | (1 << 24));
        for word in words {
            aes.write_input_fifo(word);
        }
        let out: Vec<u32> = (0..4).map(|_| aes.read_output_fifo()).collect();
        assert_eq!(aes.read_cnt() & (1 << 31), 0, "finished");

        let mut data = [0; 16];
        for (n, word) in words.iter().enumerate() {
            write_u32(&mut data, n * 4, *word);
        }
        let mut data_rev = bswap128(&data);
        let mut ctx = AesCtx::default();
        ctx.init_iv(&bswap128(&aes.cur_key), &bswap128(&aes.iv));
        ctx.ctr_xcrypt_buffer(&mut data_rev);
        let expect = bswap128(&data_rev);
        let expect: Vec<u32> = (0..4).map(|n| read_u32(&expect, n * 4)).collect();
        assert_eq!(out, expect);
    }

    /// CCM: encrypting then decrypting with the same key and nonce gives the
    /// plaintext back, and the decrypt's MAC check passes on the encrypt's MAC.
    #[test]
    fn ccm_encrypt_then_decrypt_round_trips_and_verifies() {
        let mut nds = Nds::new_for_test();
        let words = [0xAAAA_0001_u32, 0xBBBB_0002, 0xCCCC_0003, 0xDDDD_0004];
        let run = |aes: &mut DsiAes, mode: u32, input: &[u32]| -> Vec<u32> {
            aes.write_key_normal(0, 4, 0x0BAD_F00D, 0xFFFF_FFFF);
            aes.write_iv(0, 0x2222_2222, 0xFFFF_FFFF);
            aes.write_blk_cnt(1 << 16);
            aes.write_cnt((1 << 31) | (mode << 28) | (1 << 24) | (1 << 20) | (7 << 16));
            for word in input {
                aes.write_input_fifo(*word);
            }
            let mut out = Vec::new();
            while !aes.output_fifo.is_empty() {
                out.push(aes.read_output_fifo());
            }
            out
        };

        let mut enc = aes(&mut nds);
        let sealed = run(&mut enc, 1, &words);
        assert_eq!(sealed.len(), 8, "four words, then the MAC");

        let mut dec = aes(&mut nds);
        for (n, word) in sealed[4..].iter().enumerate() {
            write_u32(&mut dec.mac, n * 4, *word);
        }
        let opened = run(&mut dec, 0, &sealed[..4]);
        assert_eq!(opened, words);
        assert_ne!(dec.read_cnt() & (1 << 21), 0, "the MAC matched");
    }
}
