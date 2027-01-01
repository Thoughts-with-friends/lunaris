//! `DSi_I2S.cpp`: the DSi's I2S interface, which mixes the DS's sound with
//! the DSP's and feeds the microphone FIFO (MIC_CNT, MIC_DATA, SNDEXCNT).
//!
//! What is marked TODO(port) below waits for the DSi component it names.

use crate::{
    fifo::Fifo,
    logging::debug,
    mic::MicSource,
    nds::{IRQ2_DSI_MIC_EXT, NdsPtr},
    savestate::Savestate,
    spu::AudioSampleRate,
};

pub struct DsiI2s {
    nds: NdsPtr,

    mic_cnt: u16,
    snd_ex_cnt: u16,
    mic_clock_divider: u8,
    mic_fifo: Fifo<u32, 16>,
    mic_temp_sample: i16,
    mic_temp_count: u8,
}

impl DsiI2s {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            mic_cnt: 0,
            snd_ex_cnt: 0,
            mic_clock_divider: 0,
            mic_fifo: Fifo::default(),
            mic_temp_sample: 0,
            mic_temp_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.mic_cnt = 0;
        self.snd_ex_cnt = 0;
        self.mic_clock_divider = 0;
        self.mic_temp_sample = 0;
        self.mic_temp_count = 0;

        self.mic_fifo.clear();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"I2Si");

        file.var(&mut self.mic_cnt);
        file.var(&mut self.snd_ex_cnt);
        file.var(&mut self.mic_clock_divider);
        file.var(&mut self.mic_temp_sample);
        file.var(&mut self.mic_temp_count);

        self.mic_fifo.do_savestate(file);
    }

    #[must_use]
    pub const fn read_mic_cnt(&self) -> u16 {
        let mut ret = self.mic_cnt;
        let level = self.mic_fifo.level();
        if level == 0 {
            ret |= 1 << 8;
        }
        if level >= 8 {
            ret |= 1 << 9;
        }
        if level == 16 {
            ret |= 1 << 10;
        }
        ret
    }

    pub fn write_mic_cnt(&mut self, val: u16, mut mask: u16) {
        if self.mic_cnt & (1 << 15) != 0 {
            // data format, sampling rate and FIFO clear can only be written to
            // when bit 15 is cleared
            mask &= !0x100F;
        }

        let val = (val & mask) | (self.mic_cnt & !mask);

        if val & (1 << 12) != 0 {
            self.mic_cnt &= !(1 << 11);
            self.mic_fifo.clear();
            self.mic_temp_sample = 0;
            self.mic_temp_count = 0;
        }

        if (val ^ self.mic_cnt) & (1 << 15) != 0 {
            // if needed, start or stop the mic
            if val & (1 << 15) != 0 {
                self.mic_clock_divider = 0;
                self.mic_temp_count = 0;

                self.nds.mic.start(MicSource::Dsi);
            } else {
                self.nds.mic.stop(MicSource::Dsi);
            }
        }

        self.mic_cnt = (val & 0xE00F) | (self.mic_cnt & (1 << 11));
    }

    pub fn read_mic_data(&mut self) -> u32 {
        // reads from this register, of all sizes, always pull a word from the FIFO
        // if the FIFO is empty, the last word is repeated
        self.mic_fifo.read()
    }

    #[must_use]
    pub const fn read_snd_ex_cnt(&self) -> u16 {
        self.snd_ex_cnt
    }

    pub fn write_snd_ex_cnt(&mut self, val: u16, mask: u16) {
        let mut val = (val & mask) | (self.snd_ex_cnt & !mask);

        // Note: SNDEXCNT can be accessed in "NDS mode"
        // This is due to the corresponding SCFG_EXT flag not being disabled
        // If it is disabled (with homebrew), SNDEXCNT cannot be accessed
        // This is more purely a software mistake on the DSi menu's part

        // I2S frequency can only be changed if it was disabled before the write
        if self.snd_ex_cnt & (1 << 15) != 0 {
            val &= !(1 << 13);
            val |= self.snd_ex_cnt & (1 << 13);
        }

        if (self.snd_ex_cnt ^ val) & (1 << 13) != 0 {
            let fast = val & (1 << 13) != 0;
            debug!("Changed I2S frequency to {}Hz", if fast { 47605 } else { 32728 });

            let rate = if fast { AudioSampleRate::Rate47KHz } else { AudioSampleRate::Rate32KHz };
            self.nds.spu.set_sample_rate(rate);
        }

        self.snd_ex_cnt = val & 0xE00F;
    }

    pub fn sample_clock(&mut self, output: &mut [i16; 2]) {
        if self.snd_ex_cnt & (1 << 15) == 0 {
            // I2S interface disabled
            // no audio gets fed to the output or to the mic
            *output = [0; 2];
            return;
        }

        let output_nitro = *output;
        let mic_input = self.nds.mic.read_sample();

        let mut output_dsp = [0_i16; 2];
        self.nds.dsp.sample_clock(&mut output_dsp, mic_input);

        self.write_mic_data(mic_input);

        if self.snd_ex_cnt & (1 << 14) != 0 {
            // mute
            *output = [0; 2];
        } else {
            // NITRO/DSP ratio
            // any value greater than 8 acts the same as 8
            let fn_ = i32::from((self.snd_ex_cnt & 0xF).min(8));
            let fd = 8_i32.wrapping_sub(fn_);

            for side in 0..2 {
                let mixed = i32::from(output_nitro[side])
                    .wrapping_mul(fn_)
                    .wrapping_add(i32::from(output_dsp[side]).wrapping_mul(fd));
                output[side] = (mixed >> 3) as i16;
            }
        }
    }

    fn write_mic_data(&mut self, sample: i16) {
        if self.mic_cnt & (1 << 15) == 0 {
            // mic disabled
            return;
        }

        if self.mic_cnt & (1 << 11) != 0 {
            // FIFO overrun
            return;
        }

        // NOTE on mic data format (bit 0-1) and sampling rate (bit 2-3)
        // -
        // Due to the way the I2S interface works, each mic sample is duplicated.
        // Format 0 simply feeds both samples into the FIFO.
        // Formats 1 and 2 reject one of the two samples, in order to produce mono data.
        // Format 3 rejects both samples.
        // This suggests that the "data format" is actually a bitfield specifying which samples,
        // "left" or "right", to reject. However, since both are the same, it isn't clear which
        // one is "left" or "right".
        // Figuring this out would require hardware modification in order to feed custom I2S data.
        // -
        // Sampling rate uses a simple counter.
        // For example, with sampling rate value 2 (F/3), at each sample the counter goes:
        // 0 1 2 0 1 2 0 1 2 ...
        // When the data format is 0 or 1, samples are accepted when the counter is 0.
        // However, when the data format is 2, samples are only accepted when the counter is 2
        // (the maximum value for the current sampling rate setting).
        // This can be verified by starting the mic interface and measuring the time until the
        // FIFO becomes non-empty.

        let mic_mode = (self.mic_cnt & 0x3) as u8;
        let mic_rate = ((self.mic_cnt >> 2) & 0x3) as u8;

        if mic_mode == 3 {
            return;
        }

        let chk = if mic_mode == 2 { mic_rate } else { 0 };
        let capture = self.mic_clock_divider == chk;

        if self.mic_clock_divider >= mic_rate {
            self.mic_clock_divider = 0;
        } else {
            self.mic_clock_divider = self.mic_clock_divider.wrapping_add(1);
        }

        if capture {
            let val = if mic_mode == 0 {
                // feed two samples at once

                let val = u32::from(sample.cast_unsigned());
                val | (val << 16)
            } else {
                // feed one sample at once
                // we can only fill the FIFO if we already received another sample

                if self.mic_temp_count == 0 {
                    self.mic_temp_sample = sample;
                    self.mic_temp_count = 1;
                    return;
                }

                u32::from(self.mic_temp_sample.cast_unsigned())
                    | (u32::from(sample.cast_unsigned()) << 16)
            };

            if self.mic_fifo.is_full() {
                self.mic_cnt |= 1 << 11;
            } else {
                self.mic_fifo.write(val);
            }

            self.mic_temp_count = 0;
        }

        // MIC_CNT IRQ bits aren't mutually exclusive
        // also, the bit 14 IRQ signals an overrun, not a FIFO full condition

        let mut nds = self.nds;
        if self.mic_cnt & (1 << 11) != 0 {
            // overrun, raise IRQ if needed

            if self.mic_cnt & (1 << 14) != 0 {
                nds.set_irq2(IRQ2_DSI_MIC_EXT);
            }

            nds.mic.stop(MicSource::Dsi);
        } else if self.mic_fifo.level() == 8 {
            // FIFO became half-full, check for DMA and raise IRQ if needed

            if self.mic_cnt & (1 << 13) != 0 {
                nds.set_irq2(IRQ2_DSI_MIC_EXT);
            }

            nds.check_ndmas(1, 0x2C);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn i2s(nds: &mut Nds) -> DsiI2s {
        let mut i2s = DsiI2s::new(nds.test_ptr());
        i2s.reset();
        i2s
    }

    #[test]
    fn mic_cnt_reports_the_fifo_level() {
        let mut nds = Nds::new_for_test();
        let mut i2s = i2s(&mut nds);
        assert_eq!(i2s.read_mic_cnt(), 1 << 8, "empty");
        for _ in 0..8 {
            i2s.mic_fifo.write(0);
        }
        assert_eq!(i2s.read_mic_cnt(), 1 << 9, "half full");
        for _ in 0..8 {
            i2s.mic_fifo.write(0);
        }
        assert_eq!(i2s.read_mic_cnt(), (1 << 9) | (1 << 10), "full");
    }

    #[test]
    fn format_and_rate_are_locked_while_enabled() {
        let mut nds = Nds::new_for_test();
        let mut i2s = i2s(&mut nds);
        i2s.write_mic_cnt(0x8005, 0xFFFF);
        assert_eq!(i2s.mic_cnt & 0x800F, 0x8005);
        i2s.write_mic_cnt(0x800A, 0xFFFF);
        assert_eq!(i2s.mic_cnt & 0x000F, 0x0005, "kept while bit 15 is set");
        i2s.write_mic_cnt(0x0000, 0xFFFF);
        i2s.write_mic_cnt(0x000A, 0xFFFF);
        assert_eq!(i2s.mic_cnt & 0x000F, 0x000A);
    }

    #[test]
    fn the_mixer_weighs_nitro_against_the_dsp_and_mutes() {
        let mut nds = Nds::new_for_test();
        let mut i2s = i2s(&mut nds);
        let mut out = [800, -800];
        i2s.sample_clock(&mut out);
        assert_eq!(out, [0, 0], "the interface is off");

        i2s.snd_ex_cnt = 0x8000 | 4;
        let mut out = [800, -800];
        i2s.sample_clock(&mut out);
        assert_eq!(out, [400, -400], "half NITRO, half (silent) DSP");

        i2s.snd_ex_cnt = 0x8000 | 0xF;
        let mut out = [800, -800];
        i2s.sample_clock(&mut out);
        assert_eq!(out, [800, -800], "above 8 counts as 8");

        i2s.snd_ex_cnt = 0x8000 | (1 << 14) | 8;
        let mut out = [800, -800];
        i2s.sample_clock(&mut out);
        assert_eq!(out, [0, 0], "muted");
    }

    #[test]
    fn mono_formats_pair_two_samples_per_word() {
        let mut nds = Nds::new_for_test();
        let mut i2s = i2s(&mut nds);
        i2s.mic_cnt = 0x8001;
        i2s.write_mic_data(0x1111);
        assert_eq!(i2s.mic_fifo.level(), 0, "waits for a second sample");
        i2s.write_mic_data(0x2222);
        assert_eq!(i2s.mic_fifo.read(), 0x2222_1111);

        i2s.mic_cnt = 0x8000;
        i2s.write_mic_data(0x3333);
        assert_eq!(i2s.mic_fifo.read(), 0x3333_3333, "stereo duplicates");
    }
}
