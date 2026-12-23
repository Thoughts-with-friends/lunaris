//! `DSi_Camera.cpp`: the DSi's camera interface (`DSi_CamModule`, 0x04004200)
//! and its two Aptina cameras, which sit on the I2C bus (`DSi_Camera`).

use crate::{
    logging::{debug, warn},
    nds::{EVENT_DSI_CAM_IRQ, EVENT_DSI_CAM_TRANSFER, IRQ_DSI_CAMERA, Nds, NdsPtr},
    savestate::Savestate,
};

// note on camera data/etc intervals
// on hardware those are likely affected by several factors
// namely, how long cameras take to process frames
// camera IRQ is fired at roughly 15FPS with default config

// camera IRQ marks camera VBlank
// each scanline takes roughly 3173 cycles
const IRQ_INTERVAL: i32 = 2_234_248; // ~15 FPS
const SCANLINE_TIME: i32 = 3173;
const TRANSFER_START: i32 = IRQ_INTERVAL.wrapping_sub(SCANLINE_TIME.wrapping_mul(480));

/// YUYV framebuffer, two pixels per word
const FRAME_WORDS: usize = 640_usize.wrapping_mul(480).wrapping_div(2);

/// `DSi_CamModule::sPixelBuffer`: pixel data buffers hold a maximum of 512 words,
/// regardless of how long scanlines are
#[derive(Clone, Copy)]
struct PixelBuffer {
    data: [u32; 512],
    read_pos: u32,
    write_pos: u32,
}

impl PixelBuffer {
    const EMPTY: Self = Self { data: [0; 512], read_pos: 0, write_pos: 0 };
}

pub struct DsiCamModule {
    nds: NdsPtr,

    module_cnt: u16,
    cnt: u16,

    crop_start: u32,
    crop_end: u32,

    transferring: bool,

    pixel_buffer: [PixelBuffer; 2],
    cur_pixel_buffer: u8,
    buffer_num_lines: u32,
    /// Index into `DSi_I2CHost`'s cameras.
    cur_camera: Option<usize>,
}

impl DsiCamModule {
    pub(crate) const fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            module_cnt: 0,
            cnt: 0,
            crop_start: 0,
            crop_end: 0,
            transferring: false,
            pixel_buffer: [PixelBuffer::EMPTY; 2],
            cur_pixel_buffer: 0,
            buffer_num_lines: 0,
            cur_camera: None,
        }
    }

    pub(crate) fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(EVENT_DSI_CAM_IRQ, &[|nds, param| nds.cam_module.irq(param)]);
        nds.register_event_funcs(
            EVENT_DSI_CAM_TRANSFER,
            &[|nds, line| {
                nds.cam_module.transfer_scanline(line);
            }],
        );
    }

    pub fn reset(&mut self) {
        self.module_cnt = 0; // CHECKME
        self.cnt = 0;

        self.crop_start = 0;
        self.crop_end = 0;

        self.transferring = false;

        self.pixel_buffer = [PixelBuffer::EMPTY; 2];
        self.cur_pixel_buffer = 0;
        self.buffer_num_lines = 0;
        self.cur_camera = None;

        // TODO: ideally this should be started when a camera is active
        // instead of just being a constant thing
        self.nds.schedule_event(EVENT_DSI_CAM_IRQ, false, IRQ_INTERVAL, 0, 0);
    }

    pub fn stop(&mut self) {
        let mut nds = self.nds;
        for camera in &mut nds.i2c.cameras {
            camera.stop();
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"CAMi");

        file.var(&mut self.module_cnt);
        file.var(&mut self.cnt);

        file.var(&mut self.crop_start);
        file.var(&mut self.crop_end);

        file.bool32(&mut self.transferring);

        for buffer in &mut self.pixel_buffer {
            file.var_array(&mut buffer.data);
            file.var(&mut buffer.read_pos);
            file.var(&mut buffer.write_pos);
        }
        file.var(&mut self.cur_pixel_buffer);

        file.var(&mut self.buffer_num_lines);

        if !file.saving() {
            self.cur_camera = self.active_camera();
        }
    }

    fn active_camera(&self) -> Option<usize> {
        // TODO: cameras don't have any priority!
        // activating both together will jumble the image data together
        self.nds.i2c.cameras.iter().position(DsiCamera::is_activated)
    }

    fn irq(&mut self, _param: u32) {
        let activecam = self.active_camera();

        let mut nds = self.nds;
        if let Some(cam) = activecam {
            nds.i2c.cameras[cam].start_transfer();

            if self.cnt & (1 << 11) != 0 {
                nds.set_irq(0, IRQ_DSI_CAMERA);
            }

            self.cur_camera = activecam;
            nds.schedule_event(EVENT_DSI_CAM_TRANSFER, false, TRANSFER_START, 0, 0);
        }

        nds.schedule_event(EVENT_DSI_CAM_IRQ, true, IRQ_INTERVAL, 0, 0);
    }

    fn transfer_scanline(&mut self, line: u32) {
        if self.cnt & (1 << 4) != 0 {
            self.transferring = false;
            return;
        }

        if line == 0 {
            if self.cnt & (1 << 15) == 0 {
                return;
            }

            self.buffer_num_lines = 0;
            self.transferring = true;
        }

        let mut nds = self.nds;
        let Some(cur) = self.cur_camera else {
            self.transferring = false;
            return;
        };
        let camera = &mut nds.i2c.cameras[cur];

        let mut tmpbuf = [0_u32; 512];
        let (datalen, lines_next) = camera.transfer_scanline(&mut tmpbuf, 512);

        let delay = (lines_next as i32).wrapping_mul(SCANLINE_TIME);

        let mut copystart = 0_usize;
        let mut copylen = datalen;
        let mut line_last = false;
        let mut skip_line = false;

        if self.cnt & (1 << 14) != 0 {
            // crop picture

            let ystart = (self.crop_start >> 16) & 0x1FF;
            let yend = (self.crop_end >> 16) & 0x1FF;
            if line < ystart || line > yend {
                if line == yend.wrapping_add(1) {
                    line_last = true;
                }
                skip_line = true;
            } else {
                let xstart = ((self.crop_start >> 1) & 0x1FF) as usize;
                let xend = ((self.crop_end >> 1) & 0x1FF) as usize;

                copystart = xstart;
                copylen = xend.wrapping_add(1).saturating_sub(xstart);

                if copystart.saturating_add(copylen) > datalen {
                    copylen = datalen.saturating_sub(copystart);
                }
            }
        }

        if !skip_line {
            let buffer = &mut self.pixel_buffer[usize::from(self.cur_pixel_buffer)];
            let write_pos = (buffer.write_pos as usize).min(512);
            let maxlen = 512_usize.wrapping_sub(write_pos);

            copylen = copylen.min(maxlen);

            let src = &tmpbuf[copystart..copystart.wrapping_add(copylen)];
            let dst = &mut buffer.data[write_pos..write_pos.wrapping_add(copylen)];
            if self.cnt & (1 << 13) != 0 {
                // convert to RGB

                for (dst, &val) in dst.iter_mut().zip(src) {
                    *dst = yuyv_to_rgb555(val);
                }
            } else {
                // return raw data

                dst.copy_from_slice(src);
            }

            buffer.write_pos = buffer.write_pos.wrapping_add(copylen as u32).min(512);

            let numscan = u32::from(self.cnt & 0x000F);
            if self.buffer_num_lines >= numscan {
                self.buffer_num_lines = 0;
                self.swap_pixel_buffers();
            } else {
                self.buffer_num_lines = self.buffer_num_lines.wrapping_add(1);
            }
        }

        // skip_line:
        let done = nds.i2c.cameras[cur].transfer_done();
        if (done || line_last) && self.buffer_num_lines > 0 {
            // when the frame is finished, transfer any remaining data if needed
            // (if the frame height isn't a multiple of the DMA interval)
            self.buffer_num_lines = 0;
            self.swap_pixel_buffers();
        }

        if done {
            self.transferring = false;
            return;
        }

        nds.schedule_event(EVENT_DSI_CAM_TRANSFER, false, delay, 0, line.wrapping_add(1));
    }

    fn swap_pixel_buffers(&mut self) {
        // pixel buffers are swapped every time a buffer is filled (ie. when the DMA interval is reached)
        // the swap fails if the other buffer isn't empty

        let cur = usize::from(self.cur_pixel_buffer);
        let other = &mut self.pixel_buffer[cur ^ 1];
        if other.read_pos < other.write_pos {
            // overrun
            self.cnt |= 1 << 4;
            self.transferring = false;
        } else {
            other.write_pos = 0;
            self.pixel_buffer[cur].read_pos = 0;
            self.cur_pixel_buffer ^= 1;
            self.nds.check_ndmas(0, 0x0B);
        }
    }

    const fn is_transferring(&self) -> bool {
        self.cnt & (1 << 15) != 0 || self.transferring
    }

    pub fn read8(&mut self, addr: u32) -> u8 {
        debug!("unknown DSi cam read8 {addr:08X}");
        0
    }

    pub fn read16(&mut self, addr: u32) -> u16 {
        match addr {
            0x0400_4200 => return self.module_cnt | (1 << 7),
            0x0400_4202 => return self.cnt | if self.transferring { 1 << 15 } else { 0 },
            _ => {}
        }

        debug!("unknown DSi cam read16 {addr:08X}");
        0
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        match addr {
            0x0400_4204 => {
                let buffer = &mut self.pixel_buffer[usize::from(self.cur_pixel_buffer ^ 1)];
                return if buffer.read_pos < buffer.write_pos {
                    let ret = buffer.data[buffer.read_pos as usize];
                    buffer.read_pos = buffer.read_pos.wrapping_add(1);
                    ret
                } else if buffer.read_pos > 0 {
                    buffer.data[buffer.read_pos.wrapping_sub(1) as usize]
                } else {
                    buffer.data[0]
                };
            }
            0x0400_4210 => return self.crop_start,
            0x0400_4214 => return self.crop_end,
            _ => {}
        }

        debug!("unknown DSi cam read32 {addr:08X}");
        0
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        debug!("unknown DSi cam write8 {addr:08X} {val:02X}");
    }

    pub fn write16(&mut self, addr: u32, mut val: u16) {
        match addr {
            0x0400_4200 => {
                if self.is_transferring() {
                    return;
                }

                let oldcnt = self.module_cnt;
                self.module_cnt = val;

                // bit 1 doesn't seem to actually do anything?
                // bit 5 controls camera reset

                let mut nds = self.nds;
                if self.module_cnt & (1 << 5) == 0 && oldcnt & (1 << 5) != 0 {
                    for camera in &mut nds.i2c.cameras {
                        camera.reset();
                    }
                } else if self.module_cnt & (1 << 5) != 0 && oldcnt & (1 << 5) == 0 {
                    for camera in &mut nds.i2c.cameras {
                        camera.release_reset();
                    }
                }
            }
            0x0400_4202 => {
                // checkme
                let oldmask = if self.is_transferring() {
                    val &= 0x8F20;
                    0x601F
                } else {
                    val &= 0xEF2F;
                    0x0010
                };

                self.cnt = (self.cnt & oldmask) | (val & !0x0020);
                if val & (1 << 5) != 0 {
                    self.cnt &= !(1 << 4);
                    self.pixel_buffer = [PixelBuffer::EMPTY; 2];
                    self.cur_pixel_buffer = 0;
                }
            }
            0x0400_4210 => {
                if !self.is_transferring() {
                    self.crop_start = (self.crop_start & 0x01FF_0000) | u32::from(val & 0x03FE);
                }
            }
            0x0400_4212 => {
                if !self.is_transferring() {
                    self.crop_start = (self.crop_start & 0x03FE) | (u32::from(val & 0x01FF) << 16);
                }
            }
            0x0400_4214 => {
                if !self.is_transferring() {
                    self.crop_end = (self.crop_end & 0x01FF_0000) | u32::from(val & 0x03FE);
                }
            }
            0x0400_4216 => {
                if !self.is_transferring() {
                    self.crop_end = (self.crop_end & 0x03FE) | (u32::from(val & 0x01FF) << 16);
                }
            }
            _ => debug!("unknown DSi cam write16 {addr:08X} {val:04X}"),
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        match addr {
            0x0400_4210 => {
                if !self.is_transferring() {
                    self.crop_start = val & 0x01FF_03FE;
                }
            }
            0x0400_4214 => {
                if !self.is_transferring() {
                    self.crop_end = val & 0x01FF_03FE;
                }
            }
            _ => debug!("unknown DSi cam write32 {addr:08X} {val:08X}"),
        }
    }
}

/// Two YUYV pixels to two RGB555 ones, as `TransferScanline` converts them.
fn yuyv_to_rgb555(val: u32) -> u32 {
    let y1 = (val & 0xFF) as i32;
    let u = (((val >> 8) & 0xFF) as i32).wrapping_sub(128);
    let y2 = ((val >> 16) & 0xFF) as i32;
    let v = (((val >> 24) & 0xFF) as i32).wrapping_sub(128);

    let rv = v.wrapping_mul(91881) >> 16;
    let gv = v.wrapping_mul(46793) >> 16;
    let gu = u.wrapping_mul(22544) >> 16;
    let bu = u.wrapping_mul(116_129) >> 16;

    let col = |y: i32| {
        let r = y.wrapping_add(rv).clamp(0, 255) as u32;
        let g = y.wrapping_sub(gv).wrapping_sub(gu).clamp(0, 255) as u32;
        let b = y.wrapping_add(bu).clamp(0, 255) as u32;
        (r >> 3) | ((g >> 3) << 5) | ((b >> 3) << 10) | 0x8000
    };

    col(y1) | (col(y2) << 16)
}

/// `DSi_Camera`: one of the cameras; 0 faces outside, 1 is the selfie camera.
pub struct DsiCamera {
    nds: NdsPtr,
    pub num: u32,

    reset_held: bool,

    data_pos: u32,
    reg_addr: u32,
    reg_data: u16,

    pll_div: u16,
    pll_p_div: u16,
    pll_cnt: u16,
    clocks_cnt: u16,
    standby_cnt: u16,
    misc_cnt: u16,

    mcu_addr: u16,
    mcu_regs: Box<[u8]>,

    frame_width: u16,
    frame_height: u16,
    frame_read_mode: u16,
    frame_format: u16,
    internal_y: u32,
    transfer_y: u32,
    /// YUYV framebuffer, two pixels per word
    frame_buffer: Box<[u32]>,
}

impl DsiCamera {
    pub(crate) fn new(nds: NdsPtr, num: u32) -> Self {
        Self {
            nds,
            num,
            reset_held: true,
            data_pos: 0,
            reg_addr: 0,
            reg_data: 0,
            pll_div: 0,
            pll_p_div: 0,
            pll_cnt: 0,
            clocks_cnt: 0,
            standby_cnt: 0,
            misc_cnt: 0,
            mcu_addr: 0,
            mcu_regs: vec![0; 0x8000].into_boxed_slice(),
            frame_width: 0,
            frame_height: 0,
            frame_read_mode: 0,
            frame_format: 0,
            internal_y: 0,
            transfer_y: 0,
            frame_buffer: vec![0; FRAME_WORDS].into_boxed_slice(),
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        let magic = [b'C', b'A', b'M', b'0'.wrapping_add(self.num as u8)];
        file.section(&magic);

        file.var(&mut self.data_pos);
        file.var(&mut self.reg_addr);
        file.var(&mut self.reg_data);

        file.var(&mut self.pll_div);
        file.var(&mut self.pll_p_div);
        file.var(&mut self.pll_cnt);
        file.var(&mut self.clocks_cnt);
        file.var(&mut self.standby_cnt);
        file.var(&mut self.misc_cnt);

        file.var(&mut self.mcu_addr);
        file.var_array(&mut self.mcu_regs);
    }

    pub fn reset(&mut self) {
        self.nds.platform.camera_stop(self.num);

        self.reset_held = true;

        self.data_pos = 0;
        self.reg_addr = 0;
        self.reg_data = 0;

        self.pll_div = 0x0366;
        self.pll_p_div = 0x00F5;
        self.pll_cnt = 0x21F9;
        self.clocks_cnt = 0;
        self.standby_cnt = 0x4029; // checkme
        self.misc_cnt = 0;

        self.mcu_addr = 0;
        self.mcu_regs.fill(0);

        // default state is preview mode (checkme)
        self.mcu_regs[0x2104] = 3;

        self.internal_y = 0;
        self.transfer_y = 0;
        self.frame_buffer.fill(0);
    }

    pub const fn release_reset(&mut self) {
        self.reset_held = false;
    }

    pub fn stop(&mut self) {
        self.nds.platform.camera_stop(self.num);
    }

    #[must_use]
    pub const fn is_activated(&self) -> bool {
        if self.standby_cnt & (1 << 14) != 0 {
            return false; // standby
        }
        if self.misc_cnt & (1 << 9) == 0 {
            return false; // data transfer not enabled
        }

        true
    }

    fn mcu_u16(&self, addr: usize) -> u16 {
        u16::from_le_bytes([self.mcu_regs[addr], self.mcu_regs[addr.wrapping_add(1)]])
    }

    pub fn start_transfer(&mut self) {
        self.internal_y = 0;
        self.transfer_y = 0;

        let state = self.mcu_regs[0x2104];
        let regs = match state {
            3 => Some([0x2703, 0x2705, 0x2717, 0x2755]), // preview
            7 => Some([0x2707, 0x2709, 0x272D, 0x2757]), // capture
            _ => None,
        };
        [self.frame_width, self.frame_height, self.frame_read_mode, self.frame_format] =
            regs.map_or([0; 4], |regs| regs.map(|reg| self.mcu_u16(reg)));

        let mut nds = self.nds;
        nds.platform.camera_capture_frame(self.num, &mut self.frame_buffer, 640, 480, true);
    }

    #[must_use]
    pub fn transfer_done(&self) -> bool {
        self.transfer_y >= u32::from(self.frame_height)
    }

    /// Lengths in words: the words written, and the scanlines until the next one.
    pub fn transfer_scanline(&mut self, buffer: &mut [u32], maxlen: usize) -> (usize, u32) {
        let mut nlines = 0_u32;

        let frame_width = u32::from(self.frame_width);
        let frame_height = u32::from(self.frame_height);
        if self.transfer_y >= frame_height || self.internal_y >= 480 {
            return (0, nlines);
        }

        if frame_width > 640
            || frame_height > 480
            || frame_width < 2
            || frame_height < 2
            || frame_width & 1 != 0
        {
            // TODO work out something for these cases?
            warn!("CAM{}: invalid resolution {}x{}", self.num, frame_width, frame_height);
            return (0, nlines);
        }

        // TODO: non-YUV pixel formats and all

        let retlen = (frame_width >> 1) as usize;
        let mut sy = self.internal_y;
        if self.frame_read_mode & (1 << 1) != 0 {
            sy = 479_u32.wrapping_sub(sy);
        }
        let row = &self.frame_buffer[(sy as usize).wrapping_mul(320)..][..320];

        let count = retlen.min(maxlen).min(buffer.len());
        if self.frame_read_mode & (1 << 0) != 0 {
            for (dx, dst) in buffer[..count].iter_mut().enumerate() {
                let sx = (dx as u32).wrapping_mul(640).checked_div(frame_width).unwrap_or(0);

                *dst = row[sx as usize];
            }
        } else {
            for (dx, dst) in buffer[..count].iter_mut().enumerate() {
                let sx = 319_u32.wrapping_sub(
                    (dx as u32).wrapping_mul(640).checked_div(frame_width).unwrap_or(0),
                );

                let val = row[sx as usize];
                *dst = (val & 0xFF00_FF00) | ((val >> 16) & 0xFF) | ((val & 0xFF) << 16);
            }
        }

        // determine how many scanlines we're skipping until the next scanline
        let oldy = self.transfer_y;
        loop {
            self.internal_y = self.internal_y.wrapping_add(1);
            self.transfer_y = self.internal_y.wrapping_mul(frame_height).wrapping_div(480);
            nlines = nlines.wrapping_add(1);
            if self.transfer_y != oldy || self.internal_y >= 480 {
                break;
            }
        }

        (retlen, nlines)
    }

    pub(crate) const fn acquire(&mut self) {
        self.data_pos = 0;
    }

    pub(crate) fn read(&mut self, last: bool) -> u8 {
        if self.reset_held {
            return 0xFF;
        }

        let ret = if self.data_pos & 0x1 != 0 {
            self.reg_addr = self.reg_addr.wrapping_add(2); // checkme
            (self.reg_data & 0xFF) as u8
        } else {
            self.reg_data = self.i2c_read_reg(self.reg_addr as u16);
            (self.reg_data >> 8) as u8
        };

        if last {
            self.data_pos = 0;
        } else {
            self.data_pos = self.data_pos.wrapping_add(1);
        }

        ret
    }

    pub(crate) fn write(&mut self, val: u8, last: bool) {
        if self.reset_held {
            return;
        }

        if self.data_pos < 2 {
            if self.data_pos == 0 {
                self.reg_addr = u32::from(val) << 8;
            } else {
                self.reg_addr |= u32::from(val);
            }

            if self.reg_addr & 0x1 != 0 {
                warn!("DSi_Camera: !! UNALIGNED REG ADDRESS {:04X}", self.reg_addr);
            }
        } else if self.data_pos & 0x1 != 0 {
            self.reg_data |= u16::from(val);
            self.i2c_write_reg(self.reg_addr as u16, self.reg_data);
            self.reg_addr = self.reg_addr.wrapping_add(2); // checkme
        } else {
            self.reg_data = u16::from(val) << 8;
        }

        if last {
            self.data_pos = 0;
        } else {
            self.data_pos = self.data_pos.wrapping_add(1);
        }
    }

    fn i2c_read_reg(&self, addr: u16) -> u16 {
        match addr {
            0x0000 => return 0x2280, // chip ID
            0x0010 => return self.pll_div,
            0x0012 => return self.pll_p_div,
            0x0014 => return self.pll_cnt,
            0x0016 => return self.clocks_cnt,
            0x0018 => return self.standby_cnt,
            0x001A => return self.misc_cnt,

            0x098C => return self.mcu_addr,
            0x0990..=0x099E if addr & 1 == 0 => {
                let addr = addr.wrapping_sub(0x0990);
                let base = (self.mcu_addr & 0x7FFF).wrapping_add(addr);
                let mut ret = u16::from(self.mcu_read(base));
                if self.mcu_addr & (1 << 15) == 0 {
                    ret |= u16::from(self.mcu_read(base.wrapping_add(1))) << 8;
                }
                return ret;
            }

            0x301A => return ((!self.standby_cnt) & 0x4000) >> 12,
            _ => {}
        }

        if self.num == 1 {
            debug!("DSi_Camera{}: unknown read {addr:04X}", self.num);
        }
        0
    }

    fn i2c_write_reg(&mut self, addr: u16, mut val: u16) {
        match addr {
            0x0010 => self.pll_div = val & 0x3FFF,
            0x0012 => self.pll_p_div = val & 0xBFFF,
            0x0014 => {
                // shouldn't be instant either?
                val &= 0x7FFF;
                val |= (val & 0x0002) << 14;
                self.pll_cnt = val;
            }
            0x0016 => self.clocks_cnt = val,
            0x0018 => {
                let wasactive = self.is_activated();
                // TODO: this shouldn't be instant, but uh
                val &= 0x003F;
                val |= (val & 0x0001) << 14;
                self.standby_cnt = val;
                self.notify_activation(wasactive);
            }
            0x001A => {
                let wasactive = self.is_activated();
                self.misc_cnt = val & 0x0B7B;
                self.notify_activation(wasactive);
            }

            0x098C => self.mcu_addr = val,
            0x0990..=0x099E if addr & 1 == 0 => {
                let addr = addr.wrapping_sub(0x0990);
                let base = (self.mcu_addr & 0x7FFF).wrapping_add(addr);
                self.mcu_write(base, (val & 0xFF) as u8);
                if self.mcu_addr & (1 << 15) == 0 {
                    self.mcu_write(base.wrapping_add(1), (val >> 8) as u8);
                }
            }
            _ => {
                if self.num == 1 {
                    debug!("DSi_Camera{}: unknown write {addr:04X} {val:04X}", self.num);
                }
            }
        }
    }

    fn notify_activation(&mut self, wasactive: bool) {
        let isactive = self.is_activated();
        if isactive && !wasactive {
            self.nds.platform.camera_start(self.num);
        } else if wasactive && !isactive {
            self.nds.platform.camera_stop(self.num);
        }
    }

    // TODO: not sure at all what is the accessible range
    // or if there is any overlap in the address range

    fn mcu_read(&self, addr: u16) -> u8 {
        self.mcu_regs[usize::from(addr & 0x7FFF)]
    }

    fn mcu_write(&mut self, addr: u16, val: u8) {
        let addr = usize::from(addr & 0x7FFF);

        match addr {
            0x2103 => {
                // SEQ_CMD
                self.mcu_regs[addr] = 0;
                if val == 2 {
                    self.mcu_regs[0x2104] = 7; // capture mode
                } else if val == 1 {
                    self.mcu_regs[0x2104] = 3; // preview mode
                } else if val != 5 && val != 6 {
                    debug!("CAM{}: atypical SEQ_CMD {val:04X}", self.num);
                }
            }
            0x2104 => {} // SEQ_STATE, read-only
            _ => self.mcu_regs[addr] = val,
        }
    }

    /// A frame from the host: `width`×`height` pixels, as 0xRRGGBB words if `rgb`,
    /// otherwise as YUYV words of two pixels each.
    pub fn input_frame(&mut self, data: &[u32], width: usize, height: usize, rgb: bool) {
        // TODO: double-buffering?

        if width == 640 && height == 480 && !rgb {
            self.frame_buffer.copy_from_slice(&data[..FRAME_WORDS]);
            return;
        }

        for dy in 0..480_usize {
            let sy = dy.wrapping_mul(height).wrapping_div(480);

            for dx in (0..640_usize).step_by(2) {
                let word = if rgb {
                    let sx1 = dx.wrapping_mul(width).wrapping_div(640);
                    let sx2 = dx.wrapping_add(1).wrapping_mul(width).wrapping_div(640);
                    let row = sy.wrapping_mul(width);
                    rgb_pair_to_yuyv(data[row.wrapping_add(sx1)], data[row.wrapping_add(sx2)])
                } else {
                    let sx = dx.wrapping_mul(width).wrapping_div(640);
                    data[sy.wrapping_mul(width).wrapping_add(sx).wrapping_div(2)]
                };

                self.frame_buffer[dy.wrapping_mul(640).wrapping_add(dx).wrapping_div(2)] = word;
            }
        }
    }
}

/// Two 0xRRGGBB pixels to one YUYV word, as `InputFrame` converts them.
fn rgb_pair_to_yuyv(pixel1: u32, pixel2: u32) -> u32 {
    let yuv = |pixel: u32| {
        let r = ((pixel >> 16) & 0xFF) as i32;
        let g = ((pixel >> 8) & 0xFF) as i32;
        let b = (pixel & 0xFF) as i32;

        let y = r
            .wrapping_mul(19595)
            .wrapping_add(g.wrapping_mul(38470))
            .wrapping_add(b.wrapping_mul(7471))
            >> 16;
        let u = b.wrapping_sub(y).wrapping_mul(32244) >> 16;
        let v = r.wrapping_sub(y).wrapping_mul(57475) >> 16;

        (y.clamp(0, 255), u.wrapping_add(128).clamp(0, 255), v.wrapping_add(128).clamp(0, 255))
    };
    let (y1, u1, v1) = yuv(pixel1);
    let (y2, u2, v2) = yuv(pixel2);

    // huh
    let u = u1.wrapping_add(u2) >> 1;
    let v = v1.wrapping_add(v2) >> 1;

    (y1 as u32) | ((u as u32) << 8) | ((y2 as u32) << 16) | ((v as u32) << 24)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(nds: &mut Nds) -> DsiCamera {
        let mut camera = DsiCamera::new(nds.test_ptr(), 0);
        camera.reset();
        camera.release_reset();
        camera
    }

    /// Writes `val` to the camera register `reg` over I2C.
    fn write_reg(camera: &mut DsiCamera, reg: u16, val: u16) {
        camera.acquire();
        let [rh, rl] = reg.to_be_bytes();
        let [vh, vl] = val.to_be_bytes();
        camera.write(rh, false);
        camera.write(rl, false);
        camera.write(vh, false);
        camera.write(vl, true);
    }

    fn read_reg(camera: &mut DsiCamera, reg: u16) -> u16 {
        camera.acquire();
        let [rh, rl] = reg.to_be_bytes();
        camera.write(rh, false);
        camera.write(rl, true);
        let hi = camera.read(false);
        let lo = camera.read(true);
        u16::from_be_bytes([hi, lo])
    }

    #[test]
    fn i2c_reads_the_chip_id_and_writes_through_to_the_mcu() {
        let mut nds = Nds::new_for_test();
        let mut camera = camera(&mut nds);
        assert_eq!(read_reg(&mut camera, 0x0000), 0x2280);

        write_reg(&mut camera, 0x098C, 0x2703);
        write_reg(&mut camera, 0x0990, 0x0100);
        assert_eq!(camera.mcu_u16(0x2703), 0x0100, "16-bit MCU access");
        assert_eq!(read_reg(&mut camera, 0x0990), 0x0100);

        write_reg(&mut camera, 0x098C, 0xA103);
        write_reg(&mut camera, 0x0990, 0x0002);
        assert_eq!(camera.mcu_regs[0x2104], 7, "SEQ_CMD 2 enters capture mode");
    }

    #[test]
    fn a_held_reset_ignores_the_bus() {
        let mut nds = Nds::new_for_test();
        let mut camera = DsiCamera::new(nds.test_ptr(), 1);
        camera.reset();
        assert_eq!(read_reg(&mut camera, 0x0000), 0xFFFF);
    }

    #[test]
    fn activation_needs_standby_off_and_transfers_on() {
        let mut nds = Nds::new_for_test();
        let mut camera = camera(&mut nds);
        assert!(!camera.is_activated());
        write_reg(&mut camera, 0x0018, 0x0000);
        write_reg(&mut camera, 0x001A, 0x0200);
        assert!(camera.is_activated());
        write_reg(&mut camera, 0x0018, 0x0001);
        assert!(!camera.is_activated(), "bit 0 sets standby on bit 14");
    }

    #[test]
    fn scanlines_scale_the_frame_and_mirror_without_bit_0() {
        let mut nds = Nds::new_for_test();
        let mut camera = camera(&mut nds);
        for (i, word) in camera.frame_buffer.iter_mut().enumerate() {
            *word = i as u32;
        }
        // 320x240 preview, normal read order
        camera.mcu_regs[0x2703..0x2707].copy_from_slice(&[0x40, 0x01, 0xF0, 0x00]);
        camera.mcu_regs[0x2717] = 1;
        camera.start_transfer();
        camera.frame_buffer.iter_mut().enumerate().for_each(|(i, w)| *w = i as u32);

        let mut buf = [0; 512];
        assert_eq!(camera.transfer_scanline(&mut buf, 512), (160, 2), "every other line");
        assert_eq!(&buf[..3], &[0, 2, 4]);
        assert!(!camera.transfer_done());

        camera.frame_read_mode = 0; // latched by start_transfer
        camera.transfer_scanline(&mut buf, 512);
        let val = camera.frame_buffer[2 * 320 + 319];
        let swapped = (val & 0xFF00_FF00) | ((val >> 16) & 0xFF) | ((val & 0xFF) << 16);
        assert_eq!(buf[0], swapped, "mirrored, with the two Y samples swapped");
    }

    #[test]
    fn colour_conversions_keep_grey_grey() {
        // Y=0xFF, U=V=0x80 is white
        assert_eq!(yuyv_to_rgb555(0x80FF_80FF), 0xFFFF_FFFF);
        assert_eq!(yuyv_to_rgb555(0x8000_8000), 0x8000_8000);
        let word = rgb_pair_to_yuyv(0x80_80_80, 0x80_80_80);
        assert_eq!(word, 0x8080_8080);
    }
}
