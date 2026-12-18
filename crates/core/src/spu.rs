//! `SPU.cpp`: 16 sound channels, two capture units and the mixer, run once per
//! output sample (every 1024 system cycles, 704 at the `DSi`'s 47 kHz).
//!
//! What it mixes is resampled by `blip_buf` into [`AudioOutput`], which the
//! frontend may read from another thread.
//!
//! TODO upstream: capture addition modes, overflow bugs; channel hold

use std::{
    marker::PhantomPinned,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use melon_blip_buf::Blip;

use crate::{
    logging::warn,
    nds::{EVENT_SPU, Nds, NdsPtr},
    savestate::Savestate,
};

const INTERNAL_SAMPLE_RATE: f32 = 16_756_991.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSampleRate {
    Rate32KHz,
    Rate47KHz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioBitDepth {
    Auto,
    Bits10,
    Bits16,
}

/// audio interpolation is an improvement upon the original hardware
/// (which performs no interpolation)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioInterpolation {
    #[default]
    None,
    Linear,
    Cosine,
    Cubic,
    SnesGaussian,
}

const ADPCM_INDEX_TABLE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

const ADPCM_TABLE: [u16; 89] = [
    0x0007, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D, 0x000E, 0x0010, 0x0011, 0x0013, 0x0015,
    0x0017, 0x0019, 0x001C, 0x001F, 0x0022, 0x0025, 0x0029, 0x002D, 0x0032, 0x0037, 0x003C, 0x0042,
    0x0049, 0x0050, 0x0058, 0x0061, 0x006B, 0x0076, 0x0082, 0x008F, 0x009D, 0x00AD, 0x00BE, 0x00D1,
    0x00E6, 0x00FD, 0x0117, 0x0133, 0x0151, 0x0173, 0x0198, 0x01C1, 0x01EE, 0x0220, 0x0256, 0x0292,
    0x02D4, 0x031C, 0x036C, 0x03C3, 0x0424, 0x048E, 0x0502, 0x0583, 0x0610, 0x06AB, 0x0756, 0x0812,
    0x08E0, 0x09C3, 0x0ABD, 0x0BD0, 0x0CFF, 0x0E4C, 0x0FBA, 0x114C, 0x1307, 0x14EE, 0x1706, 0x1954,
    0x1BDC, 0x1EA5, 0x21B6, 0x2515, 0x28CA, 0x2CDF, 0x315B, 0x364B, 0x3BB9, 0x41B2, 0x4844, 0x4F7E,
    0x5771, 0x602F, 0x69CE, 0x7462, 0x7FFF,
];

/// cos(theta) from its Taylor series, as upstream computes it at compile time
const fn cosine(theta: f64) -> f64 {
    let (mut sum, mut power, mut factorial, mut sign) = (1.0, 1.0, 1_u64, 1.0);
    let mut i = 1;
    while i <= 20 {
        power *= theta;
        factorial = factorial.wrapping_mul(i);
        if i & 1 == 0 {
            sign = -sign;
            sum += sign * power / factorial as f64;
        }
        i = i.wrapping_add(1);
    }
    sum
}

// interpolation tables
// values are 1:1:14 fixed-point
static INTERP_COS: [i16; 0x100] = {
    let mut interp = [0; 0x100];
    let mut i = 0;
    while i < 0x100 {
        let ratio = (i as f64 * std::f64::consts::PI / 255.0) as f32;
        let ratio = (1.0 - cosine(ratio as f64)) as f32;
        interp[i] = (ratio * 8192.0) as i16;
        i = i.wrapping_add(1);
    }
    interp
};

static INTERP_CUBIC: [[i16; 4]; 0x100] = {
    let mut interp = [[0; 4]; 0x100];
    let mut i = 0_i32;
    while i < 0x100 {
        let square = i.wrapping_mul(i);
        let (i1, i2, i3) = (i << 6, square >> 2, square.wrapping_mul(i) >> 10);
        interp[i as usize] = [
            (i2 << 1).wrapping_sub(i3).wrapping_sub(i1) as i16,
            i3.wrapping_sub(i2 << 1).wrapping_add(0x4000) as i16,
            i2.wrapping_add(i1).wrapping_sub(i3) as i16,
            i3.wrapping_sub(i2) as i16,
        ];
        i = i.wrapping_add(1);
    }
    interp
};

static INTERP_SNES_GAUSS: [i16; 0x200] = [
    0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000,
    0x000, 0x000, 0x000, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001,
    0x001, 0x002, 0x002, 0x002, 0x002, 0x002, 0x002, 0x002, 0x003, 0x003, 0x003, 0x003, 0x003,
    0x004, 0x004, 0x004, 0x004, 0x004, 0x005, 0x005, 0x005, 0x005, 0x006, 0x006, 0x006, 0x006,
    0x007, 0x007, 0x007, 0x008, 0x008, 0x008, 0x009, 0x009, 0x009, 0x00A, 0x00A, 0x00A, 0x00B,
    0x00B, 0x00B, 0x00C, 0x00C, 0x00D, 0x00D, 0x00E, 0x00E, 0x00F, 0x00F, 0x00F, 0x010, 0x010,
    0x011, 0x011, 0x012, 0x013, 0x013, 0x014, 0x014, 0x015, 0x015, 0x016, 0x017, 0x017, 0x018,
    0x018, 0x019, 0x01A, 0x01B, 0x01B, 0x01C, 0x01D, 0x01D, 0x01E, 0x01F, 0x020, 0x020, 0x021,
    0x022, 0x023, 0x024, 0x024, 0x025, 0x026, 0x027, 0x028, 0x029, 0x02A, 0x02B, 0x02C, 0x02D,
    0x02E, 0x02F, 0x030, 0x031, 0x032, 0x033, 0x034, 0x035, 0x036, 0x037, 0x038, 0x03A, 0x03B,
    0x03C, 0x03D, 0x03E, 0x040, 0x041, 0x042, 0x043, 0x045, 0x046, 0x047, 0x049, 0x04A, 0x04C,
    0x04D, 0x04E, 0x050, 0x051, 0x053, 0x054, 0x056, 0x057, 0x059, 0x05A, 0x05C, 0x05E, 0x05F,
    0x061, 0x063, 0x064, 0x066, 0x068, 0x06A, 0x06B, 0x06D, 0x06F, 0x071, 0x073, 0x075, 0x076,
    0x078, 0x07A, 0x07C, 0x07E, 0x080, 0x082, 0x084, 0x086, 0x089, 0x08B, 0x08D, 0x08F, 0x091,
    0x093, 0x096, 0x098, 0x09A, 0x09C, 0x09F, 0x0A1, 0x0A3, 0x0A6, 0x0A8, 0x0AB, 0x0AD, 0x0AF,
    0x0B2, 0x0B4, 0x0B7, 0x0BA, 0x0BC, 0x0BF, 0x0C1, 0x0C4, 0x0C7, 0x0C9, 0x0CC, 0x0CF, 0x0D2,
    0x0D4, 0x0D7, 0x0DA, 0x0DD, 0x0E0, 0x0E3, 0x0E6, 0x0E9, 0x0EC, 0x0EF, 0x0F2, 0x0F5, 0x0F8,
    0x0FB, 0x0FE, 0x101, 0x104, 0x107, 0x10B, 0x10E, 0x111, 0x114, 0x118, 0x11B, 0x11E, 0x122,
    0x125, 0x129, 0x12C, 0x130, 0x133, 0x137, 0x13A, 0x13E, 0x141, 0x145, 0x148, 0x14C, 0x150,
    0x153, 0x157, 0x15B, 0x15F, 0x162, 0x166, 0x16A, 0x16E, 0x172, 0x176, 0x17A, 0x17D, 0x181,
    0x185, 0x189, 0x18D, 0x191, 0x195, 0x19A, 0x19E, 0x1A2, 0x1A6, 0x1AA, 0x1AE, 0x1B2, 0x1B7,
    0x1BB, 0x1BF, 0x1C3, 0x1C8, 0x1CC, 0x1D0, 0x1D5, 0x1D9, 0x1DD, 0x1E2, 0x1E6, 0x1EB, 0x1EF,
    0x1F3, 0x1F8, 0x1FC, 0x201, 0x205, 0x20A, 0x20F, 0x213, 0x218, 0x21C, 0x221, 0x226, 0x22A,
    0x22F, 0x233, 0x238, 0x23D, 0x241, 0x246, 0x24B, 0x250, 0x254, 0x259, 0x25E, 0x263, 0x267,
    0x26C, 0x271, 0x276, 0x27B, 0x280, 0x284, 0x289, 0x28E, 0x293, 0x298, 0x29D, 0x2A2, 0x2A6,
    0x2AB, 0x2B0, 0x2B5, 0x2BA, 0x2BF, 0x2C4, 0x2C9, 0x2CE, 0x2D3, 0x2D8, 0x2DC, 0x2E1, 0x2E6,
    0x2EB, 0x2F0, 0x2F5, 0x2FA, 0x2FF, 0x304, 0x309, 0x30E, 0x313, 0x318, 0x31D, 0x322, 0x326,
    0x32B, 0x330, 0x335, 0x33A, 0x33F, 0x344, 0x349, 0x34E, 0x353, 0x357, 0x35C, 0x361, 0x366,
    0x36B, 0x370, 0x374, 0x379, 0x37E, 0x383, 0x388, 0x38C, 0x391, 0x396, 0x39B, 0x39F, 0x3A4,
    0x3A9, 0x3AD, 0x3B2, 0x3B7, 0x3BB, 0x3C0, 0x3C5, 0x3C9, 0x3CE, 0x3D2, 0x3D7, 0x3DC, 0x3E0,
    0x3E5, 0x3E9, 0x3ED, 0x3F2, 0x3F6, 0x3FB, 0x3FF, 0x403, 0x408, 0x40C, 0x410, 0x415, 0x419,
    0x41D, 0x421, 0x425, 0x42A, 0x42E, 0x432, 0x436, 0x43A, 0x43E, 0x442, 0x446, 0x44A, 0x44E,
    0x452, 0x455, 0x459, 0x45D, 0x461, 0x465, 0x468, 0x46C, 0x470, 0x473, 0x477, 0x47A, 0x47E,
    0x481, 0x485, 0x488, 0x48C, 0x48F, 0x492, 0x496, 0x499, 0x49C, 0x49F, 0x4A2, 0x4A6, 0x4A9,
    0x4AC, 0x4AF, 0x4B2, 0x4B5, 0x4B7, 0x4BA, 0x4BD, 0x4C0, 0x4C3, 0x4C5, 0x4C8, 0x4CB, 0x4CD,
    0x4D0, 0x4D2, 0x4D5, 0x4D7, 0x4D9, 0x4DC, 0x4DE, 0x4E0, 0x4E3, 0x4E5, 0x4E7, 0x4E9, 0x4EB,
    0x4ED, 0x4EF, 0x4F1, 0x4F3, 0x4F5, 0x4F6, 0x4F8, 0x4FA, 0x4FB, 0x4FD, 0x4FF, 0x500, 0x502,
    0x503, 0x504, 0x506, 0x507, 0x508, 0x50A, 0x50B, 0x50C, 0x50D, 0x50E, 0x50F, 0x510, 0x511,
    0x511, 0x512, 0x513, 0x514, 0x514, 0x515, 0x516, 0x516, 0x517, 0x517, 0x517, 0x518, 0x518,
    0x518, 0x518, 0x518, 0x519, 0x519,
];

/// The sum of `sample * weight`, shifted down.
fn weighted<const N: usize>(terms: [(i32, i16); N], shift: u32) -> i32 {
    let sum = terms.iter().fold(0_i32, |sum, (sample, weight)| {
        sum.wrapping_add(sample.wrapping_mul((*weight).into()))
    });
    sum.wrapping_shr(shift)
}

const CNT_ENABLE: u32 = 1 << 31;

const PCM8: u32 = 0;
const PCM16: u32 = 1;
const ADPCM: u32 = 2;
const PSG: u32 = 3;
const NOISE: u32 = 4;

/// `SPUChannel`
struct SpuChannel {
    nds: NdsPtr,
    num: u32,

    interp_type: AudioInterpolation,

    cnt: u32,
    src_addr: u32,
    timer_reload: u16,
    loop_pos: u32,
    length: u32,

    volume: u8,
    volume_shift: u8,
    pan: u8,

    key_on: bool,
    timer: u32,
    pos: i32,
    prev_sample: [i16; 3],
    cur_sample: i16,
    noise_val: u16,

    adpcm_val: i32,
    adpcm_index: i32,
    adpcm_val_loop: i32,
    adpcm_index_loop: i32,
    adpcm_cur_byte: u8,

    /// 8 words; the read position is in bytes, the write position in words.
    fifo: [u8; 32],
    fifo_read_pos: u32,
    fifo_write_pos: u32,
    fifo_read_offset: u32,
    fifo_level: u32,

    _pin: PhantomPinned,
}

impl SpuChannel {
    const fn new(num: u32, nds: NdsPtr) -> Self {
        Self {
            nds,
            num,
            interp_type: AudioInterpolation::None,
            cnt: 0,
            src_addr: 0,
            timer_reload: 0,
            loop_pos: 0,
            length: 0,
            volume: 0,
            volume_shift: 0,
            pan: 0,
            key_on: false,
            timer: 0,
            pos: 0,
            prev_sample: [0; 3],
            cur_sample: 0,
            noise_val: 0,
            adpcm_val: 0,
            adpcm_index: 0,
            adpcm_val_loop: 0,
            adpcm_index_loop: 0,
            adpcm_cur_byte: 0,
            fifo: [0; 32],
            fifo_read_pos: 0,
            fifo_write_pos: 0,
            fifo_read_offset: 0,
            fifo_level: 0,
            _pin: PhantomPinned,
        }
    }

    const fn reset(&mut self) {
        self.key_on = false;

        self.set_cnt(0);
        self.src_addr = 0;
        self.timer_reload = 0;
        self.loop_pos = 0;
        self.length = 0;

        self.timer = 0;

        self.pos = 0;
        self.fifo_read_pos = 0;
        self.fifo_write_pos = 0;
        self.fifo_read_offset = 0;
        self.fifo_level = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.cnt);
        file.var(&mut self.src_addr);
        file.var(&mut self.timer_reload);
        file.var(&mut self.loop_pos);
        file.var(&mut self.length);

        file.var(&mut self.volume);
        file.var(&mut self.volume_shift);
        file.var(&mut self.pan);

        file.var_bool(&mut self.key_on);
        file.var(&mut self.timer);
        file.var(&mut self.pos);
        file.var(&mut self.prev_sample);
        file.var(&mut self.cur_sample);
        file.var(&mut self.noise_val);

        file.var(&mut self.adpcm_val);
        file.var(&mut self.adpcm_index);
        file.var(&mut self.adpcm_val_loop);
        file.var(&mut self.adpcm_index_loop);
        file.var(&mut self.adpcm_cur_byte);

        file.var(&mut self.fifo_read_pos);
        file.var(&mut self.fifo_write_pos);
        file.var(&mut self.fifo_read_offset);
        file.var(&mut self.fifo_level);
        file.var(&mut self.fifo);
    }

    const fn set_cnt(&mut self, val: u32) {
        let old_cnt = self.cnt;
        self.cnt = val & 0xFF7F_837F;

        self.volume = full_volume(self.cnt);
        self.volume_shift = [4, 3, 2, 0][((self.cnt >> 8) & 0x3) as usize];
        self.pan = full_volume(self.cnt >> 16);

        if val & !old_cnt & CNT_ENABLE != 0 {
            self.key_on = true;
        }
    }

    const fn set_src_addr(&mut self, val: u32) {
        self.src_addr = val & 0x07FF_FFFC;
    }

    const fn set_loop_pos(&mut self, val: u16) {
        self.loop_pos = (val as u32) << 2;
    }

    const fn set_length(&mut self, val: u32) {
        self.length = (val & 0x001F_FFFF) << 2;
    }

    const fn total_length(&self) -> u32 {
        self.loop_pos.wrapping_add(self.length)
    }

    const fn format(&self) -> u32 {
        (self.cnt >> 29) & 0x3
    }

    fn fifo_buffer_data(&mut self) {
        let total_len = self.total_length();
        if self.fifo_read_offset >= total_len {
            let repeat_mode = (self.cnt >> 27) & 0x3;
            if repeat_mode & 1 != 0 {
                self.fifo_read_offset = self.loop_pos;
            } else if repeat_mode & 2 != 0 {
                return; // one-shot sound, we're done
            }
        }

        // Saturating: if the sound got shorter while playing, melonDS reads
        // almost 4 GiB here.
        let burst_len = total_len.saturating_sub(self.fifo_read_offset).min(16);

        // sound DMA can't read from the ARM7 BIOS
        let readable = self.src_addr.wrapping_add(self.fifo_read_offset) >= 0x4000;
        for _ in (0..burst_len).step_by(4) {
            let val = if readable {
                let addr = self.src_addr.wrapping_add(self.fifo_read_offset);
                self.nds.arm7_read::<u32>(addr)
            } else {
                0
            };
            let at = (self.fifo_write_pos << 2) as usize;
            self.fifo[at..][..4].copy_from_slice(&val.to_le_bytes());
            self.fifo_read_offset = self.fifo_read_offset.wrapping_add(4);
            self.fifo_write_pos = self.fifo_write_pos.wrapping_add(1) & 0x7;
        }

        self.fifo_level = self.fifo_level.wrapping_add(burst_len);
    }

    fn fifo_read_data<const N: usize>(&mut self) -> [u8; N] {
        let at = self.fifo_read_pos as usize;
        let ret = std::array::from_fn(|i| self.fifo[at.wrapping_add(i) & 0x1F]);

        self.fifo_read_pos = self.fifo_read_pos.wrapping_add(N as u32) & 0x1F;
        self.fifo_level = self.fifo_level.wrapping_sub(N as u32);

        if self.fifo_level <= 16 {
            self.fifo_buffer_data();
        }
        ret
    }

    fn start(&mut self) {
        self.timer = self.timer_reload.into();

        self.pos = if self.format() == 3 { -1 } else { -3 };

        self.noise_val = 0x7FFF;
        self.prev_sample = [0; 3];
        self.cur_sample = 0;

        self.fifo_read_pos = 0;
        self.fifo_write_pos = 0;
        self.fifo_read_offset = 0;
        self.fifo_level = 0;

        // when starting a channel, buffer data
        if self.format() != 3 {
            self.fifo_buffer_data();
            self.fifo_buffer_data();
        }
    }

    /// At the end of the data: whether the channel goes on, from `loop_pos` (in
    /// samples) if it loops.
    const fn end_reached(&mut self, loop_pos: u32) -> bool {
        let repeat = (self.cnt >> 27) & 0x3;
        if repeat & 1 != 0 {
            self.pos = loop_pos.cast_signed();
        } else if repeat & 2 != 0 {
            self.cur_sample = 0;
            self.cnt &= !CNT_ENABLE;
            return false;
        }
        true
    }

    fn next_sample_pcm8(&mut self) {
        self.pos = self.pos.wrapping_add(1);
        if self.pos < 0 {
            return;
        }
        if self.pos.cast_unsigned() >= self.total_length() && !self.end_reached(self.loop_pos) {
            return;
        }
        let [val] = self.fifo_read_data();
        self.cur_sample = i16::from_le_bytes([0, val]);
    }

    fn next_sample_pcm16(&mut self) {
        self.pos = self.pos.wrapping_add(1);
        if self.pos < 0 {
            return;
        }
        let past_end = self.pos.cast_unsigned() << 1 >= self.total_length();
        if past_end && !self.end_reached(self.loop_pos >> 1) {
            return;
        }
        self.cur_sample = i16::from_le_bytes(self.fifo_read_data());
    }

    fn next_sample_adpcm(&mut self) {
        self.pos = self.pos.wrapping_add(1);
        if self.pos < 8 {
            if self.pos == 0 {
                // setup ADPCM
                let [val_low, val_high, index, _] = self.fifo_read_data();
                self.adpcm_val = i16::from_le_bytes([val_low, val_high]).into();
                self.adpcm_index = i32::from(index & 0x7F).min(88);

                self.adpcm_val_loop = self.adpcm_val;
                self.adpcm_index_loop = self.adpcm_index;
            }
            return;
        }

        if self.pos.cast_unsigned() >> 1 >= self.total_length() {
            if !self.end_reached(self.loop_pos << 1) {
                return;
            }
            if self.cnt & (1 << 27) != 0 {
                self.adpcm_val = self.adpcm_val_loop;
                self.adpcm_index = self.adpcm_index_loop;
                [self.adpcm_cur_byte] = self.fifo_read_data();
            }
        } else {
            if self.pos & 0x1 == 0 {
                [self.adpcm_cur_byte] = self.fifo_read_data();
            } else {
                self.adpcm_cur_byte >>= 4;
            }

            let byte = self.adpcm_cur_byte;
            let val = ADPCM_TABLE[self.adpcm_index as usize];
            let mut diff = val >> 3;
            for (bit, part) in [(0x1, val >> 2), (0x2, val >> 1), (0x4, val)] {
                if byte & bit != 0 {
                    diff = diff.wrapping_add(part);
                }
            }

            self.adpcm_val = if byte & 0x8 != 0 {
                self.adpcm_val.wrapping_sub(diff.into()).max(-0x7FFF)
            } else {
                self.adpcm_val.wrapping_add(diff.into()).min(0x7FFF)
            };

            let step = ADPCM_INDEX_TABLE[usize::from(byte & 0x7)];
            self.adpcm_index = self.adpcm_index.wrapping_add(step).clamp(0, 88);

            if self.pos.cast_unsigned() == self.loop_pos << 1 {
                self.adpcm_val_loop = self.adpcm_val;
                self.adpcm_index_loop = self.adpcm_index;
            }
        }

        self.cur_sample = self.adpcm_val as i16;
    }

    const fn next_sample_psg(&mut self) {
        self.pos = self.pos.wrapping_add(1);
        // Of 8 steps the last duty + 1 are high; duty 7 is always low.
        let duty = (self.cnt >> 24) & 0x7;
        let step = self.pos.cast_unsigned() & 0x7;
        let high = duty != 7 && step.wrapping_add(duty) >= 7;
        self.cur_sample = if high { 0x7FFF } else { -0x7FFF };
    }

    const fn next_sample_noise(&mut self) {
        let carry = self.noise_val & 0x1 != 0;
        self.noise_val >>= 1;
        if carry {
            self.noise_val ^= 0x6000;
        }
        self.cur_sample = if carry { -0x7FFF } else { 0x7FFF };
    }

    fn run<const TYPE: u32>(&mut self, cycles: u32) -> i32 {
        if self.cnt & CNT_ENABLE == 0 {
            return 0;
        }
        if TYPE < PSG && self.total_length() < 16 {
            return 0;
        }

        if self.key_on {
            self.start();
            self.key_on = false;
        }

        // 1 sample = 512 cycles at 16MHz
        // (or 352 cycles at 47KHz)
        self.timer = self.timer.wrapping_add(cycles);

        let interpolate = TYPE < PSG && self.interp_type != AudioInterpolation::None;
        while self.timer >> 16 != 0 {
            let over = self.timer.wrapping_sub(0x1_0000);
            self.timer = over.wrapping_add(self.timer_reload.into());

            // for optional interpolation: save previous samples
            // the interpolated audio will be delayed by a couple samples,
            // but it's easier to deal with this way
            if interpolate {
                self.prev_sample = [self.cur_sample, self.prev_sample[0], self.prev_sample[1]];
            }

            match TYPE {
                PCM8 => self.next_sample_pcm8(),
                PCM16 => self.next_sample_pcm16(),
                ADPCM => self.next_sample_adpcm(),
                PSG => self.next_sample_psg(),
                _ => self.next_sample_noise(),
            }

            if self.cnt & CNT_ENABLE == 0 {
                break;
            }
        }

        let val = if interpolate { self.interpolated() } else { self.cur_sample.into() };
        val.wrapping_shl(self.volume_shift.into()).wrapping_mul(self.volume.into())
    }

    /// interpolation (emulation improvement, not a hardware feature)
    fn interpolated(&self) -> i32 {
        let reload = u32::from(self.timer_reload);
        let period = 0x1_0000_u32.wrapping_sub(reload);
        let elapsed = self.timer.wrapping_sub(reload).wrapping_mul(0x100);
        let pos = elapsed.checked_div(period).unwrap_or(0).min(0xFF) as usize;
        let rest = 0xFF_usize.wrapping_sub(pos);

        let val = i32::from(self.cur_sample);
        let [prev0, prev1, prev2] = self.prev_sample.map(i32::from);
        match self.interp_type {
            AudioInterpolation::None => val,
            AudioInterpolation::Linear => weighted([(val, pos as i16), (prev0, rest as i16)], 8),
            AudioInterpolation::Cosine => {
                weighted([(val, INTERP_COS[pos]), (prev0, INTERP_COS[rest])], 14)
            }
            AudioInterpolation::Cubic => {
                let [w0, w1, w2, w3] = INTERP_CUBIC[pos];
                weighted([(prev2, w0), (prev1, w1), (prev0, w2), (val, w3)], 14)
            }
            AudioInterpolation::SnesGaussian => {
                let gauss = &INTERP_SNES_GAUSS;
                let term = |sample: i32, weight: i16| {
                    // Avoid clipping (from fullsnes)
                    let sample = (sample >> 1).clamp(-0x3FFA, 0x3FF8);
                    i32::from(weight).wrapping_mul(sample) >> 10
                };
                term(prev2, gauss[rest])
                    .wrapping_add(term(prev1, gauss[0x100 | rest]))
                    .wrapping_add(term(prev0, gauss[0x100 | pos]))
                    .wrapping_add(term(val, gauss[pos]))
                    .clamp(-0x8000, 0x7FFF)
            }
        }
    }

    fn do_run(&mut self, cycles: u32) -> i32 {
        match (self.format(), self.num) {
            (0, _) => self.run::<PCM8>(cycles),
            (1, _) => self.run::<PCM16>(cycles),
            (2, _) => self.run::<ADPCM>(cycles),
            (_, 14..) => self.run::<NOISE>(cycles),
            (_, 8..) => self.run::<PSG>(cycles),
            _ => 0,
        }
    }

    /// `val` on the left and on the right.
    const fn panned(&self, val: i32) -> [i32; 2] {
        let pan = self.pan as i64;
        let val = val as i64;
        [
            (val.wrapping_mul(128_i64.wrapping_sub(pan)) >> 10) as i32,
            (val.wrapping_mul(pan) >> 10) as i32,
        ]
    }
}

/// The low 7 bits, 127 counting as 128.
const fn full_volume(val: u32) -> u8 {
    let val = (val & 0x7F) as u8;
    if val == 127 { 128 } else { val }
}

/// `SPUCaptureUnit`: writes the mixer's output back to memory.
struct SpuCaptureUnit {
    nds: NdsPtr,

    cnt: u8,
    dst_addr: u32,
    timer_reload: u16,
    length: u32,

    timer: u32,
    pos: i32,

    /// 4 words; the write position is in bytes, the read position in words.
    fifo: [u8; 16],
    fifo_read_pos: u32,
    fifo_write_pos: u32,
    fifo_write_offset: u32,
    fifo_level: u32,

    _pin: PhantomPinned,
}

impl SpuCaptureUnit {
    const fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            cnt: 0,
            dst_addr: 0,
            timer_reload: 0,
            length: 0,
            timer: 0,
            pos: 0,
            fifo: [0; 16],
            fifo_read_pos: 0,
            fifo_write_pos: 0,
            fifo_write_offset: 0,
            fifo_level: 0,
            _pin: PhantomPinned,
        }
    }

    fn reset(&mut self) {
        self.set_cnt(0);
        self.dst_addr = 0;
        self.timer_reload = 0;
        self.length = 0;
        self.start(); // everything else to 0
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.cnt);
        file.var(&mut self.dst_addr);
        file.var(&mut self.timer_reload);
        file.var(&mut self.length);

        file.var(&mut self.timer);
        file.var(&mut self.pos);

        file.var(&mut self.fifo_read_pos);
        file.var(&mut self.fifo_write_pos);
        file.var(&mut self.fifo_write_offset);
        file.var(&mut self.fifo_level);
        file.var(&mut self.fifo);
    }

    fn set_cnt(&mut self, val: u8) {
        if val & !self.cnt & 0x80 != 0 {
            self.start();
        }
        self.cnt = val & 0x8F;
        if val & 0x80 == 0 {
            self.cnt &= !0x01;
        }
        if val & 0x03 != 0 {
            warn!("!! UNSUPPORTED SPU CAPTURE MODE {val:02X}");
        }
    }

    const fn set_dst_addr(&mut self, val: u32) {
        self.dst_addr = val & 0x07FF_FFFC;
    }

    const fn set_length(&mut self, val: u16) {
        self.length = if val == 0 { 4 } else { (val as u32) << 2 };
    }

    const fn start(&mut self) {
        self.timer = self.timer_reload as u32;
        self.pos = 0;
        self.fifo_read_pos = 0;
        self.fifo_write_pos = 0;
        self.fifo_write_offset = 0;
        self.fifo_level = 0;
    }

    fn fifo_flush_data(&mut self) {
        for _ in 0..4 {
            let at = (self.fifo_read_pos << 2) as usize;
            let word = std::array::from_fn(|i| self.fifo[at | i]);
            let addr = self.dst_addr.wrapping_add(self.fifo_write_offset);
            self.nds.arm7_write(addr, u32::from_le_bytes(word));

            self.fifo_read_pos = self.fifo_read_pos.wrapping_add(1) & 0x3;
            self.fifo_level = self.fifo_level.wrapping_sub(4);

            self.fifo_write_offset = self.fifo_write_offset.wrapping_add(4);
            if self.fifo_write_offset >= self.length {
                self.fifo_write_offset = 0;
                break;
            }
        }
    }

    fn fifo_write_data(&mut self, data: &[u8]) {
        for byte in data {
            self.fifo[(self.fifo_write_pos & 0xF) as usize] = *byte;
            self.fifo_write_pos = self.fifo_write_pos.wrapping_add(1) & 0xF;
        }
        self.fifo_level = self.fifo_level.wrapping_add(data.len() as u32);

        if self.fifo_level >= 16 {
            self.fifo_flush_data();
        }
    }

    fn run(&mut self, cycles: u32, sample: i16) {
        self.timer = self.timer.wrapping_add(cycles);

        let pcm8 = self.cnt & 0x08 != 0;
        while self.timer >> 16 != 0 {
            let over = self.timer.wrapping_sub(0x1_0000);
            self.timer = over.wrapping_add(self.timer_reload.into());

            let [low, high] = sample.to_le_bytes();
            let data: &[u8] = if pcm8 { &[high] } else { &[low, high] };
            self.fifo_write_data(data);
            self.pos = self.pos.wrapping_add(data.len() as i32);
            if self.pos.cast_unsigned() >= self.length {
                if self.fifo_level >= 4 {
                    self.fifo_flush_data();
                }
                if self.cnt & 0x04 != 0 {
                    self.cnt &= 0x7F;
                    return;
                }
                self.pos = 0;
            }
        }
    }
}

/// The finished audio: a ring of stereo frames at the output sample rate.
#[derive(Default)]
pub struct AudioOutput {
    /// Interleaved; its length is a power of two.
    buffer: Vec<i16>,
    read_pos: usize,
    write_pos: usize,
}

impl AudioOutput {
    const fn wrap(&self, pos: usize) -> usize {
        pos & self.buffer.len().wrapping_sub(1)
    }

    fn clear(&mut self) {
        self.buffer.fill(0);
        self.drain();
    }

    fn push(&mut self, frame: [i16; 2]) {
        let pos = self.write_pos;
        self.buffer[pos..][..2].copy_from_slice(&frame);
        self.write_pos = self.wrap(pos.wrapping_add(2));
        if self.write_pos == self.read_pos {
            // advance the read position too, to avoid losing the entire FIFO
            self.read_pos = self.wrap(self.read_pos.wrapping_add(2));
        }
    }

    /// `GetOutputSize`: frames waiting to be read.
    #[must_use]
    pub const fn size(&self) -> usize {
        self.wrap(self.write_pos.wrapping_sub(self.read_pos)) >> 1
    }

    /// `ReadOutput`: fills `data` with interleaved samples and returns the
    /// number of frames there were.
    pub fn read(&mut self, data: &mut [i16]) -> usize {
        let frames = self.size().min(data.len() >> 1);
        for frame in data.as_chunks_mut::<2>().0.iter_mut().take(frames) {
            frame.copy_from_slice(&self.buffer[self.read_pos..][..2]);
            self.read_pos = self.wrap(self.read_pos.wrapping_add(2));
        }
        frames
    }

    /// `TrimOutput`: keep only the newest half of what fits.
    pub const fn trim(&mut self) {
        let half = self.buffer.len() >> 1;
        self.read_pos = self.wrap(self.write_pos.wrapping_sub(half));
    }

    /// `DrainOutput`: throw everything away.
    pub const fn drain(&mut self) {
        self.read_pos = 0;
        self.write_pos = 0;
    }
}

/// `Platform::Mutex_Lock(AudioLock)`
fn lock(output: &Mutex<AudioOutput>) -> MutexGuard<'_, AudioOutput> {
    output.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Spu {
    nds: NdsPtr,

    output_sample_rate: f64,
    output_skew: f64,
    blip: [Blip; 2],
    blip_timer: u32,
    output: Arc<Mutex<AudioOutput>>,
    output_last_samples: [i16; 2],

    mix_interval: u32,

    cnt: u16,
    master_volume: u8,
    bias: u16,
    apply_bias: bool,
    degrade_10bit: bool,
    mute: bool,

    channels: [SpuChannel; 16],
    capture: [SpuCaptureUnit; 2],

    _pin: PhantomPinned,
}

impl Spu {
    /// Nothing is read through `nds` here; see [`Self::register_events`].
    #[must_use]
    pub fn new(nds: NdsPtr, output_sample_rate: f64) -> Self {
        Self {
            nds,
            output_sample_rate,
            output_skew: 1.0,
            blip: [Blip::new(512), Blip::new(512)],
            blip_timer: 0,
            output: Arc::default(),
            output_last_samples: [0; 2],
            mix_interval: 1024,
            cnt: 0,
            master_volume: 0,
            bias: 0,
            apply_bias: true,
            degrade_10bit: false,
            mute: false,
            channels: std::array::from_fn(|i| SpuChannel::new(i as u32, nds)),
            capture: [SpuCaptureUnit::new(nds), SpuCaptureUnit::new(nds)],
            _pin: PhantomPinned,
        }
    }

    pub(crate) fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(EVENT_SPU, &[|nds, cycles| nds.spu.mix(cycles)]);
    }

    pub fn reset(&mut self) {
        self.init_output();

        self.cnt = 0;
        self.master_volume = 0;
        self.bias = 0;
        self.mute = true;

        self.channels.iter_mut().for_each(SpuChannel::reset);
        self.capture.iter_mut().for_each(SpuCaptureUnit::reset);

        self.nds.schedule_event(EVENT_SPU, false, 1024, 0, 0);
    }

    pub fn stop(&mut self) {
        self.blip.iter_mut().for_each(Blip::clear);
        self.blip_timer = 0;
        lock(&self.output).clear();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"SPU.");

        file.var(&mut self.cnt);
        file.var(&mut self.master_volume);
        file.var(&mut self.bias);
        file.var(&mut self.output_last_samples);
        file.var(&mut self.mix_interval);
        file.bool32(&mut self.mute);

        for channel in &mut self.channels {
            channel.do_savestate(file);
        }
        for capture in &mut self.capture {
            capture.do_savestate(file);
        }
    }

    pub const fn set_power_cnt(&mut self, on: bool) {
        self.mute = !on;
    }

    pub const fn set_sample_rate(&mut self, rate: AudioSampleRate) {
        self.mix_interval = match rate {
            AudioSampleRate::Rate32KHz => 1024,
            AudioSampleRate::Rate47KHz => 704,
        };
        self.output_last_samples = [0; 2];
    }

    pub fn set_interpolation(&mut self, interp_type: AudioInterpolation) {
        for channel in &mut self.channels {
            channel.interp_type = interp_type;
        }
    }

    pub const fn set_bias(&mut self, bias: u16) {
        self.bias = bias;
    }

    pub const fn set_apply_bias(&mut self, enable: bool) {
        self.apply_bias = enable;
    }

    pub fn set_bit_depth(&mut self, depth: AudioBitDepth) {
        self.degrade_10bit = match depth {
            AudioBitDepth::Auto => self.nds.console_type == 0,
            AudioBitDepth::Bits10 => true,
            AudioBitDepth::Bits16 => false,
        };
    }

    fn mix(&mut self, cycles: u32) {
        let mut output = if self.cnt & (1 << 15) != 0 { self.mix_channels(cycles) } else { [0; 2] };
        for sample in &mut output {
            let scaled = i64::from(*sample).wrapping_mul(self.master_volume.into());
            *sample = (scaled >> 7) as i32 >> 8;

            // Add SOUNDBIAS value
            // The value used by all commercial games is 0x200, so we subtract that so it won't
            // offset the final sound output.
            if self.apply_bias {
                *sample = sample.wrapping_add(i32::from(self.bias) << 6).wrapping_sub(0x8000);
            }
        }
        let mut output = output.map(|sample| sample.clamp(-0x8000, 0x7FFF) as i16);
        if self.mute {
            // on the DSi, POWCNT2 bit 0 only disables NITRO mixer output
            output = [0; 2];
        }

        let mut nds = self.nds;
        nds.mic.advance(cycles << 1);

        if nds.console_type == 1 {
            // for the DSi, we run the I2S interface here, so it can mix in DSP audio
            nds.i2s.sample_clock(&mut output);
        }

        // The original DS and DS lite degrade the output from 16 to 10 bit before output
        if self.degrade_10bit {
            output = output.map(|sample| sample & !0x3F);
        }

        self.blip_timer = self.blip_timer.wrapping_add(cycles);
        for (side, sample) in output.into_iter().enumerate() {
            let last = std::mem::replace(&mut self.output_last_samples[side], sample);
            if sample != last {
                let delta = i32::from(sample).wrapping_sub(last.into());
                self.blip[side].add_delta(self.blip_timer, delta);
            }
        }

        if self.blip_timer >= 512 * 128 {
            self.buffer_audio();
        }

        let interval = self.mix_interval;
        nds.schedule_event(EVENT_SPU, true, interval.cast_signed(), 0, interval >> 1);
    }

    /// What goes out on each side, before the master volume.
    fn mix_channels(&mut self, cycles: u32) -> [i32; 2] {
        let mut mixer = [0_i32; 2];
        let (mut ch1, mut ch3) = ([0; 2], [0; 2]);
        // TODO upstream: addition from capture registers
        for (i, channel) in self.channels.iter_mut().enumerate() {
            let val = channel.do_run(cycles);
            let panned = channel.panned(val);
            let bypassed = match i {
                1 => {
                    ch1 = panned;
                    self.cnt & (1 << 12) != 0
                }
                3 => {
                    ch3 = panned;
                    self.cnt & (1 << 13) != 0
                }
                _ => false,
            };
            if !bypassed {
                mixer = add(mixer, panned);
            }
        }

        // sound capture
        // TODO upstream: other sound capture sources, along with their bugs
        for (capture, val) in self.capture.iter_mut().zip(mixer) {
            if capture.cnt & (1 << 7) != 0 {
                capture.run(cycles, (val >> 8).clamp(-0x8000, 0x7FFF) as i16);
            }
        }

        // final output
        let both = add(ch1, ch3);
        std::array::from_fn(|side| {
            let source = if side == 0 { self.cnt >> 8 } else { self.cnt >> 10 };
            match source & 0x3 {
                0 => mixer[side],
                1 => ch1[side],
                2 => ch3[side],
                _ => both[side],
            }
        })
    }

    /// Moves the resampled audio to the output.
    pub fn buffer_audio(&mut self) {
        let [left, right] = &mut self.blip;
        left.end_frame(self.blip_timer);
        right.end_frame(self.blip_timer);
        self.blip_timer = 0;

        let avail = left.samples_avail();
        if avail == 0 {
            return;
        }
        let mut temp = vec![0; avail << 1];
        left.read_samples(&mut temp, avail, true);
        right.read_samples(&mut temp[1..], avail, true);

        let mut output = lock(&self.output);
        temp.as_chunks().0.iter().for_each(|frame| output.push(*frame));
    }

    /// The output, to be read from any thread.
    #[must_use]
    pub fn output(&self) -> Arc<Mutex<AudioOutput>> {
        Arc::clone(&self.output)
    }

    /// `ReadOutput`, see [`AudioOutput::read`].
    pub fn read_output(&self, data: &mut [i16]) -> usize {
        lock(&self.output).read(data)
    }

    fn update_rates(&mut self) {
        for blip in &mut self.blip {
            let rate = f64::from(INTERNAL_SAMPLE_RATE) * self.output_skew;
            blip.set_rates(rate, self.output_sample_rate);
        }
    }

    pub fn init_output(&mut self) {
        self.update_rates();

        let frame = f64::from(INTERNAL_SAMPLE_RATE / 60.0 / INTERNAL_SAMPLE_RATE);
        let need_samples = (frame * self.output_sample_rate).ceil() as usize;
        let size = need_samples.max(512).next_power_of_two() << 1; // in frames

        let mut output = lock(&self.output);
        output.buffer.resize(size << 1, 0);
        output.clear();
    }

    pub fn set_output_sample_rate(&mut self, rate: f64) {
        self.output_sample_rate = rate;
        self.init_output();
    }

    pub fn set_output_skew(&mut self, skew: f64) {
        self.output_skew = skew;
        self.update_rates();
    }

    /// The channel with the register at `addr`, if it is one of a channel.
    fn channel(&mut self, addr: u32) -> Option<&mut SpuChannel> {
        (addr < 0x0400_0500).then(|| &mut self.channels[((addr >> 4) & 0xF) as usize])
    }

    const fn capture_cnts(&self) -> u16 {
        u16::from_le_bytes([self.capture[0].cnt, self.capture[1].cnt])
    }

    #[must_use]
    pub fn read8(&mut self, addr: u32) -> u8 {
        if let Some(channel) = self.channel(addr) {
            if let Some(byte) = channel.cnt.to_le_bytes().get((addr & 0xF) as usize) {
                return *byte;
            }
        } else {
            match addr {
                0x0400_0500 => return (self.cnt & 0x7F) as u8,
                0x0400_0501 => return (self.cnt >> 8) as u8,

                0x0400_0508 => return self.capture[0].cnt,
                0x0400_0509 => return self.capture[1].cnt,
                _ => {}
            }
        }
        warn!("unknown SPU read8 {addr:08X}");
        0
    }

    #[must_use]
    pub fn read16(&mut self, addr: u32) -> u16 {
        if let Some(channel) = self.channel(addr) {
            match addr & 0xF {
                0x0 => return channel.cnt as u16,
                0x2 => return (channel.cnt >> 16) as u16,
                _ => {}
            }
        } else {
            match addr {
                0x0400_0500 => return self.cnt,
                0x0400_0504 => return self.bias,
                0x0400_0508 => return self.capture_cnts(),
                _ => {}
            }
        }
        warn!("unknown SPU read16 {addr:08X}");
        0
    }

    #[must_use]
    pub fn read32(&mut self, addr: u32) -> u32 {
        if let Some(channel) = self.channel(addr) {
            if addr & 0xF == 0 {
                return channel.cnt;
            }
        } else {
            match addr {
                0x0400_0500 => return self.cnt.into(),
                0x0400_0504 => return self.bias.into(),
                0x0400_0508 => return self.capture_cnts().into(),

                0x0400_0510 => return self.capture[0].dst_addr,
                0x0400_0518 => return self.capture[1].dst_addr,
                _ => {}
            }
        }
        warn!("unknown SPU read32 {addr:08X}");
        0
    }

    const fn write_cnt(&mut self, val: u16) {
        self.cnt = val & 0xBF7F;
        self.master_volume = full_volume(val as u32);
    }

    fn write_capture_cnts(&mut self, val: u16) {
        for (capture, cnt) in self.capture.iter_mut().zip(val.to_le_bytes()) {
            capture.set_cnt(cnt);
        }
    }

    /// Channels 1 and 3 share their timer with the capture units.
    const fn write_timer_reload(&mut self, addr: u32, val: u16) {
        self.channels[((addr >> 4) & 0xF) as usize].timer_reload = val;
        match addr & 0xF0 {
            0x10 => self.capture[0].timer_reload = val,
            0x30 => self.capture[1].timer_reload = val,
            _ => {}
        }
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        if let Some(channel) = self.channel(addr) {
            let mut cnt = channel.cnt.to_le_bytes();
            if let Some(byte) = cnt.get_mut((addr & 0xF) as usize) {
                *byte = val;
                return channel.set_cnt(u32::from_le_bytes(cnt));
            }
        } else {
            match addr {
                0x0400_0500 => return self.write_cnt((self.cnt & 0xBF00) | u16::from(val)),
                0x0400_0501 => {
                    self.cnt = (self.cnt & 0x007F) | (u16::from(val & 0xBF) << 8);
                    return;
                }

                0x0400_0508 => return self.capture[0].set_cnt(val),
                0x0400_0509 => return self.capture[1].set_cnt(val),
                _ => {}
            }
        }
        warn!("unknown SPU write8 {addr:08X} {val:02X}");
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        let wide = u32::from(val);
        if let Some(channel) = self.channel(addr) {
            let length = channel.length >> 2;
            match addr & 0xF {
                0x0 => channel.set_cnt((channel.cnt & 0xFFFF_0000) | wide),
                0x2 => channel.set_cnt((channel.cnt & 0x0000_FFFF) | (wide << 16)),
                0x8 => self.write_timer_reload(addr, val),
                0xA => channel.set_loop_pos(val),
                0xC => channel.set_length((length & 0xFFFF_0000) | wide),
                0xE => channel.set_length((length & 0x0000_FFFF) | (wide << 16)),
                _ => warn!("unknown SPU write16 {addr:08X} {val:04X}"),
            }
        } else {
            match addr {
                0x0400_0500 => self.write_cnt(val),
                0x0400_0504 => self.bias = val & 0x3FF,
                0x0400_0508 => self.write_capture_cnts(val),

                0x0400_0514 => self.capture[0].set_length(val),
                0x0400_051C => self.capture[1].set_length(val),
                _ => warn!("unknown SPU write16 {addr:08X} {val:04X}"),
            }
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        if let Some(channel) = self.channel(addr) {
            match addr & 0xF {
                0x0 => channel.set_cnt(val),
                0x4 => channel.set_src_addr(val),
                0x8 => {
                    channel.set_loop_pos((val >> 16) as u16);
                    self.write_timer_reload(addr, val as u16);
                }
                0xC => channel.set_length(val),
                _ => {}
            }
        } else {
            match addr {
                0x0400_0510 => self.capture[0].set_dst_addr(val),
                0x0400_0518 => self.capture[1].set_dst_addr(val),
                0x0400_0500 | 0x0400_0504 | 0x0400_0508 | 0x0400_0514 | 0x0400_051C => {
                    self.write16(addr, val as u16);
                }
                _ => {}
            }
        }
    }
}

const fn add(a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    [a[0].wrapping_add(b[0]), a[1].wrapping_add(b[1])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.arm7_write::<u16>(0x0400_0304, 1); // speakers on
        nds.arm7_write::<u16>(0x0400_0500, 0x807F);
        nds.arm7_write::<u16>(0x0400_0504, 0x200);
        nds
    }

    #[test]
    fn interpolation_tables() {
        assert_eq!(INTERP_COS[0], 0);
        assert!(INTERP_COS[0xFF].abs_diff(0x4000) < 8, "{:X}", INTERP_COS[0xFF]);
        assert!(INTERP_COS.is_sorted());
        assert_eq!(INTERP_CUBIC[0], [0, 0x4000, 0, 0]);
    }

    #[test]
    fn psg_duty() {
        let mut nds = console();
        let channel = &mut nds.spu.channels[8];
        for (duty, high) in (0..).zip([1, 2, 3, 4, 5, 6, 7, 0]) {
            channel.cnt = duty << 24;
            channel.pos = -1;
            let mut samples = [0; 8];
            for sample in &mut samples {
                channel.next_sample_psg();
                *sample = channel.cur_sample;
            }
            assert_eq!(samples.iter().filter(|sample| **sample > 0).count(), high);
            assert!(samples.is_sorted());
        }
    }

    #[test]
    fn one_shot_pcm8_plays_once_and_stops() {
        let mut nds = console();
        for i in 0..4_u32 {
            let word = 0x0403_0201_u32.wrapping_add(i.wrapping_mul(0x0404_0404));
            nds.arm7_write(0x0200_0000 | (i << 2), word);
        }
        nds.arm7_write::<u32>(0x0400_0404, 0x0200_0000);
        nds.arm7_write::<u32>(0x0400_0408, 0xFE00); // one sample per mix
        nds.arm7_write::<u32>(0x0400_040C, 4);
        nds.arm7_write::<u32>(0x0400_0400, 0x9000_007F);

        let mut samples = [0; 19];
        for sample in &mut samples {
            nds.spu.mix(512);
            *sample = nds.spu.output_last_samples[0];
        }
        // two samples of delay
        let expected: Vec<_> = [0, 0].into_iter().chain((1..=16).map(|i| i << 8)).collect();
        assert_eq!(samples[..18], expected);
        assert_eq!(samples[18], 0);
        assert_eq!(nds.arm7_read::<u8>(0x0400_0403), 0x10);
    }

    #[test]
    fn capture_writes_the_mixer_output() {
        let mut nds = console();
        for (addr, val) in [
            (0x0400_0510, 0x0200_1000), // destination
            (0x0400_0514, 2),           // words
            (0x0400_0418, 0xFE00),      // its timer is channel 1's
            (0x0400_0488, 0xFE00),
            (0x0400_0508, 0x84), // one-shot PCM16
            (0x0400_0480, 0xE700_007F),
        ] {
            nds.arm7_write::<u32>(addr, val);
        }
        (0..4).for_each(|_| nds.spu.mix(512));
        assert_eq!(nds.arm7_read::<u8>(0x0400_0508), 0x04);
        // always low: -0x7FFF at full volume on the left
        assert_eq!(nds.arm7_read::<u32>(0x0200_1000), 0x8001_8001);
        assert_eq!(nds.arm7_read::<u32>(0x0200_1004), 0x8001_8001);
        assert_eq!(nds.arm7_read::<u32>(0x0200_1008), 0);
    }

    #[test]
    fn output_ring_keeps_the_newest() {
        let mut output = AudioOutput { buffer: vec![0; 8], ..AudioOutput::default() };
        for i in 0..5 {
            output.push([i, i]);
        }
        assert_eq!(output.size(), 3);
        let mut data = [0; 8];
        assert_eq!(output.read(&mut data[..2]), 1);
        assert_eq!(output.read(&mut data[2..]), 2);
        assert_eq!(data, [2, 2, 3, 3, 4, 4, 0, 0]);
        assert_eq!(output.read(&mut data), 0);
    }
}
