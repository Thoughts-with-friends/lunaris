//! `DSi_SD.cpp`: the DSi's SD/MMC host controllers (`DSi_SDHost`), one for the
//! SD card slot and the NAND (0x04004800), one for the SDIO wifi (0x04004A00),
//! and the storage devices behind them (`DSi_MMCStorage`).

use std::io::{Read, Seek, SeekFrom, Write};

use crate::{
    dsi_nand::NandImage,
    dsi_nwifi::DsiNWifi,
    fat_storage::FatStorage,
    fifo::Fifo,
    logging::{debug, error, warn},
    nds::{
        EVENT_DSI_NWIFI, EVENT_DSI_SDIO_TRANSFER, EVENT_DSI_SDMMC_TRANSFER, IRQ2_DSI_SD_DATA1,
        IRQ2_DSI_SDIO, IRQ2_DSI_SDIO_DATA1, IRQ2_DSI_SDMMC, Nds, NdsPtr,
    },
    nds_cart::sd::SdCard,
    savestate::Savestate,
};

// observed IRQ behavior during transfers
//
// during reads:
// * bit23 is cleared during the first block, always set otherwise. weird
// * bit24 (RXRDY) gets set when the FIFO is full
//
// during reads with FIFO32:
// * FIFO16 drains directly into FIFO32
// * when bit24 is set, FIFO32 is already full (with contents from the other FIFO)
// * reading from an empty FIFO just wraps around (and sets bit21)
// * FIFO32 starts filling when bit24 would be set?
//
//
// TX:
// * when sending command, if current FIFO full
// * upon ContinueTransfer(), if current FIFO full
// * -> upon DataTX() if current FIFO full
// * when filling FIFO

pub const MMC_DEFAULT_BLOCK_SIZE: u32 = 512;
pub const MMC_MAXIMUM_BLOCK_SIZE: u32 = 512;

/// `MMCCommand`
pub mod mmc_command {
    pub const RESET: u32 = 0;
    pub const GET_OCR: u32 = 1;
    pub const ALL_GET_CID: u32 = 2;
    pub const GET_RCA: u32 = 3;
    pub const SDIO_OP_COND: u32 = 5;
    pub const SWITCH: u32 = 6;
    pub const SELECT: u32 = 7;
    pub const SET_VOLTAGE: u32 = 8;
    pub const GET_CSD: u32 = 9;
    pub const GET_CID: u32 = 10;
    pub const STOP_TRANSMISSION: u32 = 12;
    pub const GET_CSR: u32 = 13;
    pub const SET_BLOCK_LENGTH: u32 = 16;
    pub const READ_SINGLE_BLOCK: u32 = 17;
    pub const READ_MULTIPLE_BLOCKS: u32 = 18;
    pub const WRITE_SINGLE_BLOCK: u32 = 24;
    pub const WRITE_MULTIPLE_BLOCKS: u32 = 25;
    pub const IO_RW_DIRECT: u32 = 52;
    pub const IO_RW_EXTENDED: u32 = 53;
    pub const APP_COMMAND: u32 = 55;
    pub const DATA_BLOCK: u32 = 56;
}

/// `MMCAppCommand`
pub mod mmc_app_command {
    pub const SET_BUS_WIDTH: u32 = 6;
    pub const GET_SSR: u32 = 13;
    pub const GET_WRITE_BLOCK_COUNT: u32 = 22;
    pub const SET_WRITE_BLOCK_COUNT: u32 = 23;
    pub const SET_OCR: u32 = 41;
    pub const SET_CARD_DETECT: u32 = 42;
    pub const GET_SCR: u32 = 51;
}

use mmc_command as cmds;

const TRANSFER_TX: u32 = 0;
const TRANSFER_RX: u32 = 1;

/// `DSi_SDHost`
pub struct DsiSdHost {
    nds: NdsPtr,
    num: u32,

    port_select: u16,
    soft_reset: u16,
    sd_clock: u16,
    sd_option: u16,

    /// IF
    irq_status: u32,
    /// ~IE
    irq_mask: u32,

    card_irq_status: u16,
    card_irq_mask: u16,
    card_irq_ctl: u16,

    data_ctl: u16,
    data32_irq: u16,
    /// 0=16bit 1=32bit
    data_mode: u32,
    block_count16: u16,
    block_count32: u16,
    block_count_internal: u16,
    block_len16: u16,
    block_len32: u16,
    stop_action: u16,

    command: u16,
    param: u32,
    response_buffer: [u16; 8],

    ports: [Option<SdDevice>; 2],

    /// FIFO accessible for read/write
    cur_fifo: u32,
    data_fifo: [Fifo<u16, 0x100>; 2],
    data_fifo32: Fifo<u32, 0x80>,

    pub tx_req: bool,
}

impl DsiSdHost {
    /// An SDMMC host (`num` 0), or an SDIO host (`num` 1).
    pub(crate) fn new(nds: NdsPtr, num: u32) -> Self {
        let ports = if num == 1 {
            [Some(SdDevice::NWifi(Box::new(DsiNWifi::new(nds)))), None]
        } else {
            [None, None]
        };
        Self {
            nds,
            num,
            port_select: 0,
            soft_reset: 0,
            sd_clock: 0,
            sd_option: 0,
            irq_status: 0,
            irq_mask: 0,
            card_irq_status: 0,
            card_irq_mask: 0,
            card_irq_ctl: 0,
            data_ctl: 0,
            data32_irq: 0,
            data_mode: 0,
            block_count16: 0,
            block_count32: 0,
            block_count_internal: 0,
            block_len16: 0,
            block_len32: 0,
            stop_action: 0,
            command: 0,
            param: 0,
            response_buffer: [0; 8],
            ports,
            cur_fifo: 0,
            data_fifo: [Fifo::default(), Fifo::default()],
            data_fifo32: Fifo::default(),
            tx_req: false,
        }
    }

    pub(crate) fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(
            EVENT_DSI_SDMMC_TRANSFER,
            &[|nds, param| nds.sdmmc.finish_tx(param), |nds, param| nds.sdmmc.finish_rx(param)],
        );
        nds.register_event_funcs(
            EVENT_DSI_SDIO_TRANSFER,
            &[|nds, param| nds.sdio.finish_tx(param), |nds, param| nds.sdio.finish_rx(param)],
        );
        nds.register_event_funcs(EVENT_DSI_NWIFI, &[|nds, param| nds.sdio.nwifi_ms_timer(param)]);
    }

    /// `DSi_NWifi::MSTimer`, run on the NWifi of port 0 of the SDIO host.
    fn nwifi_ms_timer(&mut self, param: u32) {
        let Some(mut dev) = self.ports[0].take() else { return };
        if let SdDevice::NWifi(nw) = &mut dev {
            nw.ms_timer(self, param);
        }
        if self.ports[0].is_none() {
            self.ports[0] = Some(dev);
        }
    }

    const fn desc(&self) -> &'static str {
        if self.num != 0 { "SDIO" } else { "SD/MMC" }
    }

    const fn transfer_event(&self) -> usize {
        if self.num != 0 { EVENT_DSI_SDIO_TRANSFER } else { EVENT_DSI_SDMMC_TRANSFER }
    }

    const fn irq2(&self) -> u32 {
        if self.num != 0 { IRQ2_DSI_SDIO } else { IRQ2_DSI_SDMMC }
    }

    pub fn reset(&mut self) {
        if self.num == 0 {
            self.port_select = 0x0200; // CHECKME
        } else {
            self.port_select = 0x0100; // CHECKME
        }

        self.soft_reset = 0x0007; // CHECKME
        self.sd_clock = 0;
        self.sd_option = 0;

        self.command = 0;
        self.param = 0;
        self.response_buffer = [0; 8];

        self.data_fifo[0].clear();
        self.data_fifo[1].clear();
        self.cur_fifo = 0;
        self.data_fifo32.clear();

        self.irq_status = 0;
        self.irq_mask = 0x8B7F_031D;

        self.card_irq_status = 0;
        self.card_irq_mask = 0xC007;
        self.card_irq_ctl = 0;

        self.data_ctl = 0;
        self.data32_irq = 0;
        self.data_mode = 0;
        self.block_count16 = 0;
        self.block_count32 = 0;
        self.block_count_internal = 0;
        self.block_len16 = 0;
        self.block_len32 = 0;
        self.stop_action = 0;

        self.tx_req = false;

        self.ports.iter_mut().flatten().for_each(SdDevice::reset);
    }

    fn mmc(&self, port: usize) -> Option<&DsiMmcStorage> {
        if self.num != 0 {
            return None;
        }
        match &self.ports[port] {
            Some(SdDevice::Mmc(mmc)) => Some(mmc),
            _ => None,
        }
    }

    fn mmc_mut(&mut self, port: usize) -> Option<&mut DsiMmcStorage> {
        if self.num != 0 {
            return None;
        }
        match &mut self.ports[port] {
            Some(SdDevice::Mmc(mmc)) => Some(mmc),
            _ => None,
        }
    }

    #[must_use]
    pub fn sd_card(&self) -> Option<&FatStorage> {
        self.mmc(0).and_then(DsiMmcStorage::sd_card)
    }

    pub fn sd_card_mut(&mut self) -> Option<&mut FatStorage> {
        self.mmc_mut(0).and_then(DsiMmcStorage::sd_card_mut)
    }

    #[must_use]
    pub fn nand(&self) -> Option<&NandImage> {
        self.mmc(1).and_then(DsiMmcStorage::nand)
    }

    pub fn nand_mut(&mut self) -> Option<&mut NandImage> {
        self.mmc_mut(1).and_then(DsiMmcStorage::nand_mut)
    }

    pub fn set_sd_card(&mut self, sdcard: Option<FatStorage>) {
        if self.num != 0 {
            return;
        }

        match (sdcard, self.mmc_mut(0)) {
            (Some(sdcard), Some(mmc)) => mmc.set_storage(DsiStorage::Sd(sdcard)),
            (Some(sdcard), None) => {
                self.ports[0] = Some(SdDevice::Mmc(DsiMmcStorage::new(DsiStorage::Sd(sdcard))))
            }
            (None, _) => self.ports[0] = None,
        }
    }

    pub fn set_nand(&mut self, nand: Option<NandImage>) {
        if self.num != 0 {
            return;
        }

        match (nand, self.mmc_mut(1)) {
            (Some(nand), Some(mmc)) => mmc.set_storage(DsiStorage::Nand(nand)),
            (Some(nand), None) => {
                self.ports[1] = Some(SdDevice::Mmc(DsiMmcStorage::new(DsiStorage::Nand(nand))))
            }
            (None, _) => self.ports[1] = None,
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num != 0 { b"SDIO" } else { b"SDMM" });

        file.var(&mut self.port_select);
        file.var(&mut self.soft_reset);
        file.var(&mut self.sd_clock);
        file.var(&mut self.sd_option);

        file.var(&mut self.irq_status);
        file.var(&mut self.irq_mask);

        file.var(&mut self.card_irq_status);
        file.var(&mut self.card_irq_mask);
        file.var(&mut self.card_irq_ctl);

        file.var(&mut self.data_ctl);
        file.var(&mut self.data32_irq);
        file.var(&mut self.data_mode);
        file.var(&mut self.block_count16);
        file.var(&mut self.block_count32);
        file.var(&mut self.block_count_internal);
        file.var(&mut self.block_len16);
        file.var(&mut self.block_len32);
        file.var(&mut self.stop_action);

        file.var(&mut self.command);
        file.var(&mut self.param);
        file.var_array(&mut self.response_buffer);

        file.var(&mut self.cur_fifo);
        self.data_fifo[0].do_savestate(file);
        self.data_fifo[1].do_savestate(file);
        self.data_fifo32.do_savestate(file);

        for port in self.ports.iter_mut().flatten() {
            port.do_savestate(file);
        }
    }

    /// Runs `f` on the device of the selected port, which is taken out of its
    /// slot meanwhile so that it can call back into the host. `false` if there
    /// is none.
    fn with_device(&mut self, f: impl FnOnce(&mut SdDevice, &mut Self)) -> bool {
        let port = usize::from(self.port_select & 0x1);
        let Some(mut dev) = self.ports[port].take() else { return false };
        f(&mut dev, self);
        // A device set meanwhile wins over the one taken out.
        if self.ports[port].is_none() {
            self.ports[port] = Some(dev);
        }
        true
    }

    fn update_data32_irq(&mut self) {
        if self.data_mode == 0 {
            return;
        }

        let flags = |data32_irq: u16| {
            let flags = ((data32_irq >> 8) & 0x1) | (((!data32_irq) >> 8) & 0x2);
            flags & (data32_irq >> 11)
        };
        let oldflags = flags(self.data32_irq);

        self.data32_irq &= !0x0300;
        if self.data_fifo32.level() >= u32::from(self.block_len32 >> 2) {
            self.data32_irq |= 1 << 8;
        }
        if !self.data_fifo32.is_empty() {
            self.data32_irq |= 1 << 9;
        }

        let newflags = flags(self.data32_irq);

        if oldflags == 0 && newflags != 0 {
            let irq = self.irq2();
            self.nds.set_irq2(irq);
        }
    }

    #[expect(dead_code, reason = "unused in melonDS too")]
    fn clear_irq(&mut self, irq: u32) {
        self.irq_status &= !(1_u32.wrapping_shl(irq));
    }

    fn set_irq(&mut self, irq: u32) {
        let oldflags = self.irq_status & !self.irq_mask;

        self.irq_status |= 1_u32.wrapping_shl(irq);
        let newflags = self.irq_status & !self.irq_mask;

        if oldflags == 0 && newflags != 0 {
            let irq = self.irq2();
            self.nds.set_irq2(irq);
        }
    }

    fn update_irq(&mut self, oldmask: u32) {
        let oldflags = self.irq_status & !oldmask;
        let newflags = self.irq_status & !self.irq_mask;

        if oldflags == 0 && newflags != 0 {
            let irq = self.irq2();
            self.nds.set_irq2(irq);
        }
    }

    fn raise_card_irq(&mut self) {
        let (irq, data1) = if self.num != 0 {
            (IRQ2_DSI_SDIO, IRQ2_DSI_SDIO_DATA1)
        } else {
            (IRQ2_DSI_SDMMC, IRQ2_DSI_SD_DATA1)
        };
        self.nds.set_irq2(irq);
        self.nds.set_irq2(data1);
    }

    pub fn set_card_irq(&mut self) {
        let dev = self.ports[usize::from(self.port_select & 0x1)].as_ref();
        let irq = dev.is_some_and(SdDevice::irq);
        self.set_card_irq_to(irq);
    }

    /// [`Self::set_card_irq`] called by the device of `port`, which is out of
    /// its slot while it runs, with its IRQ line `irq`.
    pub fn set_card_irq_from(&mut self, port: u16, irq: bool) {
        if self.port_select & 0x1 == port {
            self.set_card_irq_to(irq);
        } else {
            self.set_card_irq();
        }
    }

    fn set_card_irq_to(&mut self, dev_irq: bool) {
        if self.card_irq_ctl & (1 << 0) == 0 {
            return;
        }

        let oldflags = self.card_irq_status & !self.card_irq_mask;

        if dev_irq {
            self.card_irq_status |= 1 << 0;
        } else {
            self.card_irq_status &= !(1 << 0);
        }

        let newflags = self.card_irq_status & !self.card_irq_mask;

        if oldflags == 0 && newflags != 0 {
            // checkme
            self.raise_card_irq();
        }
    }

    fn update_card_irq(&mut self, oldmask: u16) {
        let oldflags = self.card_irq_status & !oldmask;
        let newflags = self.card_irq_status & !self.card_irq_mask;

        if oldflags == 0 && newflags != 0 {
            // checkme
            self.raise_card_irq();
        }
    }

    pub fn send_response(&mut self, val: u32, last: bool) {
        self.response_buffer.copy_within(0..6, 2);
        let [lo, hi] = [val as u16, (val >> 16) as u16];
        self.response_buffer[0] = lo;
        self.response_buffer[1] = hi;

        if last {
            self.set_irq(0);
        }
    }

    pub fn finish_rx(&mut self, _param: u32) {
        self.check_swap_fifo();

        if self.data_mode == 1 {
            self.update_fifo32();
        } else {
            self.set_irq(24);
        }
    }

    /// Takes in a block the device read, returning its length.
    pub fn data_rx(&mut self, data: &[u8], mut len: u32) -> u32 {
        if len != u32::from(self.block_len16) {
            warn!("!! BAD BLOCKLEN");
            len = u32::from(self.block_len16);
        }

        let f = (self.cur_fifo ^ 1) as usize;
        for i in (0..len as usize).step_by(2) {
            let lo = data.get(i).copied().unwrap_or(0);
            let hi = data.get(i.wrapping_add(1)).copied().unwrap_or(0);
            self.data_fifo[f].write(u16::from_le_bytes([lo, hi]));
        }

        //CurFIFO = f;
        //SetIRQ(24);
        // TODO: determine what the delay should be!
        // for now, this is a placeholder
        // we need a delay because DSi boot2 will send a command and then wait for IRQ0
        // but if IRQ24 is thrown instantly, the handler clears IRQ0 before the
        // send-command function starts polling IRQ status
        let event = self.transfer_event();
        self.nds.schedule_event(event, false, 512, TRANSFER_RX, 0);

        len
    }

    pub fn finish_tx(&mut self, _param: u32) {
        if self.block_count_internal == 0 {
            if self.stop_action & (1 << 8) != 0 {
                self.with_device(|dev, host| dev.send_cmd(host, cmds::STOP_TRANSMISSION, 0));
            }

            // CHECKME: presumably IRQ2 should not trigger here, but rather
            // when the data transfer is done
            //SetIRQ(0);
            self.set_irq(2);
            self.tx_req = false;
        } else {
            self.with_device(|dev, host| dev.continue_transfer(host));
        }
    }

    /// Fills `data` with a block to write, returning its length, or 0 if the
    /// FIFO does not have it yet.
    pub fn data_tx(&mut self, data: &mut [u8], len: u32) -> u32 {
        self.tx_req = true;

        let f = self.cur_fifo as usize;

        if self.data_mode == 1 {
            if (self.data_fifo32.level() << 2) < len {
                if self.data_fifo32.is_empty() {
                    self.set_irq(25);
                    let mode = if self.num != 0 { 0x29 } else { 0x28 };
                    self.nds.check_ndmas(1, mode);
                }
                return 0;
            }

            // drain FIFO32 into FIFO16

            if !self.data_fifo[f].is_empty() {
                warn!("VERY BAD!! TRYING TO DRAIN FIFO32 INTO FIFO16 BUT IT CONTAINS SHIT ALREADY");
            }
            loop {
                let f = self.cur_fifo as usize;
                if (self.data_fifo[f].level() << 1) >= u32::from(self.block_len16) {
                    break;
                }
                if self.data_fifo32.is_empty() {
                    break;
                }

                let val = self.data_fifo32.read();
                self.data_fifo[f].write(val as u16);
                self.data_fifo[f].write((val >> 16) as u16);
            }

            self.update_data32_irq();

            if self.block_count32 > 1 {
                self.block_count32 = self.block_count32.wrapping_sub(1);
            }
        } else if (self.data_fifo[f].level() << 1) < len {
            if self.data_fifo[f].is_empty() {
                self.set_irq(25);
            }
            return 0;
        }

        for i in (0..len as usize).step_by(2) {
            let [lo, hi] = self.data_fifo[f].read().to_le_bytes();
            if let Some(byte) = data.get_mut(i) {
                *byte = lo;
            }
            if let Some(byte) = data.get_mut(i.wrapping_add(1)) {
                *byte = hi;
            }
        }

        self.cur_fifo ^= 1;
        self.block_count_internal = self.block_count_internal.wrapping_sub(1);

        let event = self.transfer_event();
        self.nds.schedule_event(event, false, 512, TRANSFER_TX, 0);

        len
    }

    #[must_use]
    pub fn get_transferrable_len(&self, len: u32) -> u32 {
        len.min(u32::from(self.block_len16)) // checkme
    }

    pub fn check_rx(&mut self) {
        self.check_swap_fifo();

        if self.block_count_internal <= 1 {
            if self.stop_action & (1 << 8) != 0 {
                self.with_device(|dev, host| dev.send_cmd(host, cmds::STOP_TRANSMISSION, 0));
            }

            // CHECKME: presumably IRQ2 should not trigger here, but rather
            // when the data transfer is done
            //SetIRQ(0);
            self.set_irq(2);
        } else {
            self.block_count_internal = self.block_count_internal.wrapping_sub(1);

            self.with_device(|dev, host| dev.continue_transfer(host));
        }
    }

    pub fn check_tx(&mut self) {
        if !self.tx_req {
            return;
        }

        if self.data_mode == 1 {
            if (self.data_fifo32.level() << 2) < u32::from(self.block_len32) {
                return;
            }
        } else {
            let f = self.cur_fifo as usize;
            if (self.data_fifo[f].level() << 1) < u32::from(self.block_len16) {
                return;
            }
        }

        self.with_device(|dev, host| dev.continue_transfer(host));
    }

    pub fn read(&mut self, addr: u32) -> u16 {
        match addr & 0x1FF {
            0x000 => self.command,
            0x002 => self.port_select & 0x030F,
            0x004 => self.param as u16,
            0x006 => (self.param >> 16) as u16,

            0x008 => self.stop_action,
            0x00A => self.block_count16,

            reg @ 0x00C..=0x01A if reg & 1 == 0 => {
                self.response_buffer[((reg.wrapping_sub(0x00C)) >> 1) as usize]
            }

            0x01C => {
                let mut ret =
                    (self.irq_status & (0x031D | if self.num != 0 { 2 } else { 0 })) as u16;

                if self.num == 0 {
                    if let Some(port) = &self.ports[0] {
                        // basic check of whether the SD card is inserted
                        ret |= 0x0020;
                        if !port.read_only() {
                            ret |= 0x0080;
                        }
                    }
                } else {
                    // SDIO wifi is always inserted, I guess
                    ret |= 0x00A0;
                }
                ret
            }
            0x01E => ((self.irq_status >> 16) & 0x8B7F) as u16,
            0x020 => (self.irq_mask & 0x031D) as u16,
            0x022 => ((self.irq_mask >> 16) & 0x8B7F) as u16,

            0x024 => self.sd_clock,
            0x026 => self.block_len16,
            0x028 => self.sd_option,

            0x02C => 0, // TODO
            0x02E => 0, // TODO

            0x034 => self.card_irq_ctl,
            0x036 => self.card_irq_status,
            0x038 => self.card_irq_mask,

            0x030 => self.read_fifo16(),

            0x0D8 => self.data_ctl,

            0x0E0 => self.soft_reset,

            0x0F6 => 0, // MMC write protect (always 0)

            0x100 => self.data32_irq,
            0x102 => 0,
            0x104 => self.block_len32,
            0x108 => self.block_count32,

            // dunno
            0x106 | 0x10A => 0,

            _ => {
                warn!("unknown {} read {addr:08X}", self.desc());
                0
            }
        }
    }

    pub fn read_fifo16(&mut self) -> u16 {
        let f = self.cur_fifo as usize;
        if self.data_fifo[f].is_empty() {
            // TODO
            // on hardware it seems to wrap around. underflow bit is set upon the first 'empty' read.
            return 0;
        }

        let ret = self.data_fifo[f].read();

        if self.data_fifo[f].is_empty() {
            self.check_rx();
        }

        ret
    }

    pub fn read_fifo32(&mut self) -> u32 {
        if self.data_mode != 1 {
            return 0;
        }

        if self.data_fifo32.is_empty() {
            // TODO
            return 0;
        }

        let ret = self.data_fifo32.read();

        if self.data_fifo32.is_empty() {
            self.check_rx();
        }

        self.update_data32_irq();

        ret
    }

    pub fn write(&mut self, addr: u32, val: u16) {
        match addr & 0x1FF {
            0x000 => {
                self.command = val;
                let cmd = u32::from(self.command & 0x3F);
                let kind = (self.command >> 6) & 0x3;
                let param = self.param;

                let sent = self.with_device(|dev, host| {
                    // CHECKME
                    // "Setting Command Type to "ACMD" is automatically sending an APP_CMD prefix prior to the command number"
                    // except DSi boot2 manually sends an APP_CMD prefix AND sets the next command to be ACMD
                    match kind {
                        0 => dev.send_cmd(host, cmd, param),
                        1 =>
                        /*dev->SendCMD(55, 0);*/
                        {
                            dev.send_cmd(host, cmd, param)
                        }
                        _ => warn!(
                            "{}: unknown command type {kind}, {cmd:02X} {param:08X}",
                            host.desc()
                        ),
                    }
                });
                if !sent {
                    debug!("{}: SENDING CMD {val:04X} TO NULL DEVICE", self.desc());
                }
            }

            0x002 => self.port_select = (val & 0x040F) | (self.port_select & 0x0300),
            0x004 => self.param = (self.param & 0xFFFF_0000) | u32::from(val),
            0x006 => self.param = (self.param & 0x0000_FFFF) | (u32::from(val) << 16),

            0x008 => self.stop_action = val & 0x0101,
            0x00A => {
                self.block_count16 = val;
                self.block_count_internal = val;
            }

            0x01C => self.irq_status &= u32::from(val) | 0xFFFF_0000,
            0x01E => self.irq_status &= (u32::from(val) << 16) | 0xFFFF,
            0x020 => {
                let oldmask = self.irq_mask;
                self.irq_mask = (self.irq_mask & 0x8B7F_0000) | u32::from(val & 0x031D);
                self.update_irq(oldmask);
            }
            0x022 => {
                let oldmask = self.irq_mask;
                self.irq_mask = (self.irq_mask & 0x0000_031D) | (u32::from(val & 0x8B7F) << 16);
                self.update_irq(oldmask);
                //if (!DataFIFO[CurFIFO]->IsEmpty()) SetIRQ(24); // checkme
                //if (DataFIFO[CurFIFO]->IsEmpty()) SetIRQ(25); // checkme
            }

            0x024 => self.sd_clock = val & 0x03FF,
            0x026 => {
                self.block_len16 = val & 0x03FF;
                if u32::from(self.block_len16) > MMC_MAXIMUM_BLOCK_SIZE {
                    self.block_len16 = MMC_MAXIMUM_BLOCK_SIZE as u16;
                }
            }
            0x028 => self.sd_option = val & 0xC1FF,

            0x030 => self.write_fifo16(val),

            0x034 => {
                self.card_irq_ctl = val & 0x0305;
                self.set_card_irq();
            }
            0x036 => self.card_irq_status &= val,
            0x038 => {
                let oldmask = self.card_irq_mask;
                self.card_irq_mask = val & 0xC007;
                self.update_card_irq(oldmask);
                //CardIRQMask = val & 0xC007;
                //SetCardIRQ();
            }

            0x0D8 => {
                self.data_ctl = val & 0x0022;
                self.data_mode =
                    u32::from(((self.data_ctl >> 1) & 0x1) & ((self.data32_irq >> 1) & 0x1));
            }

            0x0E0 => {
                if self.soft_reset & 0x0001 != 0 && val & 0x0001 == 0 {
                    debug!("{}: RESET", self.desc());
                    self.stop_action = 0;
                    self.response_buffer = [0; 8];
                    self.irq_status = 0;
                    // TODO: ERROR_DETAIL_STATUS
                    self.sd_clock &= !0x0500;
                    self.sd_option = 0x40EE;
                    // TODO: CARD_IRQ_STAT
                    // TODO: FIFO16 shit

                    self.ports.iter_mut().flatten().for_each(SdDevice::reset);
                }
                self.soft_reset = 0x0006 | (val & 0x0001);
            }

            0x100 => {
                self.data32_irq = (val & 0x1802) | (self.data32_irq & 0x0300);
                if val & (1 << 10) != 0 {
                    self.data_fifo32.clear();
                }
                self.data_mode =
                    u32::from(((self.data_ctl >> 1) & 0x1) & ((self.data32_irq >> 1) & 0x1));
            }
            0x104 => self.block_len32 = val & 0x03FF,
            0x108 => self.block_count32 = val,

            // dunno
            0x102 | 0x106 | 0x10A => {}

            _ => warn!("unknown {} write {addr:08X} {val:04X}", self.desc()),
        }
    }

    pub fn write_fifo16(&mut self, val: u16) {
        let f = self.cur_fifo as usize;
        if self.data_fifo[f].is_full() {
            // TODO
            error!("!!!! {} FIFO (16) FULL", self.desc());
            return;
        }

        self.data_fifo[f].write(val);

        self.check_tx();
    }

    pub fn write_fifo32(&mut self, val: u32) {
        if self.data_mode != 1 {
            return;
        }

        if self.data_fifo32.is_full() {
            // TODO
            error!("!!!! {} FIFO (32) FULL", self.desc());
            return;
        }

        self.data_fifo32.write(val);

        self.check_tx();

        self.update_data32_irq();
    }

    pub fn update_fifo32(&mut self) {
        // check whether we can drain FIFO32 into FIFO16, or vice versa

        if self.data_mode != 1 {
            return;
        }

        if !self.data_fifo32.is_empty() {
            warn!("VERY BAD!! TRYING TO DRAIN FIFO16 INTO FIFO32 BUT IT CONTAINS SHIT ALREADY");
        }
        loop {
            let f = self.cur_fifo as usize;
            if (self.data_fifo32.level() << 2) >= u32::from(self.block_len32) {
                break;
            }
            if self.data_fifo[f].is_empty() {
                break;
            }

            let mut val = u32::from(self.data_fifo[f].read());
            val |= u32::from(self.data_fifo[f].read()) << 16;
            self.data_fifo32.write(val);
        }

        self.update_data32_irq();

        if (self.data_fifo32.level() << 2) >= u32::from(self.block_len32) {
            let mode = if self.num != 0 { 0x29 } else { 0x28 };
            self.nds.check_ndmas(1, mode);
        }
    }

    pub fn check_swap_fifo(&mut self) {
        // check whether we can swap the FIFOs

        let f = self.cur_fifo as usize;
        let cur_empty = if self.data_mode == 1 {
            self.data_fifo32.is_empty()
        } else {
            self.data_fifo[f].is_empty()
        };
        if cur_empty && (self.data_fifo[f ^ 1].level() << 1) >= u32::from(self.block_len16) {
            self.cur_fifo ^= 1;
        }
    }
}

/// `DSi_SDDevice`: what can sit in a port of a host.
#[expect(
    clippy::large_enum_variant,
    reason = "the SD/MMC host's ports are all MMC storage, boxing it buys nothing"
)]
pub enum SdDevice {
    Mmc(DsiMmcStorage),
    NWifi(Box<DsiNWifi>),
}

impl SdDevice {
    fn reset(&mut self) {
        match self {
            Self::Mmc(mmc) => mmc.reset(),
            Self::NWifi(nw) => nw.reset(),
        }
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        match self {
            Self::Mmc(mmc) => mmc.do_savestate(file),
            Self::NWifi(nw) => nw.do_savestate(file),
        }
    }

    fn send_cmd(&mut self, host: &mut DsiSdHost, cmd: u32, param: u32) {
        match self {
            Self::Mmc(mmc) => mmc.send_cmd(host, cmd, param),
            Self::NWifi(nw) => nw.send_cmd(host, cmd, param),
        }
    }

    fn continue_transfer(&mut self, host: &mut DsiSdHost) {
        match self {
            Self::Mmc(mmc) => mmc.continue_transfer(host),
            Self::NWifi(nw) => nw.continue_transfer(host),
        }
    }

    const fn irq(&self) -> bool {
        match self {
            Self::Mmc(mmc) => mmc.irq,
            Self::NWifi(nw) => nw.irq,
        }
    }

    const fn read_only(&self) -> bool {
        match self {
            Self::Mmc(mmc) => mmc.read_only,
            Self::NWifi(_) => false,
        }
    }
}

/// `DSiStorage`: what a [`DsiMmcStorage`] keeps its blocks in.
pub enum DsiStorage {
    Nothing,
    Sd(FatStorage),
    Nand(NandImage),
}

const DSI_SD_CARD_CID: [u8; 16] = [
    0xBD, 0x12, 0x34, 0x56, 0x78, 0x03, 0x4D, 0x30, 0x30, 0x46, 0x50, 0x41, 0x00, 0x00, 0x15, 0x00,
];

/// `DSi_MMCStorage`: the SD card, or the NAND.
pub struct DsiMmcStorage {
    pub irq: bool,
    pub read_only: bool,

    storage: DsiStorage,

    cid: [u8; 16],
    csd: [u8; 16],

    csr: u32,
    ocr: u32,
    rca: u32,
    scr: [u8; 8],
    ssr: [u8; 64],

    block_size: u32,
    rw_address: u64,
    rw_command: u32,
}

impl DsiMmcStorage {
    #[must_use]
    pub fn new(storage: DsiStorage) -> Self {
        let mut mmc = Self {
            irq: false,
            read_only: false,
            storage: DsiStorage::Nothing,
            cid: [0; 16],
            csd: [0; 16],
            csr: 0,
            ocr: 0,
            rca: 0,
            scr: [0; 8],
            ssr: [0; 64],
            block_size: 0,
            rw_address: 0,
            rw_command: 0,
        };
        match storage {
            DsiStorage::Nand(nand) => {
                mmc.read_only = false;
                mmc.set_cid(nand.emmc_cid());
                mmc.storage = DsiStorage::Nand(nand);
            }
            DsiStorage::Sd(sdcard) => {
                mmc.read_only = sdcard.is_read_only();
                mmc.set_cid(&DSI_SD_CARD_CID);
                mmc.storage = DsiStorage::Sd(sdcard);
            }
            DsiStorage::Nothing => {}
        }
        mmc
    }

    #[must_use]
    pub const fn sd_card(&self) -> Option<&FatStorage> {
        if let DsiStorage::Sd(sd) = &self.storage { Some(sd) } else { None }
    }

    pub const fn sd_card_mut(&mut self) -> Option<&mut FatStorage> {
        if let DsiStorage::Sd(sd) = &mut self.storage { Some(sd) } else { None }
    }

    #[must_use]
    pub const fn nand(&self) -> Option<&NandImage> {
        if let DsiStorage::Nand(nand) = &self.storage { Some(nand) } else { None }
    }

    pub const fn nand_mut(&mut self) -> Option<&mut NandImage> {
        if let DsiStorage::Nand(nand) = &mut self.storage { Some(nand) } else { None }
    }

    /// `SetStorage`, `SetSDCard` and `SetNAND`: unlike the constructor, these
    /// keep the CID and the read-only flag.
    pub fn set_storage(&mut self, storage: DsiStorage) {
        self.storage = storage;
    }

    pub const fn set_cid(&mut self, cid: &[u8; 16]) {
        self.cid = *cid;
    }

    const fn is_nand(&self) -> bool {
        matches!(self.storage, DsiStorage::Nand(_))
    }

    const fn set_state(&mut self, state: u32) {
        self.csr &= !(0xF << 9);
        self.csr |= state << 9;
    }

    pub fn reset(&mut self) {
        // TODO: reset file access????

        self.csr = 0x0000_0100; // checkme

        // TODO: busy bit
        // TODO: SDHC/SDXC bit
        self.ocr = 0x80FF_8000;

        // TODO: customize based on card size etc
        self.csd = [
            0x40, 0x40, 0x96, 0xE9, 0x7F, 0xDB, 0xF6, 0xDF, 0x01, 0x59, 0x0F, 0x2A, 0x01, 0x26,
            0x90, 0x00,
        ];

        // checkme
        self.scr = [0; 8];
        self.scr[..4].copy_from_slice(&0x012A_0000_u32.to_le_bytes());

        self.ssr = [0; 64];

        self.block_size = MMC_DEFAULT_BLOCK_SIZE;
        self.rw_address = 0;
        self.rw_command = cmds::RESET;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.is_nand() { b"NAND" } else { b"SDCR" });

        file.var_array(&mut self.cid);
        file.var_array(&mut self.csd);

        file.var(&mut self.csr);
        file.var(&mut self.ocr);
        file.var(&mut self.rca);
        file.var_array(&mut self.scr);
        file.var_array(&mut self.ssr);

        file.var(&mut self.block_size);
        file.var(&mut self.rw_address);

        file.var(&mut self.rw_command);

        // TODO: what about the file contents?
    }

    /// Sends the four words of a 128-bit register, the last first.
    fn send_register(host: &mut DsiSdHost, reg: &[u8; 16]) {
        let word =
            |n: usize| u32::from_le_bytes(*reg[n..].first_chunk().expect("inside the register"));
        host.send_response(word(12), false);
        host.send_response(word(8), false);
        host.send_response(word(4), false);
        host.send_response(word(0), true);
    }

    pub fn send_cmd(&mut self, host: &mut DsiSdHost, cmd: u32, mut param: u32) {
        if self.csr & (1 << 5) != 0 {
            self.csr &= !(1 << 5);
            return self.send_acmd(host, cmd, param);
        }

        match cmd {
            cmds::RESET => host.send_response(self.csr, true),

            cmds::GET_OCR => {
                // CHECKME!!
                // also TODO: it's different for the SD card
                if self.is_nand() {
                    param &= !(1 << 30);
                    self.ocr &= 0xBF00_0000;
                    self.ocr |= param & 0x40FF_FFFF;
                    host.send_response(self.ocr, true);
                    self.set_state(0x01);
                } else {
                    debug!("CMD1 on SD card!!");
                }
            }

            cmds::ALL_GET_CID | cmds::GET_CID => {
                Self::send_register(host, &self.cid);
                if cmd == cmds::ALL_GET_CID {
                    self.set_state(0x02);
                }
            }

            cmds::GET_RCA => {
                if self.is_nand() {
                    self.rca = param >> 16;
                    host.send_response(self.csr | 0x10000, true); // huh??
                } else {
                    // TODO
                    debug!("CMD3 on SD card: TODO");
                    let csr = self.csr;
                    host.send_response(
                        (csr & 0x1FFF) | ((csr >> 6) & 0x2000) | ((csr >> 8) & 0xC000) | (1 << 16),
                        true,
                    );
                }
            }

            // TODO!
            cmds::SWITCH | cmds::SELECT => host.send_response(self.csr, true),

            cmds::SET_VOLTAGE => host.send_response(param, true),

            cmds::GET_CSD => Self::send_register(host, &self.csd),

            cmds::STOP_TRANSMISSION => {
                self.set_state(0x04);
                if let DsiStorage::Nand(nand) = &mut self.storage {
                    let _ = nand.file().flush();
                }
                self.rw_command = cmds::RESET;
                host.send_response(self.csr, true);
            }

            cmds::GET_CSR => host.send_response(self.csr, true),

            cmds::SET_BLOCK_LENGTH => {
                self.block_size = param;
                if self.block_size > MMC_MAXIMUM_BLOCK_SIZE {
                    // TODO! raise error
                    warn!("!! SD/MMC: BAD BLOCK LEN {}", self.block_size);
                    self.block_size = MMC_DEFAULT_BLOCK_SIZE;
                }
                self.set_state(0x04); // CHECKME
                host.send_response(self.csr, true);
            }

            cmds::READ_SINGLE_BLOCK | cmds::READ_MULTIPLE_BLOCKS => {
                self.start_rw(cmd, param);
                host.send_response(self.csr, true);
                let len = self.read_block(host, self.rw_address);
                self.rw_address = self.rw_address.wrapping_add(u64::from(len));
                self.set_state(0x05);
            }

            cmds::WRITE_SINGLE_BLOCK | cmds::WRITE_MULTIPLE_BLOCKS => {
                self.start_rw(cmd, param);
                host.send_response(self.csr, true);
                let len = self.write_block(host, self.rw_address);
                self.rw_address = self.rw_address.wrapping_add(u64::from(len));
                self.set_state(0x04);
            }

            cmds::APP_COMMAND => {
                self.csr |= 1 << 5;
                host.send_response(self.csr, true);
            }

            _ => warn!("MMC: unknown CMD {cmd} {param:08X}"),
        }
    }

    fn start_rw(&mut self, cmd: u32, param: u32) {
        self.rw_address = u64::from(param);
        if self.ocr & (1 << 30) != 0 {
            self.rw_address <<= 9;
            self.block_size = MMC_DEFAULT_BLOCK_SIZE;
        }
        self.rw_command = cmd;
    }

    pub fn send_acmd(&mut self, host: &mut DsiSdHost, cmd: u32, mut param: u32) {
        use mmc_app_command as acmds;

        match cmd {
            //printf("SET BUS WIDTH %08X\n", param);
            acmds::SET_BUS_WIDTH | acmds::SET_CARD_DETECT => host.send_response(self.csr, true),

            acmds::GET_SSR => {
                host.send_response(self.csr, true);
                host.data_rx(&self.ssr, 64);
            }

            acmds::SET_OCR => {
                // CHECKME:
                // DSi boot2 sets this to 0x40100000 (hardcoded)
                // then has two codepaths depending on whether bit30 did get set
                // is it settable at all on the MMC? probably not.
                if self.is_nand() {
                    param &= !(1 << 30);
                }
                self.ocr &= 0xBF00_0000;
                self.ocr |= param & 0x40FF_FFFF;
                host.send_response(self.ocr, true);
                self.set_state(0x01);
            }

            acmds::GET_SCR => {
                host.send_response(self.csr, true);
                host.data_rx(&self.scr, 8);
            }

            _ => warn!("MMC: unknown ACMD {cmd} {param:08X}"),
        }
    }

    pub fn continue_transfer(&mut self, host: &mut DsiSdHost) {
        if self.rw_command == cmds::RESET {
            return;
        }

        let len = match self.rw_command {
            cmds::READ_SINGLE_BLOCK | cmds::READ_MULTIPLE_BLOCKS => {
                if self.rw_command == cmds::READ_SINGLE_BLOCK {
                    self.rw_command = cmds::RESET;
                }
                self.read_block(host, self.rw_address)
            }

            cmds::WRITE_SINGLE_BLOCK | cmds::WRITE_MULTIPLE_BLOCKS => {
                if self.rw_command == cmds::WRITE_SINGLE_BLOCK {
                    self.rw_command = cmds::RESET;
                }
                self.write_block(host, self.rw_address)
            }

            _ => 0,
        };

        self.rw_address = self.rw_address.wrapping_add(u64::from(len));
    }

    fn read_block(&mut self, host: &mut DsiSdHost, addr: u64) -> u32 {
        let len = host.get_transferrable_len(self.block_size);

        // Twice the size, so that a block that starts in the middle of the
        // sector does not run past the end, as it would in C.
        let mut data = [0_u8; 2 * MMC_MAXIMUM_BLOCK_SIZE as usize];
        let offset = (addr & 0x1FF) as usize;
        match &mut self.storage {
            DsiStorage::Sd(sd) => {
                sd.read_sectors((addr >> 9) as u32, &mut data[..MMC_MAXIMUM_BLOCK_SIZE as usize]);
            }
            DsiStorage::Nand(nand) => {
                let file = nand.file();
                let block = &mut data[offset..offset.wrapping_add(len as usize)];
                let _ = file.seek(SeekFrom::Start(addr)).and_then(|_| file.read(block));
            }
            DsiStorage::Nothing => {}
        }

        host.data_rx(&data[offset..], len)
    }

    fn write_block(&mut self, host: &mut DsiSdHost, addr: u64) -> u32 {
        let mut len = host.get_transferrable_len(self.block_size);

        let mut data = [0_u8; 2 * MMC_MAXIMUM_BLOCK_SIZE as usize];
        let offset = (addr & 0x1FF) as usize;
        if len < MMC_DEFAULT_BLOCK_SIZE
            && let DsiStorage::Sd(sd) = &mut self.storage
        {
            sd.read_sectors((addr >> 9) as u32, &mut data[..MMC_MAXIMUM_BLOCK_SIZE as usize]);
        }
        len = host.data_tx(&mut data[offset..], len);
        if len != 0 && !self.read_only {
            match &mut self.storage {
                DsiStorage::Sd(sd) => {
                    sd.write_sectors((addr >> 9) as u32, &data[..MMC_MAXIMUM_BLOCK_SIZE as usize]);
                }
                DsiStorage::Nand(nand) => {
                    let file = nand.file();
                    let block = &data[offset..offset.wrapping_add(len as usize)];
                    let _ = file.seek(SeekFrom::Start(addr)).and_then(|_| file.write_all(block));
                }
                DsiStorage::Nothing => {}
            }
        }

        len
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    fn nand_with(data: &[u8]) -> NandImage {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("lunaris-dsi-sd-{}-{n}.bin", std::process::id()));
        let mut file =
            File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        file.set_len(0x10_0000).unwrap();
        file.write_all(data).unwrap();
        file.seek(SeekFrom::Start(0x10_0000 - 0x40)).unwrap();
        file.write_all(b"DSi eMMC CID/CPU").unwrap();
        file.write_all(&[0x11; 16]).unwrap();
        file.write_all(&[0; 8]).unwrap();
        NandImage::new(file, &[0; 16]).unwrap()
    }

    #[test]
    fn a_block_read_comes_out_of_the_fifo() {
        let mut nds = Nds::new_for_test();
        let data: Vec<u8> = (0..0x400_u32).map(|n| (n.wrapping_mul(3)) as u8).collect();
        let mut host = DsiSdHost::new(nds.test_ptr(), 0);
        host.set_nand(Some(nand_with(&data)));
        host.reset();
        assert_eq!(host.nand().map(NandImage::emmc_cid), Some(&[0x11; 16]));

        host.write(0x002, 1); // port 1: the NAND
        host.write(0x026, 0x200);
        host.write(0x00A, 1);
        host.write(0x004, 0x200);
        host.write(0x006, 0);
        host.write(0x000, cmds::READ_SINGLE_BLOCK as u16);
        assert_eq!(host.read(0x01C) & 1, 1, "the response is in");

        // What the transfer event does.
        host.finish_rx(0);
        assert_ne!(host.irq_status & (1 << 24), 0, "RXRDY");
        let words: Vec<u16> = (0..0x100).map(|_| host.read(0x030)).collect();
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        assert_eq!(bytes, data[0x200..0x400]);
        assert_ne!(host.irq_status & (1 << 2), 0, "the transfer is over");
    }

    #[test]
    fn the_cid_is_sent_last_word_first() {
        let mut nds = Nds::new_for_test();
        let mut host = DsiSdHost::new(nds.test_ptr(), 0);
        host.set_nand(Some(nand_with(&[])));
        host.reset();
        host.write(0x002, 1);
        host.write(0x000, cmds::GET_CID as u16);
        assert!((0x00C..0x01C).step_by(2).all(|reg| host.read(reg) == 0x1111));
    }
}
