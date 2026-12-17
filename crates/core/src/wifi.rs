//! `Wifi.cpp`: the transceiver.
//!
//! ```text
//!   04800000  registers ──► RAM at 04804000: TX frames, RX ring buffer
//!   us_timer, every 8 µs:
//!     TX slots ─► process_tx ─► Platform (local multiplayer), WifiAp
//!     Platform, WifiAp ─► check_rx ─► start_rx ─► RAM ─► finish_rx
//! ```
//!
//! multiplayer host TX sequence:
//! 1. preamble
//! 2. IRQ7
//! 3. send data
//! 4. optional IRQ1
//! 5. wait for client replies (duration: 16 + ((10 * `CMD_REPLYTIME`) * numclients) + ack preamble (96))
//! 6. IRQ7
//! 7. send ack (32 bytes)
//! 8. optional IRQ1, along with IRQ12 if the transfer was successful or if
//!    there's no time left for a retry
//!
//! if the transfer has to be retried (for example, didn't get replies from all clients)
//! and there is time, it repeats the sequence
//!
//! if there isn't enough time left on `CMD_COUNT`, IRQ12 is triggered alone when
//! `CMD_COUNT` is 10, and the packet txheader[0] is set to 5
//!
//! RFSTATUS values:
//! - 0 = initial
//! - 1 = waiting for incoming packets
//! - 2 = switching from RX to TX
//! - 3 = TX
//! - 4 = switching from TX to RX
//! - 5 = MP host data sent, waiting for replies (RFPINS=0x0084)
//! - 6 = RX
//! - 7 = switching from RX reply to TX ack
//! - 8 = MP client sending reply, MP host sending ack (RFPINS=0x0046)
//! - 9 = idle

// wifi TODO:
// * RXSTAT
// * TX errors (if applicable)

use self::reg::*;
use crate::{
    logging::{debug, error, info, warn},
    mem::boxed_array,
    nds::{EVENT_WIFI, IRQ_WIFI, Nds, NdsPtr},
    savestate::Savestate,
    spi_firmware::{CONSOLE_DS, CONSOLE_DS_LITE, CONSOLE_DSI, header, read16, write16},
    wifi_ap::WifiAp,
};

/// The registers' offsets.
pub mod reg {
    pub const W_ID: u32 = 0x000;

    pub const W_MODE_RESET: u32 = 0x004;
    pub const W_MODE_WEP: u32 = 0x006;
    pub const W_TX_STAT_CNT: u32 = 0x008;
    pub const W_IF: u32 = 0x010;
    pub const W_IE: u32 = 0x012;

    pub const W_MAC_ADDR0: u32 = 0x018;
    pub const W_MAC_ADDR1: u32 = 0x01A;
    pub const W_MAC_ADDR2: u32 = 0x01C;
    pub const W_BSSID0: u32 = 0x020;
    pub const W_BSSID1: u32 = 0x022;
    pub const W_BSSID2: u32 = 0x024;
    pub const W_AID_LOW: u32 = 0x028;
    pub const W_AID_FULL: u32 = 0x02A;

    pub const W_TX_RETRY_LIMIT: u32 = 0x02C;
    pub const W_RX_CNT: u32 = 0x030;
    pub const W_WEP_CNT: u32 = 0x032;

    pub const W_TRX_POWER: u32 = 0x034;
    pub const W_POWER_US: u32 = 0x036;
    pub const W_POWER_TX: u32 = 0x038;
    pub const W_POWER_STATE: u32 = 0x03C;
    pub const W_POWER_FORCE: u32 = 0x040;
    pub const W_POWER_DOWN_CTRL: u32 = 0x048;

    pub const W_RANDOM: u32 = 0x044;

    pub const W_RX_BUF_BEGIN: u32 = 0x050;
    pub const W_RX_BUF_END: u32 = 0x052;
    pub const W_RX_BUF_WRITE_CURSOR: u32 = 0x054;
    pub const W_RX_BUF_WRITE_ADDR: u32 = 0x056;
    pub const W_RX_BUF_READ_ADDR: u32 = 0x058;
    pub const W_RX_BUF_READ_CURSOR: u32 = 0x05A;
    pub const W_RX_BUF_COUNT: u32 = 0x05C;
    pub const W_RX_BUF_DATA_READ: u32 = 0x060;
    pub const W_RX_BUF_GAP_ADDR: u32 = 0x062;
    pub const W_RX_BUF_GAP_SIZE: u32 = 0x064;

    pub const W_TX_BUF_WRITE_ADDR: u32 = 0x068;
    pub const W_TX_BUF_COUNT: u32 = 0x06C;
    pub const W_TX_BUF_DATA_WRITE: u32 = 0x070;
    pub const W_TX_BUF_GAP_ADDR: u32 = 0x074;
    pub const W_TX_BUF_GAP_SIZE: u32 = 0x076;

    pub const W_TX_SLOT_BEACON: u32 = 0x080;
    pub const W_TX_BEACON_TIM: u32 = 0x084;
    pub const W_LISTEN_COUNT: u32 = 0x088;
    pub const W_BEACON_INTERVAL: u32 = 0x08C;
    pub const W_LISTEN_INTERVAL: u32 = 0x08E;
    pub const W_TX_SLOT_CMD: u32 = 0x090;
    pub const W_TX_SLOT_REPLY1: u32 = 0x094;
    pub const W_TX_SLOT_REPLY2: u32 = 0x098;
    pub const W_TX_SLOT_LOC1: u32 = 0x0A0;
    pub const W_TX_SLOT_LOC2: u32 = 0x0A4;
    pub const W_TX_SLOT_LOC3: u32 = 0x0A8;
    pub const W_TX_REQ_RESET: u32 = 0x0AC;
    pub const W_TX_REQ_SET: u32 = 0x0AE;
    pub const W_TX_REQ_READ: u32 = 0x0B0;
    pub const W_TX_SLOT_RESET: u32 = 0x0B4;
    pub const W_TX_BUSY: u32 = 0x0B6;
    pub const W_TX_STAT: u32 = 0x0B8;
    pub const W_PREAMBLE: u32 = 0x0BC;
    pub const W_CMD_TOTAL_TIME: u32 = 0x0C0;
    pub const W_CMD_REPLY_TIME: u32 = 0x0C4;
    pub const W_RX_FILTER: u32 = 0x0D0;
    pub const W_RX_LEN_CROP: u32 = 0x0DA;
    pub const W_RX_FILTER2: u32 = 0x0E0;

    pub const W_US_COUNT_CNT: u32 = 0x0E8;
    pub const W_US_COMPARE_CNT: u32 = 0x0EA;
    pub const W_CMD_COUNT_CNT: u32 = 0x0EE;

    pub const W_US_COMPARE0: u32 = 0x0F0;
    pub const W_US_COMPARE3: u32 = 0x0F6;
    pub const W_US_COUNT0: u32 = 0x0F8;
    pub const W_US_COUNT3: u32 = 0x0FE;

    pub const W_CONTENT_FREE: u32 = 0x10C;
    pub const W_PRE_BEACON: u32 = 0x110;
    pub const W_CMD_COUNT: u32 = 0x118;
    pub const W_BEACON_COUNT1: u32 = 0x11C;
    pub const W_BEACON_COUNT2: u32 = 0x134;

    pub const W_BB_CNT: u32 = 0x158;
    pub const W_BB_WRITE: u32 = 0x15A;
    pub const W_BB_READ: u32 = 0x15C;
    pub const W_BB_BUSY: u32 = 0x15E;

    pub const W_RF_DATA2: u32 = 0x17C;
    pub const W_RF_DATA1: u32 = 0x17E;
    pub const W_RF_BUSY: u32 = 0x180;
    pub const W_RF_CNT: u32 = 0x184;

    pub const W_TX_HEADER_CNT: u32 = 0x194;
    pub const W_RF_PINS: u32 = 0x19C;

    pub const W_RX_STAT_INC_IF: u32 = 0x1A8;
    pub const W_RX_STAT_HALF_IF: u32 = 0x1AC;
    pub const W_RX_COUNT: u32 = 0x1C4;

    /// Counts for 16 clients, 8 bits each.
    pub const W_CMD_STAT0: u32 = 0x1D0;
    pub const W_CMD_STAT7: u32 = 0x1DE;

    pub const W_TX_SEQ_NO: u32 = 0x210;
    pub const W_RF_STATUS: u32 = 0x214;
    pub const W_IF_SET: u32 = 0x21C;
    pub const W_RXTX_ADDR: u32 = 0x268;
}

// destination MACs for MP frames
const MP_CMD_MAC: [u8; 6] = [0x03, 0x09, 0xBF, 0x00, 0x00, 0x00];
const MP_REPLY_MAC: [u8; 6] = [0x03, 0x09, 0xBF, 0x00, 0x00, 0x10];
const MP_ACK_MAC: [u8; 6] = [0x03, 0x09, 0xBF, 0x00, 0x00, 0x03];

/// µs per call of `us_timer`
const TIMER_INTERVAL: i32 = 8;
const TIME_CHECK_MASK: u32 = !7;

/// `Wifi::com_status`
const COM_RX: u32 = 0x1;
const COM_TX: u32 = 0x2;

/// A flag in the RX header.
const FROM_BSS: u16 = 0x8000;

const NO_SLOT: u32 = u32::MAX;
const SLOT_CMD: usize = 1;
const SLOT_BEACON: usize = 4;
const SLOT_REPLY: usize = 5;

const RX_BUFFER_SIZE: usize = 2048;
/// Per client, in the buffer of `Platform::mp_recv_replies`.
const REPLY_SIZE: usize = 1024;

/// Registers of the baseband chip that cannot be written, with their values.
const BB_FIXED: [(u8, u8); 21] = [
    (0x00, 0x6D),
    (0x0D, 0x00),
    (0x0E, 0x00),
    (0x0F, 0x00),
    (0x10, 0x00),
    (0x11, 0x00),
    (0x12, 0x00),
    (0x16, 0x00),
    (0x17, 0x00),
    (0x18, 0x00),
    (0x19, 0x00),
    (0x1A, 0x00),
    (0x27, 0x00),
    (0x4D, 0x00), // 00 or BF
    (0x5D, 0x01),
    (0x5E, 0x00),
    (0x5F, 0x00),
    (0x60, 0x00),
    (0x61, 0x00),
    (0x64, 0xFF), // FF or 3F
    (0x66, 0x00),
];
/// All of them from here on are.
const BB_FIXED_REST: usize = 0x69;

// CONSOLE_* of the iQue models
const CONSOLE_IQUE_DS: u8 = 0x43;
const CONSOLE_IQUE_DS_LITE: u8 = 0x63;

const RF_CHIP_TYPE3: u8 = 3;

#[derive(Debug, Clone, Copy, Default)]
struct TxSlot {
    valid: bool,
    /// Of the 12-byte TX header, in RAM.
    addr: u16,
    length: u16,
    /// Mbit/s, 1 or 2
    rate: u8,
    cur_phase: u8,
    cur_phase_time: i32,
    halfword_time_mask: u32,
}

impl TxSlot {
    /// µs per byte
    const fn byte_time(&self) -> u32 {
        if self.rate == 2 { 4 } else { 8 }
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        file.bool32(&mut self.valid);
        file.var(&mut self.addr);
        file.var(&mut self.length);
        file.var(&mut self.rate);
        file.var(&mut self.cur_phase);
        file.var(&mut self.cur_phase_time);
        file.var(&mut self.halfword_time_mask);
    }
}

pub struct Wifi {
    nds: NdsPtr,

    ram: Box<[u8; 0x2000]>,
    io: Box<[u16; 0x800]>,

    enabled: bool,
    power_on: bool,

    timer_error: i32,

    random: u16,

    /// general, always-on microsecond counter
    us_timestamp: u64,

    us_counter: u64,
    us_compare: u64,
    block_beacon_irq14: bool,

    cmd_counter: u32,

    bb_regs: [u8; 0x100],
    /// Non-zero for those that cannot be written.
    bb_regs_ro: [u8; 0x100],

    rf_version: u8,
    rf_regs: [u32; 0x40],

    rf_channel_index: [u32; 2],
    rf_channel_data: [[u32; 2]; 14],
    /// `1..=14`, 0 if the RF registers select none.
    cur_channel: i32,

    tx_slots: [TxSlot; 6],
    tx_buffer: Box<[u8; 0x2000]>,

    rx_buffer: Box<[u8; RX_BUFFER_SIZE]>,
    rx_buffer_ptr: u32,
    rx_time: i32,
    rx_halfword_time_mask: u32,

    /// 0=waiting for packets  1=receiving  2=sending
    com_status: u32,
    tx_cur_slot: u32,
    rx_counter: u32,

    mp_reply_timer: i32,
    mp_client_mask: u16,
    mp_client_fail: u16,

    mp_client_replies: Box<[u8; 15 * REPLY_SIZE]>,

    mp_last_seqno: u16,

    us_until_power_on: i32,

    // MULTIPLAYER SYNC APPARATUS
    is_mp: bool,
    is_mp_client: bool,
    /// for clients: timestamp for next sync point
    next_sync: u64,
    rx_timestamp: u64,

    ap: WifiAp,
}

fn rx_mac(buffer: &[u8; RX_BUFFER_SIZE], at: usize) -> [u8; 6] {
    buffer[at..].first_chunk().copied().unwrap_or_default()
}

fn num_clients(bitmask: u16) -> u32 {
    (bitmask & 0xFFFE).count_ones()
}

const fn bit(val: u16, bit: u32) -> bool {
    val & 1_u16.wrapping_shl(bit) != 0
}

impl Wifi {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            ram: boxed_array(0),
            io: boxed_array(0),
            enabled: false,
            power_on: false,
            timer_error: 0,
            random: 1,
            us_timestamp: 0,
            us_counter: 0,
            us_compare: 0,
            block_beacon_irq14: false,
            cmd_counter: 0,
            bb_regs: [0; 0x100],
            bb_regs_ro: [0; 0x100],
            rf_version: 0,
            rf_regs: [0; 0x40],
            rf_channel_index: [0; 2],
            rf_channel_data: [[0; 2]; 14],
            cur_channel: 0,
            tx_slots: [TxSlot::default(); 6],
            tx_buffer: boxed_array(0),
            rx_buffer: boxed_array(0),
            rx_buffer_ptr: 0,
            rx_time: 0,
            rx_halfword_time_mask: u32::MAX,
            com_status: 0,
            tx_cur_slot: NO_SLOT,
            rx_counter: 0,
            mp_reply_timer: 0,
            mp_client_mask: 0,
            mp_client_fail: 0,
            mp_client_replies: boxed_array(0),
            mp_last_seqno: 0xFFFF,
            us_until_power_on: 0,
            is_mp: false,
            is_mp_client: false,
            next_sync: 0,
            rx_timestamp: 0,
            ap: WifiAp::default(),
        }
    }

    pub fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(EVENT_WIFI, &[|nds, _| nds.wifi.us_timer()]);
    }

    /// Call this after the firmware changed, too.
    pub fn reset(&mut self) {
        let timer_error = self.timer_error;
        *self = Self { timer_error, ..Self::new(self.nds) };

        for (id, val) in BB_FIXED {
            self.bb_regs[usize::from(id)] = val;
            self.bb_regs_ro[usize::from(id)] = 1;
        }
        self.bb_regs_ro[BB_FIXED_REST..].fill(1);

        let console = self.load_firmware();
        self.set_io(
            W_ID,
            match console {
                CONSOLE_DS | CONSOLE_IQUE_DS => 0x1440,
                CONSOLE_DS_LITE | CONSOLE_IQUE_DS_LITE => 0xC340,
                // DSi has the modern DS-wifi variant
                CONSOLE_DSI if self.nds.console_type == 1 => 0xC340,
                _ => {
                    warn!("wifi: unknown console type {console:02X}");
                    0x1440
                }
            },
        );

        for addr in [W_MAC_ADDR0, W_MAC_ADDR1, W_MAC_ADDR2, W_BSSID0, W_BSSID1, W_BSSID2] {
            self.set_io(addr, 0xFFFF);
        }

        // TODO: find out what the initial values are
        self.set_io(W_POWER_US, 0x0001);
    }

    /// load channel index/data from the firmware
    /// the current channel will be determined by RF settings
    /// so we compare the two 'most important' RF registers to these values to figure out which
    /// channel is selected
    ///
    /// Returns the console type.
    fn load_firmware(&mut self) -> u8 {
        /// The 14 channels' values of two registers, 3 bytes each.
        const TYPE2_RF56: usize = 0xF2;
        /// A register's number, then its 14 values.
        const TYPE3_RF: [usize; 2] = [0x116, 0x125];

        let nds = self.nds;
        let fw = nds.spi.firmware_mem.firmware.bytes();

        self.rf_version = fw[header::RF_CHIP_TYPE];
        if self.rf_version == RF_CHIP_TYPE3 {
            for (i, start) in TYPE3_RF.into_iter().enumerate() {
                let [index, values @ ..] = &fw[start..=start.wrapping_add(14)] else { continue };
                self.rf_channel_index[i] = u32::from(*index);
                for (channel, val) in self.rf_channel_data.iter_mut().zip(values) {
                    channel[i] = u32::from(*val);
                }
            }
        } else {
            let values = fw[TYPE2_RF56..].as_chunks::<3>().0.as_chunks::<2>().0;
            let channels = self.rf_channel_data.iter_mut().zip(values);
            for (channel, regs) in channels {
                *channel = regs.map(|[a, b, c]| u32::from_le_bytes([a, b, c & 0x03, 0]));
            }
            self.rf_channel_index = values[0].map(|[_, _, c]| u32::from(c >> 2));
        }
        fw[header::CONSOLE_TYPE]
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"WIFI");

        // berp.
        // not sure we're saving enough shit at all there.
        // also: savestate and wifi can't fucking work together!!
        // or it can but you would be disconnected

        file.var_array(&mut *self.ram);
        file.var_array(&mut *self.io);

        file.bool32(&mut self.enabled);
        file.bool32(&mut self.power_on);

        file.var(&mut self.random);

        file.var(&mut self.timer_error);

        file.var(&mut self.bb_regs);
        file.var(&mut self.bb_regs_ro);

        file.var(&mut self.rf_version);
        file.var(&mut self.rf_regs);

        file.var(&mut self.cur_channel);

        file.var(&mut self.us_counter);
        file.var(&mut self.us_compare);
        file.bool32(&mut self.block_beacon_irq14);

        file.var(&mut self.cmd_counter);

        file.var(&mut self.us_timestamp);

        for slot in &mut self.tx_slots {
            slot.do_savestate(file);
        }

        file.var_array(&mut *self.tx_buffer);

        file.var_array(&mut *self.rx_buffer);
        file.var(&mut self.rx_buffer_ptr);
        file.var(&mut self.rx_time);
        file.var(&mut self.rx_halfword_time_mask);

        file.var(&mut self.com_status);
        file.var(&mut self.tx_cur_slot);
        file.var(&mut self.rx_counter);

        file.var(&mut self.mp_reply_timer);
        file.var(&mut self.mp_client_mask);
        file.var(&mut self.mp_client_fail);

        file.var_array(&mut *self.mp_client_replies);

        file.var(&mut self.mp_last_seqno);

        file.var(&mut self.us_until_power_on);

        file.bool32(&mut self.is_mp);
        file.bool32(&mut self.is_mp_client);
        file.var(&mut self.next_sync);
        file.var(&mut self.rx_timestamp);
    }

    // ---- Access to the memories --------------

    #[inline(always)]
    fn io(&self, addr: u32) -> u16 {
        self.io[((addr & 0xFFF) >> 1) as usize]
    }

    #[inline(always)]
    fn io_mut(&mut self, addr: u32) -> &mut u16 {
        &mut self.io[((addr & 0xFFF) >> 1) as usize]
    }

    #[inline(always)]
    fn set_io(&mut self, addr: u32, val: u16) {
        *self.io_mut(addr) = val;
    }

    fn or_io(&mut self, addr: u32, bits: u16) {
        *self.io_mut(addr) |= bits;
    }

    fn and_io(&mut self, addr: u32, bits: u16) {
        *self.io_mut(addr) &= bits;
    }

    /// Decrements it, returning whether it reached 0.
    fn count_down(&mut self, addr: u32) -> bool {
        let count = self.io_mut(addr);
        *count = count.wrapping_sub(1);
        *count == 0
    }

    /// `addr` wraps around; melonDS would run into the registers.
    #[inline(always)]
    fn ram16(&self, addr: u16) -> u16 {
        let at = usize::from(addr & 0x1FFE);
        u16::from_le_bytes([self.ram[at], self.ram[at | 1]])
    }

    #[inline(always)]
    fn set_ram16(&mut self, addr: u16, val: u16) {
        let at = usize::from(addr & 0x1FFE);
        [self.ram[at], self.ram[at | 1]] = val.to_le_bytes();
    }

    /// Of a TX frame, `offset` bytes into its header.
    fn slot16(&self, slot: &TxSlot, offset: u16) -> u16 {
        self.ram16(slot.addr.wrapping_add(offset))
    }

    fn set_slot16(&mut self, slot: &TxSlot, offset: u16, val: u16) {
        self.set_ram16(slot.addr.wrapping_add(offset), val);
    }

    fn rx16(&self, at: usize) -> u16 {
        read16(&*self.rx_buffer, at)
    }

    fn address(&self, addr: u32) -> [u8; 6] {
        let [a, b] = self.io(addr).to_le_bytes();
        let [c, d] = self.io(addr.wrapping_add(2)).to_le_bytes();
        let [e, f] = self.io(addr.wrapping_add(4)).to_le_bytes();
        [a, b, c, d, e, f]
    }

    #[must_use]
    pub fn mac(&self) -> [u8; 6] {
        self.address(W_MAC_ADDR0)
    }

    #[must_use]
    pub fn bssid(&self) -> [u8; 6] {
        self.address(W_BSSID0)
    }

    // ---- Power and interrupts ----------------

    fn schedule_timer(&mut self, first: bool) {
        if first {
            self.timer_error = 0;
        }

        let cycles = 33_513_982_i32.wrapping_mul(TIMER_INTERVAL).wrapping_sub(self.timer_error);
        let delay = cycles.wrapping_add(999_999).wrapping_div(1_000_000);
        self.timer_error = delay.wrapping_mul(1_000_000).wrapping_sub(cycles);

        self.nds.schedule_event(EVENT_WIFI, !first, delay, 0, 0);
    }

    fn update_power_on(&mut self) {
        // TODO for DSi:
        // * W_POWER_US doesn't work (atleast on DWM-W024)
        // * other registers like GPIO_WIFI may also control wifi power/clock
        // * turning wifi off via POWCNT2 while sending breaks further attempts at sending frames
        let on = self.enabled && (self.nds.console_type == 1 || self.io(W_POWER_US) & 0x1 == 0);

        if on == self.power_on {
            return;
        }

        self.power_on = on;
        if on {
            debug!("WIFI: ON");

            self.schedule_timer(true);

            self.nds.platform.mp_begin();
        } else {
            debug!("WIFI: OFF");

            self.nds.cancel_event(EVENT_WIFI);

            self.nds.platform.mp_end();
        }
    }

    /// `USTimestamp`: microseconds since the last reset, which local multiplayer
    /// is timed by.
    #[must_use]
    pub const fn us_timestamp(&self) -> u64 {
        self.us_timestamp
    }

    pub fn set_power_cnt(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.update_power_on();
    }

    /// Runs `f`, which changes IF or IE, and interrupts if that set a flag
    /// with none set before.
    fn change_irq(&mut self, f: impl FnOnce(&mut Self)) {
        let old = self.io(W_IF) & self.io(W_IE);
        f(self);
        if old == 0 && self.io(W_IF) & self.io(W_IE) != 0 {
            self.nds.set_irq(1, IRQ_WIFI);
        }
    }

    fn set_irq(&mut self, irq: u32) {
        self.change_irq(|wifi| wifi.or_io(W_IF, 1_u16.wrapping_shl(irq)));
    }

    fn set_irq13(&mut self) {
        self.set_irq(13);

        // auto power-down should only happen in automatic power saving mode (0).
        // it must not happen when power saving is disabled (mode 2): stations
        // running in that mode (eg. dswifi in infrastructure mode) don't service
        // IRQ13/IRQ15, so a power-down triggered by the one-shot W_BeaconCount2
        // countdown (armed at 0xFFFF = ~67s) would turn the transceiver off
        // with nothing ever waking it up again
        if self.io(W_MODE_WEP) & 0x7 == 0 && !bit(self.io(W_POWER_TX), 1) {
            self.update_power_status(-1);
        }
    }

    /// `source`: 0=USCOMPARE 1=BEACONCOUNT 2=forced
    fn set_irq14(&mut self, source: u32) {
        // CHECKME: is this also done for USCOMPARE IRQ?
        if source != 2 {
            self.set_io(W_BEACON_COUNT1, self.io(W_BEACON_INTERVAL));
        }

        if self.block_beacon_irq14 && source == 1 {
            return;
        }
        if self.io(W_US_COMPARE_CNT) & 0x0001 == 0 {
            return;
        }

        self.set_irq(14);

        if source == 2 {
            debug!("wifi: weird forced IRQ14");
        }

        self.set_io(W_BEACON_COUNT2, 0xFFFF);
        self.and_io(W_TX_REQ_READ, 0xFFF2);

        if self.io(W_TX_SLOT_BEACON) & 0x8000 != 0 {
            self.start_tx_beacon();
        }

        if self.io(W_LISTEN_COUNT) == 0 {
            self.set_io(W_LISTEN_COUNT, self.io(W_LISTEN_INTERVAL));
        }

        self.count_down(W_LISTEN_COUNT);
    }

    fn set_irq15(&mut self) {
        self.set_irq(15);

        // unlike auto sleep, auto wakeup works under all power management modes
        if bit(self.io(W_POWER_TX), 0) {
            self.update_power_status(1);
        }
    }

    fn set_status(&mut self, status: u16) {
        // TODO, eventually: states 2/4/7
        const RF_PINS: [u16; 10] = [0x04, 0x84, 0, 0x46, 0, 0x84, 0x87, 0, 0x46, 0x04];
        self.set_io(W_RF_STATUS, status);
        self.set_io(W_RF_PINS, RF_PINS[usize::from(status)]);
    }

    /// Whether the transceiver is off, or going to be.
    fn powered_down(&self) -> bool {
        bit(self.io(W_POWER_STATE), 9)
    }

    fn stop_transceiver(&mut self) {
        self.set_io(W_TRX_POWER, 0);
        self.set_status(9);
    }

    /// The power the transceiver should have: 3 for on, 0 for off, or `cur`.
    fn requested_power(&self, cur: u32, mut power: i32) -> u32 {
        let force = self.io(W_POWER_FORCE);
        if bit(force, 15) {
            return if bit(force, 0) { 0 } else { 3 };
        }
        if !bit(self.io(W_MODE_RESET), 0) {
            return 0;
        }

        if power == 0 {
            let state = self.io(W_POWER_STATE);
            if state & 0x0202 == 0x0202 {
                power = 1;
            } else if state & 0x0201 == 0x0001 {
                power = -1;
            }
        }

        // W_PowerDownCtrl:
        // * bit 0 inhibits a regular power-down
        // * bit 1 forces a wakeup, atleast partial
        let ctrl = self.io(W_POWER_DOWN_CTRL);

        if power == -1 && bit(ctrl, 0) {
            power = 0;
        }

        // TODO: support partial power statuses (W_PowerDownCtrl=1 or 2)
        match power {
            1 => 3,
            -1 => {
                if ctrl != 0 {
                    3
                } else {
                    0
                }
            }
            _ if bit(ctrl, 1) => 3,
            _ => cur,
        }
    }

    /// TRANSCEIVER POWER MANAGEMENT
    ///
    /// * `W_PowerForce` overrides all else
    /// * `W_ModeReset` bit0 forcibly turns off the transceiver when cleared
    /// * power is normally turned on or off either by IRQ15/IRQ13 or by `W_PowerState`
    ///   depending on the power management mode selected in `W_ModeWEP`
    /// * `W_PowerDownCtrl` controls how deep a regular power-down is
    ///
    /// `power`: 1=on 0=no change -1=off
    fn update_power_status(&mut self, power: i32) {
        let trx = u32::from(self.io(W_TRX_POWER) == 1);
        let cur = trx | if self.powered_down() { 0 } else { 2 };
        let req = self.requested_power(cur, power);

        if req == cur {
            return;
        }

        if req & 1 != 0 {
            if cur & 1 == 0 {
                self.set_io(W_TRX_POWER, 1);
                self.set_status(1);
            }
        } else {
            // signal the transceiver is going to turn off (checkme)
            self.set_io(W_TRX_POWER, 2);

            if self.com_status == 0 {
                self.stop_transceiver();
            }
        }

        if req & 2 != 0 {
            // power on

            self.or_io(W_POWER_STATE, 1 << 8);
            if cur & 2 == 0 && self.us_until_power_on == 0 {
                debug!("wifi: TRX power ON");

                self.us_until_power_on = -2048;
                self.set_irq(11);
            }
        } else {
            // power off

            if cur & 2 != 0 {
                debug!("wifi: TRX power OFF");
            }

            self.and_io(W_POWER_STATE, !0x0101);
            self.or_io(W_POWER_STATE, 1 << 9);
            self.us_until_power_on = 0;
        }
    }

    // ---- Transmission ------------------------

    fn preamble_len(&self, rate: u8) -> i32 {
        if rate != 1 && self.io(W_PREAMBLE) & 0x0004 != 0 { 96 } else { 192 }
    }

    fn increment_tx_seqno(&mut self) {
        let seqno = self.io_mut(W_TX_SEQ_NO);
        *seqno = seqno.wrapping_add(1) & 0x0FFF;
    }

    fn increment_tx_count(&mut self, slot: &TxSlot) {
        let count = (self.slot16(slot, 0x4) as u8).saturating_add(1);
        self.set_slot16(slot, 0x4, count.into());
    }

    fn report_mp_reply_errors(&mut self, clientfail: u16) {
        // TODO: do these trigger any IRQ?

        for client in (1..16_u32).filter(|client| bit(clientfail, *client)) {
            let count = self.io_mut(W_CMD_STAT0 | client);
            let mut bytes = count.to_le_bytes();
            let byte = &mut bytes[(client & 1) as usize];
            *byte = byte.wrapping_add(1);
            *count = u16::from_le_bytes(bytes);
        }
    }

    fn tx_send_frame(&mut self, num: usize) {
        let slot = self.tx_slots[num];
        let retry = self.slot16(&slot, 0x4) as u8 != 0;
        let keep_seqno = retry || (num == SLOT_CMD && bit(self.io(W_TX_SLOT_CMD), 14));

        if !keep_seqno {
            if !bit(self.io(W_TX_HEADER_CNT), 2) {
                self.set_slot16(&slot, 0xC + 22, self.io(W_TX_SEQ_NO) << 4);
            }
            self.increment_tx_seqno();
        }

        // WEP frame
        // TODO: what happens when sending a WEP frame while WEP processing is off?
        // TODO: some form of actual WEP processing?
        // for now we just set the WEP FCS to a nonzero value, because some games require it
        if bit(self.slot16(&slot, 0xC), 14) && bit(self.io(W_WEP_CNT), 15) {
            let wep_fcs = slot.addr.wrapping_add(slot.length).wrapping_add(0xC - 7) & !0x1;
            self.set_ram16(wep_fcs, 0x4466);
            self.set_ram16(wep_fcs.wrapping_add(2), 0x2233);
        }

        // With the TX header; up to the end of the RAM at most.
        let start = usize::from(slot.addr & 0x1FFE);
        let len = usize::from(slot.length).wrapping_add(12).min(0x2000_usize.wrapping_sub(start));
        self.tx_buffer[..len].copy_from_slice(&self.ram[start..][..len]);

        if retry {
            self.tx_buffer[0xD] |= 1 << 3;
        }

        if self.cur_channel == 0 {
            return;
        }
        self.tx_buffer[9] = self.cur_channel as u8;

        if num == SLOT_REPLY {
            self.increment_tx_count(&slot);
        }
        let aid = self.io(W_AID_LOW);
        let timestamp = self.us_timestamp;
        let platform = &mut *self.nds.platform;
        match num {
            SLOT_CMD => {
                write16(&mut *self.tx_buffer, 12 + 24 + 2, self.mp_client_mask);
                platform.mp_send_cmd(&self.tx_buffer[..len], timestamp);
            }
            SLOT_REPLY => platform.mp_send_reply(&self.tx_buffer[..len], timestamp, aid),
            SLOT_BEACON => {
                let counter = self.us_counter.to_le_bytes();
                self.tx_buffer[0xC + 24..][..8].copy_from_slice(&counter);
                platform.mp_send_packet(&self.tx_buffer[..len], timestamp);
            }
            _ => {
                platform.mp_send_packet(&self.tx_buffer[..len], timestamp);
                if !self.is_mp {
                    self.ap.send_packet(platform, &self.tx_buffer[..len]);
                }
            }
        }
    }

    /// Sets a slot up from the register that fires it, up to the preamble.
    fn start_tx(&mut self, num: usize, port: u32) {
        let mut slot = TxSlot {
            valid: true,
            addr: (self.io(port) & 0x0FFF) << 1,
            cur_phase: 0,
            ..self.tx_slots[num]
        };
        slot.length = self.slot16(&slot, 0xA) & 0x3FFF;
        slot.rate = if self.slot16(&slot, 0x8) as u8 == 0x14 { 2 } else { 1 };
        slot.cur_phase_time = self.preamble_len(slot.rate);
        self.tx_slots[num] = slot;
    }

    fn start_tx_loc(&mut self, num: usize, port: u32) {
        if self.io(port) & 0x7000 != 0 {
            warn!("wifi: unusual bits set in {port:03X}: {:04X}", self.io(port));
        }
        self.start_tx(num, port);
    }

    /// How long the host waits for the clients in the mask.
    fn reply_window(&self) -> u32 {
        let client_time = u32::from(self.io(W_CMD_REPLY_TIME)).wrapping_add(10);
        client_time.wrapping_mul(num_clients(self.mp_client_mask)).wrapping_add(112)
    }

    fn start_tx_cmd(&mut self) {
        if self.io(W_TX_SLOT_CMD) & 0x3000 != 0 {
            warn!("wifi: !! unusual TXSLOT_CMD bits set {:04X}", self.io(W_TX_SLOT_CMD));
        }
        self.start_tx(SLOT_CMD, W_TX_SLOT_CMD);
        let slot = self.tx_slots[SLOT_CMD];

        self.mp_client_mask = self.slot16(&slot, 12 + 24 + 2) & self.mp_client_fail;
        self.mp_client_fail &= self.mp_client_mask;

        let duration = u32::from(slot.length)
            .wrapping_add(32) // the ack
            .wrapping_mul(slot.byte_time())
            .wrapping_add(slot.cur_phase_time.cast_unsigned())
            .wrapping_add(self.reply_window());

        if self.cmd_counter <= duration.wrapping_add(100) {
            let slot = &mut self.tx_slots[SLOT_CMD];
            slot.cur_phase = 13;
            slot.cur_phase_time = self.cmd_counter.wrapping_sub(100).cast_signed();
        }

        // starting a CMD transfer wakes up the transceiver automatically
        self.update_power_status(1);
    }

    fn start_tx_beacon(&mut self) {
        self.start_tx(SLOT_BEACON, W_TX_SLOT_BEACON);
        self.or_io(W_TX_BUSY, 0x0010);
    }

    fn fire_tx(&mut self) {
        const SLOTS: [(u32, u16); 4] = [
            (W_TX_SLOT_LOC1, 0x0001),
            (W_TX_SLOT_CMD, 0x0002),
            (W_TX_SLOT_LOC2, 0x0004),
            (W_TX_SLOT_LOC3, 0x0008),
        ];

        if self.io(W_RX_CNT) & 0x8000 == 0 {
            return;
        }

        let queued = SLOTS.iter().filter(|(port, _)| self.io(*port) & 0x8000 != 0);
        let queued = queued.fold(0, |slots, (_, bit)| slots | bit);
        let start = queued & self.io(W_TX_REQ_READ) & !self.io(W_TX_BUSY);
        self.or_io(W_TX_BUSY, start);

        if start & 0x0008 != 0 {
            self.start_tx_loc(3, W_TX_SLOT_LOC3);
        } else if start & 0x0004 != 0 {
            self.start_tx_loc(2, W_TX_SLOT_LOC2);
        } else if start & 0x0002 != 0 {
            self.mp_client_fail = 0xFFFE;
            self.start_tx_cmd();
        } else if start & 0x0001 != 0 {
            self.start_tx_loc(0, W_TX_SLOT_LOC1);
        }
    }

    /// A frame made of halfwords after its TX header, for the other consoles.
    fn mp_frame<const N: usize>(&self, rate: u8, words: &[u16]) -> [u8; N] {
        let mut frame = [0; N];
        frame[0x8] = rate;
        frame[0x9] = self.cur_channel as u8;
        write16(&mut frame, 0xA, (N as u16).wrapping_sub(12));
        for (bytes, word) in frame[0xC..].as_chunks_mut().0.iter_mut().zip(words) {
            *bytes = word.to_le_bytes();
        }
        frame
    }

    fn send_mp_default_reply(&mut self) {
        if self.cur_channel == 0 {
            return;
        }
        // TODO: rate
        let reply: [u8; 12 + 28] = self.mp_frame(
            0x14,
            &[
                0x0158,
                0x00F0, // TODO??
                self.io(W_BSSID0),
                self.io(W_BSSID1),
                self.io(W_BSSID2),
                self.io(W_MAC_ADDR0),
                self.io(W_MAC_ADDR1),
                self.io(W_MAC_ADDR2),
                0x0903,
                0x00BF,
                0x1000,
                self.io(W_TX_SEQ_NO) << 4,
            ],
        );
        let (timestamp, aid) = (self.us_timestamp, self.io(W_AID_LOW));
        self.nds.platform.mp_send_reply(&reply, timestamp, aid);
    }

    fn send_mp_reply(&mut self, clienttime: u16, clientmask: u16) {
        let mut slot = self.tx_slots[SLOT_REPLY];

        // mark the last packet as success. dunno what the MSB is, it changes.
        if self.io(W_TX_SLOT_REPLY2) & 0x8000 != 0 {
            self.set_slot16(&slot, 0, 0x0001);
        }

        // CHECKME!!
        // can the transfer rate for MP replies be set, or is it determined from the CMD transfer rate?
        // how does it work for default empty replies?
        slot.rate = 2;

        self.set_io(W_TX_SLOT_REPLY2, self.io(W_TX_SLOT_REPLY1));
        self.set_io(W_TX_SLOT_REPLY1, 0);

        let preamble = self.preamble_len(slot.rate);
        let reply = self.io(W_TX_SLOT_REPLY2);
        slot.valid = reply & 0x8000 != 0;
        if slot.valid {
            slot.addr = (reply & 0x0FFF) << 1;
            slot.length = self.slot16(&slot, 0xA) & 0x3FFF;

            // the packet is entirely ignored if it lasts longer than the maximum reply time
            let duration = u32::from(slot.length)
                .wrapping_mul(slot.byte_time())
                .wrapping_add(preamble.cast_unsigned());
            slot.valid = duration <= clienttime.into();
        }

        let before = 0xFFFE & !u16::MAX.wrapping_shl(self.io(W_AID_LOW).into());
        let wait = i32::from(clienttime)
            .wrapping_add(10)
            .wrapping_mul(num_clients(clientmask & before).cast_signed());
        slot.cur_phase_time = wait.wrapping_add(16).wrapping_add(preamble);
        slot.cur_phase = if slot.valid { 0 } else { 10 };
        self.tx_slots[SLOT_REPLY] = slot;

        // this seems to be set upon IRQ0
        // TODO: how does it behave if the packet addr is changed before it gets sent? (maybe just not possible)
        if slot.valid {
            self.tx_send_frame(SLOT_REPLY);
        } else {
            self.send_mp_default_reply();
        }

        self.or_io(W_TX_BUSY, 0x0080);
    }

    fn send_mp_ack(&mut self, cmdcount: u16, clientfail: u16) {
        if self.cur_channel == 0 {
            return;
        }
        let cmd = self.tx_slots[SLOT_CMD];
        let mut ack: [u8; 12 + 32] = self.mp_frame(
            if cmd.rate == 2 { 0x14 } else { 0xA },
            &[
                0x0218,
                0,
                0x0903,
                0x00BF,
                0x0300,
                self.io(W_BSSID0),
                self.io(W_BSSID1),
                self.io(W_BSSID2),
                self.io(W_MAC_ADDR0),
                self.io(W_MAC_ADDR1),
                self.io(W_MAC_ADDR2),
                self.io(W_TX_SEQ_NO) << 4,
                cmdcount,
                clientfail,
            ],
        );

        let runahead = if clientfail == 0 {
            let next_beacon = if self.io(W_TX_BUSY) & 0x0010 != 0 {
                0
            } else {
                let ms = u32::from(self.io(W_BEACON_COUNT1)).wrapping_sub(1);
                (ms << 10).wrapping_add(0x400_u32.wrapping_sub(self.us_counter as u32 & 0x3FF))
            };
            let mut runahead = self.cmd_counter.min(next_beacon).cast_signed();
            if self.cmd_counter < 1000 {
                runahead = runahead.wrapping_sub(210);
            }
            let ack_time = (cmd.byte_time() << 5).cast_signed();
            runahead.wrapping_sub(ack_time).max(0)
        } else {
            self.preamble_len(cmd.rate)
        };
        ack[..4].copy_from_slice(&runahead.to_le_bytes());

        let timestamp = self.us_timestamp;
        self.nds.platform.mp_send_ack(&ack, timestamp);
    }

    /// Between the changes of phase.
    fn continue_tx(&mut self, num: usize) {
        let slot = self.tx_slots[num];
        if slot.cur_phase == 1 {
            if slot.cur_phase_time.cast_unsigned() & slot.halfword_time_mask == 0 {
                let addr = self.io_mut(W_RXTX_ADDR);
                *addr = addr.wrapping_add(1);
            }
        } else if slot.cur_phase == 2 {
            self.mp_reply_timer = self.mp_reply_timer.wrapping_sub(TIMER_INTERVAL);
            if self.mp_reply_timer <= 0 && self.mp_client_mask != 0 {
                let client = self.mp_client_mask.trailing_zeros();

                if !bit(self.mp_client_fail, client) {
                    self.mp_client_reply_rx(client as usize);
                }

                let time = i32::from(self.io(W_CMD_REPLY_TIME)).wrapping_add(10);
                self.mp_reply_timer = self.mp_reply_timer.wrapping_add(time);
                self.mp_client_mask &= !1_u16.wrapping_shl(client);
            }
        }
    }

    /// The preamble is over.
    fn tx_start_data(&mut self, num: usize) {
        self.set_irq(7);
        self.set_status(if num == SLOT_REPLY { 8 } else { 3 });

        let slot = &mut self.tx_slots[num];
        let mask = if slot.rate == 2 { 0x7 } else { 0xF };
        slot.halfword_time_mask = mask & TIME_CHECK_MASK;
        slot.cur_phase = 1;
        slot.cur_phase_time = u32::from(slot.length).wrapping_mul(slot.byte_time()).cast_signed();

        // set TX addr
        let slot = *slot;
        self.set_io(W_RXTX_ADDR, slot.addr >> 1);

        if num != SLOT_REPLY {
            self.tx_send_frame(num);
        }

        // if the packet is being sent via LOC1..3, send it to the AP
        // any packet sent via CMD/REPLY/BEACON isn't going to have much use outside of local MP
        if matches!(num, 0 | 2 | 3) {
            let framectl = self.slot16(&slot, 0xC) & 0x00FF;
            if framectl == 0x0010 {
                debug!(
                    "[HOST] syncing client {:04X}, sync={:016X}",
                    self.slot16(&slot, 0xC + 24 + 4),
                    self.us_timestamp
                );
            } else if framectl == 0x00C0 && self.is_mp_client {
                info!("[CLIENT] deauth");
                self.is_mp = false;
                self.is_mp_client = false;
            }
        }
    }

    /// The frame is out. Returns whether the slot is done.
    fn tx_data_done(&mut self, num: usize) -> bool {
        let slot = self.tx_slots[num];
        // for the MP CMD and reply slots, this is set later
        if num != SLOT_CMD && num != SLOT_REPLY {
            self.set_slot16(&slot, 0, 0x0001);
        }
        let count = self.slot16(&slot, 4) & 0x00FF;
        self.set_slot16(&slot, 4, count);

        let stat_cnt = self.io(W_TX_STAT_CNT);
        let report = |wifi: &mut Self, stat| {
            wifi.set_io(W_TX_STAT, stat);
            wifi.set_irq(1);
        };
        match num {
            SLOT_CMD => {
                if stat_cnt & 0x4000 != 0 {
                    report(self, 0x0800);
                }
                self.set_status(5);

                self.mp_reply_timer = self.preamble_len(slot.rate).wrapping_add(16);

                if self.mp_client_mask != 0 {
                    let (timestamp, mask) = (self.us_timestamp, self.mp_client_mask);
                    let replies = &mut *self.mp_client_replies;
                    let replied = self.nds.platform.mp_recv_replies(replies, timestamp, mask);
                    self.mp_client_fail &= !replied;
                }

                // TODO: 112 likely includes the ack preamble, which needs adjusted
                // for long-preamble settings
                let time = self.reply_window().cast_signed();
                let slot = &mut self.tx_slots[num];
                slot.cur_phase = 2;
                slot.cur_phase_time = time;
                return false;
            }
            SLOT_REPLY => {
                if stat_cnt & 0x1000 != 0 {
                    report(self, 0x0401);
                }
                self.set_status(1);

                self.and_io(W_TX_BUSY, !0x80);
                self.fire_tx();
                return true;
            }
            _ => {}
        }

        self.and_io(W_TX_BUSY, !1_u16.wrapping_shl(num as u32));

        if num == SLOT_BEACON {
            if stat_cnt & 0x8000 != 0 {
                report(self, 0x0301);
            }
        } else {
            let loc = (num as u16).saturating_sub(1);
            report(self, 0x0001 | (loc << 12));
            self.and_io(W_TX_SLOT_LOC1 | (u32::from(loc) << 2), 0x7FFF);
        }

        self.set_status(1);

        self.fire_tx();
        true
    }

    /// The CMD slot is free again.
    fn end_tx_cmd(&mut self) {
        self.and_io(W_TX_BUSY, !(1 << 1));
        self.and_io(W_TX_SLOT_CMD, 0x7FFF);

        self.set_status(1);
        self.set_irq(12);

        self.fire_tx();
    }

    /// Returns whether the slot is done.
    fn process_tx(&mut self, num: usize) -> bool {
        let slot = &mut self.tx_slots[num];
        slot.cur_phase_time = slot.cur_phase_time.wrapping_sub(TIMER_INTERVAL);
        let slot = *slot;
        if slot.cur_phase_time > 0 {
            self.continue_tx(num);
            return false;
        }

        match slot.cur_phase {
            0 => self.tx_start_data(num),

            // preamble done (default empty MP reply)
            10 => {
                self.set_irq(7);
                self.set_status(8);

                let slot = &mut self.tx_slots[num];
                slot.cur_phase = 11;
                slot.cur_phase_time = 28 * 4;
                slot.halfword_time_mask = u32::MAX;
            }

            1 => return self.tx_data_done(num),

            // MP default reply transfer finished
            11 => {
                self.increment_tx_seqno();

                self.and_io(W_TX_BUSY, !0x80);
                self.set_status(1);
                self.fire_tx();
                return true;
            }

            // MP host transfer done
            2 => {
                self.set_irq(7);
                self.set_status(8);

                self.set_io(W_RXTX_ADDR, 0xFC0);

                self.report_mp_reply_errors(self.mp_client_fail);

                // send
                self.send_mp_ack(self.cmd_count(), self.mp_client_fail);

                let slot = &mut self.tx_slots[num];
                slot.cur_phase_time = (slot.byte_time() << 5).cast_signed();
                slot.cur_phase = 3;
            }

            // MP host ack transfer (reply wait done)
            3 => {
                let fail = self.mp_client_fail;
                self.set_slot16(&slot, 0, if fail == 0 { 0x0001 } else { 0x0005 });

                // this is set to indicate which clients failed to reply
                self.set_slot16(&slot, 2, fail);
                if fail == 0 {
                    self.increment_tx_count(&slot);
                }

                self.increment_tx_seqno();

                if self.io(W_TX_STAT_CNT) & 0x2000 != 0 {
                    self.set_io(W_TX_STAT, 0x0B01);
                    self.set_irq(1);
                }

                // if some clients failed to respond: try again
                // TODO: fix this (causes instability)
                self.end_tx_cmd();
                return true;
            }

            // MP transfer failed (timeout)
            13 => {
                self.set_slot16(&slot, 0, 0x0005);
                self.increment_tx_seqno();
                self.end_tx_cmd();
                return true;
            }

            _ => {}
        }

        false
    }

    /// The slot to process next.
    fn select_tx_slot(&mut self) {
        // checkme: priority order of beacon/reply
        // TODO: for CMD, check CMDCOUNT
        const PRIORITIES: [(u16, u32); 6] =
            [(0x0080, 5), (0x0010, 4), (0x0008, 3), (0x0004, 2), (0x0002, 1), (0x0001, 0)];
        let busy = self.io(W_TX_BUSY);
        let slot = PRIORITIES.iter().find(|(bit, _)| busy & bit != 0);
        self.tx_cur_slot = slot.map_or(NO_SLOT, |(_, slot)| *slot);
    }

    // ---- Reception ---------------------------

    /// The next halfword in the ring buffer.
    fn next_rx_addr(&self, addr: u16) -> u16 {
        let addr = addr.wrapping_add(2) & 0x1FFE;
        if addr == self.io(W_RX_BUF_END) & 0x1FFE { self.io(W_RX_BUF_BEGIN) & 0x1FFE } else { addr }
    }

    /// Starts writing the frame in the buffer to the RAM.
    fn start_rx(&mut self) {
        let len = i32::from(self.rx16(8));
        let txrate = self.rx16(6);
        let (byte_time, mask) = if txrate == 0x14 { (4, 0x7) } else { (8, 0xF) };
        self.rx_time = len.wrapping_mul(byte_time);
        self.rx_halfword_time_mask = mask & TIME_CHECK_MASK;

        // after the header
        let start = self.io(W_RX_BUF_WRITE_CURSOR) << 1;
        let addr = (0..6).fold(start, |addr, _| self.next_rx_addr(addr));
        self.set_io(W_RXTX_ADDR, addr >> 1);

        self.rx_buffer_ptr = 12;

        self.set_irq(6);
        self.set_status(6);
        self.com_status |= COM_RX;
    }

    fn data_frame_accepted(&self, rxflags: u16, framectl: u16) -> bool {
        let filter = self.io(W_RX_FILTER);
        match ((framectl >> 4) & 0xF, rxflags & 0xF) {
            (0x0 | 0x4, _) | (0x1, 0xE) | (0x2, 0xC) => true,
            (0x1, 0xD) => bit(filter, 7),
            (0x1, _) => bit(filter, 1),
            (0x2, _) => bit(filter, 2),
            (0x3, _) => bit(filter, 3),
            (0x5, 0xF) => bit(filter, 8),
            (0x5, _) => bit(filter, 4),
            (0x6, _) => bit(filter, 5),
            (0x7, _) => bit(filter, 6),
            _ => false,
        }
    }

    /// For data frames. `rxflags` already says whether it is from this BSS.
    fn filter_rx_data(&mut self, framectl: u16, mut rxflags: u16) -> Option<(u16, bool)> {
        let filter = self.io(W_RX_FILTER);
        // the second: retransmit
        if (rxflags & FROM_BSS == 0 && !bit(filter, 11)) || (bit(framectl, 11) && !bit(filter, 0)) {
            return None;
        }

        // check for MP frames
        // the hardware simply checks for these specific MAC addresses
        // the reply check has priority over the other checks
        // TODO: it seems to be impossible to receive a MP reply outside of a CMD transfer's reply timeframe
        // if the framectl subtype field is 1 or 5
        // maybe one of the unknown registers controls that?
        // maybe it is impossible to receive CF-Ack frames outside of a CF-Poll period?
        // TODO: GBAtek says frame type F is for all empty packets?
        // my hardware tests say otherwise
        let mut dupe = false;
        rxflags |= if rx_mac(&self.rx_buffer, 12 + 16) == MP_REPLY_MAC {
            if framectl & 0xF0 == 0x50 { 0x000F } else { 0x000E }
        } else {
            match rx_mac(&self.rx_buffer, 12 + 4) {
                MP_CMD_MAC => {
                    let seqno = self.rx16(12 + 22);
                    dupe = seqno == self.mp_last_seqno;
                    self.mp_last_seqno = seqno;
                    0x000C
                }
                MP_ACK_MAC => 0x000D,
                _ => 0x0008,
            }
        };
        self.data_frame_accepted(rxflags, framectl).then_some((rxflags, dupe))
    }

    /// apply RX filtering
    ///
    /// Returns the flags for the RX header if the frame passes, and whether it
    /// is a MP command that was received before.
    // TODO:
    // * RXFILTER bits 0, 9, 10, 12 not fully understood
    // * port 0D8 also affects reception of frames
    // * MP CMD frames with a duplicate sequence number are ignored
    fn filter_rx(&mut self, framectl: u16) -> Option<(u16, bool)> {
        let filter = self.io(W_RX_FILTER);
        let from_bss = |offset: usize| {
            let bssid = rx_mac(&self.rx_buffer, offset.wrapping_add(12));
            if bssid == self.bssid() { FROM_BSS } else { 0 }
        };

        let mut rxflags = 0x0010;
        let passed = match (framectl >> 2) & 0x3 {
            // management
            0 => {
                rxflags |= from_bss(16);
                let known = rxflags & FROM_BSS != 0;
                match (framectl >> 4) & 0xF {
                    // beacon
                    0x8 => {
                        rxflags |= 0x0001;
                        (known || bit(filter, 0)).then_some(rxflags)
                    }
                    // CHECKME!
                    0x0..=0x5 | 0xA..=0xC => (known || filter & (3 << 9) != 0).then_some(rxflags),
                    _ => Some(rxflags),
                }
            }
            // control: PS-poll
            1 if framectl & 0xF0 == 0xA0 => {
                rxflags |= from_bss(4);
                let pass = rxflags & FROM_BSS != 0 || bit(filter, 11);
                pass.then_some(rxflags | 0x0005)
            }
            // data
            2 => {
                let fromto = u32::from((framectl >> 8) & 0x3);
                if bit(self.io(W_RX_FILTER2), fromto) {
                    return None;
                }
                rxflags |= [16, 4, 10].get(fromto as usize).map_or(0, |offset| from_bss(*offset));

                return self.filter_rx_data(framectl, rxflags);
            }
            3 => Some(rxflags),
            _ => None,
        };
        passed.map(|rxflags| (rxflags, false))
    }

    /// Writes the RX header and passes the frame to the software.
    fn complete_rx(&mut self, rxflags: u16) {
        // build the RX header
        let header = [
            Some(rxflags),
            Some(0x0040), // ???
            None,
            Some(self.rx16(6)), // TX rate
            Some(self.rx16(8)), // frame length
            Some(0x4080),       // RSSI
        ];
        let mut addr = self.io(W_RX_BUF_WRITE_CURSOR) << 1;
        for word in header {
            if let Some(word) = word {
                self.set_ram16(addr, word);
            }
            addr = self.next_rx_addr(addr);
        }

        // signal successful reception

        let mut addr = self.io(W_RXTX_ADDR) << 1;
        if addr & 0x2 != 0 {
            addr = self.next_rx_addr(addr);
        }
        self.set_io(W_RX_BUF_WRITE_CURSOR, (addr & !0x3) >> 1);

        self.set_irq(0);
    }

    fn finish_rx(&mut self) {
        self.com_status &= !COM_RX;
        self.rx_counter = 0;

        if self.com_status == 0 {
            if self.powered_down() {
                self.stop_transceiver();
            } else {
                self.set_status(1);
            }
        }

        // TODO: RX stats

        let framectl = self.rx16(12);

        // check the frame's destination address
        // note: the hardware always checks the first address field, regardless of the frame type/etc
        // similarly, the second address field is used to send acks to non-broadcast frames

        let dst = rx_mac(&self.rx_buffer, 12 + 4);
        if dst[0] & 0x01 == 0 && dst != self.mac() {
            return;
        }

        // reject the frame if it's a WEP frame and WEP is off
        // TODO: check if sending WEP frames with WEP off works at all?

        if bit(framectl, 14) && !bit(self.io(W_WEP_CNT), 15) {
            return;
        }

        let Some((rxflags, cmd_dupe)) = self.filter_rx(framectl) else { return };

        if !cmd_dupe {
            self.complete_rx(rxflags);
        }

        if rxflags & 0x800F == 0x800C {
            // reply to CMD frames

            let clientmask = self.rx16(0xC + 26);
            let aid = self.io(W_AID_LOW);
            if aid != 0 && bit(clientmask, aid.into()) {
                self.send_mp_reply(self.rx16(0xC + 24), clientmask);
            } else {
                // send a blank
                // this is just so the host can have something to receive, instead of hitting a timeout
                // in the case this client wasn't ready to send a reply
                // TODO: also send this if we have RX disabled

                let timestamp = self.us_timestamp;
                self.nds.platform.mp_send_reply(&[], timestamp, 0);
            }
        } else if rxflags & 0x800F == 0x8001 {
            // when receiving a beacon with the right BSSID, the beacon's timestamp
            // is copied to USCOUNTER

            let byte_time = if self.rx16(6) == 0x14 { 4 } else { 8 };
            let len = u32::from(self.rx16(8)).wrapping_mul(byte_time);
            let len = len.wrapping_sub(76); // CHECKME: is this offset fixed?

            let timestamp = self.rx_buffer[12 + 24..].first_chunk().copied().unwrap_or_default();
            self.us_counter = u64::from_le_bytes(timestamp).wrapping_add(len.into());
        }
    }

    /// Whether frames can be received at all.
    fn can_receive(&self) -> bool {
        !self.powered_down()
            && self.io(W_RX_CNT) & 0x8000 != 0
            && self.io(W_RX_BUF_BEGIN) != self.io(W_RX_BUF_END)
    }

    /// Cuts what the registers say off the frame in the buffer, and leaves its
    /// rate and length where `start_rx` expects them.
    fn crop_rx(&mut self, framectl: u16, len: u16, txrate: u8) -> u16 {
        // TODO: what are the maximum crop values?
        let crop = self.io(W_RX_LEN_CROP);
        let len = if bit(framectl, 14) {
            let len = len.saturating_sub((crop >> 7) & 0x1FE);
            if len > 24 {
                // without the IV
                let end = usize::from(len).wrapping_add(12 + 28).min(RX_BUFFER_SIZE);
                self.rx_buffer.copy_within(12 + 28..end, 12 + 24);
            }
            len
        } else {
            len.saturating_sub((crop << 1) & 0x1FE)
        };

        write16(&mut *self.rx_buffer, 6, txrate.into());
        write16(&mut *self.rx_buffer, 8, len);
        len
    }

    /// `client`: `1..16`
    fn mp_client_reply_rx(&mut self, client: usize) {
        if !self.can_receive() {
            return;
        }

        let start = client.wrapping_sub(1).wrapping_mul(REPLY_SIZE);
        let Some(reply) = self.mp_client_replies.get(start..) else { return };
        let (len, txrate, framectl) = (read16(reply, 10), reply[8], read16(reply, 12));

        // TODO rework RX system so we don't need this (by reading directly into MPClientReplies)
        // melonDS moves the payload of WEP frames before it copies the reply
        // over it, which undoes that.
        let wep = bit(framectl, 14);
        let crop = self.io(W_RX_LEN_CROP);
        let crop = if wep { crop >> 7 } else { crop << 1 } & 0x1FE;
        let size = usize::from(len.saturating_sub(crop)).wrapping_add(12);
        let size = size.min(reply.len()).min(RX_BUFFER_SIZE);
        self.rx_buffer[..size].copy_from_slice(&reply[..size]);
        write16(&mut *self.rx_buffer, 6, txrate.into());
        write16(&mut *self.rx_buffer, 8, len.saturating_sub(crop));

        self.rx_timestamp = 0;
        self.start_rx();
    }

    /// A packet from the host, or from anyone. Returns its length, 0 for none,
    /// and its timestamp.
    fn receive_packet(&mut self, from_host: bool) -> (usize, u64) {
        let platform = &mut *self.nds.platform;
        if from_host {
            return platform.mp_recv_host_packet(&mut *self.rx_buffer).unwrap_or_else(|| {
                // host is gone
                // TODO: make this more resilient
                self.is_mp = false;
                self.is_mp_client = false;
                (0, 0)
            });
        }
        let received = platform.mp_recv_packet(&mut *self.rx_buffer);
        if received.0 != 0 || self.is_mp {
            return received;
        }
        let mac = self.address(W_MAC_ADDR0);
        let len = self.ap.recv_packet(&mut *self.nds.platform, &mut self.rx_buffer, mac);
        (len, received.1)
    }

    /// Looks for a frame for this console, and starts receiving it or sets
    /// when it arrives. Returns whether there was one.
    fn check_rx(&mut self, from_host: bool) -> bool {
        if !self.can_receive() {
            return false;
        }

        let (timestamp, len, framectl, txrate) = loop {
            let (rxlen, timestamp) = self.receive_packet(from_host);
            if rxlen == 0 {
                return false;
            }
            if rxlen < 12 + 24 {
                continue;
            }

            let len = self.rx16(10);
            if usize::from(len) != rxlen.wrapping_sub(12) {
                error!("bad frame length {len}/{}", rxlen.wrapping_sub(12));
                continue;
            }

            let channel = i32::from(self.rx_buffer[9]);
            if channel != self.cur_channel || self.cur_channel == 0 {
                debug!("received frame but bad channel {channel} (expected {})", self.cur_channel);
                continue;
            }

            // hack: ignore MP frames if not engaged in a MP comm
            if !from_host && !self.is_mp {
                let dst = rx_mac(&self.rx_buffer, 12 + 4);
                if rx_mac(&self.rx_buffer, 12 + 16) == MP_REPLY_MAC
                    || dst == MP_CMD_MAC
                    || dst == MP_REPLY_MAC
                {
                    continue;
                }
            }

            let (framectl, txrate) = (self.rx16(12), self.rx_buffer[8]);
            break (timestamp, self.crop_rx(framectl, len, txrate), framectl, txrate);
        };

        self.accept_rx(timestamp, len, framectl & 0x00FF, txrate);
        true
    }

    fn accept_rx(&mut self, timestamp: u64, len: u16, frametype: u16, txrate: u8) {
        let dst = rx_mac(&self.rx_buffer, 12 + 4);
        let macgood = dst[0] & 0x01 != 0 || dst == self.mac();
        let synced = timestamp != 0 && macgood;
        let air_time = u64::from(len).wrapping_mul(if txrate == 0x14 { 4 } else { 8 });

        // HACK: when receiving auth/assoc frames, extend the post-beacon interval
        // during MP comm, the host will periodically wake up to send a beacon, and stay awake during the
        // post-beacon interval to see if any clients are trying to connect
        // the auth/assoc procedure would normally fit during that window, but when we are emulating wifi
        // and not yet synced, these frames may lag behind, preventing a successful connection
        if matches!(frametype, 0x00B0 | 0x0010 | 0x0000) && synced {
            let count = self.io_mut(W_BEACON_COUNT2);
            if *count != 0 {
                *count = count.wrapping_add(10);
            }
        }

        if frametype == 0x0010 && synced {
            // if receiving an association response: get the sync value from the host

            let aid = self.rx16(12 + 24 + 4);

            if aid != 0 {
                debug!("[CLIENT {:01X}] host sync={timestamp:016X}", aid & 0xF);

                self.is_mp = true;
                self.is_mp_client = true;
                self.us_timestamp = timestamp;
                self.next_sync = self.rx_timestamp.wrapping_add(air_time);
            }
        } else if frametype == 0x00C0 && synced && self.is_mp_client {
            self.is_mp = false;
            self.is_mp_client = false;
            self.next_sync = 0;
        } else if macgood && self.is_mp_client {
            // if we are being a MP client, we need to delay this frame until we reach the
            // timestamp it came with
            // we also need to determine how far we can run after having received this frame

            self.rx_timestamp = timestamp.max(self.us_timestamp);
            self.next_sync = self.rx_timestamp.wrapping_add(air_time);

            let more = match dst {
                MP_CMD_MAC => {
                    // include the MP reply time window
                    let clienttime = u32::from(self.rx16(12 + 24)).wrapping_add(10);
                    let clients = num_clients(self.rx16(12 + 26));
                    clienttime.wrapping_mul(clients).wrapping_add(112)
                }
                // how much the host runs ahead
                MP_ACK_MAC => u32::from(self.rx16(0)) | (u32::from(self.rx16(2)) << 16),
                _ => 0,
            };
            self.next_sync = self.next_sync.wrapping_add(more.into());
            return;
        }

        // otherwise, just start receiving this frame now
        self.rx_timestamp = 0;
        self.start_rx();
    }

    // ---- Time --------------------------------

    fn ms_timer(&mut self) {
        if self.io(W_US_COMPARE_CNT) != 0 && self.us_counter & !0x3FF == self.us_compare {
            self.block_beacon_irq14 = false;
            self.set_irq14(0);
        }

        if self.io(W_BEACON_COUNT1) != 0 && self.count_down(W_BEACON_COUNT1) {
            self.set_irq14(1);
        }
        if self.io(W_BEACON_COUNT1) == 0 {
            self.set_io(W_BEACON_COUNT1, self.io(W_BEACON_INTERVAL));
        }

        if self.io(W_BEACON_COUNT2) != 0 && self.count_down(W_BEACON_COUNT2) {
            self.set_irq13();
        }
    }

    /// For clients, which run behind their host.
    fn sync_with_host(&mut self) {
        if self.rx_timestamp != 0 && self.us_timestamp >= self.rx_timestamp {
            self.rx_timestamp = 0;
            self.start_rx();
        }

        if self.us_timestamp >= self.next_sync {
            // TODO: not do this every tick if it fails to receive a frame!
            self.check_rx(true);
        }
    }

    fn advance_us_counter(&mut self) {
        self.us_counter = self.us_counter.wrapping_add(TIMER_INTERVAL as u64);
        let uspart = self.us_counter as u32 & 0x3FF;

        if self.io(W_US_COMPARE_CNT) != 0 {
            let beacon_us = (u32::from(self.io(W_BEACON_COUNT1)) << 10) | (0x3FF ^ uspart);
            let pre_beacon = u32::from(self.io(W_PRE_BEACON));
            if beacon_us & TIME_CHECK_MASK == pre_beacon & TIME_CHECK_MASK {
                self.set_irq15();
            }
        }

        if uspart & TIME_CHECK_MASK == 0 {
            self.ms_timer();
        }
    }

    fn us_timer(&mut self) {
        self.us_timestamp = self.us_timestamp.wrapping_add(TIMER_INTERVAL as u64);

        if self.is_mp_client && self.com_status == 0 {
            self.sync_with_host();
        }

        if self.us_timestamp as u32 & 0x3FF & TIME_CHECK_MASK == 0 {
            self.ap.ms_timer();
        }

        if self.us_until_power_on < 0 {
            self.us_until_power_on = self.us_until_power_on.wrapping_add(TIMER_INTERVAL);

            if self.us_until_power_on >= 0 {
                self.us_until_power_on = 0;

                self.set_io(W_POWER_STATE, 0);
                self.set_status(1);

                self.update_power_status(0);
            }
        }

        if self.io(W_US_COUNT_CNT) != 0 {
            self.advance_us_counter();
        }

        if self.io(W_CMD_COUNT_CNT) & 0x0001 != 0 {
            self.cmd_counter = self.cmd_counter.saturating_sub(TIMER_INTERVAL as u32);
        }

        let content_free = self.io_mut(W_CONTENT_FREE);
        *content_free = content_free.saturating_sub(TIMER_INTERVAL as u16);

        if self.com_status == 0 {
            self.idle();
        }
        if self.com_status & COM_TX != 0 {
            self.transmit();
        }
        if self.com_status & COM_RX != 0 {
            self.receive();
        }

        self.schedule_timer(false);
    }

    /// Neither sending nor receiving: looks for something to do.
    fn idle(&mut self) {
        if self.io(W_TX_BUSY) != 0 {
            if self.powered_down() {
                self.tx_cur_slot = NO_SLOT;
            } else {
                self.com_status = COM_TX;
                self.select_tx_slot();
            }
            return;
        }

        if (!self.is_mp_client || self.us_timestamp > self.next_sync)
            && self.rx_counter & 0x1FF & TIME_CHECK_MASK == 0
        {
            self.check_rx(false);
        }

        self.rx_counter = self.rx_counter.wrapping_add(TIMER_INTERVAL as u32);
    }

    fn transmit(&mut self) {
        let slot = self.tx_cur_slot as usize;
        if slot < self.tx_slots.len() && !self.process_tx(slot) {
            return;
        }

        if self.powered_down() {
            self.set_io(W_TX_BUSY, 0);
            self.stop_transceiver();
        }

        // transfer finished, see if there's another slot to do
        self.select_tx_slot();
        if self.tx_cur_slot == NO_SLOT {
            self.com_status = 0;
            self.rx_counter = 0;
        }
    }

    fn receive(&mut self) {
        self.rx_time = self.rx_time.wrapping_sub(TIMER_INTERVAL);
        if self.rx_time.cast_unsigned() & self.rx_halfword_time_mask != 0 {
            return;
        }

        let addr = self.io(W_RXTX_ADDR) << 1;
        if addr < 0x1FFF {
            let word = self.rx16((self.rx_buffer_ptr as usize).min(RX_BUFFER_SIZE));
            self.set_ram16(addr, word);
        }

        let addr = self.next_rx_addr(addr);
        self.set_io(W_RXTX_ADDR, addr >> 1);
        self.rx_buffer_ptr = self.rx_buffer_ptr.wrapping_add(2);

        if self.rx_time <= 0 {
            // finished receiving
            self.finish_rx();
        } else if addr == self.io(W_RX_BUF_READ_CURSOR) << 1 {
            // TODO: properly check the crossing of the read cursor
            // (for example, if it is outside of the RX buffer)

            debug!("wifi: RX buffer full at {addr:04X}");
            self.rx_time = 0;
            self.set_status(1);
            if self.tx_cur_slot == NO_SLOT {
                self.com_status &= !COM_RX;
                self.rx_counter = 0;
            }
            // TODO: proper error management
            if self.com_status == 0 && self.powered_down() {
                self.stop_transceiver();
            }
        }
    }

    // ---- The RF chip -------------------------

    fn change_channel(&mut self) {
        // The numbers come from the firmware; there are only 0x40 registers.
        let selected = self.rf_channel_index.map(|index| self.rf_regs[(index & 0x3F) as usize]);

        let channel = self.rf_channel_data.iter().position(|channel| *channel == selected);
        self.cur_channel = channel.map_or(0, |i| (i as i32).wrapping_add(1));

        if self.cur_channel > 0 {
            debug!("wifi: switching to channel {}", self.cur_channel);
        } else {
            debug!("wifi: invalid channel values {selected:05X?}");
        }
    }

    fn write_rf(&mut self, id: u32, val: u32) {
        self.rf_regs[(id & 0x3F) as usize] = val;
        if self.rf_channel_index.contains(&id) {
            self.change_channel();
        }
    }

    fn rf_transfer_type2(&mut self) {
        let data2 = self.io(W_RF_DATA2);
        let id = u32::from(data2 >> 2) & 0x1F;

        if data2 & 0x0080 != 0 {
            let data = self.rf_regs[id as usize];
            self.set_io(W_RF_DATA1, data as u16);
            self.set_io(W_RF_DATA2, (data2 & 0xFFFC) | ((data >> 16) as u16 & 0x3));
        } else {
            let data = u32::from(self.io(W_RF_DATA1)) | (u32::from(data2 & 0x0003) << 16);
            self.write_rf(id, data);
        }
    }

    fn rf_transfer_type3(&mut self) {
        let data1 = self.io(W_RF_DATA1);
        let id = u32::from(data1 >> 8) & 0x3F;

        match self.io(W_RF_DATA2) & 0xF {
            6 => {
                let val = self.rf_regs[id as usize] as u16 & 0xFF;
                self.set_io(W_RF_DATA1, (data1 & 0xFF00) | val);
            }
            5 => self.write_rf(id, u32::from(data1 & 0xFF)),
            _ => {}
        }
    }

    // ---- The registers -----------------------

    /// Counts in units of 10 µs.
    const fn cmd_count(&self) -> u16 {
        self.cmd_counter.wrapping_add(9).wrapping_div(10) as u16
    }

    fn count_rx_read(&mut self) {
        if self.io(W_RX_BUF_COUNT) > 0 && self.count_down(W_RX_BUF_COUNT) {
            self.set_irq(9);
        }
    }

    fn read_rx_data(&mut self) -> u16 {
        let (begin, end) = (self.io(W_RX_BUF_BEGIN) & 0x1FFE, self.io(W_RX_BUF_END) & 0x1FFE);
        let addr = self.io(W_RX_BUF_READ_ADDR);
        let val = self.ram16(addr);

        let mut addr = addr.wrapping_add(2);
        if addr == end {
            addr = begin;
        }
        if addr == self.io(W_RX_BUF_GAP_ADDR) {
            addr = addr.wrapping_add(self.io(W_RX_BUF_GAP_SIZE) << 1);
            if addr >= end {
                addr = addr.wrapping_add(begin).wrapping_sub(end);
            }

            if self.io(W_ID) == 0xC340 {
                self.set_io(W_RX_BUF_GAP_SIZE, 0);
            }
        }

        self.set_io(W_RX_BUF_READ_ADDR, addr & 0x1FFE);
        self.set_io(W_RX_BUF_DATA_READ, val);

        self.count_rx_read();
        self.io(W_RX_BUF_DATA_READ)
    }

    pub fn read(&mut self, addr: u32) -> u16 {
        if addr >= 0x0481_0000 {
            return 0;
        }

        // Bits of a 64-bit counter.
        let part = |val: u64| val.wrapping_shr((addr & 0x6) << 3) as u16;

        let addr = addr & 0x7FFE;
        match addr {
            0x4000..0x6000 => self.ram16(addr as u16),
            0x2000..0x4000 => 0xFFFF,

            // random generator. not accurate
            W_RANDOM => {
                // TODO: rotate the sequence based on the ARM7 cycle counter (if this is important)
                let val = self.random;
                self.random = (val & 0x1) ^ (((val & 0x3FF) << 1) | (val >> 10));
                self.random
            }

            W_PREAMBLE => self.io(W_PREAMBLE) & 0x0003,

            W_US_COUNT0..=W_US_COUNT3 => part(self.us_counter),
            W_US_COMPARE0..=W_US_COMPARE3 => part(self.us_compare),

            W_CMD_COUNT => self.cmd_count(),

            W_BB_READ => {
                let cnt = self.io(W_BB_CNT);
                if cnt & 0xF000 != 0x6000 {
                    error!("WIFI: bad BB read, CNT={cnt:04X}");
                    return 0;
                }
                self.bb_regs[usize::from(cnt & 0xFF)].into()
            }

            W_BB_BUSY => 0, // TODO eventually (BB busy flag)
            W_RF_BUSY => 0, // TODO eventually (RF busy flag)

            W_RX_BUF_DATA_READ => self.read_rx_data(),

            W_TX_BUSY => self.io(W_TX_BUSY) & 0x001F, // no bit for MP replies. odd

            W_CMD_STAT0..=W_CMD_STAT7 => std::mem::take(self.io_mut(addr)),

            _ => self.io(addr),
        }
    }

    fn write_mode_reset(&mut self, val: u16) {
        let old = self.io(W_MODE_RESET);
        self.set_io(W_MODE_RESET, val & 0x0001);

        if (old ^ val) & 0x0001 != 0 {
            // TODO: 02A2??
            self.set_io(0x27C, if val & 0x0001 != 0 { 0x0005 } else { 0x000A });

            self.update_power_status(0);
        }

        if val & 0x2000 != 0 {
            // TODO: other ports??
            for addr in [W_RX_BUF_WRITE_ADDR, W_CMD_TOTAL_TIME, W_CMD_REPLY_TIME, 0x1A4] {
                self.set_io(addr, 0);
            }
            self.set_io(0x278, 0x000F);
        }
        if val & 0x4000 != 0 {
            const VALUES: [(u32, u16); 26] = [
                (W_MODE_WEP, 0),
                (W_TX_STAT_CNT, 0),
                (0x00A, 0),
                (W_MAC_ADDR0, 0),
                (W_MAC_ADDR1, 0),
                (W_MAC_ADDR2, 0),
                (W_BSSID0, 0),
                (W_BSSID1, 0),
                (W_BSSID2, 0),
                (W_AID_LOW, 0),
                (W_AID_FULL, 0),
                (W_TX_RETRY_LIMIT, 0x0707),
                (0x02E, 0),
                (W_RX_BUF_BEGIN, 0x4000),
                (W_RX_BUF_END, 0x4800),
                (W_TX_BEACON_TIM, 0),
                (W_PREAMBLE, 0x0001),
                (W_RX_FILTER, 0x0401),
                (0x0D4, 0x0001),
                (W_RX_FILTER2, 0x0008),
                (0x0EC, 0x3F03),
                (W_TX_HEADER_CNT, 0),
                (0x198, 0),
                (0x1A2, 0x0001),
                (0x224, 0x0003),
                (0x230, 0x0047),
            ];
            for (addr, val) in VALUES {
                self.set_io(addr, val);
            }
        }
    }

    /// What the power management mode makes of `W_PowerDownCtrl`, if
    /// `W_PowerTX` lets it.
    fn apply_power_mode(&mut self) {
        if bit(self.io(W_POWER_TX), 1) {
            match self.io(W_MODE_WEP) & 0x7 {
                1 => self.or_io(W_POWER_DOWN_CTRL, 1 << 1),
                2 => self.set_io(W_POWER_DOWN_CTRL, 3),
                _ => {}
            }
        }
    }

    fn write_power_state(&mut self, val: u16) {
        if self.io(W_MODE_WEP) & 0x7 != 3 {
            return;
        }

        let mut val = (self.io(W_POWER_STATE) & 0x0300) | (val & 0x0003);
        val &= if val & 0x0300 == 0x0200 { !(1 << 0) } else { !(1 << 1) };

        if !bit(val, 9) {
            val &= !(1 << 8);
        }

        self.set_io(W_POWER_STATE, val);
        self.update_power_status(0);
    }

    fn write_tx_data(&mut self, val: u16) {
        let addr = self.io(W_TX_BUF_WRITE_ADDR);
        self.set_ram16(addr, val);

        let mut addr = addr.wrapping_add(2);
        if addr == self.io(W_TX_BUF_GAP_ADDR) {
            addr = addr.wrapping_add(self.io(W_TX_BUF_GAP_SIZE) << 1);
        }

        self.set_io(W_TX_BUF_WRITE_ADDR, addr & 0x1FFE);

        if self.io(W_TX_BUF_COUNT) > 0 && self.count_down(W_TX_BUF_COUNT) {
            self.set_irq(8);
        }
    }

    fn reset_tx_slots(&mut self, val: u16) {
        const SLOTS: [(u16, u32); 6] = [
            (0x0001, W_TX_SLOT_LOC1),
            (0x0002, W_TX_SLOT_CMD),
            (0x0004, W_TX_SLOT_LOC2),
            (0x0008, W_TX_SLOT_LOC3),
            // checkme: any bits affecting the beacon slot?
            (0x0040, W_TX_SLOT_REPLY2),
            (0x0080, W_TX_SLOT_REPLY1),
        ];
        for (_, port) in SLOTS.into_iter().filter(|(bit, _)| val & bit != 0) {
            self.and_io(port, 0x7FFF);
        }
        if val & 0xFF30 != 0 && val != 0xFFFF {
            warn!("unusual TXSLOTRESET {val:04X}");
        }
    }

    fn write_rx_cnt(&mut self, val: u16) {
        if val & 0x0001 != 0 {
            self.set_io(W_RX_BUF_WRITE_CURSOR, self.io(W_RX_BUF_WRITE_ADDR));
        }
        if val & 0x0080 != 0 {
            self.set_io(W_TX_SLOT_REPLY2, self.io(W_TX_SLOT_REPLY1));
            self.set_io(W_TX_SLOT_REPLY1, 0);
        }
        if val & 0x8000 != 0 {
            self.fire_tx();
        }
        let val = val & 0xFF0E;
        if val & 0x7FFF != 0 {
            warn!("wifi: unknown RXCNT bits set {val:04X}");
        }
        self.set_io(W_RX_CNT, val);
    }

    fn write_us_part(reg: &mut u64, addr: u32, val: u16) {
        let shift = (addr & 0x6) << 3;
        *reg = (*reg & !0xFFFF_u64.wrapping_shl(shift)) | u64::from(val).wrapping_shl(shift);
    }

    pub fn write(&mut self, addr: u32, val: u16) {
        if addr >= 0x0481_0000 {
            return;
        }

        let addr = addr & 0x7FFE;
        match addr {
            0x4000..0x6000 => self.set_ram16(addr as u16, val),
            0x2000..0x4000 => {}

            W_MODE_RESET => self.write_mode_reset(val),

            W_MODE_WEP => {
                self.set_io(W_MODE_WEP, val & 0x007F);

                if bit(self.io(W_POWER_TX), 1) {
                    self.apply_power_mode();
                    if val & 0x7 != 3 {
                        self.and_io(W_POWER_STATE, 0x0300);
                    }

                    self.update_power_status(0);
                }
            }

            W_IE => self.change_irq(|wifi| wifi.set_io(W_IE, val)),
            W_IF => self.and_io(W_IF, !val),
            W_IF_SET => {
                self.change_irq(|wifi| wifi.or_io(W_IF, val & 0xFBFF));
                debug!("wifi: force-setting IF {val:04X}");
            }

            W_AID_LOW => self.set_io(W_AID_LOW, val & 0x000F),
            W_AID_FULL => self.set_io(W_AID_FULL, val & 0x07FF),

            W_POWER_US => {
                self.set_io(W_POWER_US, val & 0x0003);
                self.update_power_on();
            }

            W_POWER_TX => {
                self.set_io(W_POWER_TX, val & 0x0003);
                if bit(val, 1) {
                    self.apply_power_mode();
                    self.update_power_status(0);
                }
            }

            W_POWER_STATE => self.write_power_state(val),

            W_POWER_FORCE => {
                self.set_io(W_POWER_FORCE, val & 0x8001);
                self.update_power_status(0);
            }

            W_POWER_DOWN_CTRL => {
                self.set_io(W_POWER_DOWN_CTRL, val & 0x0003);
                self.apply_power_mode();

                if val != 0 && val != 3 {
                    warn!("wifi: unusual W_PowerDownCtrl value {val:04X}");
                }

                self.update_power_status(0);
            }

            W_US_COUNT_CNT => self.set_io(W_US_COUNT_CNT, val & 0x0001),
            W_US_COMPARE_CNT => {
                if val & 0x0002 != 0 {
                    self.set_irq14(2);
                }
                self.set_io(W_US_COMPARE_CNT, val & 0x0001);
            }

            W_US_COUNT0..=W_US_COUNT3 => Self::write_us_part(&mut self.us_counter, addr, val),
            W_US_COMPARE0..=W_US_COMPARE3 => {
                let first = addr == W_US_COMPARE0;
                let part = if first { val & 0xFC00 } else { val };
                Self::write_us_part(&mut self.us_compare, addr, part);
                if first && val & 0x0001 != 0 {
                    self.block_beacon_irq14 = true;
                }
            }

            W_CMD_COUNT => self.cmd_counter = u32::from(val).wrapping_mul(10),

            W_BB_CNT => {
                self.set_io(W_BB_CNT, val);
                let id = usize::from(val & 0xFF);
                if val & 0xF000 == 0x5000 && self.bb_regs_ro[id] == 0 {
                    self.bb_regs[id] = self.io(W_BB_WRITE) as u8;
                }
            }

            W_RF_DATA2 => {
                self.set_io(W_RF_DATA2, val);
                if self.rf_version == RF_CHIP_TYPE3 {
                    self.rf_transfer_type3();
                } else {
                    self.rf_transfer_type2();
                }
            }
            W_RF_CNT => self.set_io(W_RF_CNT, val & 0x413F),

            W_RX_CNT => self.write_rx_cnt(val),

            W_RX_BUF_DATA_READ => {
                warn!("wifi: writing to RXBUF_DATA_READ. wat");
                self.count_rx_read();
            }

            W_RX_BUF_READ_ADDR | W_RX_BUF_GAP_ADDR | W_TX_BUF_WRITE_ADDR | W_TX_BUF_GAP_ADDR => {
                self.set_io(addr, val & 0x1FFE);
            }
            W_RX_BUF_GAP_SIZE | W_RX_BUF_COUNT | W_RX_BUF_WRITE_ADDR | W_RX_BUF_READ_CURSOR
            | W_TX_BUF_GAP_SIZE | W_TX_BUF_COUNT => self.set_io(addr, val & 0x0FFF),

            W_TX_REQ_RESET => self.and_io(W_TX_REQ_READ, !val),
            W_TX_REQ_SET => {
                self.or_io(W_TX_REQ_READ, val);
                self.fire_tx();
            }

            W_TX_SLOT_RESET => {
                self.reset_tx_slots(val);
                self.set_io(W_TX_SLOT_RESET, 0); // checkme (write-only port)
            }

            W_TX_BUF_DATA_WRITE => self.write_tx_data(val),

            W_TX_SLOT_BEACON => {
                self.is_mp = val & 0x8000 != 0;
                self.set_io(W_TX_SLOT_BEACON, val);
            }

            W_TX_SLOT_CMD | W_TX_SLOT_LOC1 | W_TX_SLOT_LOC2 | W_TX_SLOT_LOC3 => {
                let val = if addr == W_TX_SLOT_CMD && self.cmd_counter == 0 {
                    (val & 0x7FFF) | (self.io(W_TX_SLOT_CMD) & 0x8000)
                } else {
                    val
                };
                // checkme: is it possible to cancel a queued transfer that hasn't started yet
                // by clearing bit15 here?
                self.set_io(addr, val);
                self.fire_tx();
            }

            // read-only ports
            W_ID
            | W_TRX_POWER
            | W_RANDOM
            | W_RX_BUF_WRITE_CURSOR
            | W_TX_SLOT_REPLY2
            | W_TX_REQ_READ
            | W_TX_BUSY
            | W_TX_STAT
            | W_BB_READ
            | W_BB_BUSY
            | W_RF_BUSY
            | W_RF_PINS
            | W_RX_STAT_INC_IF
            | W_RX_STAT_HALF_IF
            | W_RX_COUNT
            | W_TX_SEQ_NO
            | W_RF_STATUS
            | W_RXTX_ADDR => {}

            _ => self.set_io(addr, val),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x0480_0000;

    /// A console with its transceiver on, on channel 6, running in a loop.
    fn powered() -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.arm9.halted = 1;
        nds.arm7.halted = 1;
        nds.start();
        nds.arm7_write(0x0400_0304, 0x0002_u16);
        for (addr, val) in [
            (W_POWER_US, 0_u16),
            (W_MODE_RESET, 0x6001),
            (W_POWER_FORCE, 0x8000),
            (W_RX_BUF_BEGIN, 0x4C00),
            (W_RX_BUF_END, 0x5F60),
            (W_RX_BUF_WRITE_ADDR, 0x0600),
            (W_RX_CNT, 0x8001),
            (W_RX_FILTER2, 0),
        ] {
            nds.arm7_write(BASE | addr, val);
        }
        for val in [0x014C_u16, 0x0245] {
            nds.arm7_write(BASE | W_RF_DATA1, val);
            nds.arm7_write(BASE | W_RF_DATA2, 5_u16);
        }
        nds
    }

    #[test]
    fn needs_power() {
        let mut nds = Nds::new_for_test();
        nds.arm7_write(BASE | W_RX_FILTER, 0x1234_u16);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_RX_FILTER), 0);
        nds.arm7_write(0x0400_0304, 0x0002_u16);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_ID), 0xC340);
        nds.arm7_write(BASE | 0x4100, 0x1234_5678_u32);
        assert_eq!(nds.arm7_read::<u32>(BASE | 0x4100), 0x1234_5678);
        assert_eq!(nds.arm7_read::<u8>(BASE | 0xC103), 0x12, "mirrored");
    }

    #[test]
    fn firmware_selects_the_channel() {
        let nds = powered();
        assert_eq!(nds.wifi.cur_channel, 6);
    }

    #[test]
    fn receives_beacons_of_the_access_point() {
        let mut nds = powered();
        (0..12).for_each(|_| {
            nds.run_frame();
        });
        assert_ne!(nds.arm7_read::<u16>(BASE | W_IF) & 0x0041, 0);
        let header = (0..6).map(|i| nds.arm7_read::<u16>(BASE | 0x4C00 | (i << 1)));
        assert_eq!(header.collect::<Vec<_>>(), [0x0011, 0x0040, 0, 0x14, 0x40, 0x4080]);
        assert_eq!(nds.arm7_read::<u16>(BASE | 0x4C0C), 0x0080);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_RX_BUF_WRITE_CURSOR), 0x0626);
    }

    #[test]
    fn sends_from_a_slot() {
        let mut nds = powered();
        nds.arm7_write(BASE | 0x4108, 0x14_u16);
        nds.arm7_write(BASE | 0x410A, 100_u16);
        nds.arm7_write(BASE | W_TX_REQ_SET, 0x000F_u16);
        nds.arm7_write(BASE | W_TX_SLOT_LOC1, 0x8080_u16);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_TX_BUSY), 1);
        nds.run_frame();
        assert_eq!(nds.arm7_read::<u16>(BASE | W_TX_BUSY), 0);
        assert_eq!(nds.arm7_read::<u16>(BASE | 0x4100), 1);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_TX_STAT), 1);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_IF) & 0x82, 0x82);
        assert_eq!(nds.arm7_read::<u16>(BASE | W_TX_SEQ_NO), 1);
    }

    #[test]
    fn savestate_round_trip() {
        let mut nds = powered();
        nds.run_frame();
        let mut file = Savestate::new_saving();
        nds.wifi.do_savestate(&mut file);
        let saved = file.finish().expect("no error");
        let mut file = Savestate::new_loading(saved.clone());
        nds.wifi.reset();
        nds.wifi.do_savestate(&mut file);
        assert!(!file.error);
        let mut file = Savestate::new_saving();
        nds.wifi.do_savestate(&mut file);
        assert_eq!(file.finish(), Some(saved));
    }
}
