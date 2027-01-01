//! `DSi_DSP.h`, `DSi_DSP.cpp`: the DSi's Teak DSP as the ARM9 sees it, its
//! `DSP_*` registers at 0x040043xx, and the core behind them: Teakra, the
//! emulated DSP, or one of the high-level stand-ins for the microcodes
//! games load.

use crate::{
    crc32::crc32,
    dsp_hle::{aac_ucode::AacUcode, g711_ucode::G711Ucode, graphics_ucode::GraphicsUcode},
    fifo::Fifo,
    logging::info,
    nds::{EVENT_DSI_DSP, EVENT_DSI_DSP_HLE, IRQ_DSI_DSP, NdsPtr},
    savestate::Savestate,
    teakra::{self, Teakra},
};

/// `DSPInterface`: what `DSi_DSP` needs from the core behind it.
pub trait DspInterface {
    fn reset(&mut self);
    fn do_savestate(&mut self, file: &mut Savestate);

    fn get_id(&self) -> u32;

    // APBP Data
    fn send_data_is_empty(&self, index: u8) -> bool;
    fn send_data(&mut self, index: u8, value: u16);
    fn recv_data_is_ready(&self, index: u8) -> bool;
    fn recv_data(&mut self, index: u8) -> u16;

    // APBP Semaphore
    fn set_semaphore(&mut self, value: u16);
    fn clear_semaphore(&mut self, value: u16);
    fn mask_semaphore(&mut self, value: u16);
    fn get_semaphore(&self) -> u16;

    // for implementing DSP_PDATA/PADR DMA transfers
    fn program_read(&self, address: u32) -> u16;
    fn program_write(&mut self, address: u32, value: u16);
    fn data_read_a32(&self, address: u32) -> u16;
    fn data_write_a32(&mut self, address: u32, value: u16);
    fn mmio_read(&mut self, address: u16) -> u16;
    fn mmio_write(&mut self, address: u16, value: u16);

    // DSP_PADR is only 16-bit, so this is where the DMA interface gets the
    // upper 16-bits from
    fn dma_chan0_get_src_high(&mut self) -> u16;
    fn dma_chan0_get_dst_high(&mut self) -> u16;

    fn ahbm_get_unit_size(&self, i: u16) -> u16;
    fn ahbm_get_direction(&self, i: u16) -> u16;
    fn ahbm_get_dma_channel(&self, i: u16) -> u16;
    // we need these as AHBM does some weird stuff on unaligned accesses internally
    fn ahbm_read16(&mut self, addr: u32) -> u16;
    fn ahbm_write16(&mut self, addr: u32, value: u16);
    fn ahbm_read32(&mut self, addr: u32) -> u16;
    fn ahbm_write32(&mut self, addr: u32, value: u32);

    // core
    fn start(&mut self) {}
    fn run(&mut self, _cycle: u32) {}

    fn sample_clock(&mut self, output: &mut [i16; 2], input: i16);

    /// The microcodes' `FinishCmd`, which each registers for
    /// `Event_DSi_DSPHLE`; here the event calls it on whichever core there
    /// is.
    fn finish_cmd(&mut self, _param: u32) {}
}

/// `DSi_DSP::DataMemoryOffset`, from Teakra's `memory_interface.h`.
///
/// NOTE: ^ IS IN DSP WORDS, NOT IN BYTES!
pub const DATA_MEMORY_OFFSET: u32 = 0x20000;

/// The microcode classes of `DSP_HLE::UcodeBase`, the high half of their
/// savestate ID.
pub const UCODE_CLASS_AAC: u32 = 0;
pub const UCODE_CLASS_GRAPHICS: u32 = 1;
pub const UCODE_CLASS_G711: u32 = 2;

/// `DSi_DSP`
pub struct DsiDsp {
    nds: NdsPtr,

    dsp_hle: bool,
    dsp_core: Option<Box<dyn DspInterface>>,

    scfg_rst: bool,

    dsp_padr: u16,
    dsp_pcfg: u16,
    dsp_psts: u16,
    dsp_psem: u16,
    dsp_pmask: u16,
    dsp_pclear: u16,
    dsp_cmd: [u16; 3],
    dsp_rep: [u16; 3],

    dsp_timestamp: u64,

    pdata_read_fifo: Fifo<u16, 16>,
    pdata_dma_len: i32,
}

impl DsiDsp {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            dsp_hle: false,
            dsp_core: None,
            scfg_rst: false,
            dsp_padr: 0,
            dsp_pcfg: 0,
            dsp_psts: 0,
            dsp_psem: 0,
            dsp_pmask: 0,
            dsp_pclear: 0,
            dsp_cmd: [0; 3],
            dsp_rep: [0; 3],
            dsp_timestamp: 0,
            pdata_read_fifo: Fifo::default(),
            pdata_dma_len: 0,
        }
    }

    pub(crate) fn register_events(nds: &mut crate::nds::Nds) {
        nds.register_event_funcs(EVENT_DSI_DSP, &[|nds, param| nds.dsp.dsp_catch_up_u32(param)]);
        nds.register_event_funcs(
            EVENT_DSI_DSP_HLE,
            &[|nds, param| {
                if let Some(core) = &mut nds.dsp.dsp_core {
                    core.finish_cmd(param);
                }
            }],
        );
    }

    pub fn reset(&mut self) {
        self.dsp_timestamp = 0;
        self.dsp_padr = 0;
        self.dsp_pcfg = 0;
        self.dsp_psts = 0;
        self.dsp_psem = 0;
        self.dsp_pmask = 0xff;
        self.dsp_pclear = 0;
        self.dsp_cmd = [0; 3];
        self.dsp_rep = [0; 3];
        self.pdata_dma_len = 0;

        self.pdata_read_fifo.clear();

        if self.dsp_hle {
            self.stop_dsp();
        } else if let Some(core) = &mut self.dsp_core {
            core.reset();
        }

        self.nds.cancel_event(EVENT_DSI_DSP);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"DSPi");

        self.pdata_read_fifo.do_savestate(file);

        file.var(&mut self.dsp_timestamp);
        file.var(&mut self.pdata_dma_len);

        file.var(&mut self.dsp_padr);
        file.var(&mut self.dsp_pcfg);
        file.var(&mut self.dsp_psts);
        file.var(&mut self.dsp_psem);
        file.var(&mut self.dsp_pmask);
        file.var(&mut self.dsp_pclear);
        file.var(&mut self.dsp_cmd[0]);
        file.var(&mut self.dsp_cmd[1]);
        file.var(&mut self.dsp_cmd[2]);
        file.var(&mut self.dsp_rep[0]);
        file.var(&mut self.dsp_rep[1]);
        file.var(&mut self.dsp_rep[2]);
        let mut rst = u8::from(self.scfg_rst);
        file.var(&mut rst);
        self.scfg_rst = rst != 0;

        if self.dsp_hle {
            // for DSP HLE, handle the specific core as needed
            if file.saving() {
                let mut id = self.dsp_core.as_ref().map_or(0xFFFF_FFFF, |core| core.get_id());
                file.var(&mut id);
            } else {
                let mut id = 0_u32;
                file.var(&mut id);

                self.stop_dsp();
                if id == teakra::ID {
                    self.start_dsp_lle();
                } else {
                    let uclass = id >> 16;
                    let uver = i32::from((id & 0xFFFF) as u16 as i16);
                    self.dsp_core = self.new_hle_ucode(uclass, uver);
                }
            }
        }

        if let Some(core) = &mut self.dsp_core {
            core.do_savestate(file);
        }
    }

    #[must_use]
    pub const fn get_dsp_hle(&self) -> bool {
        self.dsp_hle
    }

    pub fn set_dsp_hle(&mut self, hle: bool) {
        self.stop_dsp();
        self.dsp_hle = hle;
        if !self.dsp_hle {
            self.start_dsp_lle();
        }
    }

    /// The `DSP_HLE` stand-in of class `uclass`, version `uver`.
    fn new_hle_ucode(&self, uclass: u32, uver: i32) -> Option<Box<dyn DspInterface>> {
        Some(match uclass {
            UCODE_CLASS_AAC => Box::new(AacUcode::new(self.nds, uver)),
            UCODE_CLASS_G711 => Box::new(G711Ucode::new(self.nds, uver)),
            UCODE_CLASS_GRAPHICS => Box::new(GraphicsUcode::new(self.nds, uver)),
            _ => return None,
        })
    }

    pub fn start_dsp_hle(&mut self) {
        let mut crc = 0;

        // Hash NWRAM B, which contains the DSP program
        // The hash should be in the DSP's memory view
        for slot in 0..8 {
            crc = match self.nds.nwram_dsp_slot(1, slot) {
                Some(ptr) => crc32(ptr, crc),
                // a slot nothing is mapped to hashes as what a null pointer reads
                None => crc32(&[0; 0x8000], crc),
            };
        }

        info!("DSP_HLE: CRC = {crc:08X}");

        let ucode = match crc {
            0x7867_C94B => Some((UCODE_CLASS_AAC, -1)), // DSi sound app AAC ucode
            0x0CAF_EF48 => Some((UCODE_CLASS_AAC, 0x00)), // AAC SDK ucode v0
            0xEF51_74AA => Some((UCODE_CLASS_AAC, 0x01)), // AAC SDK ucode v0 patch
            0x1D32_0185 => Some((UCODE_CLASS_AAC, 0x20)), // AAC SDK ucode v2
            0xAE11_D2FB => Some((UCODE_CLASS_AAC, 0x40)), // AAC SDK ucode v4
            0xFAA1_B612 => Some((UCODE_CLASS_G711, 0x00)), // G711 SDK ucode v0
            0x7EEE_19FE => Some((UCODE_CLASS_G711, 0x10)), // G711 SDK ucode v1
            0x6056_C6FF => Some((UCODE_CLASS_G711, 0x20)), // G711 SDK ucode v2
            0x2C28_1DAE => Some((UCODE_CLASS_G711, 0x30)), // G711 SDK ucode v3
            0x2A1D_7F94 => Some((UCODE_CLASS_G711, 0x40)), // G711 SDK ucode v4
            0x4EBE_B519 => Some((UCODE_CLASS_G711, 0x50)), // G711 SDK ucode v5
            0xCD2A_8B1B => Some((UCODE_CLASS_GRAPHICS, 0x00)), // Graphics SDK ucode v0
            0x7323_B75B => Some((UCODE_CLASS_GRAPHICS, 0x10)), // Graphics SDK ucode v1
            0xBD4B_63B6 => Some((UCODE_CLASS_GRAPHICS, 0x11)), // Graphics SDK ucode v1 patch
            0x448B_B6A2 => Some((UCODE_CLASS_GRAPHICS, 0x20)), // Graphics SDK ucode v2
            0x63CA_EC33 => Some((UCODE_CLASS_GRAPHICS, 0x30)), // Graphics SDK ucode v3
            0x1451_EB84 => Some((UCODE_CLASS_GRAPHICS, 0x40)), // Graphics SDK ucode v4
            0x2C97_4FC8 => Some((UCODE_CLASS_GRAPHICS, 0x50)), // Graphics SDK ucode v5
            _ => None,
        };
        match ucode.and_then(|(uclass, uver)| self.new_hle_ucode(uclass, uver)) {
            Some(core) => self.dsp_core = Some(core),
            None => {
                info!("DSP_HLE: unknown ucode, falling back to Teakra");
                self.start_dsp_lle();
            }
        }

        if let Some(core) = &mut self.dsp_core {
            core.reset();
            core.start();
        }
    }

    pub fn stop_dsp(&mut self) {
        // a microcode's destructor cancels its event
        if let Some(core) = self.dsp_core.take()
            && core.get_id() != teakra::ID
        {
            self.nds.cancel_event(EVENT_DSI_DSP_HLE);
        }
    }

    pub fn start_dsp_lle(&mut self) {
        // The reply, semaphore, shared memory, AHBM and microphone callbacks
        // are what Teakra calls through its console pointer.
        self.dsp_core = Some(Teakra::new(self.nds));
    }

    /// `IrqRep0` to `IrqRep2`.
    pub fn irq_rep(&mut self, channel: usize) {
        let bit = match channel {
            0 => 1 << 9,
            1 => 1 << 10,
            _ => 1 << 11,
        };
        if self.dsp_pcfg & bit != 0 {
            self.nds.set_irq(0, IRQ_DSI_DSP);
        }
    }

    pub fn irq_sem(&mut self) {
        self.dsp_psts |= 1 << 9;
        // apparently these are always fired?
        self.nds.set_irq(0, IRQ_DSI_DSP);
    }

    #[must_use]
    pub fn dsp_read16(&self, addr: u32) -> u16 {
        let bank = if addr & 0x40000 == 0 { 1 } else { 2 };
        self.nds.nwram_dsp_slot(bank, ((addr >> 15) & 0x7) as usize).map_or(0, |ptr| {
            let at = (addr & 0x7FFF) as usize;
            u16::from_le_bytes([ptr[at], ptr[at | 1]])
        })
    }

    pub fn dsp_write16(&mut self, addr: u32, val: u16) {
        // TODO: does the rule for overlapping NWRAM slots also apply to the DSP side?
        let bank = if addr & 0x40000 == 0 { 1 } else { 2 };
        if let Some(ptr) = self.nds.nwram_dsp_slot_mut(bank, ((addr >> 15) & 0x7) as usize) {
            let at = (addr & 0x7FFF) as usize;
            ptr[at..][..2].copy_from_slice(&val.to_le_bytes());
        }
    }

    pub fn sample_clock(&mut self, output: &mut [i16; 2], input: i16) {
        if let Some(core) = &mut self.dsp_core {
            core.sample_clock(output, input);
        } else {
            *output = [0; 2];
        }
    }

    /// `IsRstReleased`: `SCFG_RST` bit 0.
    #[must_use]
    pub const fn is_rst_released(&self) -> bool {
        self.scfg_rst
    }

    pub fn set_rst_line(&mut self, release: bool) {
        self.scfg_rst = release;
        self.reset();
        self.dsp_timestamp = self.nds.arm9_timestamp; // only start now!
    }

    fn is_dsp_core_enabled(&self) -> bool {
        (self.nds.dsi.scfg_clock9 & (1 << 1)) != 0
            && self.scfg_rst
            && (self.dsp_pcfg & (1 << 0)) == 0
    }

    #[expect(dead_code, reason = "the original declares it and never calls it")]
    fn is_dsp_io_enabled(&self) -> bool {
        (self.nds.dsi.scfg_clock9 & (1 << 1)) != 0 && self.scfg_rst
    }

    fn get_psts(&self) -> u16 {
        let mut r = self.dsp_psts & (1 << 9); // this is the only sticky bit
        //r &= ~((1<<2)|(1<<7)); // we support instant resets and wrfifo xfers
        r |= 1 << 8; // write fifo is always empty (inf. speed)

        if self.pdata_read_fifo.is_full() {
            r |= 1 << 5;
        }
        if !self.pdata_read_fifo.is_empty() {
            r |= (1 << 6) | (1 << 0);
        }

        if let Some(core) = &self.dsp_core {
            if !core.send_data_is_empty(0) {
                r |= 1 << 13;
            }
            if !core.send_data_is_empty(1) {
                r |= 1 << 14;
            }
            if !core.send_data_is_empty(2) {
                r |= 1 << 15;
            }
            if core.recv_data_is_ready(0) {
                r |= 1 << 10;
            }
            if core.recv_data_is_ready(1) {
                r |= 1 << 11;
            }
            if core.recv_data_is_ready(2) {
                r |= 1 << 12;
            }
        }

        r
    }

    fn pdata_dma_write(&mut self, wrval: u16) {
        let mut addr = u32::from(self.dsp_padr);

        let mut nds = self.nds;
        if let Some(core) = &mut self.dsp_core {
            match self.dsp_pcfg & (7 << 12) {
                // memory region select
                0x0000 => {
                    // data
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    core.data_write_a32(addr, wrval);
                }
                0x1000 => {
                    // mmio
                    core.mmio_write((addr & 0x7FF) as u16, wrval);
                }
                0x5000 => {
                    // program
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    core.program_write(addr, wrval);
                }
                0x7000 => {
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    // only do stuff when AHBM is configured correctly
                    if core.ahbm_get_dma_channel(0) == 0 && core.ahbm_get_direction(0) == 1
                    /*W*/
                    {
                        match core.ahbm_get_unit_size(0) {
                            0 => nds.arm9_write::<u8>(addr, wrval as u8), /* 8bit */
                            1 => core.ahbm_write16(addr, wrval),          /* 16 b */
                            // does it work like this, or should it first buffer two u16's
                            // until it has enough data to write to the actual destination?
                            // -> this seems to be correct behavior!
                            2 => core.ahbm_write32(addr, u32::from(wrval)), /* 32 b */
                            _ => {}
                        }
                    }
                }
                _ => return,
            }
        }

        if self.dsp_pcfg & (1 << 1) != 0 {
            // auto-increment
            self.dsp_padr = self.dsp_padr.wrapping_add(1); // overflows and stays within a 64k 'page' // TODO: is this +1 or +2?
        }

        self.nds.set_irq(0, IRQ_DSI_DSP); // wrfifo empty
    }

    // TODO: FIFO interrupts! (rd full, nonempty)
    fn pdata_dma_read(&mut self) -> u16 {
        let mut r = 0;
        let mut addr = u32::from(self.dsp_padr);

        let mut nds = self.nds;
        if let Some(core) = &mut self.dsp_core {
            match self.dsp_pcfg & (7 << 12) {
                // memory region select
                0x0000 => {
                    // data
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    r = core.data_read_a32(addr);
                }
                0x1000 => {
                    // mmio
                    r = core.mmio_read((addr & 0x7FF) as u16);
                }
                0x5000 => {
                    // program
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    r = core.program_read(addr);
                }
                0x7000 => {
                    addr |= u32::from(core.dma_chan0_get_dst_high()) << 16;
                    // only do stuff when AHBM is configured correctly
                    if core.ahbm_get_dma_channel(0) == 0 && core.ahbm_get_direction(0) == 0
                    /*R*/
                    {
                        match core.ahbm_get_unit_size(0) {
                            0 => r = u16::from(nds.arm9_read::<u8>(addr)), /* 8bit */
                            1 => r = core.ahbm_read16(addr),               /* 16 b */
                            2 => r = core.ahbm_read32(addr),               /* 32 b */
                            _ => {}
                        }
                    }
                }
                _ => return r,
            }
        }

        if self.dsp_pcfg & (1 << 1) != 0 {
            // auto-increment
            self.dsp_padr = self.dsp_padr.wrapping_add(1); // overflows and stays within a 64k 'page' // TODO: is this +1 or +2?
        }

        r
    }

    fn pdata_dma_fetch(&mut self) {
        if self.pdata_dma_len == 0 {
            return;
        }

        let value = self.pdata_dma_read();
        self.pdata_read_fifo.write(value);

        if self.pdata_dma_len > 0 {
            self.pdata_dma_len = self.pdata_dma_len.wrapping_sub(1);
        }
    }

    fn pdata_dma_start(&mut self) {
        self.pdata_dma_len = match (self.dsp_pcfg & (3 << 2)) >> 2 {
            0 => 1,
            1 => 8,
            2 => 16,
            _ => -1,
        };

        // fill a single fifo
        let amt = if self.pdata_dma_len < 0 { 16 } else { self.pdata_dma_len };
        for _ in 0..amt {
            self.pdata_dma_fetch();
        }

        self.nds.set_irq(0, IRQ_DSI_DSP);
    }

    fn pdata_dma_cancel(&mut self) {
        self.pdata_dma_len = 0;
        self.pdata_read_fifo.clear();
    }

    fn pdata_dma_read_mmio(&mut self) -> u16 {
        let mut ret = 0; // TODO: is this actually 0, or just open bus?

        if !self.pdata_read_fifo.is_empty() {
            ret = self.pdata_read_fifo.read();
        }

        // aha, there's more to come
        if self.pdata_dma_len != 0 {
            let mut left = 16_i32.wrapping_sub(self.pdata_read_fifo.level() as i32);
            if self.pdata_dma_len > 0 && self.pdata_dma_len < left {
                left = self.pdata_dma_len;
            }

            for _ in 0..left {
                self.pdata_dma_fetch();
            }
        }

        // TODO only trigger IRQ if enabled!!
        if !self.pdata_read_fifo.is_empty() || self.pdata_read_fifo.is_full() {
            self.nds.set_irq(0, IRQ_DSI_DSP);
        }

        ret
    }

    pub fn read8(&mut self, addr: u32) -> u8 {
        self.dsp_catch_up();

        let addr = addr & 0x3F; // mirroring wheee

        // ports are a bit weird, 16-bit regs in 32-bit spaces
        match addr {
            // no 8-bit PDATA read
            // no DSP_PADR read
            0x08 => (self.dsp_pcfg & 0xFF) as u8,
            0x09 => (self.dsp_pcfg >> 8) as u8,
            0x0C => (self.get_psts() & 0xFF) as u8,
            0x0D => (self.get_psts() >> 8) as u8,
            0x10 => (self.dsp_psem & 0xFF) as u8,
            0x11 => (self.dsp_psem >> 8) as u8,
            0x14 => (self.dsp_pmask & 0xFF) as u8,
            0x15 => (self.dsp_pmask >> 8) as u8,
            // no DSP_PCLEAR read
            0x1C => self.dsp_core.as_ref().map_or(0, |core| (core.get_semaphore() & 0xFF) as u8), // SEM
            0x1D => self.dsp_core.as_ref().map_or(0, |core| (core.get_semaphore() >> 8) as u8),
            _ => 0,
        }
    }

    pub fn read16(&mut self, addr: u32) -> u16 {
        self.dsp_catch_up();

        let addr = addr & 0x3E; // mirroring wheee

        // ports are a bit weird, 16-bit regs in 32-bit spaces
        match addr {
            0x00 => self.pdata_dma_read_mmio(),
            // no DSP_PADR read
            0x08 => self.dsp_pcfg,
            0x0C => self.get_psts(),
            0x10 => self.dsp_psem,
            0x14 => self.dsp_pmask,
            // no DSP_PCLEAR read
            0x1C => self.dsp_core.as_ref().map_or(0, |core| core.get_semaphore()), // SEM
            0x20 => self.dsp_cmd[0],
            0x28 => self.dsp_cmd[1],
            0x30 => self.dsp_cmd[2],

            0x24 => self.dsp_core.as_mut().map_or(0, |core| core.recv_data(0)),
            0x2C => self.dsp_core.as_mut().map_or(0, |core| core.recv_data(1)),
            0x34 => self.dsp_core.as_mut().map_or(0, |core| core.recv_data(2)),
            _ => 0,
        }
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        let addr = addr & 0x3C;
        u32::from(self.read16(addr)) // *shrug* (doesn't do anything unintended due to the
        // 4byte spacing between regs while they're all 16bit)
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        self.dsp_catch_up();

        let addr = addr & 0x3F;
        match addr {
            // no 8-bit PDATA or PADR writes
            0x08 => self.dsp_pcfg = (self.dsp_pcfg & 0xFF00) | u16::from(val),
            0x09 => self.dsp_pcfg = (self.dsp_pcfg & 0x00FF) | (u16::from(val) << 8),
            // no PSTS writes
            // no 8-bit semaphore writes
            // no 8-bit CMDx writes
            // no REPx writes
            _ => {}
        }
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        self.dsp_catch_up();

        let addr = addr & 0x3E;
        match addr {
            0x00 => self.pdata_dma_write(val),
            0x04 => self.dsp_padr = val,

            0x08 => {
                if (self.dsp_pcfg & (1 << 0)) != 0 && (val & (1 << 0)) == 0 {
                    if self.dsp_hle {
                        self.start_dsp_hle();
                    }
                } else if (self.dsp_pcfg & (1 << 0)) == 0 && (val & (1 << 0)) != 0 {
                    if self.dsp_hle {
                        self.stop_dsp();
                    } else if let Some(core) = &mut self.dsp_core {
                        core.reset();
                    }
                }
                self.dsp_pcfg = val;
                if self.dsp_pcfg & (1 << 4) != 0 {
                    self.pdata_dma_start();
                } else {
                    self.pdata_dma_cancel();
                }
            }
            // no PSTS writes
            0x10 => {
                self.dsp_psem = val;
                if let Some(core) = &mut self.dsp_core {
                    core.set_semaphore(val);
                }
            }
            0x14 => {
                self.dsp_pmask = val;
                if let Some(core) = &mut self.dsp_core {
                    core.mask_semaphore(val);
                }
            }
            0x18 => {
                // PCLEAR
                if let Some(core) = &mut self.dsp_core {
                    core.clear_semaphore(val);
                    if core.get_semaphore() == 0 {
                        self.dsp_psts &= !(1 << 9);
                    }
                } else {
                    self.dsp_psts &= !(1 << 9);
                }
            }
            // SEM not writable
            0x20 | 0x28 | 0x30 => {
                // CMD0 to CMD2
                let index = (addr.wrapping_sub(0x20) >> 3) as u8;
                self.dsp_cmd[usize::from(index)] = val;
                if let Some(core) = &mut self.dsp_core {
                    core.send_data(index, val);
                }
            }
            // no REPx writes
            _ => {}
        }
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        let addr = addr & 0x3C;
        self.write16(addr, (val & 0xFFFF) as u16);
    }

    fn dsp_catch_up(&mut self) -> bool {
        if !self.is_dsp_core_enabled() {
            // nothing to do, but advance the current time so that we don't do an
            // unreasonable amount of cycles when rst is released
            if self.dsp_timestamp < self.nds.arm9_timestamp {
                self.dsp_timestamp = self.nds.arm9_timestamp;
            }

            return false;
        }

        let curtime = self.nds.arm9_timestamp;

        if self.dsp_timestamp >= curtime {
            return true; // ummmm?!
        }

        let mut backlog = curtime.wrapping_sub(self.dsp_timestamp);

        while backlog & (1 << 32) != 0 {
            // god I hope this never happens
            self.run((backlog & ((1 << 32) - 1)) as u32);
            backlog = curtime.wrapping_sub(self.dsp_timestamp);
        }
        self.run(backlog as u32);

        true
    }

    pub fn dsp_catch_up_u32(&mut self, _: u32) {
        self.dsp_catch_up();
    }

    pub fn run(&mut self, cycles: u32) {
        if !self.is_dsp_core_enabled() {
            self.dsp_timestamp = self.dsp_timestamp.wrapping_add(u64::from(cycles));
            return;
        }

        if let Some(core) = &mut self.dsp_core {
            core.run(cycles);
        }

        self.dsp_timestamp = self.dsp_timestamp.wrapping_add(u64::from(cycles));

        self.nds.cancel_event(EVENT_DSI_DSP);
        self.nds.schedule_event(EVENT_DSI_DSP, false, 4096, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dsp_hle::ucode_base::UcodeBase,
        mem::{ARM7_BIOS_SIZE, ARM9_BIOS_SIZE},
        nds::Nds,
        platform::NullPlatform,
    };

    /// A DSi after a reset whose DSP sees all of NWRAM B and C, part `i` in
    /// its slot `i`.
    fn dsi_with_dsp_memory() -> Box<Nds> {
        let mut nds = Nds::new(1, Box::new(NullPlatform));
        nds.set_arm9_bios(&[0; ARM9_BIOS_SIZE]);
        nds.set_arm7_bios(&[0; ARM7_BIOS_SIZE]);
        nds.reset();
        for i in 0..8_u8 {
            nds.map_nwram_b(u32::from(i), 0x80 | (i << 2) | 2);
            nds.map_nwram_c(u32::from(i), 0x80 | (i << 2) | 2);
        }
        nds
    }

    #[test]
    fn the_dsp_reads_and_writes_its_nwram_slots() {
        let mut nds = dsi_with_dsp_memory();
        nds.dsp.dsp_write16(0x4_0010, 0xBEEF); // data, bank C
        assert_eq!(nds.dsi.nwram[2].bytes()[0x10..0x12], [0xEF, 0xBE]);
        assert_eq!(nds.dsp.dsp_read16(0x4_0010), 0xBEEF);
        nds.dsp.dsp_write16(0x0_8002, 0x1234); // program, bank B part 1
        assert_eq!(nds.dsi.nwram[1].bytes()[0x8002..0x8004], [0x34, 0x12]);
    }

    #[test]
    fn g711_ucode_decodes_a_law_through_its_pipes() {
        let mut nds = dsi_with_dsp_memory();
        let ptr = nds.test_ptr();
        nds.dsp.dsp_hle = true;
        nds.dsp.dsp_core = Some(Box::new(G711Ucode::new(ptr, 0x00)));
        let core = nds.dsp.dsp_core.as_mut().unwrap();
        core.reset();
        core.start();

        // the three sync replies, then the pipe monitor's address
        for (reg, index) in [(0x24, 0), (0x2C, 1)] {
            assert!(nds.dsp.dsp_core.as_ref().unwrap().recv_data_is_ready(index));
            assert_eq!(nds.dsp.read16(reg), 1);
        }
        assert_eq!(nds.dsp.read16(0x34), 1);
        assert_eq!(nds.dsp.read16(0x34), UcodeBase::PIPE_MONITOR_ADDR as u16);
        assert_eq!(nds.dsp.read16(0x1C), 0x8000, "the pipe semaphore");

        // two A-law bytes in main RAM
        nds.arm9_write::<u8>(0x0200_0000, 0x55);
        nds.arm9_write::<u8>(0x0200_0001, 0xD5);

        // the command in pipe 7: decode A-law, 2 samples
        let pipe7 = UcodeBase::PIPE_MONITOR_ADDR + 7 * 5;
        let buffer = UcodeBase::PIPE_BUFFER_ADDR + 0x700;
        let params = [0x0000, 0x0001, 0x0200, 0x0000, 0x0200, 0x1000, 0x0000, 0x0002];
        for (i, &word) in params.iter().enumerate() {
            nds.dsp.dsp_core.as_mut().unwrap().data_write_a32(buffer + i as u32, word);
        }
        nds.dsp.dsp_core.as_mut().unwrap().data_write_a32(pipe7 + 3, 16); // write pointer, bytes

        nds.dsp.write16(0x30, 7); // CMD2: pipe 7 was written
        assert_eq!(nds.dsp.read16(0x34), 7, "the pipe that was read");
        nds.dsp.dsp_core.as_mut().unwrap().finish_cmd(0);

        assert_eq!(nds.arm9_read::<u16>(0x0200_1000), 8);
        assert_eq!(nds.arm9_read::<u16>(0x0200_1002).cast_signed(), -8);
        assert_eq!(nds.dsp.read16(0x34), 6, "the reply pipe was written");
    }
}
