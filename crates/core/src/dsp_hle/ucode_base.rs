//! `DSP_HLE/UcodeBase.h`, `UcodeBase.cpp`: what the microcodes Nintendo's
//! SDK loads into the DSP have in common: the command and reply registers,
//! the semaphores, the pipes in DSP data memory, and audio out and mic in.
//!
//! The original holds `u16*` pointers into the NWRAM the DSP sees as its
//! data memory; here a [`DataPtr`] is the word where such a pointer points,
//! in bank C, and reads and writes through it are checked. As with the
//! original's pointers, one may run past the 32 KiB slot it starts in, into
//! what follows it in the bank.

use crate::{fifo::Fifo, logging::error, mic::MicSource, nds::NdsPtr, savestate::Savestate};

/// `GetDataMemPointer`: the word of NWRAM bank C it points at, or `None` for
/// the null pointer of a slot nothing is mapped to.
pub type DataPtr = Option<usize>;

/// `UcodeBase`: the state and methods the microcodes share. Each microcode
/// owns one and forwards the [`crate::dsi_dsp::DspInterface`] methods it
/// does not change to it.
pub struct UcodeBase {
    pub(crate) nds: NdsPtr,
    pub ucode_class: u32,
    pub ucode_version: i32,

    pub exit: bool,

    pub cmd_reg: [u16; 3],
    pub cmd_written: [bool; 3],
    pub reply_reg: [u16; 3],
    pub reply_written: [bool; 3],
    pub reply_read_cb: [u8; 3],
    pub reply_read_cb_param: [u32; 3],

    /// ARM9 -> DSP
    pub semaphore_in: u16,
    /// DSP -> ARM9
    pub semaphore_out: u16,
    /// DSP -> ARM9
    pub semaphore_mask: u16,

    pub audio_playing: bool,
    pub audio_out_halve: bool,
    pub audio_out_addr: u32,
    pub audio_out_length: u32,
    pub audio_out_fifo: Fifo<i16, 16>,

    pub mic_sampling: bool,
    pub mic_in_fifo: Fifo<i16, 8>,
}

impl UcodeBase {
    pub const PIPE_MONITOR_ADDR: u32 = 0x0800;
    pub const PIPE_BUFFER_ADDR: u32 = 0x1000;
    pub const MIC_BUFFER_ADDR: u32 = 0x2000;

    pub(crate) fn new(nds: NdsPtr, ucode_class: u32, ucode_version: i32) -> Self {
        Self {
            nds,
            ucode_class,
            ucode_version,
            exit: false,
            cmd_reg: [0; 3],
            cmd_written: [false; 3],
            reply_reg: [0; 3],
            reply_written: [false; 3],
            reply_read_cb: [0; 3],
            reply_read_cb_param: [0; 3],
            semaphore_in: 0,
            semaphore_out: 0,
            semaphore_mask: 0,
            audio_playing: false,
            audio_out_halve: false,
            audio_out_addr: 0,
            audio_out_length: 0,
            audio_out_fifo: Fifo::default(),
            mic_sampling: false,
            mic_in_fifo: Fifo::default(),
        }
    }

    pub fn reset(&mut self) {
        self.exit = false;

        self.cmd_reg = [0; 3];
        self.cmd_written = [false; 3];
        self.reply_reg = [0; 3];
        self.reply_written = [false; 3];
        self.reply_read_cb = [0; 3];
        self.reply_read_cb_param = [0; 3];

        self.semaphore_in = 0;
        self.semaphore_out = 0;
        self.semaphore_mask = 0;

        self.audio_playing = false;
        self.audio_out_halve = false;
        self.audio_out_addr = 0;
        self.audio_out_length = 0;
        self.audio_out_fifo.clear();

        self.mic_sampling = false;
        self.mic_in_fifo.clear();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"DSPH");

        file.bool32(&mut self.exit);

        file.var_array(&mut self.cmd_reg);
        bool_array(file, &mut self.cmd_written);
        file.var_array(&mut self.reply_reg);
        bool_array(file, &mut self.reply_written);
        file.var_array(&mut self.reply_read_cb);
        file.var_array(&mut self.reply_read_cb_param);

        file.var(&mut self.semaphore_in);
        file.var(&mut self.semaphore_out);
        file.var(&mut self.semaphore_mask);

        file.bool32(&mut self.audio_playing);
        file.bool32(&mut self.audio_out_halve);
        file.var(&mut self.audio_out_addr);
        file.var(&mut self.audio_out_length);
        self.audio_out_fifo.do_savestate(file);

        file.bool32(&mut self.mic_sampling);
        self.mic_in_fifo.do_savestate(file);
    }

    /// `GetID`
    #[must_use]
    pub const fn get_id(&self) -> u32 {
        (self.ucode_class << 16) | (self.ucode_version as u32 & 0xFFFF)
    }

    #[must_use]
    pub fn recv_data_is_ready(&self, index: u8) -> bool {
        self.reply_written[usize::from(index)]
    }

    #[must_use]
    pub fn send_data_is_empty(&self, index: u8) -> bool {
        !self.cmd_written[usize::from(index)]
    }

    pub fn recv_data(&mut self, index: u8) -> u16 {
        let i = usize::from(index);
        if !self.reply_written[i] {
            return 0; // CHECKME
        }

        let ret = self.reply_reg[i];
        self.reply_written[i] = false;

        if self.reply_read_cb[i] != 0 {
            self.on_reply_read(index);
            self.reply_read_cb[i] = 0;
        }

        ret
    }

    pub fn send_data(&mut self, index: u8, val: u16) {
        let i = usize::from(index);
        // TODO less ambiguous naming for those functions
        if self.cmd_written[i] {
            error!("??? trying to write cmd but there's already one");
            return; // CHECKME
        }

        self.cmd_reg[i] = val;
        self.cmd_written[i] = true;

        if self.exit {
            return;
        }

        if index == 2 {
            if val == 0x8000 {
                // stop DSP
                self.send_reply(2, 0x8000);
                self.exit = true;
            } else if val == 5 {
                // received data on audio pipe, try to run an audio command
                self.try_start_audio_cmd();
            }

            self.cmd_written[2] = false;
        }
    }

    pub fn send_reply(&mut self, index: u8, val: u16) {
        let i = usize::from(index);
        if self.reply_written[i] {
            error!("??? trying to write reply but there's already one");
            return;
        }

        self.reply_reg[i] = val;
        self.reply_written[i] = true;

        self.nds.dsp.irq_rep(i);
    }

    pub fn set_reply_read_callback(&mut self, index: u8, callback: u8, param: u32) {
        let i = usize::from(index);
        self.reply_read_cb[i] = callback;
        self.reply_read_cb_param[i] = param;

        if !self.reply_written[i] {
            self.on_reply_read(index);
            self.reply_read_cb[i] = 0;
        }
    }

    fn on_reply_read(&mut self, index: u8) {
        if index != 2 {
            return;
        }
        match self.reply_read_cb[2] {
            1 => {
                // finish init
                // after sync replies were read, send pipe monitor addr
                self.send_reply(2, Self::PIPE_MONITOR_ADDR as u16);
                self.set_semaphore_out(0x8000);
            }

            2 => {
                // response to "play sound" command
                let pipe = self.load_pipe(4);
                let outlen = self.reply_read_cb_param[2];
                let resp = [0x0000, 0x1200, (outlen >> 16) as u16, (outlen & 0xFFFF) as u16];
                self.write_pipe(pipe, &resp);
            }

            3 => {
                // response to mic commands
                let rpipe = self.load_pipe(4);
                let cmd = self.reply_read_cb_param[2];
                let resp = [
                    (cmd >> 16) as u16,
                    (cmd & 0xFFFF) as u16,
                    (Self::MIC_BUFFER_ADDR >> 16) as u16,
                    (Self::MIC_BUFFER_ADDR & 0xFFFF) as u16,
                ];
                self.write_pipe(rpipe, &resp);
            }
            _ => {}
        }
    }

    #[must_use]
    pub const fn dma_chan0_get_src_high(&self) -> u16 {
        // TODO?
        0
    }

    #[must_use]
    pub const fn dma_chan0_get_dst_high(&self) -> u16 {
        // TODO?
        0
    }

    #[must_use]
    pub fn data_read_a32(&self, addr: u32) -> u16 {
        let addr = addr << 1;
        self.nds.nwram_dsp_slot(2, ((addr >> 15) & 0x7) as usize).map_or(0, |ptr| {
            let at = (addr & 0x7FFF) as usize;
            u16::from_le_bytes([ptr[at], ptr[at | 1]])
        })
    }

    pub fn data_write_a32(&mut self, addr: u32, val: u16) {
        let addr = addr << 1;
        if let Some(ptr) = self.nds.nwram_dsp_slot_mut(2, ((addr >> 15) & 0x7) as usize) {
            let at = (addr & 0x7FFF) as usize;
            ptr[at..][..2].copy_from_slice(&val.to_le_bytes());
        }
    }

    #[must_use]
    pub fn program_read(&self, addr: u32) -> u16 {
        let addr = addr << 1;
        self.nds.nwram_dsp_slot(1, ((addr >> 15) & 0x7) as usize).map_or(0, |ptr| {
            let at = (addr & 0x7FFF) as usize;
            u16::from_le_bytes([ptr[at], ptr[at | 1]])
        })
    }

    pub fn program_write(&mut self, addr: u32, val: u16) {
        let addr = addr << 1;
        if let Some(ptr) = self.nds.nwram_dsp_slot_mut(1, ((addr >> 15) & 0x7) as usize) {
            let at = (addr & 0x7FFF) as usize;
            ptr[at..][..2].copy_from_slice(&val.to_le_bytes());
        }
    }

    #[must_use]
    pub const fn get_semaphore(&self) -> u16 {
        self.semaphore_out
    }

    pub const fn set_semaphore(&mut self, val: u16) {
        self.semaphore_in |= val;
    }

    pub const fn clear_semaphore(&mut self, val: u16) {
        self.semaphore_out &= !val;
    }

    pub const fn mask_semaphore(&mut self, val: u16) {
        self.semaphore_mask = val;
    }

    pub fn set_semaphore_out(&mut self, val: u16) {
        self.semaphore_out |= val;
        if self.semaphore_out & !self.semaphore_mask != 0 {
            self.nds.dsp.irq_sem();
        }
    }

    /// `GetDataMemPointer`: pointer only valid within 32K page.
    #[must_use]
    pub fn get_data_mem_pointer(&self, addr: u32) -> DataPtr {
        let part = self.nds.nwram_dsp_part(2, ((addr >> 14) & 0x7) as usize)?;
        Some((usize::from(part) << 14).wrapping_add((addr & 0x3FFF) as usize))
    }

    /// `ptr[offset]`; what runs past bank C reads as 0.
    #[must_use]
    pub fn mem_read(&self, ptr: DataPtr, offset: usize) -> u16 {
        let Some(word) = ptr.map(|p| p.wrapping_add(offset)) else { return 0 };
        let bank = self.nds.dsi.nwram[2].bytes();
        match bank.get(word.wrapping_mul(2)..).and_then(|rest| rest.get(..2)) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    /// `ptr[offset] = val`; what runs past bank C goes nowhere.
    pub fn mem_write(&mut self, ptr: DataPtr, offset: usize, val: u16) {
        let Some(word) = ptr.map(|p| p.wrapping_add(offset)) else { return };
        let bank = self.nds.dsi.nwram[2].bytes_mut();
        if let Some(b) = bank.get_mut(word.wrapping_mul(2)..).and_then(|rest| rest.get_mut(..2)) {
            b.copy_from_slice(&val.to_le_bytes());
        }
    }

    pub fn start(&mut self) {
        // initialize pipe structure
        let pipe = self.get_data_mem_pointer(Self::PIPE_MONITOR_ADDR);
        let mut at = 0_usize;
        for i in 0..16_u16 {
            let fields = [
                (Self::PIPE_BUFFER_ADDR as u16).wrapping_add(0x100_u16.wrapping_mul(i)), // buffer address
                0x200, // length in bytes
                0,     // read pointer
                0,     // write pointer
                i,     // pipe index
            ];
            for field in fields {
                self.mem_write(pipe, at, field);
                at = at.wrapping_add(1);
            }
        }

        self.send_reply(0, 1);
        self.send_reply(1, 1);
        self.send_reply(2, 1);
        self.set_reply_read_callback(2, 1, 0);
    }

    #[must_use]
    pub fn load_pipe(&self, index: u8) -> DataPtr {
        self.get_data_mem_pointer(
            Self::PIPE_MONITOR_ADDR.wrapping_add(u32::from(index).wrapping_mul(5)),
        )
    }

    #[must_use]
    pub fn get_pipe_length(&self, pipe: DataPtr) -> u32 {
        let (p1, p2, p3) = (self.mem_read(pipe, 1), self.mem_read(pipe, 2), self.mem_read(pipe, 3));
        let rdptr = u32::from(p2 & 0x7FFF);
        let wrptr = u32::from(p3 & 0x7FFF);
        let ret = if (p2 ^ p3) & 0x8000 != 0 {
            let len = u32::from(p1);
            wrptr.wrapping_add(len).wrapping_sub(rdptr)
        } else {
            wrptr.wrapping_sub(rdptr)
        };

        if ret & 1 != 0 {
            error!("HUH? pipe length is odd? ({})", ret.cast_signed());
        }
        ret >> 1
    }

    pub fn read_pipe(&mut self, pipe: DataPtr, data: &mut [u16]) -> u32 {
        let pipebuf = self.get_data_mem_pointer(u32::from(self.mem_read(pipe, 0)));
        let pipelen = self.mem_read(pipe, 1) >> 1;
        let p2 = self.mem_read(pipe, 2);
        let mut rdptr = (p2 & 0x7FFF) >> 1;
        let mut rdphase = p2 & 0x8000;
        let wrptr = (self.mem_read(pipe, 3) & 0x7FFF) >> 1;

        let mut rdlen = 0_u32;
        for slot in data.iter_mut() {
            *slot = self.mem_read(pipebuf, usize::from(rdptr));
            rdptr = rdptr.wrapping_add(1);
            rdlen = rdlen.wrapping_add(1);
            if rdptr >= pipelen {
                rdptr = 0;
                rdphase ^= 0x8000;
            }
            if rdptr == wrptr {
                break;
            }
        }

        self.mem_write(pipe, 2, (rdptr << 1) | rdphase);
        let index = self.mem_read(pipe, 4);
        self.send_reply(2, index);
        self.set_semaphore_out(0x8000);

        rdlen
    }

    pub fn write_pipe(&mut self, pipe: DataPtr, data: &[u16]) -> u32 {
        let pipebuf = self.get_data_mem_pointer(u32::from(self.mem_read(pipe, 0)));
        let pipelen = self.mem_read(pipe, 1) >> 1;
        let rdptr = (self.mem_read(pipe, 2) & 0x7FFF) >> 1;
        let p3 = self.mem_read(pipe, 3);
        let mut wrptr = (p3 & 0x7FFF) >> 1;
        let mut wrphase = p3 & 0x8000;

        let mut wrlen = 0_u32;
        for &value in data {
            self.mem_write(pipebuf, usize::from(wrptr), value);
            wrptr = wrptr.wrapping_add(1);
            wrlen = wrlen.wrapping_add(1);
            if wrptr >= pipelen {
                wrptr = 0;
                wrphase ^= 0x8000;
            }
            if wrptr == rdptr {
                error!("DSP_HLE: PIPE {} IS FULL!!", self.mem_read(pipe, 4));
                break;
            }
        }

        self.mem_write(pipe, 3, (wrptr << 1) | wrphase);
        let index = self.mem_read(pipe, 4);
        self.send_reply(2, index);
        self.set_semaphore_out(0x8000);

        wrlen
    }

    // TODO: those could be accelerated eventually?
    // by providing a way to read/write blocks of memory in NDS
    // rather than having to decode the address for every word

    /// `ReadARM9Mem(&mem[offset], addr, len)`: `len` bytes.
    pub fn read_arm9_mem(&mut self, mem: DataPtr, mut offset: usize, mut addr: u32, mut len: u32) {
        if addr & 2 != 0 {
            let v = self.nds.arm9_read::<u16>(addr);
            self.mem_write(mem, offset, v);
            offset = offset.wrapping_add(1);
            addr = addr.wrapping_add(2);
            len = len.wrapping_sub(2);
        }
        while len >= 4 {
            let v = self.nds.arm9_read::<u32>(addr);
            self.mem_write(mem, offset, v as u16);
            self.mem_write(mem, offset.wrapping_add(1), (v >> 16) as u16);
            offset = offset.wrapping_add(2);
            addr = addr.wrapping_add(4);
            len = len.wrapping_sub(4);
        }
        if len != 0 {
            let v = self.nds.arm9_read::<u16>(addr);
            self.mem_write(mem, offset, v);
        }
    }

    /// `WriteARM9Mem(&mem[offset], addr, len)`: `len` bytes.
    pub fn write_arm9_mem(&mut self, mem: DataPtr, mut offset: usize, mut addr: u32, mut len: u32) {
        if addr & 2 != 0 {
            let v = self.mem_read(mem, offset);
            self.nds.arm9_write::<u16>(addr, v);
            offset = offset.wrapping_add(1);
            addr = addr.wrapping_add(2);
            len = len.wrapping_sub(2);
        }
        while len >= 4 {
            let v = u32::from(self.mem_read(mem, offset))
                | (u32::from(self.mem_read(mem, offset.wrapping_add(1))) << 16);
            self.nds.arm9_write::<u32>(addr, v);
            offset = offset.wrapping_add(2);
            addr = addr.wrapping_add(4);
            len = len.wrapping_sub(4);
        }
        if len != 0 {
            let v = self.mem_read(mem, offset);
            self.nds.arm9_write::<u16>(addr, v);
        }
    }

    fn try_start_audio_cmd(&mut self) {
        let pipe = self.load_pipe(5);
        let pipelen = self.get_pipe_length(pipe);
        if pipelen < 8 {
            return;
        }

        let mut cmdparams = [0_u16; 8];
        self.read_pipe(pipe, &mut cmdparams);
        let cmd = (u32::from(cmdparams[0]) << 16) | u32::from(cmdparams[1]);
        let addr = (u32::from(cmdparams[2]) << 16) | u32::from(cmdparams[3]);
        let len = (u32::from(cmdparams[4]) << 16) | u32::from(cmdparams[5]);

        let cmdtype = (cmd >> 12) & 0xF;
        let cmdaction = (cmd >> 8) & 0xF;
        if cmdtype == 1 && cmdaction == 1 {
            // play sound

            self.audio_out_halve = cmd & (1 << 1) != 0;
            self.audio_out_addr = addr;
            self.audio_out_length = len;
            self.audio_playing = true;

            if self.audio_out_fifo.is_empty() {
                self.audio_out_advance();
            }
        } else if cmdtype == 2 {
            if cmdaction == 1 {
                // start mic sampling

                self.mic_sampling = true;
                self.mic_in_fifo.clear();
                self.nds.mic.start(MicSource::DsiDsp);
            } else if cmdaction == 2 {
                // stop mic sampling

                self.nds.mic.stop(MicSource::DsiDsp);
                self.mic_sampling = false;
            }

            if cmdaction == 1 || cmdaction == 2 {
                // initialize mic buffer
                let micbuf = self.get_data_mem_pointer(Self::MIC_BUFFER_ADDR);
                self.mem_write(micbuf, 0, (Self::MIC_BUFFER_ADDR as u16).wrapping_add(3)); // pointer to mic buffer
                self.mem_write(micbuf, 1, 0x1000); // buffer length
                self.mem_write(micbuf, 2, 0); // write pointer
                for i in 0..0x1000_usize {
                    self.mem_write(micbuf, i.wrapping_add(3), 0);
                }
            }

            // send response to tell the ARM9 where the mic buffer is
            self.set_reply_read_callback(2, 3, cmd);
        }
    }

    fn audio_out_advance(&mut self) {
        while !self.audio_out_fifo.is_full() {
            let mut sample = self.nds.arm9_read::<u16>(self.audio_out_addr).cast_signed();

            // halve bit isn't supported by early AAC ucode
            if self.audio_out_halve && self.ucode_version != -1 {
                sample = sample.wrapping_add(sample >> 15);
                sample >>= 1;
            }

            // sounds are always mono, so each sample is duplicated to make it stereo
            self.audio_out_fifo.write(sample);
            self.audio_out_fifo.write(sample);

            self.audio_out_addr = self.audio_out_addr.wrapping_add(2);
            self.audio_out_length = self.audio_out_length.wrapping_sub(1);
            if self.audio_out_length == 0 {
                self.audio_playing = false;

                // send completion message
                self.set_reply_read_callback(2, 2, self.audio_out_length);

                break;
            }
        }
    }

    fn mic_in_advance(&mut self) {
        let micbuf = self.get_data_mem_pointer(Self::MIC_BUFFER_ADDR);
        let buflen = self.mem_read(micbuf, 1);
        let mut wrpos = self.mem_read(micbuf, 2);
        // micdata = &micbuf[3]

        while !self.mic_in_fifo.is_empty() {
            // mic input is written to a circular buffer in DSP RAM

            let val = self.mic_in_fifo.read();
            self.mem_write(
                micbuf,
                usize::from(wrpos & 0x3FFF).wrapping_add(3),
                val.cast_unsigned(),
            );

            wrpos = wrpos.wrapping_add(1);
            if wrpos >= buflen {
                wrpos = 0;
            }
        }

        self.mem_write(micbuf, 2, wrpos);
    }

    pub fn sample_clock(&mut self, output: &mut [i16; 2], input: i16) {
        if self.mic_sampling && !self.mic_in_fifo.is_full() {
            self.mic_in_fifo.write(input);
            if self.mic_in_fifo.is_full() {
                self.mic_in_advance();
            }
        }

        if self.audio_out_fifo.is_empty() && self.audio_playing {
            self.audio_out_advance();
        }

        if self.audio_out_fifo.is_empty() {
            *output = [0; 2];
        } else {
            output[0] = self.audio_out_fifo.read();
            output[1] = self.audio_out_fifo.read();
        }
    }
}

/// `VarArray` over an array of `bool`, a byte each.
fn bool_array(file: &mut Savestate, data: &mut [bool; 3]) {
    let mut bytes = data.map(u8::from);
    file.var_array(&mut bytes);
    *data = bytes.map(|b| b != 0);
}

/// The [`crate::dsi_dsp::DspInterface`] methods a microcode takes from its
/// [`UcodeBase`] unchanged; the microcode writes `reset`, `do_savestate`,
/// `send_data` and `finish_cmd`.
macro_rules! forward_to_ucode_base {
    () => {
        fn get_id(&self) -> u32 {
            self.base.get_id()
        }
        fn send_data_is_empty(&self, index: u8) -> bool {
            self.base.send_data_is_empty(index)
        }
        fn recv_data_is_ready(&self, index: u8) -> bool {
            self.base.recv_data_is_ready(index)
        }
        fn recv_data(&mut self, index: u8) -> u16 {
            self.base.recv_data(index)
        }
        fn set_semaphore(&mut self, value: u16) {
            self.base.set_semaphore(value);
        }
        fn clear_semaphore(&mut self, value: u16) {
            self.base.clear_semaphore(value);
        }
        fn mask_semaphore(&mut self, value: u16) {
            self.base.mask_semaphore(value);
        }
        fn get_semaphore(&self) -> u16 {
            self.base.get_semaphore()
        }
        fn program_read(&self, address: u32) -> u16 {
            self.base.program_read(address)
        }
        fn program_write(&mut self, address: u32, value: u16) {
            self.base.program_write(address, value);
        }
        fn data_read_a32(&self, address: u32) -> u16 {
            self.base.data_read_a32(address)
        }
        fn data_write_a32(&mut self, address: u32, value: u16) {
            self.base.data_write_a32(address, value);
        }
        fn mmio_read(&mut self, _address: u16) -> u16 {
            0
        }
        fn mmio_write(&mut self, _address: u16, _value: u16) {}
        fn dma_chan0_get_src_high(&mut self) -> u16 {
            self.base.dma_chan0_get_src_high()
        }
        fn dma_chan0_get_dst_high(&mut self) -> u16 {
            self.base.dma_chan0_get_dst_high()
        }
        fn ahbm_get_unit_size(&self, _i: u16) -> u16 {
            0
        }
        fn ahbm_get_direction(&self, _i: u16) -> u16 {
            0
        }
        fn ahbm_get_dma_channel(&self, _i: u16) -> u16 {
            0
        }
        fn ahbm_read16(&mut self, _addr: u32) -> u16 {
            0
        }
        fn ahbm_write16(&mut self, _addr: u32, _value: u16) {}
        fn ahbm_read32(&mut self, _addr: u32) -> u16 {
            0
        }
        fn ahbm_write32(&mut self, _addr: u32, _value: u32) {}
        fn start(&mut self) {
            self.base.start();
        }
        fn sample_clock(&mut self, output: &mut [i16; 2], input: i16) {
            self.base.sample_clock(output, input);
        }
    };
}
pub(crate) use forward_to_ucode_base;
