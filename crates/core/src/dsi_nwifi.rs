//! `DSi_NWifi.cpp`: the DSi's wifi module (Atheros AR6002/AR6013), an SDIO
//! device in port 0 of the SDIO host. It talks to melonAP (`wifi_ap.rs`)
//! through WMI, and bridges data frames to the platform's network.

use crate::{
    dsi_sd::{DsiSdHost, mmc_command as cmds},
    fifo::DynamicFifo,
    logging::{debug, error, info, warn},
    nds::{EVENT_DSI_NWIFI, NdsPtr},
    savestate::Savestate,
    spi_firmware::header::WIFI_BOARD,
    wifi_ap::{AP_MAC, AP_NAME},
};

/// `WifiBoard`
mod wifi_board {
    pub const W015: u8 = 0x1;
    pub const W024: u8 = 0x2;
    pub const W028: u8 = 0x3;
}

/// What the module answers from 01000 of function 0; byte 9 changes with
/// the chip.
const CIS0: [u8; 256] = {
    let mut cis = [0; 256];
    let head: &[u8] = &[
        0x01, 0x03, 0xD9, 0x01, 0xFF, //
        0x20, 0x04, 0x71, 0x02, 0x00, 0x02, //
        0x21, 0x02, 0x0C, 0x00, //
        0x22, 0x04, 0x00, 0x00, 0x08, 0x32, //
        0x1A, 0x05, 0x01, 0x01, 0x00, 0x02, 0x07, //
        0x1B, 0x08, 0xC1, 0x41, 0x30, 0x30, 0xFF, 0xFF, 0x32, 0x00, //
        0x14, 0x00, //
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, //
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, //
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, //
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    ];
    let mut i = 0;
    while i < head.len() {
        cis[i] = head[i];
        i = i.wrapping_add(1);
    }
    cis
};

/// The same from 01100; byte 4 changes with the chip.
const CIS1: [u8; 256] = {
    let mut cis = [0; 256];
    let head: &[u8] = &[
        0x20, 0x04, 0x71, 0x02, 0x00, 0x02, //
        0x21, 0x02, 0x0C, 0x00, //
        0x22, 0x2A, 0x01, //
        0x01, 0x11, //
        0x00, 0x00, 0x00, 0x00, //
        0x00, 0x00, 0x00, 0x00, 0x00, //
        0x00, 0x08, //
        0x00, 0x00, 0xFF, 0x80, //
        0x00, 0x00, 0x00, //
        0x00, 0x01, 0x0A, //
        0x00, 0x00, 0x00, 0x00, //
        0x00, 0x00, //
        0x00, 0x00, 0x00, 0x00, //
        0x00, 0x01, 0x00, 0x01, //
        0x00, 0x01, 0x00, 0x01, //
        0x80, 0x01, 0x06, //
        0x81, 0x01, 0x07, //
        0x82, 0x01, 0xDF, //
        0xFF, //
        0x01,
    ];
    let mut i = 0;
    while i < head.len() {
        cis[i] = head[i];
        i = i.wrapping_add(1);
    }
    cis
};

/// The bytes read out of a mailbox, as a hex dump for the log.
fn hex_dump(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X} ")).collect()
}

/// `DSi_NWifi`
pub struct DsiNWifi {
    nds: NdsPtr,
    pub irq: bool,

    transfer_cmd: u32,
    transfer_addr: u32,
    rem_size: u32,

    /// 0-3 from the host, 4-7 to it; 8 is an extra mailbox acting as a
    /// bigger RX buffer.
    mailbox: [DynamicFifo<u8>; 9],

    f0_irq_enable: u8,
    f0_irq_status: u8,

    f1_irq_enable: u8,
    f1_irq_enable_cpu: u8,
    f1_irq_enable_error: u8,
    f1_irq_enable_counter: u8,
    f1_irq_status: u8,
    f1_irq_status_cpu: u8,
    f1_irq_status_error: u8,
    f1_irq_status_counter: u8,

    window_data: u32,
    window_read_addr: u32,
    window_write_addr: u32,

    rom_id: u32,
    chip_id: u32,
    host_int_addr: u32,

    /// melonDS keeps these two in globals; here each module has its own.
    cis0: [u8; 256],
    cis1: [u8; 256],

    eeprom: [u8; 0x400],
    eeprom_ready: u32,

    boot_phase: u32,

    error_mask: u32,
    scan_timer: u32,

    beacon_timer: u64,
    connection_status: u32,

    lan_buffer: [u8; 2048],

    send_bss_info: bool,
}

impl DsiNWifi {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            irq: false,
            transfer_cmd: 0,
            transfer_addr: 0,
            rem_size: 0,
            // HACK
            // the mailboxes are supposed to be 0x80 bytes
            // however, as we do things instantly, emulating this is meaningless
            // and only adds complication
            mailbox: std::array::from_fn(|i| DynamicFifo::new(if i == 8 { 0x8000 } else { 0x600 })),
            f0_irq_enable: 0,
            f0_irq_status: 0,
            f1_irq_enable: 0,
            f1_irq_enable_cpu: 0,
            f1_irq_enable_error: 0,
            f1_irq_enable_counter: 0,
            f1_irq_status: 0,
            f1_irq_status_cpu: 0,
            f1_irq_status_error: 0,
            f1_irq_status_counter: 0,
            window_data: 0,
            window_read_addr: 0,
            window_write_addr: 0,
            rom_id: 0,
            chip_id: 0,
            host_int_addr: 0,
            cis0: CIS0,
            cis1: CIS1,
            eeprom: [0; 0x400],
            // this seems to control whether the firmware upload is done
            eeprom_ready: 0,
            boot_phase: 0,
            error_mask: 0,
            scan_timer: 0,
            beacon_timer: 0,
            connection_status: 0,
            lan_buffer: [0; 2048],
            send_bss_info: false,
        }
    }

    pub fn reset(&mut self) {
        self.transfer_cmd = 0xFFFF_FFFF;
        self.rem_size = 0;

        self.f0_irq_enable = 0;
        self.f0_irq_status = 0;

        self.f1_irq_enable = 0;
        self.f1_irq_enable_cpu = 0;
        self.f1_irq_enable_error = 0;
        self.f1_irq_enable_counter = 0;
        self.f1_irq_status = 0;
        self.f1_irq_status_cpu = 0;
        self.f1_irq_status_error = 0;
        self.f1_irq_status_counter = 0;

        self.window_data = 0;
        self.window_read_addr = 0;
        self.window_write_addr = 0;

        for mailbox in &mut self.mailbox {
            mailbox.clear();
        }

        let fw = &self.nds.spi.firmware_mem.firmware;

        let mac = fw.mac_address();
        info!(
            "NWifi MAC: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
        );

        let board = fw.header()[WIFI_BOARD];
        (self.rom_id, self.chip_id, self.host_int_addr) = match board {
            // AR6002
            wifi_board::W015 => (0x2000_0188, 0x0200_0001, 0x0050_0400),
            // AR6013
            wifi_board::W024 => (0x2300_0024, 0x0D00_0000, 0x0052_0000),
            // AR6014 (3DS)
            wifi_board::W028 => {
                info!("NWifi: hardware is 3DS type, unchecked");
                (0x2300_006F, 0x0D00_0001, 0x0052_0000)
            }
            _ => {
                warn!("NWifi: unknown hardware type 0x{board:x}, assuming AR6002");
                (0x2000_0188, 0x0200_0001, 0x0050_0400)
            }
        };

        self.cis0[9] = u8::from(self.chip_id >= 0x0D00_0000);
        self.cis1[4] = self.cis0[9];

        self.eeprom = [0; 0x400];

        self.eeprom[0x000..0x004].copy_from_slice(&0x300_u32.to_le_bytes());
        self.eeprom[0x008..0x00A].copy_from_slice(&0x8348_u16.to_le_bytes()); // TODO: determine properly (country code)
        self.eeprom[0x00A..0x010].copy_from_slice(&mac);
        self.eeprom[0x010..0x014].copy_from_slice(&0x6000_0000_u32.to_le_bytes());

        self.eeprom[0x03C..0x0AC].fill(0xFF);
        self.eeprom[0x140..0x148].fill(0xFF);

        let chk = self.eeprom[..0x300]
            .as_chunks::<2>()
            .0
            .iter()
            .fold(0xFFFF_u16, |chk, half| chk ^ u16::from_le_bytes(*half));

        self.eeprom[0x004..0x006].copy_from_slice(&chk.to_le_bytes());

        // TODO: SDIO reset shouldn't reset this
        // this is reset by the internal reset register, and that also resets EEPROM init
        self.boot_phase = 0;

        self.error_mask = 0;
        self.scan_timer = 0;

        self.beacon_timer = 0x10A_2220;
        self.connection_status = 0;

        self.send_bss_info = true;

        self.nds.cancel_event(EVENT_DSI_NWIFI);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"NWFi");

        for mailbox in &mut self.mailbox {
            mailbox.do_savestate(file);
        }

        file.var(&mut self.f0_irq_enable);
        file.var(&mut self.f0_irq_status);

        file.var(&mut self.f1_irq_enable);
        file.var(&mut self.f1_irq_enable_cpu);
        file.var(&mut self.f1_irq_enable_error);
        file.var(&mut self.f1_irq_enable_counter);
        file.var(&mut self.f1_irq_status);
        file.var(&mut self.f1_irq_status_cpu);
        file.var(&mut self.f1_irq_status_error);
        file.var(&mut self.f1_irq_status_counter);

        file.var(&mut self.window_data);
        file.var(&mut self.window_read_addr);
        file.var(&mut self.window_write_addr);

        file.var(&mut self.rom_id);
        file.var(&mut self.chip_id);
        file.var(&mut self.host_int_addr);

        file.var_array(&mut self.eeprom);
        file.var(&mut self.eeprom_ready);

        file.var(&mut self.boot_phase);

        file.var(&mut self.error_mask);
        file.var(&mut self.scan_timer);

        file.var(&mut self.beacon_timer);
        file.var(&mut self.connection_status);
    }

    // ---- Mailboxes ---------------------------

    fn mb_read16(&mut self, n: usize) -> u16 {
        u16::from_le_bytes([self.mailbox[n].read(), self.mailbox[n].read()])
    }

    fn mb_write16(&mut self, n: usize, val: u16) {
        for byte in val.to_le_bytes() {
            self.mailbox[n].write(byte);
        }
    }

    fn mb_read32(&mut self, n: usize) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|_| self.mailbox[n].read()))
    }

    fn mb_write32(&mut self, n: usize, val: u32) {
        for byte in val.to_le_bytes() {
            self.mailbox[n].write(byte);
        }
    }

    fn mb_drain(&mut self, n: usize) {
        while !self.mailbox[n].is_empty() {
            self.mailbox[n].read();
        }
    }

    /// `len` bytes out of mailbox 0, for the log.
    fn mb_dump(&mut self, len: i32) -> String {
        let bytes: Vec<u8> = (0..len).map(|_| self.mailbox[0].read()).collect();
        hex_dump(&bytes)
    }

    // ---- IRQs --------------------------------

    // CHECKME
    // can IRQ status bits be set when the corresponding IRQs are disabled in the enable register?
    // otherwise, does disabling them clear the status register?

    fn update_irq(&mut self, host: &mut DsiSdHost) {
        self.f0_irq_status = 0;
        self.irq = false;

        if self.f1_irq_status & self.f1_irq_enable != 0 {
            self.f0_irq_status |= 1 << 1;
        }

        if self.f0_irq_enable & (1 << 0) != 0 && self.f0_irq_status & self.f0_irq_enable != 0 {
            self.irq = true;
        }

        host.set_card_irq_from(0, self.irq);
    }

    fn update_irq_f1(&mut self, host: &mut DsiSdHost) {
        self.f1_irq_status = 0;

        for (bit, mailbox) in self.mailbox[4..8].iter().enumerate() {
            if !mailbox.is_empty() {
                self.f1_irq_status |= 1 << bit;
            }
        }
        if self.f1_irq_status_counter & self.f1_irq_enable_counter != 0 {
            self.f1_irq_status |= 1 << 4;
        }
        if self.f1_irq_status_cpu & self.f1_irq_enable_cpu != 0 {
            self.f1_irq_status |= 1 << 6;
        }
        if self.f1_irq_status_error & self.f1_irq_enable_error != 0 {
            self.f1_irq_status |= 1 << 7;
        }

        self.update_irq(host);
    }

    pub fn set_irq_f1_counter(&mut self, host: &mut DsiSdHost, n: u32) {
        self.f1_irq_status_counter |= 1_u8.wrapping_shl(n);
        self.update_irq_f1(host);
    }

    fn clear_irq_f1_counter(&mut self, host: &mut DsiSdHost, n: u32) {
        self.f1_irq_status_counter &= !1_u8.wrapping_shl(n);
        self.update_irq_f1(host);
    }

    #[allow(dead_code)]
    fn set_irq_f1_cpu(&mut self, host: &mut DsiSdHost, n: u32) {
        self.f1_irq_status_cpu |= 1_u8.wrapping_shl(n);
        self.update_irq_f1(host);
    }

    // ---- SDIO functions ----------------------

    fn f0_read(&self, addr: u32) -> u8 {
        match addr {
            0x00000 => 0x11,
            0x00001 => 0x00,

            0x00002 => 0x02, // writable??
            0x00003 => 0x02,

            0x00004 => self.f0_irq_enable,
            0x00005 => self.f0_irq_status,

            0x00008 => 0x17,

            0x00009 => 0x00,
            0x0000A => 0x10,
            0x0000B => 0x00,

            0x00012 => 0x03,

            0x00109 => 0x00,
            0x0010A => 0x11,
            0x0010B => 0x00,

            0x01000..0x01100 => self.cis0[(addr & 0xFF) as usize],
            0x01100..0x01200 => self.cis1[(addr & 0xFF) as usize],

            _ => {
                debug!("NWIFI: unknown func0 read {addr:05X}");
                0
            }
        }
    }

    fn f0_write(&mut self, host: &mut DsiSdHost, addr: u32, val: u8) {
        if addr == 0x00004 {
            self.f0_irq_enable = val;
            self.update_irq(host);
            return;
        }

        debug!("NWIFI: unknown func0 write {addr:05X} {val:02X}");
    }

    /// The mailbox function 1 reads `addr` from, and the address that
    /// drains the RX buffer after it, if any.
    const fn f1_mailbox(addr: u32) -> Option<(usize, Option<u32>)> {
        Some(match addr {
            0x0000..0x0100 => (4, Some(0x00FF)),
            0x0100..0x0200 => (5, None),
            0x0200..0x0300 => (6, None),
            0x0300..0x0400 => (7, None),
            0x0400..0x0800 => return None,
            0x0800..0x1000 => (4, Some(0x0FFF)),
            0x1000..0x1800 => (5, None),
            0x1800..0x2000 => (6, None),
            0x2000..0x2800 => (7, None),
            _ => (4, Some(0x3FFF)),
        })
    }

    fn f1_read(&mut self, host: &mut DsiSdHost, addr: u32) -> u8 {
        if let Some((n, drain_at)) = Self::f1_mailbox(addr) {
            let ret = self.mailbox[n].read();
            if drain_at == Some(addr) {
                self.drain_rx_buffer(host);
            }
            self.update_irq_f1(host);
            return ret;
        }

        match addr {
            0x00400 => self.f1_irq_status,
            0x00401 => self.f1_irq_status_cpu,
            0x00402 => self.f1_irq_status_error,
            0x00403 => self.f1_irq_status_counter,

            0x00405 => {
                let mut ret = 0;
                for (bit, mailbox) in self.mailbox[4..8].iter().enumerate() {
                    if mailbox.level() >= 4 {
                        ret |= 1 << bit;
                    }
                }
                ret
            }

            0x00408..=0x0040B => self.mailbox[4].peek(addr & 3),

            0x00418 => self.f1_irq_enable,
            0x00419 => self.f1_irq_enable_cpu,
            0x0041A => self.f1_irq_enable_error,
            0x0041B => self.f1_irq_enable_counter,

            // GROSS FUCKING HACK
            0x00440 => {
                self.clear_irq_f1_counter(host, 0);
                0
            }
            0x00450 => 1, // HAX!!

            0x00474..=0x00477 => self.window_data.to_le_bytes()[(addr & 3) as usize],

            //printf("NWIFI: unknown func1 read %05X\n", addr);
            _ => 0,
        }
    }

    fn f1_write(&mut self, host: &mut DsiSdHost, addr: u32, val: u8) {
        if let Some((n, command_at)) = Self::f1_mailbox(addr) {
            // the same mailboxes, less 4: 0-3 are the ones from the host
            let n = n.wrapping_sub(4);
            if self.mailbox[n].is_full() {
                debug!("!!! NWIFI: MBOX{n} FULL");
            }
            self.mailbox[n].write(val);
            if command_at == Some(addr) {
                self.handle_command(host); // CHECKME for 3FFF
            }
            self.update_irq_f1(host);
            return;
        }

        let shift = (addr & 3) << 3;
        let set_byte = |reg: u32| (reg & !(0xFF << shift)) | (u32::from(val) << shift);
        match addr {
            0x00418 => {
                self.f1_irq_enable = val;
                self.update_irq_f1(host);
            }
            0x00419 => {
                self.f1_irq_enable_cpu = val;
                self.update_irq_f1(host);
            }
            0x0041A => {
                self.f1_irq_enable_error = val;
                self.update_irq_f1(host);
            }
            0x0041B => {
                self.f1_irq_enable_counter = val;
                self.update_irq_f1(host);
            }

            // GROSS FUCKING HACK
            0x00440 => self.clear_irq_f1_counter(host, 0),

            0x00474..=0x00477 => self.window_data = set_byte(self.window_data),

            0x00478 => {
                self.window_write_addr = set_byte(self.window_write_addr);
                self.window_write(self.window_write_addr, self.window_data);
            }
            0x00479..=0x0047B => self.window_write_addr = set_byte(self.window_write_addr),

            0x0047C => {
                self.window_read_addr = set_byte(self.window_read_addr);
                self.window_data = self.window_read(self.window_read_addr);
            }
            0x0047D..=0x0047F => self.window_read_addr = set_byte(self.window_read_addr),

            _ => debug!("NWIFI: unknown func1 write {addr:05X} {val:02X}"),
        }
    }

    fn sdio_read(&mut self, host: &mut DsiSdHost, func: u32, addr: u32) -> u8 {
        match func {
            0 => self.f0_read(addr),
            1 => self.f1_read(host, addr),
            _ => {
                debug!("NWIFI: unknown SDIO read {func} {addr:05X}");
                0
            }
        }
    }

    fn sdio_write(&mut self, host: &mut DsiSdHost, func: u32, addr: u32, val: u8) {
        match func {
            0 => self.f0_write(host, addr, val),
            1 => self.f1_write(host, addr, val),
            _ => debug!("NWIFI: unknown SDIO write {func} {addr:05X} {val:02X}"),
        }
    }

    // ---- SD commands -------------------------

    pub fn send_cmd(&mut self, host: &mut DsiSdHost, cmd: u32, param: u32) {
        match cmd {
            cmds::STOP_TRANSMISSION => {
                // stop command
                // CHECKME: does the SDIO controller actually send those??
                // DSi firmware sets it to send them
            }

            cmds::IO_RW_DIRECT => {
                let func = (param >> 28) & 0x7;
                let addr = (param >> 9) & 0x1_FFFF;

                let val = if param & (1 << 31) != 0 {
                    // write

                    let val = param as u8;
                    self.sdio_write(host, func, addr, val);
                    if param & (1 << 27) != 0 {
                        self.sdio_read(host, func, addr) // checkme
                    } else {
                        val
                    }
                } else {
                    // read

                    self.sdio_read(host, func, addr)
                };
                host.send_response(u32::from(val) | 0x1000, true);
            }

            cmds::IO_RW_EXTENDED => {
                let addr = (param >> 9) & 0x1_FFFF;

                self.transfer_cmd = param;
                self.transfer_addr = addr;
                if param & (1 << 27) != 0 {
                    self.rem_size = (param & 0x1FF) << 9; // checkme
                } else {
                    self.rem_size = param & 0x1FF;
                    if self.rem_size == 0 {
                        self.rem_size = 0x200;
                    }
                }

                if param & (1 << 31) != 0 {
                    // write

                    self.write_block(host);
                } else {
                    // read

                    self.read_block(host);
                }
                host.send_response(0x1000, true);
            }

            cmds::SDIO_OP_COND => host.send_response(0x80FF_FF00, true),
            cmds::GET_RCA | cmds::SELECT => host.send_response(0, true),

            _ => warn!("NWIFI: unknown CMD {cmd} {param:08X}"),
        }
    }

    pub fn send_acmd(&mut self, _host: &mut DsiSdHost, cmd: u32, param: u32) {
        warn!("NWIFI: unknown ACMD {cmd} {param:08X}");
    }

    pub fn continue_transfer(&mut self, host: &mut DsiSdHost) {
        if self.transfer_cmd & (1 << 31) != 0 {
            self.write_block(host);
        } else {
            self.read_block(host);
        }
    }

    fn next_transfer_addr(&mut self) {
        if self.transfer_cmd & (1 << 26) != 0 {
            self.transfer_addr = self.transfer_addr.wrapping_add(1) & 0x1_FFFF; // checkme
        }
    }

    fn read_block(&mut self, host: &mut DsiSdHost) {
        let func = (self.transfer_cmd >> 28) & 0x7;
        let len = if self.transfer_cmd & (1 << 27) != 0 { 0x200 } else { self.rem_size };

        let len = host.get_transferrable_len(len);

        let mut data = [0_u8; 0x200];
        for byte in data.iter_mut().take(len as usize) {
            *byte = self.sdio_read(host, func, self.transfer_addr);
            self.next_transfer_addr();
        }
        let len = host.data_rx(&data, len);

        if self.rem_size > 0 {
            self.rem_size = self.rem_size.wrapping_sub(len);
            // TODO? when it reaches 0
        }
    }

    fn write_block(&mut self, host: &mut DsiSdHost) {
        let func = (self.transfer_cmd >> 28) & 0x7;
        let len = if self.transfer_cmd & (1 << 27) != 0 { 0x200 } else { self.rem_size };

        let len = host.get_transferrable_len(len);

        let mut data = [0_u8; 0x200];
        let len = host.data_tx(&mut data, len);
        if len != 0 {
            for byte in data.iter().take(len as usize) {
                self.sdio_write(host, func, self.transfer_addr, *byte);
                self.next_transfer_addr();
            }

            if self.rem_size > 0 {
                self.rem_size = self.rem_size.wrapping_sub(len);
                // TODO? when it reaches 0
            }
        }
    }

    // ---- Firmware protocols ------------------

    fn handle_command(&mut self, host: &mut DsiSdHost) {
        match self.boot_phase {
            0 => self.bmi_command(host),
            1 => self.htc_command(host),
            2 => self.wmi_command(host),
            _ => {}
        }
    }

    fn bmi_command(&mut self, host: &mut DsiSdHost) {
        let cmd = self.mb_read32(0);

        match cmd {
            0x01 => {
                // BMI_DONE
                debug!("BMI_DONE");
                self.eeprom_ready = 1; // GROSS FUCKING HACK
                let ready_msg = [0x0A, 0x00, 0x08, 0x06, 0x16, 0x00];
                self.send_wmi_event(host, 0, 0x0001, &ready_msg);
                self.boot_phase = 1;
            }

            0x03 => {
                // BMI_WRITE_MEMORY
                let addr = self.mb_read32(0);
                let len = self.mb_read32(0);
                debug!("BMI mem write {addr:08X} {len:08X}");

                for _ in 0..len {
                    let _val = self.mailbox[0].read();

                    // TODO: do something with it!!
                }
            }

            0x04 => {
                // BMI_EXECUTE
                let entry = self.mb_read32(0);
                let arg = self.mb_read32(0);

                debug!("BMI_EXECUTE {entry:08X} {arg:08X}");

                // needs a response value. not checked in firmware, actual value depends on xtensa code...
                self.mb_write32(4, 0);
            }

            0x06 => {
                // BMI_READ_SOC_REGISTER
                let addr = self.mb_read32(0);
                let val = self.window_read(addr);
                self.mb_write32(4, val);
            }

            0x07 => {
                // BMI_WRITE_SOC_REGISTER
                let addr = self.mb_read32(0);
                let val = self.mb_read32(0);
                self.window_write(addr, val);
            }

            0x08 => {
                // BMI_GET_TARGET_ID
                self.mb_write32(4, 0xFFFF_FFFF);
                self.mb_write32(4, 0x0000_000C);
                self.mb_write32(4, self.rom_id);
                self.mb_write32(4, 0x0000_0002);
            }

            0x0D => {
                // BMI_LZ_STREAM_START
                let addr = self.mb_read32(0);
                debug!("BMI_LZ_STREAM_START {addr:08X}");
            }

            0x0E => {
                // BMI_LZ_DATA
                let len = self.mb_read32(0);
                debug!("BMI LZ write {len:08X}");

                for _ in 0..len {
                    let _val = self.mailbox[0].read();

                    // TODO: do something with it!!
                }
            }

            _ => warn!("unknown BMI command {cmd:08X}"),
        }
    }

    fn htc_command(&mut self, host: &mut DsiSdHost) {
        let _h0 = self.mb_read16(0);
        let len = self.mb_read16(0);
        let _h2 = self.mb_read16(0);

        let cmd = self.mb_read16(0);

        match cmd {
            0x0002 => {
                // service connect
                let svc_id = self.mb_read16(0);
                let conn_flags = self.mb_read16(0);
                let third = self.mb_read16(0);
                debug!("service connect {svc_id:04X} {conn_flags:04X} {third:04X}");

                // responses from hardware:
                // 0003 0100 00 01 0602 00 00
                // 0003 0101 00 02 0600 00 00
                // 0003 0102 00 03 0600 00 00
                // 0003 0103 00 04 0600 00 00
                // 0003 0104 00 05 0600 00 00
                let mut svc_resp = [0_u8; 8];
                svc_resp[0..2].copy_from_slice(&svc_id.to_le_bytes());
                svc_resp[2] = 0;
                svc_resp[3] = (svc_id as u8).wrapping_add(1);
                let max_size: u16 = if svc_id == 0x0100 { 0x0602 } else { 0x0600 }; // max message size
                svc_resp[4..6].copy_from_slice(&max_size.to_le_bytes());
                svc_resp[6..8].copy_from_slice(&0x0000_u16.to_le_bytes());
                self.send_wmi_event(host, 0, 0x0003, &svc_resp);
            }

            0x0004 => {
                // setup complete
                let mut ready_evt = [0_u8; 12];
                ready_evt[0..6].copy_from_slice(&self.eeprom[0xA..0x10]); // MAC address
                ready_evt[6] = 0x02;
                ready_evt[7] = 0;
                ready_evt[8..12].copy_from_slice(&0x2300_006C_u32.to_le_bytes());
                self.send_wmi_event(host, 1, 0x1001, &ready_evt);

                let country = u16::from_le_bytes([self.eeprom[0x008], self.eeprom[0x009]]);
                let regdomain_evt = (0x8000_0000 | u32::from(country & 0x0FFF)).to_le_bytes();
                self.send_wmi_event(host, 1, 0x1006, &regdomain_evt);

                self.boot_phase = 2;
                self.nds.schedule_event(EVENT_DSI_NWIFI, false, 33611, 0, 0);
            }

            _ => {
                warn!("unknown HTC command {cmd:04X}");
                let dump = self.mb_dump(len.into());
                debug!("{dump}");
            }
        }

        self.mb_drain(0);
    }

    fn wmi_command(&mut self, host: &mut DsiSdHost) {
        let h0 = self.mb_read16(0);
        let len = self.mb_read16(0);
        let h2 = self.mb_read16(0);

        let ep = h0 as u8;
        if ep > 0x01 {
            // data endpoints
            self.wmi_send_packet(len);
        } else {
            let cmd = self.mb_read16(0);

            match cmd {
                // connect to network
                0x0001 => self.wmi_connect_to_network(host),

                0x0003 => {
                    // disconnect
                    if self.connection_status != 1 {
                        warn!("WMI: ?? trying to disconnect while not connected");
                    }

                    debug!("WMI: disconnect");
                    self.connection_status = 0;

                    let mut reply = [0_u8; 11];
                    reply[0..2].copy_from_slice(&3_u16.to_le_bytes()); // checkme
                    reply[2..8].copy_from_slice(&AP_MAC);
                    reply[8] = 3; // disconnect reason (via cmd)
                    reply[9] = 0; // assoc-response length (none here)
                    reply[10] = 0; // we need atleast one byte here, even if there is no assoc-response
                    self.send_wmi_event(host, 1, 0x1003, &reply);
                }

                0x0004 => {
                    // synchronize
                    self.mailbox[0].read();
                    // TODO??
                }

                0x0005 => {
                    // create priority stream
                    // TODO???
                    // there's a lot of crap in there.
                }

                0x0007 => {
                    // start scan
                    let forcefg = self.mb_read32(0);
                    let legacy = self.mb_read32(0);
                    let scantime = self.mb_read32(0);
                    let forceinterval = self.mb_read32(0);
                    let scantype = self.mailbox[0].read();
                    let nchannels = self.mailbox[0].read();

                    debug!(
                        "WMI: start scan, forceFG={forcefg}, legacy={legacy}, scanTime={scantime}, interval={forceinterval}, scanType={scantype}, chan={nchannels}"
                    );

                    if self.scan_timer > 0 {
                        debug!(
                            "!! CHECKME: START SCAN BUT WAS ALREADY SCANNING ({})",
                            self.scan_timer
                        );
                    }

                    // checkme
                    self.scan_timer = scantime.wrapping_mul(8);
                }

                0x0008 => {
                    // set scan params
                    // TODO: do something with the params!!
                }

                0x0009 => {
                    // set BSS filter
                    // TODO: do something with the params!!
                    let bssfilter = self.mailbox[0].read();
                    self.mailbox[0].read();
                    self.mailbox[0].read();
                    self.mailbox[0].read();
                    let iemask = self.mb_read32(0);

                    debug!("WMI: set BSS filter, filter={bssfilter:02X}, iemask={iemask:08X}");
                }

                0x000A => {
                    // set probed BSSID
                    let id = self.mailbox[0].read();
                    let flags = self.mailbox[0].read();
                    let len = self.mailbox[0].read();

                    let ssid: Vec<u8> = (0..len.min(32)).map(|_| self.mailbox[0].read()).collect();
                    // the C string ends at the first zero
                    let ssid = ssid.split(|byte| *byte == 0).next().unwrap_or_default();
                    let ssid = String::from_utf8_lossy(ssid);

                    // TODO: store it somewhere
                    debug!(
                        "WMI: set probed SSID: id={id}, flags={flags:02X}, len={len}, SSID={ssid}"
                    );
                    self.send_bss_info = flags == 0 || ssid == AP_NAME;
                }

                0x000D => {
                    // set disconnect timeout
                    self.mailbox[0].read();
                    // TODO??
                }

                0x000E => {
                    // get channel list
                    const NCHAN: usize = 11; // TODO: customize??
                    let mut reply = [0_u8; 2 + (NCHAN * 2) + 2];

                    reply[0] = 0;
                    reply[1] = NCHAN as u8;
                    for (i, freq) in (0..NCHAN).zip((2412_u16..).step_by(5)) {
                        reply[2_usize.wrapping_add(i << 1)..][..2]
                            .copy_from_slice(&freq.to_le_bytes());
                    }
                    reply[2 + (NCHAN * 2)..][..2].copy_from_slice(&0_u16.to_le_bytes());

                    self.send_wmi_event(host, 1, 0x000E, &reply);
                }

                0x0011 => {
                    // set channel params
                    self.mailbox[0].read();
                    let scan = self.mailbox[0].read();
                    let phymode = self.mailbox[0].read();
                    let len = self.mailbox[0].read();

                    let channels: Vec<u16> = (0..len.min(32)).map(|_| self.mb_read16(0)).collect();

                    // TODO: store it somewhere
                    let list: String = channels.iter().map(|chan| format!("{chan},")).collect();
                    debug!(
                        "WMI: set channel params: scan={scan}, phymode={phymode}, len={len}, channels={list}"
                    );
                }

                0x0012 => {
                    // set power mode
                    self.mailbox[0].read();
                    // TODO??
                }

                0x0017 => {
                    // dummy?
                    self.mailbox[0].read();
                }

                // set error bitmask
                0x0022 => self.error_mask = self.mb_read32(0),

                0x002E => {
                    // extension shit
                    let extcmd = self.mb_read32(0);
                    match extcmd {
                        0x2008 => {
                            // 'heartbeat'??
                            let cookie = self.mb_read32(0);
                            let source = self.mb_read32(0);

                            let mut reply = [0_u8; 12];
                            reply[0..4].copy_from_slice(&0x3007_u32.to_le_bytes());
                            reply[4..8].copy_from_slice(&cookie.to_le_bytes());
                            reply[8..12].copy_from_slice(&source.to_le_bytes());

                            self.send_wmi_event(host, 1, 0x1010, &reply);
                        }

                        _ => warn!("WMI: unknown ext cmd 002E:{extcmd:04X}"),
                    }
                }

                0x003D => {
                    // set keepalive interval
                    self.mailbox[0].read();
                    // TODO??
                }

                0x0041 => {
                    // 'WMI_SET_WSC_STATUS_CMD'
                    self.mailbox[0].read();
                    // TODO??
                }

                0x0047 => {
                    // cmd47 -- timer shenanigans??
                }

                0x0048 => {
                    // not supported by DSi??
                    self.mb_read32(0);
                    self.mb_read32(0);
                    self.mailbox[0].read();
                    self.mailbox[0].read();
                }

                0x0049 => {
                    // 'host exit notify'
                }

                0xF000 => {
                    // set bitrate
                    // TODO!
                    self.mailbox[0].read();
                    self.mailbox[0].read();
                    self.mailbox[0].read();
                }

                _ => {
                    warn!("unknown WMI command {cmd:04X} (header: {h0:04X}:{len:04X}:{h2:04X})");
                    let dump = self.mb_dump(i32::from(len).wrapping_sub(2));
                    debug!("{dump}");
                }
            }
        }

        if h0 & (1 << 8) != 0 {
            self.send_wmi_ack(host, ep);
        }

        self.mb_drain(0);
    }

    fn wmi_connect_to_network(&mut self, host: &mut DsiSdHost) {
        let kind = self.mailbox[0].read();
        let auth11 = self.mailbox[0].read();
        let auth = self.mailbox[0].read();
        let p_crypto_type = self.mailbox[0].read();
        let _p_crypto_len = self.mailbox[0].read();
        let g_crypto_type = self.mailbox[0].read();
        let _g_crypto_len = self.mailbox[0].read();
        let ssid_len = self.mailbox[0].read();

        let mut ssid = [0_u8; 32];
        for byte in &mut ssid {
            *byte = self.mailbox[0].read();
        }
        let ssid = &ssid[..usize::from(ssid_len).min(32)];
        let ssid = ssid.split(|byte| *byte == 0).next().unwrap_or_default();

        let _channel = self.mb_read16(0);

        let mut bssid = [0_u8; 6];
        bssid[0..4].copy_from_slice(&self.mb_read32(0).to_le_bytes());
        bssid[4..6].copy_from_slice(&self.mb_read16(0).to_le_bytes());

        let _flags = self.mb_read32(0);

        if kind != 0x01
            || auth11 != 0x01
            || auth != 0x01
            || p_crypto_type != 0x01
            || g_crypto_type != 0x01
            || bssid != AP_MAC
        {
            error!("WMI_Connect: bad parameters");
            // TODO: send disconnect??
            return;
        }

        debug!("WMI: connecting to network {}", String::from_utf8_lossy(ssid));

        let mut reply = [0_u8; 20];

        // hope this is right!
        reply[0..2].copy_from_slice(&2437_u16.to_le_bytes()); // channel
        reply[2..8].copy_from_slice(&AP_MAC); // BSSID
        reply[8..10].copy_from_slice(&128_u16.to_le_bytes()); // listen interval
        reply[10..12].copy_from_slice(&128_u16.to_le_bytes()); // beacon interval
        reply[12..16].copy_from_slice(&0x01_u32.to_le_bytes()); // network type

        reply[16] = 0x16; // beaconIeLen ???
        reply[17] = 0x2F; // assocReqLen
        reply[18] = 0x16; // assocRespLen
        reply[19] = 0; // ?????

        self.send_wmi_event(host, 1, 0x1002, &reply);

        self.connection_status = 1;
    }

    fn wmi_send_packet(&mut self, len: u16) {
        if self.connection_status != 1 {
            warn!("WMI: !! trying to send shit while not connected");
            // TODO: report error??
            return;
        }

        // header???
        // packets with bit1=1 are something special (sync??)
        // otherwise, ????
        // header is 001C on ARP frames, 0000 otherwise
        let hdr = self.mb_read16(0).swap_bytes();
        let kind = hdr & 0x0003;

        if kind == 2 {
            // data sync
            debug!("WMI: data sync");

            /*Mailbox[8].Write(2);    // eid
            Mailbox[8].Write(0x00);  // flags
            MB_Write16(8, 2);         // data length
            Mailbox[8].Write(0);     //
            Mailbox[8].Write(0);     //
            MB_Write16(8, 0x0200);    //

            DrainRXBuffer();*/
            return;
        }

        if kind != 0 {
            debug!("WMI: special frame {hdr:04X} len={len}");
            let dump = self.mb_dump(i32::from(len).wrapping_sub(2));
            debug!("{dump}");
            return;
        }

        debug!("WMI: send packet, hdr={hdr:04X}, len={len}");

        let mut dstmac = [0_u8; 6];
        let mut srcmac = [0_u8; 6];
        dstmac[0..4].copy_from_slice(&self.mb_read32(0).to_le_bytes());
        dstmac[4..6].copy_from_slice(&self.mb_read16(0).to_le_bytes());
        srcmac[0..4].copy_from_slice(&self.mb_read32(0).to_le_bytes());
        srcmac[4..6].copy_from_slice(&self.mb_read16(0).to_le_bytes());
        let plen = self.mb_read16(0).swap_bytes();

        let max = i32::from(len).wrapping_sub(16);
        if i32::from(plen) > max {
            error!("WMI: bad packet length {plen} > {max}");
            return;
        }

        let h0 = self.mb_read32(0);
        let h1 = self.mb_read16(0);

        if h0 != 0x0003_AAAA || h1 != 0x0000 {
            error!("WMI: bad LLC/SLIP header");
            return;
        }

        let ethertype = self.mb_read16(0);

        let lan_len = usize::from(plen).wrapping_sub(8).wrapping_add(14);

        self.lan_buffer[0..6].copy_from_slice(&dstmac); // destination MAC
        self.lan_buffer[6..12].copy_from_slice(&srcmac); // source MAC
        self.lan_buffer[12..14].copy_from_slice(&ethertype.to_le_bytes()); // type
        for i in 14..lan_len {
            let byte = self.mailbox[0].read();
            // melonDS would write past its buffer here
            if let Some(slot) = self.lan_buffer.get_mut(i) {
                *slot = byte;
            }
        }

        let lan_len = lan_len.min(self.lan_buffer.len());
        self.nds.platform.net_send_packet(&self.lan_buffer[..lan_len]);
    }

    fn send_wmi_event(&mut self, host: &mut DsiSdHost, ep: u8, id: u16, data: &[u8]) {
        let len = data.len() as u32;
        if !self.mailbox[8].can_fit(6_u32.wrapping_add(len).wrapping_add(2 + 8)) {
            error!("NWifi: !! not enough space in RX buffer for WMI event {id:04X}");
            return;
        }

        self.mailbox[8].write(ep); // eid
        self.mailbox[8].write(0x02); // flags (trailer)
        self.mb_write16(8, (len as u16).wrapping_add(2 + 8)); // data length (plus event ID and trailer)
        self.mailbox[8].write(8); // trailer length
        self.mailbox[8].write(0); //
        self.mb_write16(8, id); // event ID

        for byte in data {
            self.mailbox[8].write(*byte);
        }

        // trailer
        for byte in [0x02, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00] {
            self.mailbox[8].write(byte);
        }

        self.drain_rx_buffer(host);
    }

    fn send_wmi_ack(&mut self, host: &mut DsiSdHost, ep: u8) {
        if !self.mailbox[8].can_fit(6 + 12) {
            error!("NWifi: !! not enough space in RX buffer for WMI ack (ep #{ep})");
            return;
        }

        self.mailbox[8].write(0); // eid
        self.mailbox[8].write(0x02); // flags (trailer)
        self.mb_write16(8, 0xC); // data length (plus trailer)
        self.mailbox[8].write(0xC); // trailer length
        self.mailbox[8].write(0); //

        // credit report
        for byte in [0x01, 0x02, ep, 0x01] {
            self.mailbox[8].write(byte);
        }

        // lookahead
        for byte in [0x02, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00] {
            self.mailbox[8].write(byte);
        }

        self.drain_rx_buffer(host);
    }

    fn send_wmi_bss_info(&mut self, host: &mut DsiSdHost, kind: u8, data: &[u8]) {
        if !self.send_bss_info {
            info!("NWifi: melonAP filtered, not sending WMI BSSINFO event");
            return;
        }

        let len = data.len() as u32;
        if !self.mailbox[8].can_fit(6_u32.wrapping_add(len).wrapping_add(2 + 16)) {
            error!("NWifi: !! not enough space in RX buffer for WMI BSSINFO event");
            return;
        }

        // TODO: check when version>=2 frame type is used?
        // I observed the version<2 variant on my DSi

        self.mailbox[8].write(1); // eid
        self.mailbox[8].write(0x00); // flags
        self.mb_write16(8, (len as u16).wrapping_add(2 + 16)); // data length (plus event ID and trailer)
        self.mailbox[8].write(0xFF); // trailer length
        self.mailbox[8].write(0xFF); //
        self.mb_write16(8, 0x1004); // event ID

        self.mb_write16(8, 2437); // channel (6) (checkme!)
        self.mailbox[8].write(kind);
        self.mailbox[8].write(0x1B); // 'snr'
        self.mb_write16(8, 0xFFBC); // RSSI
        self.mb_write32(8, u32::from_le_bytes([AP_MAC[0], AP_MAC[1], AP_MAC[2], AP_MAC[3]]));
        self.mb_write16(8, u16::from_le_bytes([AP_MAC[4], AP_MAC[5]]));
        self.mb_write32(8, 0); // ieMask

        for byte in data {
            self.mailbox[8].write(*byte);
        }

        self.drain_rx_buffer(host);
    }

    fn check_rx(&mut self, host: &mut DsiSdHost) {
        if !self.mailbox[8].can_fit(2048) {
            return;
        }

        let mut rxlen = self.nds.platform.net_recv_packet(&mut self.lan_buffer);
        while rxlen > 0 {
            let buf = &self.lan_buffer;
            let mac = &self.eeprom[0x00A..0x010];

            // check destination MAC
            let broadcast = buf[0..6] == [0xFF; 6];
            // or check source MAC, in case we get a packet we just sent out
            if (!broadcast && buf[0..6] != *mac) || buf[6..12] == *mac {
                rxlen = self.nds.platform.net_recv_packet(&mut self.lan_buffer);
                continue;
            }

            // packet is good

            let ethertype = u16::from_le_bytes([buf[12], buf[13]]);
            debug!("WMI: receive packet {ethertype:04X}, len={rxlen}");

            let datalen = (rxlen as u32).wrapping_sub(14); // length of packet body

            //if (*(u16*)&LANBuffer[12] == 0x0608) // HAX!!!
            //    hdr = 0x1C00;
            let hdr = 0x80;

            // TODO: not hardcode the endpoint ID!!
            let ep = 2;

            let word = |at: usize| {
                let mut bytes = [0; 4];
                bytes.copy_from_slice(&buf[at..][..4]);
                u32::from_le_bytes(bytes)
            };
            let half = |at: usize| {
                let mut bytes = [0; 2];
                bytes.copy_from_slice(&buf[at..][..2]);
                u16::from_le_bytes(bytes)
            };
            let (dst_lo, dst_hi, src_lo, src_hi) = (word(0), half(4), word(6), half(10));

            self.mailbox[8].write(ep);
            self.mailbox[8].write(0x00);
            self.mb_write16(8, (datalen as u16).wrapping_add(16 + 8));
            self.mailbox[8].write(0);
            self.mailbox[8].write(0);

            self.mb_write16(8, hdr);
            self.mb_write32(8, dst_lo);
            self.mb_write16(8, dst_hi);
            self.mb_write32(8, src_lo);
            self.mb_write16(8, src_hi);
            let plen = (datalen as u16).wrapping_add(8).swap_bytes();
            self.mb_write16(8, plen);

            self.mb_write16(8, 0xAAAA);
            self.mb_write16(8, 0x0003);
            self.mb_write16(8, 0x0000);
            self.mb_write16(8, ethertype);

            for i in 14..rxlen.min(self.lan_buffer.len()) {
                self.mailbox[8].write(self.lan_buffer[i]);
            }

            self.drain_rx_buffer(host);
            return;
        }
    }

    // ---- The chip's memory window ------------

    fn window_read(&self, addr: u32) -> u32 {
        debug!("NWifi: window read {addr:08X}");

        if addr & 0xFF_FF00 == self.host_int_addr {
            // RAM host interest area
            // TODO: different base based on hardware version

            return match addr & 0xFF {
                // base address of EEPROM data
                // TODO find what the actual address is!
                0x54 => 0x1F_FC00,
                0x58 => self.eeprom_ready,
                _ => 0,
            };
        }

        // hax
        if addr & 0x1F_FC00 == 0x1F_FC00 {
            let at = (addr & 0x3FF) as usize;
            // melonDS reads past the EEPROM at the last three addresses
            let byte = |i: usize| self.eeprom.get(at.wrapping_add(i)).copied().unwrap_or(0);
            return u32::from_le_bytes([byte(0), byte(1), byte(2), byte(3)]);
        }

        match addr {
            0x40EC => self.chip_id, // chip ID

            // SOC_RESET_CAUSE
            0x40C0 => 2,

            _ => 0,
        }
    }

    #[allow(clippy::unused_self)]
    fn window_write(&self, addr: u32, val: u32) {
        debug!("NWifi: window write {addr:08X} {val:08X}");
    }

    fn drain_rx_buffer(&mut self, host: &mut DsiSdHost) {
        while self.mailbox[8].level() >= 6 {
            let len = u16::from_le_bytes([self.mailbox[8].peek(2), self.mailbox[8].peek(3)]);
            let totallen = u32::from(len).wrapping_add(6);
            let required = totallen.wrapping_add(0x7F) & !0x7F;

            if !self.mailbox[4].can_fit(required) {
                break;
            }

            for i in 0..required {
                let byte = if i < totallen { self.mailbox[8].read() } else { 0 };
                self.mailbox[4].write(byte);
            }
        }

        self.update_irq_f1(host);
    }

    /// `MSTimer`, every millisecond once the firmware is up.
    pub fn ms_timer(&mut self, host: &mut DsiSdHost, _param: u32) {
        self.beacon_timer = self.beacon_timer.wrapping_add(1);

        if self.scan_timer > 0 {
            self.scan_timer = self.scan_timer.wrapping_sub(1);

            // send a beacon
            if self.beacon_timer & 0x7F == 0 {
                let beacon: [u8; 40] = [
                    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // timestamp
                    0x80, 0x00, // beacon interval
                    0x21, 0x00, // capability,
                    0x01, 0x08, 0x82, 0x84, 0x8B, 0x96, 0x0C, 0x12, 0x18, 0x24, // rates
                    0x03, 0x01, 0x06, // channel
                    0x05, 0x04, 0x00, 0x00, 0x00, 0x00, // TIM
                    0x00, 0x07, b'm', b'e', b'l', b'o', b'n', b'A', b'P', // SSID
                ];

                self.send_wmi_bss_info(host, 0x01, &beacon);
                debug!("send beacon");
            }

            if self.scan_timer == 0 {
                let status = 0_u32.to_le_bytes();
                self.send_wmi_event(host, 1, 0x100A, &status);
            }
        }

        if self.connection_status == 1 {
            //if (Mailbox[4].IsEmpty())
            self.check_rx(host);
        }

        self.nds.schedule_event(EVENT_DSI_NWIFI, true, 33611, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn nwifi() -> (Box<Nds>, DsiNWifi, DsiSdHost) {
        let mut nds = Nds::new_for_test();
        let mut nw = DsiNWifi::new(nds.test_ptr());
        let mut host = DsiSdHost::new(nds.test_ptr(), 1);
        host.reset();
        nw.reset();
        (nds, nw, host)
    }

    #[test]
    fn the_cis_tables_are_read_through_function_0() {
        let (_nds, mut nw, mut host) = nwifi();
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1000), 0x01);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1005), 0x20);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1100), 0x20);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1140), 0x01, "the last byte of CIS1");
        let chip = u8::from(nw.chip_id >= 0x0D00_0000);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1009), chip);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_1104), chip);
        assert_eq!(nw.sdio_read(&mut host, 0, 0x0_0000), 0x11);
    }

    #[test]
    fn bmi_get_target_id_answers_in_mailbox_4() {
        let (_nds, mut nw, mut host) = nwifi();
        for byte in 0x08_u32.to_le_bytes() {
            nw.mailbox[0].write(byte);
        }
        nw.bmi_command(&mut host);
        assert!(nw.mailbox[0].is_empty());
        let answer: Vec<u32> = (0..4).map(|_| nw.mb_read32(4)).collect();
        assert_eq!(answer, [0xFFFF_FFFF, 0x0000_000C, nw.rom_id, 0x0000_0002]);
        assert!(nw.mailbox[4].is_empty());
    }
}
