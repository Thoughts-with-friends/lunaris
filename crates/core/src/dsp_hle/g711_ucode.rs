//! `DSP_HLE/G711Ucode.h`, `G711Ucode.cpp`: the SDK's G.711 microcode, which
//! converts between 16-bit PCM and A-law or µ-law.

use super::ucode_base::{UcodeBase, forward_to_ucode_base};
use crate::{
    dsi_dsp::{DspInterface, UCODE_CLASS_G711},
    logging::info,
    nds::{EVENT_DSI_DSP_HLE, NdsPtr},
    savestate::Savestate,
};

/// `G711Ucode`
pub struct G711Ucode {
    base: UcodeBase,

    cmd_state: u8,
    cmd_params: [u16; 8],
}

impl G711Ucode {
    #[must_use]
    pub fn new(nds: NdsPtr, version: i32) -> Self {
        info!("DSP_HLE: initializing G711 SDK ucode version {:02X}", version);
        Self {
            base: UcodeBase::new(nds, UCODE_CLASS_G711, version),
            cmd_state: 0,
            cmd_params: [0; 8],
        }
    }

    /// A 32-bit parameter out of two words, high first.
    fn param32(&self, high: usize) -> u32 {
        (u32::from(self.cmd_params[high]) << 16) | u32::from(self.cmd_params[high.wrapping_add(1)])
    }

    fn try_start_cmd(&mut self) {
        if self.cmd_state != 0 {
            return;
        }

        // try to start executing this command
        // we can run as soon as we have received 8 words in pipe 7
        let pipe = self.base.load_pipe(7);
        let pipelen = self.base.get_pipe_length(pipe);
        if pipelen < 8 {
            return;
        }

        self.base.read_pipe(pipe, &mut self.cmd_params);

        let cmd = self.param32(0);
        let len = self.param32(6);
        let action = (cmd >> 8) & 0xF;
        let kind = cmd & 0xFF;

        // gross estimation of the time the command would take
        let cmdtime = if kind != 1 && kind != 2 {
            1000
        } else if action == 1 {
            31_u32.wrapping_mul(len)
        } else {
            14_u32.wrapping_mul(len)
        };

        self.cmd_state = 1;
        self.base.nds.schedule_event(
            EVENT_DSI_DSP_HLE,
            false,
            200_u32.wrapping_add(cmdtime).cast_signed(),
            0,
            0,
        );
    }

    fn cmd_encode_a_law(&mut self) {
        const SEG_TBL: [i16; 8] = [0x1F, 0x3F, 0x7F, 0xFF, 0x1FF, 0x3FF, 0x7FF, 0xFFF];

        let mut src_addr = self.param32(2);
        let mut dst_addr = self.param32(4);
        let len = self.param32(6);

        for _ in 0..len {
            let val16 = self.base.nds.arm9_read::<u16>(src_addr).cast_signed();
            let mut val8 = val16 >> 3;
            let xor8: i16 = if val8 > 0 {
                0xD5
            } else {
                val8 = !val8;
                0x55
            };

            let seg = SEG_TBL.iter().position(|&limit| val8 <= limit);
            val8 = match seg {
                Some(seg) => {
                    let tmp = (seg << 4) as i16;
                    let shift = seg.max(1) as u32;
                    tmp | ((val8 >> shift) & 0xF)
                }
                None => 0x7F,
            };

            val8 ^= xor8;
            self.base.nds.arm9_write::<u8>(dst_addr, val8 as u8);
            src_addr = src_addr.wrapping_add(2);
            dst_addr = dst_addr.wrapping_add(1);
        }
    }

    fn cmd_encode_u_law(&mut self) {
        const SEG_TBL: [i16; 8] = [0x3F, 0x7F, 0xFF, 0x1FF, 0x3FF, 0x7FF, 0xFFF, 0x1FFF];

        let mut src_addr = self.param32(2);
        let mut dst_addr = self.param32(4);
        let len = self.param32(6);

        for _ in 0..len {
            let val16 = self.base.nds.arm9_read::<u16>(src_addr).cast_signed();
            let mut val8 = val16 >> 2;
            let xor8: i16 = if val8 > 0 {
                0xFF
            } else {
                val8 = (!val8).wrapping_add(1);
                0x7F
            };

            if val8 > 0x1FDF {
                val8 = 0x1FDF;
            }
            val8 = val8.wrapping_add(0x21);

            let seg = SEG_TBL.iter().position(|&limit| val8 <= limit);
            val8 = match seg {
                Some(seg) => {
                    let tmp = (seg << 4) as i16;
                    let shift = seg.wrapping_add(1) as u32;
                    tmp | ((val8 >> shift) & 0xF)
                }
                None => 0x7F,
            };

            val8 ^= xor8;
            self.base.nds.arm9_write::<u8>(dst_addr, val8 as u8);
            src_addr = src_addr.wrapping_add(2);
            dst_addr = dst_addr.wrapping_add(1);
        }
    }

    fn cmd_decode_a_law(&mut self) {
        let mut src_addr = self.param32(2);
        let mut dst_addr = self.param32(4);
        let len = self.param32(6);

        for _ in 0..len {
            let mut val8 = self.base.nds.arm9_read::<u8>(src_addr).cast_signed();

            val8 ^= 0x55;
            let ssign = val8;
            let mut val16 = (i16::from(val8 & 0xF) << 4).wrapping_add(8);
            let shift = (val8 >> 4) & 7;
            if shift != 0 {
                val16 = val16.wrapping_add(0x100) << shift.wrapping_sub(1);
            }
            if ssign.cast_unsigned() & 0x80 != 0 {
                val16 = val16.wrapping_neg();
            }

            self.base.nds.arm9_write::<u16>(dst_addr, val16.cast_unsigned());
            src_addr = src_addr.wrapping_add(1);
            dst_addr = dst_addr.wrapping_add(2);
        }
    }

    fn cmd_decode_u_law(&mut self) {
        let mut src_addr = self.param32(2);
        let mut dst_addr = self.param32(4);
        let len = self.param32(6);

        for _ in 0..len {
            let mut val8 = self.base.nds.arm9_read::<u8>(src_addr).cast_signed();

            val8 = !val8;
            let ssign = val8;
            let val16 = (i16::from(val8 & 0xF) << 3).wrapping_add(0x84);
            let shift = (val8 >> 4) & 7;
            let mut val16 = 0x84_i16.wrapping_sub(val16 << shift);
            if ssign.cast_unsigned() & 0x80 != 0 {
                val16 = val16.wrapping_neg();
            }

            self.base.nds.arm9_write::<u16>(dst_addr, val16.cast_unsigned());
            src_addr = src_addr.wrapping_add(1);
            dst_addr = dst_addr.wrapping_add(2);
        }
    }
}

impl DspInterface for G711Ucode {
    fn reset(&mut self) {
        self.base.reset();

        self.cmd_state = 0;
        self.cmd_params = [0; 8];
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        self.base.do_savestate(file);

        file.var(&mut self.cmd_state);
        file.var_array(&mut self.cmd_params);
    }

    fn send_data(&mut self, index: u8, val: u16) {
        self.base.send_data(index, val);

        // pipe 7 is used to send commands and parameters
        // when the pipe is written, we get notified via CMD2
        if index == 2 {
            if val == 7 {
                self.try_start_cmd();
            }

            self.base.cmd_written[2] = false;
        }
    }

    fn finish_cmd(&mut self, _param: u32) {
        if self.cmd_state != 1 {
            return;
        }

        let cmd = self.param32(0);
        let action = (cmd >> 8) & 0xF;
        let kind = cmd & 0xFF;

        if action == 1 {
            // encode
            if kind == 1 {
                self.cmd_encode_a_law();
            } else if kind == 2 {
                self.cmd_encode_u_law();
            }
        } else {
            // decode
            if kind == 1 {
                self.cmd_decode_a_law();
            } else if kind == 2 {
                self.cmd_decode_u_law();
            }
        }

        // response = processed length (even for invalid cmd type)
        let pipe = self.base.load_pipe(6);
        let resp = [self.cmd_params[6], self.cmd_params[7]];
        self.base.write_pipe(pipe, &resp);

        self.cmd_state = 0;
        self.try_start_cmd();
    }

    forward_to_ucode_base!();
}
