//! `DSP_HLE/GraphicsUcode.h`, `GraphicsUcode.cpp`: the SDK's graphics
//! microcode, which scales 15-bit pictures and converts YUV to RGB.

use super::ucode_base::{UcodeBase, forward_to_ucode_base};
use crate::{
    dsi_dsp::{DspInterface, UCODE_CLASS_GRAPHICS},
    logging::{error, info},
    nds::{EVENT_DSI_DSP_HLE, NdsPtr},
    savestate::Savestate,
};

/// `GraphicsUcode`
pub struct GraphicsUcode {
    base: UcodeBase,

    cmd_state: u8,
    cmd_index: u16,
    cmd_params: [u16; 14],
}

/// The parameters the scaling commands share.
struct Scaling {
    src_addr: u32,
    dst_addr: u32,
    src_width: u32,
    rect_width: u32,
    rect_height: u32,
    dst_width: u32,
    dst_height: u32,
}

/// `(a << 10) / b`, as the original's `int` over `u32`; a zero `b`, where
/// the original divides by zero, gives 0.
fn step(a: u32, b: u32) -> u32 {
    (a << 10).checked_div(b).unwrap_or(0)
}

/// A 15-bit colour's red, green and blue.
const fn rgb(val: u16) -> (u32, u32, u32) {
    let v = val as u32;
    (v & 0x1F, (v >> 5) & 0x1F, (v >> 10) & 0x1F)
}

impl GraphicsUcode {
    #[must_use]
    pub fn new(nds: NdsPtr, version: i32) -> Self {
        info!("DSP_HLE: initializing Graphics SDK ucode version {:02X}", version);
        Self {
            base: UcodeBase::new(nds, UCODE_CLASS_GRAPHICS, version),
            cmd_state: 0,
            cmd_index: 0,
            cmd_params: [0; 14],
        }
    }

    /// A 32-bit parameter out of two words, low first.
    fn param32(&self, low: usize) -> u32 {
        u32::from(self.cmd_params[low]) | (u32::from(self.cmd_params[low.wrapping_add(1)]) << 16)
    }

    fn try_start_cmd(&mut self) {
        if self.cmd_state == 0 {
            if !self.base.cmd_written[0] {
                return;
            }

            self.cmd_state = 1;
            self.cmd_index = self.base.cmd_reg[0];
            self.base.cmd_written[0] = false;
        }

        if self.cmd_state != 1 {
            return;
        }

        // try to start executing this command
        // we can run as soon as we have received all the parameters in pipe 7
        // the command time is a gross estimation of the time it would take on hardware
        // the point is mostly to convey the idea that these operations aren't free
        // bicubic scaling is infact quite slow!
        let pipe = self.base.load_pipe(7);
        let pipelen = self.base.get_pipe_length(pipe);
        let cmdtime: u32;

        match self.cmd_index {
            1 => {
                // scaling
                if pipelen < 14 {
                    return;
                }
                self.base.read_pipe(pipe, &mut self.cmd_params);

                let srcwidth = u32::from(self.cmd_params[11]);
                let srcheight = u32::from(self.cmd_params[12]);

                if self.cmd_params[4] == 10 {
                    // 1/3 scaling
                    // fails if source width/height aren't multiple of 3
                    if srcwidth.wrapping_rem(3) != 0 || srcheight.wrapping_rem(3) != 0 {
                        self.base.send_reply(1, 0);
                        self.cmd_state = 0;
                        return;
                    }

                    cmdtime = 30_u32.wrapping_mul(srcwidth).wrapping_mul(srcheight);
                } else {
                    // nearest/bilinear/bicubic scaling
                    let dstwidth =
                        srcwidth.wrapping_mul(u32::from(self.cmd_params[7])).wrapping_div(1000);
                    let dstheight =
                        srcheight.wrapping_mul(u32::from(self.cmd_params[8])).wrapping_div(1000);
                    let dst = dstwidth.wrapping_mul(dstheight);
                    let per_pixel: u32 = match self.cmd_params[4] {
                        // filtering
                        2 => 58,
                        3 => 605,
                        _ => 26,
                    };
                    cmdtime = 4_u32
                        .wrapping_mul(srcwidth)
                        .wrapping_mul(srcheight)
                        .wrapping_add(per_pixel.wrapping_mul(dst));
                }
            }

            2 => {
                // yuv2rgb
                if pipelen < 6 {
                    return;
                }
                self.base.read_pipe(pipe, &mut self.cmd_params[..6]);

                let len = self.param32(0);
                cmdtime = 24_u32.wrapping_mul(len >> 1);
            }

            _ => {
                // unknown
                self.base.send_reply(1, 0);
                self.cmd_state = 0;
                return;
            }
        }

        self.cmd_state = 2;
        self.base.nds.schedule_event(
            EVENT_DSI_DSP_HLE,
            false,
            200_u32.wrapping_add(cmdtime).cast_signed(),
            0,
            0,
        );
    }

    /// The parameters of a scaling command, `dst_width`/`dst_height` as
    /// the filtered ones compute them.
    fn scaling(&self) -> Scaling {
        let src_width = u32::from(self.cmd_params[5]);
        let width_scale = u32::from(self.cmd_params[7]);
        let height_scale = u32::from(self.cmd_params[8]);
        let rect_xoffset = u32::from(self.cmd_params[9]);
        let rect_yoffset = u32::from(self.cmd_params[10]);
        let rect_width = u32::from(self.cmd_params[11]);
        let rect_height = u32::from(self.cmd_params[12]);

        let src_addr = self
            .param32(0)
            .wrapping_add(rect_yoffset.wrapping_mul(src_width).wrapping_add(rect_xoffset) << 1);

        Scaling {
            src_addr,
            dst_addr: self.param32(2),
            src_width,
            rect_width,
            rect_height,
            dst_width: rect_width.wrapping_mul(width_scale).wrapping_div(1000),
            dst_height: rect_height.wrapping_mul(height_scale).wrapping_div(1000),
        }
    }

    fn cmd_scaling_nearest(&mut self) {
        let Scaling {
            src_addr, mut dst_addr, rect_width, rect_height, dst_width, dst_height, ..
        } = self.scaling();

        // sanity checks
        if dst_width == 0 || dst_height == 0 || rect_width > 16384 || dst_width > 16384 {
            error!("DSP_HLE: incorrect parameters for nearest scaling");
            return;
        }

        let sx_incr = step(rect_width.wrapping_sub(2), dst_width.wrapping_sub(1));
        let sy_incr = step(rect_height.wrapping_sub(2), dst_height.wrapping_sub(1));

        let mut sy: u32 = 0x3FF;

        let src_mem = self.base.get_data_mem_pointer(0x4000);
        let dst_mem = self.base.get_data_mem_pointer(0xC000);

        // load first line
        self.base.read_arm9_mem(src_mem, 0, src_addr, rect_width << 1);

        for _ in 0..dst_height {
            let mut sx: u32 = 0x3FF;

            for dx in 0..dst_width as usize {
                let val = self.base.mem_read(src_mem, (sx >> 10) as usize);
                self.base.mem_write(dst_mem, dx, val);
                sx = sx.wrapping_add(sx_incr);
            }

            // store scaled line
            self.base.write_arm9_mem(dst_mem, 0, dst_addr, dst_width << 1);
            dst_addr = dst_addr.wrapping_add(dst_width << 1);

            let synext = sy.wrapping_add(sy_incr);
            if (synext >> 10) != (sy >> 10) {
                // load new line if needed
                let line = src_addr.wrapping_add((synext >> 10).wrapping_mul(rect_width) << 1);
                self.base.read_arm9_mem(src_mem, 0, line, rect_width << 1);
            }
            sy = synext;
        }
    }

    fn cmd_scaling_bilinear(&mut self) {
        let Scaling {
            src_addr,
            mut dst_addr,
            src_width,
            rect_width,
            rect_height,
            dst_width,
            dst_height,
        } = self.scaling();

        // sanity checks
        if dst_width == 0 || dst_height == 0 || rect_width > 8192 || dst_width > 8192 {
            error!("DSP_HLE: incorrect parameters for bilinear scaling");
            return;
        }

        let sx_incr = step(rect_width.wrapping_sub(2), dst_width.wrapping_sub(1));
        let sy_incr = step(rect_height.wrapping_sub(2), dst_height.wrapping_sub(1));

        let mut sy: u32 = 0x200;

        let src_mem = self.base.get_data_mem_pointer(0x4000);
        let dst_mem = self.base.get_data_mem_pointer(0xC000);
        let rw = rect_width as usize;

        // load first lines
        // for bilinear scaling, we keep the current line and the next one
        self.base.read_arm9_mem(src_mem, 0, src_addr, rect_width << 1);
        self.base.read_arm9_mem(src_mem, rw, src_addr, rect_width << 1);

        for _ in 0..dst_height {
            let mut sx: u32 = 0x200;

            for dx in 0..dst_width as usize {
                let x = (sx >> 10) as usize;
                let val = [
                    self.base.mem_read(src_mem, x),
                    self.base.mem_read(src_mem, x.wrapping_add(1)),
                    self.base.mem_read(src_mem, rw.wrapping_add(x)),
                    self.base.mem_read(src_mem, rw.wrapping_add(x).wrapping_add(1)),
                ];

                let fx0 = sx & 0x3FF;
                let fx1 = 0x400_u32.wrapping_sub(fx0);
                let fy0 = sy & 0x3FF;
                let fy1 = 0x400_u32.wrapping_sub(fy0);

                let [c0, c1, c2, c3] = val.map(rgb);
                let blend = |a: u32, b: u32, c: u32, d: u32| {
                    (a.wrapping_mul(fx1).wrapping_add(b.wrapping_mul(fx0)).wrapping_mul(fy1))
                        .wrapping_add(
                            c.wrapping_mul(fx1).wrapping_add(d.wrapping_mul(fx0)).wrapping_mul(fy0),
                        )
                        >> 20
                };
                let fr = blend(c0.0, c1.0, c2.0, c3.0);
                let fg = blend(c0.1, c1.1, c2.1, c3.1);
                let fb = blend(c0.2, c1.2, c2.2, c3.2);

                let out = 0x8000 | (fr & 0x1F) | ((fg & 0x1F) << 5) | ((fb & 0x1F) << 10);
                self.base.mem_write(dst_mem, dx, out as u16);

                sx = sx.wrapping_add(sx_incr);
            }

            // store scaled line
            self.base.write_arm9_mem(dst_mem, 0, dst_addr, dst_width << 1);
            dst_addr = dst_addr.wrapping_add(dst_width << 1);

            let synext = sy.wrapping_add(sy_incr);
            if (synext >> 10) != (sy >> 10) {
                // load new lines if needed
                let line = src_addr.wrapping_add((synext >> 10).wrapping_mul(src_width) << 1);
                self.base.read_arm9_mem(src_mem, 0, line, rect_width << 1);
                self.base.read_arm9_mem(src_mem, rw, line, rect_width << 1);
            }
            sy = synext;
        }
    }

    /// `CalcBicubicWeight`
    const fn calc_bicubic_weight(x: i32) -> i32 {
        // this implements the bicubic convolution algorithm
        // https://en.wikipedia.org/wiki/Bicubic_interpolation#Bicubic_convolution_algorithm
        // Nintendo used a=-1.0
        // this function returns weights with 16 fractional bits

        if x <= 0x400 {
            // x <= 1
            // W(x) = x^3 - 2x^2 + 1

            let square = x.wrapping_mul(x) >> 2;
            let cube = square.wrapping_mul(x) >> 12;
            let square = 2_i32.wrapping_mul(square >> 2);

            cube.wrapping_sub(square).wrapping_add(0x10000)
        } else if x <= 0x800 {
            // 1 < x <= 2
            // W(x) = -x^3 + 5x^2 - 8x + 4

            let cube =
                ((x.wrapping_mul(x) >> 2).wrapping_mul(x).cast_unsigned() >> 12).cast_signed();
            let square = 5_i32.wrapping_mul(x).wrapping_mul(x) >> 4;
            let one = (-8_i32).wrapping_mul(x) << 6;

            cube.wrapping_neg().wrapping_add(square).wrapping_add(one).wrapping_add(0x40000)
        } else {
            0
        }
    }

    fn cmd_scaling_bicubic(&mut self) {
        let Scaling {
            src_addr,
            mut dst_addr,
            src_width,
            rect_width,
            rect_height,
            dst_width,
            dst_height,
        } = self.scaling();

        // sanity checks
        if dst_width == 0 || dst_height == 0 || rect_width > 4096 || dst_width > 4096 {
            error!("DSP_HLE: incorrect parameters for bicubic scaling");
            return;
        }

        let sx_incr = step(rect_width.wrapping_sub(4), dst_width.wrapping_sub(1));
        let sy_incr = step(rect_height.wrapping_sub(4), dst_height.wrapping_sub(1));

        let mut sy: u32 = 0x200;

        let src_mem = self.base.get_data_mem_pointer(0x4000);
        let dst_mem = self.base.get_data_mem_pointer(0xC000);
        let rw = rect_width as usize;

        // load first lines
        // for bicubic scaling, we keep 4 lines around the current line
        for i in 0..4_u32 {
            let line = src_addr.wrapping_add(src_width.wrapping_mul(i) << 1);
            self.base.read_arm9_mem(src_mem, rw.wrapping_mul(i as usize), line, rect_width << 1);
        }

        for _ in 0..dst_height {
            let mut sx: u32 = 0x200;

            for dx in 0..dst_width as usize {
                let fx = (sx & 0x3FF).cast_signed();
                let fy = (sy & 0x3FF).cast_signed();

                let weights = |f: i32| {
                    [
                        Self::calc_bicubic_weight(0x400_i32.wrapping_add(f)),
                        Self::calc_bicubic_weight(f),
                        Self::calc_bicubic_weight(0x400_i32.wrapping_sub(f)),
                        Self::calc_bicubic_weight(0x800_i32.wrapping_sub(f)),
                    ]
                };
                let wx = weights(fx);
                let wy = weights(fy);

                let (mut tr, mut tg, mut tb) = (0_i64, 0_i64, 0_i64);

                for (i, &wyi) in wy.iter().enumerate() {
                    for (j, &wxj) in wx.iter().enumerate() {
                        let at =
                            rw.wrapping_mul(i).wrapping_add((sx >> 10) as usize).wrapping_add(j);
                        let (vr, vg, vb) = rgb(self.base.mem_read(src_mem, at));

                        let weight = (wxj >> 1).wrapping_mul(wyi >> 1) >> 6;

                        tr = tr.wrapping_add(i64::from(vr.cast_signed().wrapping_mul(weight)));
                        tg = tg.wrapping_add(i64::from(vg.cast_signed().wrapping_mul(weight)));
                        tb = tb.wrapping_add(i64::from(vb.cast_signed().wrapping_mul(weight)));
                    }
                }

                // round and clamp final colors
                let round = |t: i64| ((t.wrapping_add(0x80_0000) >> 24) as i32).clamp(0, 31) as u32;
                let (fr, fg, fb) = (round(tr), round(tg), round(tb));

                let out = 0x8000 | (fr & 0x1F) | ((fg & 0x1F) << 5) | ((fb & 0x1F) << 10);
                self.base.mem_write(dst_mem, dx, out as u16);

                sx = sx.wrapping_add(sx_incr);
            }

            // store scaled line
            self.base.write_arm9_mem(dst_mem, 0, dst_addr, dst_width << 1);
            dst_addr = dst_addr.wrapping_add(dst_width << 1);

            let synext = sy.wrapping_add(sy_incr);
            if (synext >> 10) != (sy >> 10) {
                // load new lines if needed
                for i in 0..4_u32 {
                    let line = src_addr
                        .wrapping_add((synext >> 10).wrapping_add(i).wrapping_mul(src_width) << 1);
                    self.base.read_arm9_mem(
                        src_mem,
                        rw.wrapping_mul(i as usize),
                        line,
                        rect_width << 1,
                    );
                }
            }
            sy = synext;
        }
    }

    fn cmd_scaling_one_third(&mut self) {
        let Scaling { src_addr, mut dst_addr, src_width, rect_width, rect_height, .. } =
            self.scaling();

        // these were already checked prior to running this
        // they are guaranteed to be multiples of 3
        let dst_width = rect_width.wrapping_div(3);
        let dst_height = rect_height.wrapping_div(3);

        // sanity checks
        if rect_width > 16384 {
            error!("DSP_HLE: incorrect parameters for one-third scaling");
            return;
        }

        let mut sy: u32 = 0;

        let src_mem = self.base.get_data_mem_pointer(0x4000);
        let dst_mem = self.base.get_data_mem_pointer(0xC000);
        let rw = rect_width as usize;

        for _ in 0..dst_height {
            let mut sx: usize = 0;

            // load source lines
            for i in 0..3_u32 {
                let line = src_addr.wrapping_add(sy.wrapping_add(i).wrapping_mul(src_width) << 1);
                self.base.read_arm9_mem(
                    src_mem,
                    rw.wrapping_mul(i as usize),
                    line,
                    rect_width << 1,
                );
            }

            // for this scaling method, we take a 3x3 block of source pixels
            // and average the 8 outer pixels
            for dx in 0..dst_width as usize {
                let row1 = rw.wrapping_add(sx);
                let row2 = rw.wrapping_mul(2).wrapping_add(sx);
                let at = [
                    sx,
                    sx.wrapping_add(1),
                    sx.wrapping_add(2),
                    row1,
                    row1.wrapping_add(2),
                    row2,
                    row2.wrapping_add(1),
                    row2.wrapping_add(2),
                ];

                let (mut fr, mut fg, mut fb) = (0_u32, 0_u32, 0_u32);
                for offset in at {
                    let (r, g, b) = rgb(self.base.mem_read(src_mem, offset));
                    fr = fr.wrapping_add(r);
                    fg = fg.wrapping_add(g);
                    fb = fb.wrapping_add(b);
                }

                let out = 0x8000 | (fr >> 3) | ((fg << 2) & 0x3E0) | ((fb << 7) & 0x7C00);
                self.base.mem_write(dst_mem, dx, out as u16);

                sx = sx.wrapping_add(3);
            }

            // store scaled line
            self.base.write_arm9_mem(dst_mem, 0, dst_addr, dst_width << 1);
            dst_addr = dst_addr.wrapping_add(dst_width << 1);

            sy = sy.wrapping_add(3);
        }
    }

    fn cmd_yuv_to_rgb(&mut self) {
        let len = self.param32(0);
        let mut src_addr = self.param32(2);
        let mut dst_addr = self.param32(4);

        let mut i = 0_u32;
        while i < len {
            let val = self.base.nds.arm9_read::<u32>(src_addr);
            src_addr = src_addr.wrapping_add(4);

            let y1 = (val & 0xFF).cast_signed();
            let u = ((val >> 8) & 0xFF).cast_signed().wrapping_sub(128);
            let y2 = ((val >> 16) & 0xFF).cast_signed();
            let v = ((val >> 24) & 0xFF).cast_signed().wrapping_sub(128);

            // the ucode uses a bitshift based conversion
            // the formulas below are an equivalent

            let r = v.wrapping_mul(359) >> 8;
            let g = u.wrapping_mul(352).wrapping_add(v.wrapping_mul(731)).wrapping_neg() >> 10;
            let b = u.wrapping_mul(1815) >> 10;

            let colour = |y: i32| {
                let c = |x: i32| (y.wrapping_add(x).clamp(0, 255) >> 3).cast_unsigned();
                c(r) | (c(g) << 5) | (c(b) << 10) | 0x8000
            };
            let col1 = colour(y1);
            let col2 = colour(y2);

            self.base.nds.arm9_write::<u32>(dst_addr, col1 | (col2 << 16));
            dst_addr = dst_addr.wrapping_add(4);

            i = i.wrapping_add(4);
        }
    }
}

impl DspInterface for GraphicsUcode {
    fn reset(&mut self) {
        self.base.reset();

        self.cmd_state = 0;
        self.cmd_index = 0;
        self.cmd_params = [0; 14];
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        self.base.do_savestate(file);

        file.var(&mut self.cmd_state);
        file.var(&mut self.cmd_index);
        file.var_array(&mut self.cmd_params);
    }

    fn send_data(&mut self, index: u8, val: u16) {
        self.base.send_data(index, val);

        // CMD0 is used to send graphics commands
        // pipe 7 is used to send the command parameters
        // when the pipe is written, we get notified via CMD2
        if index == 0 {
            self.try_start_cmd();
        } else if index == 2 {
            if val == 7 {
                self.try_start_cmd();
            }

            self.base.cmd_written[2] = false;
        }
    }

    fn finish_cmd(&mut self, _param: u32) {
        if self.cmd_state != 2 {
            return;
        }

        match self.cmd_index {
            1 => match self.cmd_params[4] {
                2 => self.cmd_scaling_bilinear(),
                3 => self.cmd_scaling_bicubic(),
                10 => self.cmd_scaling_one_third(),
                _ => self.cmd_scaling_nearest(),
            },
            2 => self.cmd_yuv_to_rgb(),
            _ => {}
        }

        self.base.send_reply(1, 1);
        self.cmd_state = 0;
        self.try_start_cmd();
    }

    forward_to_ucode_base!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bicubic_weights_are_the_convolution_kernel() {
        // W(0) = 1, W(1) = 0, W(2) = 0, with 16 fractional bits
        assert_eq!(GraphicsUcode::calc_bicubic_weight(0), 0x10000);
        assert_eq!(GraphicsUcode::calc_bicubic_weight(0x400), 0);
        assert_eq!(GraphicsUcode::calc_bicubic_weight(0x800), 0);
        assert_eq!(GraphicsUcode::calc_bicubic_weight(0x801), 0, "past 2");
        // W(1.5) = -0.125 with a = -1
        assert_eq!(GraphicsUcode::calc_bicubic_weight(0x600), -0x2000);
    }
}
