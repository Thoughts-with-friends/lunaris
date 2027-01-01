//! `DSP_HLE/AACUcode.h`, `AACUcode.cpp`: the AAC decoder microcode of the
//! DSi sound app and the SDK, decoding through the frontend's
//! [`crate::platform::AacDecoder`].

use super::ucode_base::{UcodeBase, forward_to_ucode_base};
use crate::{
    dsi_dsp::{DspInterface, UCODE_CLASS_AAC},
    logging::{error, info, warn},
    nds::{EVENT_DSI_DSP_HLE, NdsPtr},
    platform::AacDecoder,
    savestate::Savestate,
};

/// `AACUcode`
pub struct AacUcode {
    base: UcodeBase,

    cmd_state: u8,
    cmd_index: u16,
    cmd_param_count: u8,
    cmd_params: [u16; 10],

    decoder: Option<Box<dyn AacDecoder>>,
    input_buf: Box<[u8; 1700]>,
    output_buf: Box<[i16; 1024 * 2]>,
    last_frequency: i32,
    last_channels: i32,
}

impl AacUcode {
    #[must_use]
    pub fn new(mut nds: NdsPtr, version: i32) -> Self {
        let decoder = nds.platform.aac_init();
        if decoder.is_none() {
            error!("DSP_HLE: failed to initialize AAC decoder");
        }

        if version == -1 {
            info!("DSP_HLE: initializing AAC decoder ucode (DSi sound app)");
        } else {
            info!("DSP_HLE: initializing AAC SDK ucode version {:02X}", version);
        }

        Self {
            base: UcodeBase::new(nds, UCODE_CLASS_AAC, version),
            cmd_state: 0,
            cmd_index: 0,
            cmd_param_count: 0,
            cmd_params: [0; 10],
            decoder,
            input_buf: Box::new([0; 1700]),
            output_buf: Box::new([0; 1024 * 2]),
            last_frequency: -1,
            last_channels: -1,
        }
    }

    fn recv_cmd_word(&mut self) {
        let val = self.base.cmd_reg[1];

        if self.cmd_state == 0 {
            if val == 1 {
                self.cmd_state = 1;
                self.cmd_index = val;
                self.cmd_param_count = 0;
            }
        } else if self.cmd_state == 1 {
            self.cmd_params[usize::from(self.cmd_param_count)] = val;
            self.cmd_param_count = self.cmd_param_count.wrapping_add(1);

            if self.cmd_param_count == 10 {
                // we received all the parameter words, schedule the command
                // 115000 cycles is the average of the time it takes on hardware
                // might be different depending on sample rate etc
                self.cmd_state = 2;
                self.cmd_decode_frame();
            }
        } else {
            return;
        }

        self.base.cmd_written[1] = false;
    }

    fn param32(&self, high: usize) -> u32 {
        (u32::from(self.cmd_params[high]) << 16) | u32::from(self.cmd_params[high.wrapping_add(1)])
    }

    fn cmd_decode_frame(&mut self) {
        let framelen = self.cmd_params[0];
        let freq = self.param32(1);
        let chan = self.cmd_params[3];
        let frameaddr = self.param32(4);
        let mut leftaddr = self.param32(6);
        let mut rightaddr = self.param32(8);

        // verify the parameters
        let fail = framelen == 0
            || framelen > 1700
            || freq == 0
            || freq > 48000
            || (chan != 1 && chan != 2)
            || frameaddr == 0
            || leftaddr == 0
            || (chan != 1 && rightaddr == 0);

        if fail {
            // end the command with return code 1 (invalid parameters)
            self.base.nds.schedule_event(EVENT_DSI_DSP_HLE, false, 256, 0, 1);
            return;
        }

        // TODO more efficient read mechanism?
        // ReadARM9Mem() doesn't work well for this
        for i in 0..u32::from(framelen) {
            self.input_buf[i as usize] = self.base.nds.arm9_read::<u8>(frameaddr.wrapping_add(i));
        }

        // NOTE
        // the DSi sound app will first send an all-zero frame, then send the actual first AAC frame
        // this seems to just be a bug in the sound app
        // the AAC ucode will fail to decode the zero frame, but without consequences
        // however, third-party AAC decoders do not like zero frames
        // so we need to detect this and bail out early
        if self.input_buf[..4] == [0; 4] {
            warn!("DSP_HLE: skipping zero AAC frame, addr={frameaddr:08X} len={framelen}");
            self.base.nds.schedule_event(EVENT_DSI_DSP_HLE, false, 512, 0, 2);
            return;
        }

        // initialize the decoder if needed
        let freq_i = freq.cast_signed();
        let chan_i = i32::from(chan);
        if freq_i != self.last_frequency || chan_i != self.last_channels {
            let configured = self.decoder.as_mut().is_some_and(|d| d.configure(freq_i, chan_i));
            if !configured {
                warn!("DSP_HLE: AAC decoder configuration failed, freq={freq} chan={chan}");
                self.last_frequency = -1;
                self.last_channels = -1;
                self.base.nds.schedule_event(EVENT_DSI_DSP_HLE, false, 512, 0, 2);
                return;
            }

            self.last_frequency = freq_i;
            self.last_channels = chan_i;
        }

        // decode the frame
        let input = &self.input_buf[..usize::from(framelen)];
        let decoded =
            self.decoder.as_mut().is_some_and(|d| d.decode_frame(input, &mut self.output_buf[..]));
        if !decoded {
            warn!("DSP_HLE: AAC decoding failed, frame addr={frameaddr:08X} len={framelen}");
            self.last_frequency = -1;
            self.last_channels = -1;
            self.base.nds.schedule_event(EVENT_DSI_DSP_HLE, false, 512, 0, 2);
            return;
        }

        let mut nds = self.base.nds;
        if chan == 1 {
            for pair in self.output_buf.as_chunks::<2>().0 {
                nds.arm9_write::<u16>(leftaddr, pair[0].cast_unsigned());
                leftaddr = leftaddr.wrapping_add(2);
            }
        } else {
            for pair in self.output_buf.as_chunks::<2>().0 {
                nds.arm9_write::<u16>(leftaddr, pair[0].cast_unsigned());
                nds.arm9_write::<u16>(rightaddr, pair[1].cast_unsigned());
                leftaddr = leftaddr.wrapping_add(2);
                rightaddr = rightaddr.wrapping_add(2);
            }
        }

        let delay = if chan == 1 { 60000 } else { 115_000 };
        self.base.nds.schedule_event(EVENT_DSI_DSP_HLE, false, delay, 0, 0);
    }
}

impl DspInterface for AacUcode {
    fn reset(&mut self) {
        self.base.reset();

        self.cmd_state = 0;
        self.cmd_index = 0;
        self.cmd_param_count = 0;
        self.cmd_params = [0; 10];

        self.input_buf.fill(0);
        self.output_buf.fill(0);

        self.last_frequency = -1;
        self.last_channels = -1;
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        self.base.do_savestate(file);

        file.var(&mut self.cmd_state);
        file.var(&mut self.cmd_index);
        file.var(&mut self.cmd_param_count);
        file.var_array(&mut self.cmd_params);

        if !file.saving() {
            self.last_frequency = -1;
            self.last_channels = -1;
        }
    }

    fn send_data(&mut self, index: u8, val: u16) {
        self.base.send_data(index, val);

        // CMD1 is used to send commands and parameters
        if index == 1 {
            self.recv_cmd_word();
        } else if index == 2 {
            self.base.cmd_written[2] = false;
        }
    }

    fn finish_cmd(&mut self, param: u32) {
        self.cmd_state = 0;
        self.cmd_param_count = 0;
        self.base.send_reply(0, param as u16);

        if self.base.cmd_written[1] {
            self.recv_cmd_word();
        }
    }

    forward_to_ucode_base!();
}
