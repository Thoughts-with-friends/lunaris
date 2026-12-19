//! `NDSCart.cpp`: the DS cartridge slot, its crypto and the choice of the
//! cartridge for a ROM.
//!
//! ```text
//!                 ┌─ Interface 0 (ARM9) ─┐ CPUSelect
//!   registers ────┤   SPI data, FIFO     ├──────────► dyn Cart
//!                 └─ Interface 1 (ARM7) ─┘            (nds_cart/*.rs)
//! ```
//!
//! | file           | cartridge                                         |
//! |----------------|---------------------------------------------------|
//! | `common`       | ROM commands, what every cartridge has            |
//! | `retail`       | SPI save memory                                   |
//! | `retail_nand`  | save memory in the ROM chip                       |
//! | `retail_ir`    | save memory behind an infrared transceiver        |
//! | `retail_bt`    | Bluetooth instead of save memory                  |
//! | `sd`           | an SD card, DLDI patching                         |
//! | `homebrew`     | melonDS's own flashcart                           |
//! | `r4`           | R4 and clones                                     |

pub mod common;
pub mod homebrew;
pub mod r4;
pub mod retail;
pub mod retail_bt;
pub mod retail_ir;
pub mod retail_nand;
pub mod sd;

use std::fmt;

use self::{
    common::{Cart, CartCommon},
    homebrew::CartHomebrew,
    r4::{CartR4, R4Language, R4Type},
    retail::CartRetail,
    retail_bt::CartRetailBt,
    retail_ir::CartRetailIr,
    retail_nand::CartRetailNand,
    sd::SdCard,
};
use crate::{
    logging::{debug, info, warn},
    nds::{
        EVENT_CART_ROM_TRANSFER7, EVENT_CART_ROM_TRANSFER9, EVENT_CART_SPI_TRANSFER7,
        EVENT_CART_SPI_TRANSFER9, EVENT_DSI_CART2_ROM_TRANSFER7, EVENT_DSI_CART2_ROM_TRANSFER9,
        EVENT_DSI_CART2_SPI_TRANSFER7, EVENT_DSI_CART2_SPI_TRANSFER9, IRQ_CART_IREQMC,
        IRQ_CART_XFER_DONE, IRQ_DSI_CART2_IREQMC, IRQ_DSI_CART2_XFER_DONE, Nds, NdsPtr,
    },
    nds_header::{NdsHeader, read_u32_padded},
    rom_list::{RomListEntry, read_rom_params},
    savestate::Savestate,
};

const ROM_TRANSFER_RECEIVE_DATA: u32 = 0;
const ROM_TRANSFER_SEND_DATA: u32 = 1;
const ROM_TRANSFER_END: u32 = 2;

const SECURE_AREA_SIZE: usize = 0x800;
/// What the BIOS leaves where the secure area ID was: an undefined instruction.
const DESTROYED_ID: u32 = 0xE7FF_DEFF;

// ---- What a cartridge sees -------------------

/// What the slot offers to the cartridge in it: the console, and the crypto
/// the slot would leave to the DS software.
pub struct CartHost {
    pub nds: NdsPtr,
    key1_key_buf: Box<[u32; 0x412]>,
}

impl CartHost {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self { nds, key1_key_buf: Box::new([0; 0x412]) }
    }

    /// Tells the frontend about a change of the save memory.
    pub fn write_nds_save(&mut self, save: &[u8], offset: usize, len: usize) {
        self.nds.platform.write_nds_save(save, offset, len);
    }

    /// One Feistel round's function.
    fn key1_round(&self, z: u32) -> u32 {
        let [d, c, b, a] = z.to_le_bytes().map(usize::from);
        let buf = &self.key1_key_buf;
        let x = buf[0x012_usize.wrapping_add(a)].wrapping_add(buf[0x112_usize.wrapping_add(b)]);
        (x ^ buf[0x212_usize.wrapping_add(c)]).wrapping_add(buf[0x312_usize.wrapping_add(d)])
    }

    pub fn key1_encrypt(&self, data: &mut [u32; 2]) {
        let [mut y, mut x] = *data;
        for key in &self.key1_key_buf[..=0xF] {
            let z = key ^ x;
            x = self.key1_round(z) ^ y;
            y = z;
        }
        *data = [x ^ self.key1_key_buf[0x10], y ^ self.key1_key_buf[0x11]];
    }

    pub fn key1_decrypt(&self, data: &mut [u32; 2]) {
        let [mut y, mut x] = *data;
        for key in self.key1_key_buf[0x2..=0x11].iter().rev() {
            let z = key ^ x;
            x = self.key1_round(z) ^ y;
            y = z;
        }
        *data = [x ^ self.key1_key_buf[0x1], y ^ self.key1_key_buf[0x0]];
    }

    fn key1_apply_keycode(&mut self, keycode: &mut [u32; 3]) {
        let [a, b, c] = *keycode;
        let mut pair = [b, c];
        self.key1_encrypt(&mut pair);
        let mut first = [a, pair[0]];
        self.key1_encrypt(&mut first);
        *keycode = [first[0], first[1], pair[1]];

        // The modulus is 2 everywhere in melonDS.
        for (i, key) in self.key1_key_buf[..=0x11].iter_mut().enumerate() {
            *key ^= keycode[i & 1].swap_bytes();
        }
        let mut temp = [0; 2];
        for i in (0..=0x410).step_by(2) {
            self.key1_encrypt(&mut temp);
            self.key1_key_buf[i] = temp[1];
            self.key1_key_buf[i | 1] = temp[0];
        }
    }

    fn key1_load_key_buf(&mut self, dsimode: bool) {
        let nds = self.nds;
        if nds.console_type == 1 {
            // DSi mode: grab the right key depending on the requested cart mode

            let (bios, at, name) = if dsimode {
                // load from ARM7 BIOS at 0xC6D0
                (nds.arm7i_bios(), 0xC6D0, "ARM7i")
            } else {
                // load from ARM9 BIOS at 0x99A0
                (nds.arm9i_bios(), 0x99A0, "ARM9i")
            };
            let words = bios[at..].as_chunks().0;
            for (key, word) in self.key1_key_buf.iter_mut().zip(words) {
                *key = u32::from_le_bytes(*word);
            }
            debug!("NDSCart: Initialized Key1_KeyBuf from {name} BIOS");
        } else if nds.is_loaded_arm7_bios_known_native() {
            // DS mode: load from ARM7 BIOS at 0x0030
            let words = nds.arm7_bios()[0x30..].as_chunks().0;
            for (key, word) in self.key1_key_buf.iter_mut().zip(words) {
                *key = u32::from_le_bytes(*word);
            }
            debug!("NDSCart: Initialized Key1_KeyBuf from ARM7 BIOS");
        } else {
            // well
            self.key1_key_buf.fill(0);
            debug!("NDSCart: Initialized Key1_KeyBuf to zero");
        }
    }

    pub fn key1_init_keycode(&mut self, dsi: bool, idcode: u32, level: u32) {
        self.key1_load_key_buf(dsi);

        let mut keycode = [idcode, idcode >> 1, idcode << 1];
        if level >= 1 {
            self.key1_apply_keycode(&mut keycode);
        }
        if level >= 2 {
            self.key1_apply_keycode(&mut keycode);
        }
        if level >= 3 {
            keycode[1] <<= 1;
            keycode[2] >>= 1;
            self.key1_apply_keycode(&mut keycode);
        }
    }

    /// Runs `f` on every block of `data`.
    fn key1_blocks(&self, data: &mut [u8], f: impl Fn(&Self, &mut [u32; 2])) {
        for block in data.as_chunks_mut::<8>().0 {
            let val = u64::from_le_bytes(*block);
            let mut words = [val as u32, (val >> 32) as u32];
            f(self, &mut words);
            *block = (u64::from(words[0]) | (u64::from(words[1]) << 32)).to_le_bytes();
        }
    }
}

// ---- The slot --------------------------------

/// One CPU's registers.
#[derive(Debug, Clone, Copy, Default)]
struct Interface {
    spi_cnt: u16,
    spi_data: u8,

    rom_cnt: u32,
    rom_command: [u8; 8],

    key2_seed0: u64,
    key2_seed1: u64,

    rom_transfer_pos: u32,
    rom_transfer_len: u32,

    /// A FIFO of two words.
    rom_data: [u32; 2],
    rom_data_pos_cpu: u32,
    rom_data_pos_cart: u32,
    rom_data_count: u32,
    /// The transfer waits for the CPU.
    rom_data_late: bool,

    spi_selected: bool,
}

impl Interface {
    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.spi_cnt);
        file.var(&mut self.spi_data);

        file.var(&mut self.rom_cnt);
        file.var(&mut self.rom_command);

        file.var(&mut self.key2_seed0);
        file.var(&mut self.key2_seed1);

        file.var(&mut self.rom_transfer_pos);
        file.var(&mut self.rom_transfer_len);

        file.var(&mut self.rom_data);
        file.var(&mut self.rom_data_pos_cpu);
        file.var(&mut self.rom_data_pos_cart);
        // Only ever 0 or 1
        self.rom_data_pos_cpu &= 1;
        self.rom_data_pos_cart &= 1;
        file.var(&mut self.rom_data_count);
        file.var_bool(&mut self.rom_data_late);

        file.var_bool(&mut self.spi_selected);
    }

    /// Cycles per byte on the bus.
    const fn transfer_cycle(&self) -> u32 {
        if self.rom_cnt & (1 << 27) != 0 { 8 } else { 5 }
    }

    /// Bytes before the next word: its own, and gap 2 before each block.
    const fn word_delay(&self) -> u32 {
        if self.rom_transfer_pos & 0x1FF == 0 {
            ((self.rom_cnt >> 16) & 0x3F).wrapping_add(4)
        } else {
            4
        }
    }
}

const fn masked(old: u64, val: u64, mask: u64) -> u64 {
    (old & !mask) | (val & mask)
}

pub struct NdsCartSlot {
    host: CartHost,
    num: u8,
    logical_num: u8,

    transfer_irq: u32,
    card_irq: u32,

    interfaces: [Interface; 2],

    /// The CPU that has the slot.
    cpu_select: u8,
    power_state: u8,
    cart_active: bool,
    cart: Option<Box<dyn Cart>>,

    key2_x: u64,
    key2_y: u64,
}

impl NdsCartSlot {
    #[must_use]
    pub fn new(nds: NdsPtr, num: u8) -> Self {
        let mut slot = Self {
            host: CartHost::new(nds),
            num,
            logical_num: num,
            transfer_irq: 0,
            card_irq: 0,
            interfaces: [Interface::default(); 2],
            cpu_select: 0,
            power_state: 0,
            cart_active: false,
            cart: None,
            key2_x: 0,
            key2_y: 0,
        };
        slot.set_logical_num(num);
        slot
    }

    /// Registers the events of both slots; the second runs on a DSi only.
    pub fn register_events(nds: &mut Nds) {
        nds.register_event_funcs(
            EVENT_CART_ROM_TRANSFER9,
            &[
                |nds, _| nds.nds_cart_slot.rom_receive_data(0),
                |nds, _| nds.nds_cart_slot.rom_send_data(0),
                |nds, _| nds.nds_cart_slot.rom_end_transfer(0),
            ],
        );
        nds.register_event_funcs(
            EVENT_CART_ROM_TRANSFER7,
            &[
                |nds, _| nds.nds_cart_slot.rom_receive_data(1),
                |nds, _| nds.nds_cart_slot.rom_send_data(1),
                |nds, _| nds.nds_cart_slot.rom_end_transfer(1),
            ],
        );
        nds.register_event_funcs(
            EVENT_CART_SPI_TRANSFER9,
            &[|nds, _| nds.nds_cart_slot.spi_transfer_done(0)],
        );
        nds.register_event_funcs(
            EVENT_CART_SPI_TRANSFER7,
            &[|nds, _| nds.nds_cart_slot.spi_transfer_done(1)],
        );

        nds.register_event_funcs(
            EVENT_DSI_CART2_ROM_TRANSFER9,
            &[
                |nds, _| nds.nds_cart_slot2.rom_receive_data(0),
                |nds, _| nds.nds_cart_slot2.rom_send_data(0),
                |nds, _| nds.nds_cart_slot2.rom_end_transfer(0),
            ],
        );
        nds.register_event_funcs(
            EVENT_DSI_CART2_ROM_TRANSFER7,
            &[
                |nds, _| nds.nds_cart_slot2.rom_receive_data(1),
                |nds, _| nds.nds_cart_slot2.rom_send_data(1),
                |nds, _| nds.nds_cart_slot2.rom_end_transfer(1),
            ],
        );
        nds.register_event_funcs(
            EVENT_DSI_CART2_SPI_TRANSFER9,
            &[|nds, _| nds.nds_cart_slot2.spi_transfer_done(0)],
        );
        nds.register_event_funcs(
            EVENT_DSI_CART2_SPI_TRANSFER7,
            &[|nds, _| nds.nds_cart_slot2.spi_transfer_done(1)],
        );
    }

    const fn rom_transfer_event(&self, cpu: usize) -> usize {
        match (self.num, cpu) {
            (0, 0) => EVENT_CART_ROM_TRANSFER9,
            (0, _) => EVENT_CART_ROM_TRANSFER7,
            (_, 0) => EVENT_DSI_CART2_ROM_TRANSFER9,
            _ => EVENT_DSI_CART2_ROM_TRANSFER7,
        }
    }

    const fn spi_transfer_event(&self, cpu: usize) -> usize {
        match (self.num, cpu) {
            (0, 0) => EVENT_CART_SPI_TRANSFER9,
            (0, _) => EVENT_CART_SPI_TRANSFER7,
            (_, 0) => EVENT_DSI_CART2_SPI_TRANSFER9,
            _ => EVENT_DSI_CART2_SPI_TRANSFER7,
        }
    }

    pub fn reset(&mut self) {
        self.set_logical_num(self.num);

        // on DS, the cart interface is always powered on
        // on DSi, start powered off - SCFG_MC is used to power the interface up/down
        self.power_state = if self.host.nds.console_type == 1 { 0 } else { 2 };

        self.interfaces = [Interface::default(); 2];

        self.key2_x = 0;
        self.key2_y = 0;

        if let Some(cart) = &mut self.cart {
            cart.reset();
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(if self.num == 0 { b"NDSC" } else { b"NC2i" });

        file.var(&mut self.logical_num);

        file.var(&mut self.key2_x);
        file.var(&mut self.key2_y);

        file.var(&mut self.cpu_select);
        self.cpu_select &= 1;
        file.var(&mut self.power_state);
        file.var_bool(&mut self.cart_active);

        for interface in &mut self.interfaces {
            interface.do_savestate(file);
        }

        // cart inserted/len/ROM/etc should be already populated
        // savestate should be loaded after the right game is loaded
        // (TODO: system to verify that indeed the right ROM is loaded)
        // (what to CRC? whole ROM? code binaries? latter would be more convenient for ie. romhaxing)

        let kind = self
            .cart
            .as_ref()
            .map_or([0, 0], |cart| [cart.cart_type() as u32, cart.common().checksum()]);
        for val in kind {
            let mut found = val;
            file.var(&mut found);
            if found != val {
                return;
            }
        }

        if let Some(cart) = &mut self.cart {
            cart.do_savestate(file, &mut self.host);
        }

        if !file.saving() {
            self.set_logical_num(self.logical_num);

            if self.cart.is_none() {
                self.cart_active = false;
            }
        }
    }

    // ---- The cartridge -----------------------

    #[must_use]
    pub fn cart(&self) -> Option<&dyn Cart> {
        self.cart.as_deref()
    }

    /// Replaces the cartridge, encrypting the new one's secure area if it is
    /// not. `None` only ejects.
    pub fn set_cart(&mut self, cart: Option<Box<dyn Cart>>) {
        if self.cart.is_some() {
            self.eject_cart();
        }
        self.cart = cart;

        let Some(cart) = &mut self.cart else {
            self.cart_active = false;
            return;
        };
        cart.reset();
        self.update_cart_state();

        let Some(cart) = &mut self.cart else { return };
        let common = cart.common_mut();
        Self::encrypt_secure_area(&mut self.host, common);

        info!("Inserted cart with game code: {:08X}", common.header.game_code());
        info!("Inserted cart with ID: {:08X}", common.chip_id);
        info!("ROM entry: {:?}", common.rom_params);
    }

    fn encrypt_secure_area(host: &mut CartHost, cart: &mut CartCommon) {
        let start = cart.header.arm9_rom_offset() as usize;
        if !(0x4000..0x8000).contains(&start) {
            return;
        }
        let game_code = cart.rom_params.game_code;
        let Some(area) = cart.rom.get_mut(start..).and_then(|rom| rom.get_mut(..SECURE_AREA_SIZE))
        else {
            return;
        };
        if read_u32_padded(area, 0) != DESTROYED_ID || read_u32_padded(area, 0x10) == DESTROYED_ID {
            debug!("No need to re-encrypt cart secure area");
            return;
        }

        area[..8].copy_from_slice(b"encryObj");

        host.key1_init_keycode(false, game_code, 3);
        host.key1_blocks(area, CartHost::key1_encrypt);

        host.key1_init_keycode(false, game_code, 2);
        host.key1_blocks(&mut area[..8], CartHost::key1_encrypt);

        debug!("Re-encrypted cart secure area");
    }

    /// The start of the ARM9 binary as the BIOS would leave it.
    pub fn decrypt_secure_area(&mut self) -> [u8; SECURE_AREA_SIZE] {
        let mut out = [0; SECURE_AREA_SIZE];
        let Some(cart) = &self.cart else { return out };
        let common = cart.common();
        let game_code = common.header.game_code();
        let start = common.header.arm9_rom_offset() as usize;
        let rom = common.rom.get(start..).unwrap_or_default();
        out.iter_mut().zip(rom).for_each(|(byte, src)| *byte = *src);

        self.host.key1_init_keycode(false, game_code, 2);
        self.host.key1_blocks(&mut out[..8], CartHost::key1_decrypt);

        self.host.key1_init_keycode(false, game_code, 3);
        self.host.key1_blocks(&mut out, CartHost::key1_decrypt);

        let destroyed = if out.starts_with(b"encryObj") {
            info!("Secure area decryption OK");
            8
        } else {
            warn!("Secure area decryption failed");
            SECURE_AREA_SIZE
        };
        for word in out[..destroyed].as_chunks_mut().0 {
            *word = DESTROYED_ID.to_le_bytes();
        }
        out
    }

    /// Takes the cartridge out.
    pub fn eject_cart(&mut self) -> Option<Box<dyn Cart>> {
        let cart = self.cart.take()?;
        // ejecting the cart triggers the gamecard IRQ
        self.raise_card_irq();
        self.cart_active = false;
        Some(cart)
    }

    #[must_use]
    pub fn save_memory(&self) -> Option<&[u8]> {
        self.cart.as_ref()?.save_memory()
    }

    pub fn set_save_memory(&mut self, save: &[u8]) {
        if let Some(cart) = &mut self.cart {
            cart.set_save_memory(save, &mut self.host);
        }
    }

    pub fn setup_direct_boot(&mut self, rom_name: &str) {
        self.power_state = 2;

        // TODO: determine actual values
        for interface in &mut self.interfaces {
            interface.rom_cnt = 1 << 29;
        }

        self.update_cart_state();

        if let Some(cart) = &mut self.cart {
            let mut nds = self.host.nds;
            cart.setup_direct_boot(rom_name, &mut nds);
        }
    }

    pub fn set_cpu_select(&mut self, sel: u8) {
        // TODO: what happens if this is changed during a transfer?
        self.cpu_select = sel & 1;

        if (self.interfaces[0].rom_cnt ^ self.interfaces[1].rom_cnt) & (1 << 29) != 0 {
            self.update_cart_state();
        }
    }

    /// Power control, for DSi.
    pub fn set_power_state(&mut self, power: u8) {
        if power == self.power_state {
            return;
        }
        self.power_state = power;

        if power == 0 {
            // state 0 clears the "reset release" bit
            for interface in &mut self.interfaces {
                interface.rom_cnt &= !(1 << 29);
            }
            self.update_cart_state();
        }

        // clock output is only active in power state 2
        self.cart_active = self.cart.is_some() && power == 2;
    }

    /// The `SCFG_MC` swap, for DSi.
    pub fn set_logical_num(&mut self, num: u8) {
        self.logical_num = num;
        (self.transfer_irq, self.card_irq) = if num == 0 {
            (IRQ_CART_XFER_DONE, IRQ_CART_IREQMC)
        } else {
            (IRQ_DSI_CART2_XFER_DONE, IRQ_DSI_CART2_IREQMC)
        };
    }

    pub fn raise_card_irq(&mut self) {
        self.host.nds.set_irq(0, self.card_irq);
        self.host.nds.set_irq(1, self.card_irq);
    }

    fn update_cart_state(&mut self) {
        let Some(cart) = &mut self.cart else { return };

        self.cart_active = self.power_state == 2;

        // /RES is held low if:
        // * ROMCTRL bit 29 is zero
        // * on DSi: power state is not 2
        let released = self.interfaces[self.cpu_select as usize].rom_cnt & (1 << 29) != 0;
        cart.common_mut().set_reset_state(!self.cart_active || !released);
    }

    /// The cartridge, if it is on and `cpu` has the slot.
    fn selected_cart(&mut self, cpu: usize) -> Option<(&mut dyn Cart, &mut CartHost)> {
        if !self.cart_active || usize::from(self.cpu_select) != cpu {
            return None;
        }
        Some((self.cart.as_deref_mut()?, &mut self.host))
    }

    /// What an access that no cartridge answers gives, as a byte.
    const fn open_bus(&self) -> u8 {
        if self.cart_active || self.power_state == 1 { 0xFF } else { 0 }
    }

    // ---- ROM registers -----------------------

    #[must_use]
    pub const fn read_rom_cnt(&self, cpu: usize) -> u32 {
        self.interfaces[cpu].rom_cnt
    }

    pub const fn write_rom_command(&mut self, cpu: usize, index: usize, val: u8) {
        self.interfaces[cpu].rom_command[index] = val;
    }

    pub const fn write_key2_seed0(&mut self, cpu: usize, val: u64, mask: u64) {
        let interface = &mut self.interfaces[cpu];
        interface.key2_seed0 = masked(interface.key2_seed0, val, mask);
    }

    pub const fn write_key2_seed1(&mut self, cpu: usize, val: u64, mask: u64) {
        let interface = &mut self.interfaces[cpu];
        interface.key2_seed1 = masked(interface.key2_seed1, val, mask);
    }

    pub fn write_rom_cnt(&mut self, cpu: usize, val: u32, mask: u32) {
        let val = val & mask;
        let old = self.interfaces[cpu].rom_cnt;
        let rom_cnt = (old & (!mask | 0x2080_0000)) | (val & 0xFF7F_7FFF);
        self.interfaces[cpu].rom_cnt = rom_cnt;

        let released = val & !old & (1 << 29) != 0;
        if released && usize::from(self.cpu_select) == cpu {
            self.update_cart_state();
        }

        // all this junk would only really be useful if melonDS was interfaced to
        // a DS cart reader
        let interface = &self.interfaces[cpu];
        if val & (1 << 15) != 0 {
            // the lower 39 bits, reversed
            self.key2_x = interface.key2_seed0.reverse_bits() >> 25;
            self.key2_y = interface.key2_seed1.reverse_bits() >> 25;
            debug!("key2 X: {:010X} Y: {:010X}", self.key2_x, self.key2_y);
        }

        // transfers will only start when bit31 changes from 0 to 1
        // and if AUXSPICNT is configured correctly
        if interface.spi_cnt & 0xA000 != 0x8000 || val & !old & (1 << 31) == 0 {
            return;
        }

        let data_size = match (rom_cnt >> 24) & 0x7 {
            0 => 0,
            7 => 4,
            size => 0x100_u32.wrapping_shl(size),
        };
        let command = interface.rom_command;
        if let Some((cart, host)) = self.selected_cart(cpu) {
            cart.rom_command_start(host, command);
        }

        let interface = &mut self.interfaces[cpu];
        interface.rom_transfer_pos = 0;
        interface.rom_transfer_len = data_size;

        // reset the FIFO
        interface.rom_data_pos_cpu = 0;
        interface.rom_data_pos_cart = 0;
        interface.rom_data_count = 0;
        interface.rom_data_late = false;

        // ROM transfer timings
        // the bus is parallel with 8 bits
        // thus a command would take 8 cycles to be transferred
        // and it would take 4 cycles to receive a word of data
        // gap1 delay applies before the data transfer
        // gap2 delay applies before each 0x200 byte block (including the first block)
        // TODO: advance read position if bit28 is set

        let mut delay = (rom_cnt & 0x1FFF).wrapping_add(8);
        if data_size != 0 {
            delay = delay.wrapping_add((rom_cnt >> 16) & 0x3F);
        }

        let send = rom_cnt & (1 << 30) != 0;
        if send {
            // Hardware bugs when WR=1:
            //
            // DRQ always gets raised when submitting a command, even if the data length is 0.
            //
            // After sending the command bytes, if the last non-zero delay isn't a multiple of 4,
            // and if the first data word isn't written to GCDATAIN in time,
            // the hardware will accidentally send out one data word even though the FIFO is empty.
            // This has consequences for the rest of the transfer (FIFO desync).
            // TODO: figure out if it is worth the trouble to emulate this
            // TODO: figure out if this also applies to gap2 delays between blocks

            // raise DRQ for the first data word
            self.raise_drq(cpu);
        }
        if data_size == 0 {
            self.schedule_rom_transfer(cpu, delay, ROM_TRANSFER_END);
        } else if send {
            self.schedule_rom_transfer(cpu, delay, ROM_TRANSFER_SEND_DATA);
        } else {
            self.schedule_rom_transfer(cpu, delay.wrapping_add(4), ROM_TRANSFER_RECEIVE_DATA);
        }
    }

    /// `delay` is in bytes on the bus.
    fn schedule_rom_transfer(&mut self, cpu: usize, delay: u32, func: u32) {
        let event = self.rom_transfer_event(cpu);
        let delay = delay.wrapping_mul(self.interfaces[cpu].transfer_cycle());
        self.host.nds.schedule_event(event, false, delay.cast_signed(), func, 0);
    }

    fn rom_receive_data(&mut self, cpu: usize) {
        let open_bus = u32::from_le_bytes([self.open_bus(); 4]);
        let data = self.selected_cart(cpu).map_or(open_bus, |(cart, _)| cart.rom_command_receive());

        let interface = &mut self.interfaces[cpu];
        interface.rom_data[interface.rom_data_pos_cart as usize] = data;
        interface.rom_data_pos_cart ^= 1;
        interface.rom_data_count = interface.rom_data_count.wrapping_add(1);
        interface.rom_transfer_pos = interface.rom_transfer_pos.wrapping_add(4);

        // raise DRQ and trigger DMA if needed

        self.raise_drq(cpu);

        // if there is space in the FIFO, schedule the next transfer

        if self.interfaces[cpu].rom_data_count < 2 {
            self.rom_advance_receive(cpu);
        } else {
            self.interfaces[cpu].rom_data_late = true;
        }
    }

    fn rom_advance_receive(&mut self, cpu: usize) {
        let interface = &self.interfaces[cpu];
        // end-of-transfer condition is handled when the last data word is read from the FIFO
        if interface.rom_transfer_pos < interface.rom_transfer_len {
            let delay = interface.word_delay();
            self.schedule_rom_transfer(cpu, delay, ROM_TRANSFER_RECEIVE_DATA);
        }
    }

    fn rom_send_data(&mut self, cpu: usize) {
        let interface = &mut self.interfaces[cpu];
        if interface.rom_data_count == 0 {
            // if we have no data available, keep track of this, and abort
            // the transfer will resume whenever data is written to the buffer
            interface.rom_data_late = true;
            return;
        }

        // fetch data from the buffer and send it to the cart

        let data = interface.rom_data[interface.rom_data_pos_cart as usize];
        interface.rom_data_pos_cart ^= 1;
        interface.rom_data_count = interface.rom_data_count.wrapping_sub(1);
        interface.rom_transfer_pos = interface.rom_transfer_pos.wrapping_add(4);
        let more = interface.rom_transfer_pos < interface.rom_transfer_len;
        if let Some((cart, _)) = self.selected_cart(cpu) {
            cart.rom_command_transmit(data);
        }

        // if needed, raise DRQ for the next data word, and schedule that transfer

        if more {
            self.raise_drq(cpu);
            let delay = self.interfaces[cpu].word_delay();
            self.schedule_rom_transfer(cpu, delay, ROM_TRANSFER_SEND_DATA);
        } else {
            self.schedule_rom_transfer(cpu, 4, ROM_TRANSFER_END);
        }
    }

    fn rom_end_transfer(&mut self, cpu: usize) {
        let interface = &mut self.interfaces[cpu];
        interface.rom_cnt &= !(1 << 31);

        interface.rom_transfer_pos = 0;
        interface.rom_transfer_len = 0;

        if interface.spi_cnt & (1 << 14) != 0 {
            self.host.nds.set_irq(cpu as u32, self.transfer_irq);
        }

        if let Some((cart, host)) = self.selected_cart(cpu) {
            cart.rom_command_finish(host);
        }
    }

    fn raise_drq(&mut self, cpu: usize) {
        // TODO: the DMA trigger is level-sensitive
        // thus, if a cart DMA gets set up while DRQ is already active, it will start immediately
        // emulating this would require keeping track of the DMA trigger line states somewhere
        // the current handling for this is a hack
        // (DMA triggering needs a cleanup anyway)

        self.interfaces[cpu].rom_cnt |= 1 << 23;
        self.check_dma(cpu);
    }

    pub fn check_dma(&mut self, cpu: usize) {
        if self.interfaces[cpu].rom_cnt & (1 << 23) == 0 {
            return;
        }

        // TODO: make this code suck less!!
        // maybe have a general "DMA trigger function" that covers both DMA types for DSi
        // use a proper enum instead of magic numbers (hardware values) for trigger IDs
        if self.logical_num == 0 {
            self.host.nds.check_dmas(cpu as u32, if cpu == 0 { 0x05 } else { 0x12 });
        } else {
            // the second cart interface can only be used with NDMA
            self.host.nds.check_ndmas(cpu as u32, if cpu == 0 { 0x05 } else { 0x25 });
        }
    }

    pub fn read_rom_data(&mut self, cpu: usize) -> u32 {
        let interface = &mut self.interfaces[cpu];
        let ret = interface.rom_data[interface.rom_data_pos_cpu as usize];
        if interface.rom_cnt & (1 << 30) != 0 {
            return ret;
        }

        interface.rom_data_pos_cpu ^= 1;
        interface.rom_data_count = interface.rom_data_count.saturating_sub(1);
        interface.rom_cnt &= !(1 << 23);

        if interface.rom_transfer_pos < interface.rom_transfer_len {
            // if the FIFO was full, we need to get the transfer going again
            if interface.rom_data_late {
                interface.rom_data_late = false;
                self.rom_advance_receive(cpu);
            }
        } else if interface.rom_data_count == 0 {
            self.rom_end_transfer(cpu);
        } else {
            self.raise_drq(cpu);
        }

        ret
    }

    pub fn write_rom_data(&mut self, cpu: usize, val: u32, mask: u32) {
        let interface = &mut self.interfaces[cpu];
        if interface.rom_cnt & (1 << 30) == 0 {
            return;
        }

        // FIFO is only advanced when writing to the MSB, same for DRQ logic

        let word = &mut interface.rom_data[interface.rom_data_pos_cpu as usize];
        *word = (*word & !mask) | (val & mask);
        if mask & 0xFF00_0000 == 0 {
            return;
        }

        interface.rom_data_pos_cpu ^= 1;
        interface.rom_data_count = interface.rom_data_count.wrapping_add(1).min(2);
        interface.rom_cnt &= !(1 << 23);

        // if we ran late, send data now

        if interface.rom_data_late {
            interface.rom_data_late = false;
            self.rom_send_data(cpu);
        }
    }

    // ---- SPI registers -----------------------

    #[must_use]
    pub const fn read_spi_cnt(&self, cpu: usize) -> u16 {
        self.interfaces[cpu].spi_cnt
    }

    pub fn write_spi_cnt(&mut self, cpu: usize, val: u16, mask: u16) {
        let val = val & mask;
        let old = self.interfaces[cpu].spi_cnt;

        if self.interfaces[cpu].spi_selected
            && let Some((cart, host)) = self.selected_cart(cpu)
        {
            // Bit 13 selects between ROM and SPI modes.
            // Clearing bit 13 during a SPI transfer causes the SPI chipselect line to go high.
            // Setting it again causes the chipselect line to go low again.
            // Pokémon Typing Adventure uses this when talking to its Bluetooth controller.
            // Setting bit 13 during a ROM transfer also affects the ROM chipselect line, but
            // it's unlikely anything uses this.
            // Toggling bit 15 doesn't affect the chipselect lines.

            if old & !val & (1 << 13) != 0 {
                cart.spi_release(host);
            } else if !old & val & (1 << 13) != 0 {
                cart.spi_select();
            }
        }

        let spi_cnt = (old & (!mask | 0x0080)) | (val & 0xE043);
        self.interfaces[cpu].spi_cnt = spi_cnt;

        // AUXSPICNT can be changed during a transfer
        // in this case, the transfer continues until the end, even if bit13 or bit15 are cleared
        // if the transfer speed is changed, the transfer continues at the new speed (TODO)
        if spi_cnt & (1 << 7) != 0 {
            debug!("!! CHANGING AUXSPICNT DURING TRANSFER: {val:04X}");
        }
    }

    #[must_use]
    pub const fn read_spi_data(&self, cpu: usize) -> u8 {
        let interface = &self.interfaces[cpu];
        // no cheesing while busy
        if interface.spi_cnt & 0xA080 == 0xA000 { interface.spi_data } else { 0 }
    }

    pub fn write_spi_data(&mut self, cpu: usize, val: u8) {
        let spi_cnt = self.interfaces[cpu].spi_cnt;
        if spi_cnt & 0xA080 != 0xA000 {
            return;
        }
        self.interfaces[cpu].spi_cnt |= 1 << 7;

        let hold = spi_cnt & (1 << 6) != 0;
        let was_selected = self.interfaces[cpu].spi_selected;
        let open_bus = self.open_bus();
        let data = self.selected_cart(cpu).map_or(open_bus, |(cart, host)| {
            if !was_selected {
                cart.spi_select();
            }
            let data = cart.spi_transmit_receive(val);
            if !hold {
                cart.spi_release(host);
            }
            data
        });
        self.interfaces[cpu].spi_data = data;
        self.interfaces[cpu].spi_selected = hold;

        // SPI transfers one bit per cycle -> 8 cycles per byte
        let delay = 64_i32.wrapping_shl(u32::from(spi_cnt & 0x3));
        let event = self.spi_transfer_event(cpu);
        self.host.nds.schedule_event(event, false, delay, 0, 0);
    }

    const fn spi_transfer_done(&mut self, cpu: usize) {
        self.interfaces[cpu].spi_cnt &= !(1 << 7);
    }
}

// ---- Loading a ROM ---------------------------

/// Used to create a cartridge of unknown type. Different carts take different
/// subsets of these, but we won't know which ones to use until we parse the
/// header.
#[derive(Default)]
pub struct NdsCartArgs {
    /// For homebrew; ignored for retail ROMs.
    pub sd_card: Option<Box<dyn SdCard>>,
    /// Save memory to load; ignored for homebrew.
    pub sram: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RomError {
    TooSmall,
    TooLarge,
    /// The header describes binaries outside of the ROM.
    BadHeader,
}

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooSmall => "the ROM is too small",
            Self::TooLarge => "the ROM is too large",
            Self::BadHeader => "the ROM header verification failed",
        })
    }
}

impl std::error::Error for RomError {}

/// Basic sanity checks to ensure we have a workable ROM file.
fn validate_rom(rom_len: usize, header: &NdsHeader) -> bool {
    let binary_fits = |offset: u32, size: u32| {
        offset >= 0x200 && offset.checked_add(size).is_some_and(|end| end as usize <= rom_len)
    };
    binary_fits(header.arm9_rom_offset(), header.arm9_size())
        && binary_fits(header.arm7_rom_offset(), header.arm7_size())
}

/// Note: most games don't check the actual value,
/// it just has to stay the same throughout gameplay.
const fn generate_cart_id(rom_len: u32, nand: bool, dsi: bool) -> u32 {
    let size = if rom_len >= 1 << 20 && rom_len <= 128 << 20 {
        (rom_len >> 20).wrapping_sub(1)
    } else {
        0x100_u32.wrapping_sub(rom_len >> 28)
    };
    let mut id = 0xC2 | (size << 8);
    if nand {
        id |= 0x0800_0000;
    }
    if dsi {
        id |= 0x4000_0000;
    }
    // cart ID for Jam with the Band
    // TODO: this kind of ID triggers different KEY1 phase
    // (repeats commands a bunch of times)
    // 0x88017FEC
    // 0x80007FC2; // pokémon typing adventure
    id
}

/// Creates the cartridge that `rom` was dumped from.
///
/// # Errors
/// If `rom` is not a DS ROM.
pub fn parse_rom(mut rom: Vec<u8>, args: NdsCartArgs) -> Result<Box<dyn Cart>, RomError> {
    if rom.len() < 0x1000 {
        return Err(RomError::TooSmall);
    }
    if rom.len() > 512 << 20 {
        return Err(RomError::TooLarge);
    }
    let original_len = rom.len() as u32;
    rom.resize(rom.len().next_power_of_two(), 0);
    let rom_len = rom.len() as u32;

    let header = NdsHeader::new(&rom);
    if !validate_rom(rom.len(), &header) {
        return Err(RomError::BadHeader);
    }

    let bad_dsi_dump = header.is_dsi() && header.dsi_region_mask() == 0;
    if bad_dsi_dump {
        info!("DS header indicates DSi, but region is zero. Going in bad dump mode.");
    }

    let game_code = header.game_code();
    let homebrew = header.is_homebrew();

    let rom_params = read_rom_params(game_code).unwrap_or_else(|| {
        warn!("ROM entry not found for gamecode {game_code}");
        RomListEntry {
            game_code,
            rom_size: rom_len,
            // no saveRAM for homebrew; else assume EEPROM 64k (TODO FIXME)
            save_mem_type: if homebrew { 0 } else { 2 },
        }
    });
    if rom_params.rom_size != original_len {
        warn!("!! bad ROM size {original_len} (expected {}) rounded to {rom_len}", {
            rom_params.rom_size
        });
    }

    let nand = (8..=10).contains(&rom_params.save_mem_type);
    let chip_id = generate_cart_id(rom_len, nand, header.is_dsi() && !bad_dsi_dump);

    let common = CartCommon::new(rom.into(), header, chip_id, bad_dsi_dump, rom_params);
    let title = common.header.game_title();
    let code = game_code.to_le_bytes();
    Ok(if homebrew {
        Box::new(CartHomebrew::new(common, args.sd_card))
    } else if title[0] == 0 && title[1..].starts_with(b"SD/TF-NDS") && code == *b"ASMA" {
        Box::new(CartR4::new(common, R4Type::R4, R4Language::English, args.sd_card))
    } else if nand {
        Box::new(CartRetailNand::new(common, args.sram))
    } else if code[0] == b'I' {
        // Pokémon HG/SS, B/W, B2/W2, or Active Health / Walk with Me
        Box::new(CartRetailIr::new(common, args.sram))
    } else if code.starts_with(b"UZP") {
        Box::new(CartRetailBt::new(common, args.sram))
    } else {
        Box::new(CartRetail::new(common, args.sram))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{common::CartType, *};

    /// 128 KiB that count up, with a header for binaries at 0x4000 and 0x8000.
    pub fn test_rom(game_code: &[u8; 4]) -> Vec<u8> {
        let mut rom: Vec<u8> =
            (0..0x8000_u32).flat_map(|i| (i.wrapping_mul(0x9E37_79B1)).to_le_bytes()).collect();
        rom[..0x400].fill(0);
        rom[0x0C..0x10].copy_from_slice(game_code);
        let words = [
            (0x20, 0x4000_u32),
            (0x24, 0x0200_0000),
            (0x28, 0x0200_0000),
            (0x2C, 0x1000),
            (0x30, 0x8000),
            (0x34, 0x0238_0000),
            (0x38, 0x0238_0000),
            (0x3C, 0x400),
        ];
        for (at, val) in words {
            rom[at..][..4].copy_from_slice(&val.to_le_bytes());
        }
        rom
    }

    fn parse(code: &[u8; 4]) -> Box<dyn Cart> {
        parse_rom(test_rom(code), NdsCartArgs::default()).expect("a valid ROM")
    }

    fn console_with(cart: Box<dyn Cart>) -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        (nds.arm9.halted, nds.arm7.halted) = (1, 1);
        nds.nds_cart_slot.set_cart(Some(cart));
        nds.nds_cart_slot.setup_direct_boot("test.nds");
        nds.nds_cart_slot.write_spi_cnt(0, 0x8000, 0xFFFF);
        nds.start();
        nds
    }

    #[test]
    fn rejects_what_is_not_a_rom() {
        let parse = |rom| parse_rom(rom, NdsCartArgs::default()).err();
        assert_eq!(parse(vec![0; 0xFFF]), Some(RomError::TooSmall));
        assert_eq!(parse(vec![0; 0x1000]), Some(RomError::BadHeader));
        let mut rom = test_rom(b"ABCD");
        rom[0x2F] = 0xFF;
        assert_eq!(parse(rom), Some(RomError::BadHeader));
    }

    #[test]
    fn kinds_of_cartridges() {
        for (code, cart_type) in [
            (b"####", CartType::Homebrew),
            (b"ZZZZ", CartType::Retail),
            (b"IPKE", CartType::RetailIr),
            (b"UZPJ", CartType::RetailBt),
            (b"UORE", CartType::RetailNand), // WarioWare D.I.Y.
        ] {
            assert_eq!(parse(code).cart_type(), cart_type, "{code:?}");
        }
    }

    #[test]
    fn cart_ids() {
        assert_eq!(generate_cart_id(64 << 20, false, false), 0x3FC2);
        assert_eq!(generate_cart_id(256 << 20, false, true), 0x4000_FFC2);
        assert_eq!(generate_cart_id(32 << 20, true, false), 0x0800_1FC2);
        assert_eq!(generate_cart_id(1 << 17, false, false), 0x1_00C2);
    }

    #[test]
    fn key1_is_invertible() {
        let mut nds = Nds::new_for_test();
        let mut host = CartHost::new(nds.test_ptr());
        host.key1_init_keycode(false, 0x4142_4344, 3);
        assert_ne!(host.key1_key_buf[0], 0);
        let mut data = [0x0123_4567, 0x89AB_CDEF];
        host.key1_encrypt(&mut data);
        assert_ne!(data, [0x0123_4567, 0x89AB_CDEF]);
        host.key1_decrypt(&mut data);
        assert_eq!(data, [0x0123_4567, 0x89AB_CDEF]);
    }

    #[test]
    fn secure_area_round_trip() {
        let mut rom = test_rom(b"ABCD");
        for at in [0x4000, 0x4004] {
            rom[at..][..4].copy_from_slice(&DESTROYED_ID.to_le_bytes());
        }
        let decrypted = rom[0x4000..0x4800].to_vec();
        let cart = parse_rom(rom, NdsCartArgs::default()).expect("a valid ROM");
        let mut nds = console_with(cart);
        let in_rom = &nds.nds_cart_slot.cart().expect("inserted").common().rom[0x4000..0x4800];
        assert_ne!(in_rom, decrypted);
        assert_eq!(nds.nds_cart_slot.decrypt_secure_area()[..], decrypted);
    }

    /// Reads 0x200 bytes at 0x8000 with the CPU.
    #[test]
    fn rom_read_through_the_registers() {
        let mut nds = console_with(parse(b"ZZZZ"));
        nds.arm9_write(0x0400_01A0, 0xC000_u16);
        nds.arm9_write(0x0400_01A8, 0x0080_00B7_u32);
        nds.arm9_write(0x0400_01AC, 0_u32);
        nds.arm9_write(0x0400_01A4, 0xA100_0000_u32);

        let mut data = Vec::new();
        let mut time = 0;
        while nds.arm9_read::<u32>(0x0400_01A4) & (1 << 31) != 0 {
            time += 1;
            nds.arm9_timestamp = time << 1;
            nds.run_system(time);
            if nds.arm9_read::<u32>(0x0400_01A4) & (1 << 23) != 0 {
                data.extend(nds.arm9_read::<u32>(0x0410_0010).to_le_bytes());
            }
        }
        assert_eq!(time, (8 + 0x200) * 5);
        assert_eq!(data, test_rom(b"ZZZZ")[0x8000..0x8200]);
        assert_eq!(nds.if_[0], 1 << IRQ_CART_XFER_DONE);
    }

    #[test]
    fn savestate_restores_the_cartridge() {
        let mut nds = console_with(parse(b"ZZZZ"));
        nds.nds_cart_slot.set_save_memory(&[1, 2, 3]);
        nds.arm9_write(0x0400_01A8, 0x0080_00B7_u32);
        let mut file = Savestate::new_saving();
        nds.nds_cart_slot.do_savestate(&mut file);
        let state = file.finish().expect("saved");

        let mut nds = console_with(parse(b"ZZZZ"));
        let mut file = Savestate::new_loading(state);
        nds.nds_cart_slot.do_savestate(&mut file);
        assert!(!file.error);
        assert_eq!(nds.nds_cart_slot.interfaces[0].rom_command[..4], [0xB7, 0, 0x80, 0]);
        assert_eq!(nds.nds_cart_slot.save_memory().map(|s| &s[..4]), Some(&[1, 2, 3, 0xFF][..]));
    }
}
