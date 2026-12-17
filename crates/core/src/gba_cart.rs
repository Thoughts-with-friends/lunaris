//! `GBACart.cpp`: the GBA slot, games and the accessories made for it.
//!
//! ```text
//!   08000000-09FFFFFF  ROM, 16 bits at a time ──┐
//!   0A000000-0AFFFFFF  SRAM, 8 bits at a time ──┴─► dyn GbaCart
//!                                                   or the open bus
//! ```

mod motion_pak;

use std::fmt;

pub use self::motion_pak::{CartMotionPakHomebrew, CartMotionPakRetail};
use crate::{
    crc32::crc32,
    logging::{debug, info, warn},
    mem::boxed_array,
    nds::{IRQ_GBA_SLOT, NdsPtr},
    platform::{AddonKey, Platform},
    savestate::Savestate,
    utils::pad_to_power_of_2,
};

const SOLAR_SENSOR_GAMECODES: [&[u8; 4]; 8] = [
    b"U3IJ", // Bokura no Taiyou - Taiyou Action RPG (Japan)
    b"U3IE", // Boktai - The Sun Is in Your Hand (USA)
    b"U3IP", // Boktai - The Sun Is in Your Hand (Europe)
    b"U32J", // Zoku Bokura no Taiyou - Taiyou Shounen Django (Japan)
    b"U32E", // Boktai 2 - Solar Boy Django (USA)
    b"U32P", // Boktai 2 - Solar Boy Django (Europe)
    b"U33J", // Shin Bokura no Taiyou - Gyakushuu no Sabata (Japan)
    b"A3IJ", // Boktai - The Sun Is in Your Hand (USA) (Sample)
];

const BOKTAI_STUB_TITLE: &[u8; 12] = b"BOKTAI STUB\0";

/// See <https://problemkaputt.de/gbatek.htm#gbacartridgeheader> for details.
mod header {
    use std::ops::Range;

    pub const NINTENDO_LOGO: Range<usize> = 0x04..0xA0;
    pub const TITLE: Range<usize> = 0xA0..0xAC;
    pub const GAME_CODE: Range<usize> = 0xAC..0xB0;
    /// must be 0x96
    pub const FIXED_VALUE: usize = 0xB2;
    pub const SIZE: usize = 0xC0;
}

/// More than any save memory there is; a state asking for more is damaged.
const MAX_SAVE_LENGTH: u32 = 0x10_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum GbaCartType {
    Default = 0x001,
    Game = 0x101,
    GameSolarSensor = 0x102,
    RamExpansion = 0x201,
    RumblePak = 0x202,
    MotionPakHomebrew = 0x203,
    MotionPakRetail = 0x204,
    GuitarGrip = 0x205,
    /// Something melonDS does not have.
    Custom = 0xF001,
}

/// Possible inputs for GBA carts that might accept user input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GbaCartInput {
    SolarSensorDown,
    SolarSensorUp,
}

/// Something in the GBA slot. The defaults are those of a thing without
/// memory.
#[allow(unused_variables)]
pub trait GbaCart {
    fn cart_type(&self) -> GbaCartType;

    fn checksum(&self) -> u32 {
        0
    }

    fn reset(&mut self) {}

    fn do_savestate(&mut self, file: &mut Savestate, platform: &mut dyn Platform) {
        file.section(b"GBCS");
    }

    /// The new value of what `input` changed, if it changed anything.
    fn set_input(&mut self, input: GbaCartInput, pressed: bool) -> Option<u8> {
        None
    }

    fn rom_read(&self, addr: u32) -> u16 {
        0
    }

    fn rom_write(&mut self, platform: &mut dyn Platform, addr: u32, val: u16) {}

    fn sram_read(&mut self, platform: &mut dyn Platform, addr: u32) -> u8 {
        0
    }

    fn sram_write(&mut self, platform: &mut dyn Platform, addr: u32, val: u8) {}

    fn rom(&self) -> Option<&[u8]> {
        None
    }

    fn save_memory(&self) -> Option<&[u8]> {
        None
    }

    fn set_save_memory(&mut self, platform: &mut dyn Platform, save: &[u8]) {}

    /// Completes a stub made without the logo every ROM has to have.
    fn set_stub_logo(&mut self, logo: &[u8]) {}

    /// Lets 33 MHz clocks pass, about a scanline at a time; returns whether the
    /// cart asks for an interrupt. For hardware that does something by itself,
    /// which nothing melonDS has in this slot does.
    fn run(&mut self, cycles: u32) -> bool {
        false
    }
}

fn game_code(rom: &[u8]) -> &[u8] {
    &rom[header::GAME_CODE]
}

// ---- Games -----------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct Gpio {
    data: u16,
    direction: u16,
    control: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveType {
    Null,
    Eeprom4K,
    Eeprom64K,
    Sram256K,
    Flash512K,
    Flash1M,
}

impl SaveType {
    const ALL: [Self; 6] = [
        Self::Null,
        Self::Eeprom4K,
        Self::Eeprom64K,
        Self::Sram256K,
        Self::Flash512K,
        Self::Flash1M,
    ];
}

/// from `DeSmuME`
///
/// ```text
///   00 ─AA@5555─► 01 ─55@2AAA─► 02 ─cmd@5555─┬─ 80 ─AA─► 81 ─55─► 82 ─30─► erase 4 KiB
///                                            ├─ 90 ─AA─► 91 ─55─► 92 ─F0─► chip ID off
///                                            ├─ A0: the next write goes to the memory
///                                            └─ B0: the next write to 0 selects the bank
/// ```
#[derive(Debug, Clone, Copy, Default)]
struct Flash {
    state: u8,
    cmd: u8,
    device: u8,
    manufacturer: u8,
    bank: u8,
}

/// Regular retail game cart (ROM, SRAM).
pub struct CartGame {
    rom: Vec<u8>,
    gpio: Gpio,
    flash: Flash,
    sram: Vec<u8>,
    sram_type: SaveType,
}

impl CartGame {
    /// `rom` starts with a whole header.
    fn new(rom: Vec<u8>, sram: Vec<u8>) -> Self {
        let mut cart = Self {
            rom,
            gpio: Gpio::default(),
            flash: Flash::default(),
            sram,
            sram_type: SaveType::Null,
        };
        cart.setup_save();
        cart
    }

    fn setup_save(&mut self) {
        // TODO: have type be determined from some list, like in NDSCart
        // and not this gross hack!!
        self.sram_type = match self.sram.len() {
            0 => SaveType::Null,
            0x200 => SaveType::Eeprom4K,
            0x2000 => SaveType::Eeprom64K,
            0x8000 => SaveType::Sram256K,
            0x1_0000 => SaveType::Flash512K,
            // .sav file with appended real time clock data (ex: emulator mGBA)
            0x2_0000 | 0x2_0010 => SaveType::Flash1M,
            len => {
                warn!("!! BAD GBA SAVE LENGTH {len}");
                self.sram_type
            }
        };

        match self.sram_type {
            SaveType::Flash512K => {
                // Panasonic 64K chip
                self.flash.device = 0x1B;
                self.flash.manufacturer = 0x32;
            }
            SaveType::Flash1M => {
                // Sanyo 128K chip
                self.flash.device = 0x13;
                self.flash.manufacturer = 0x62;
            }
            _ => {}
        }
    }

    const fn flash_address(&self, addr: u32) -> u32 {
        addr | ((self.flash.bank as u32) << 16)
    }

    // mostly ported from DeSmuME
    fn flash_read(&mut self, addr: u32) -> u8 {
        match self.flash.cmd {
            0 => return self.sram_at(self.flash_address(addr)), // no cmd
            // chip ID
            0x90 => match addr {
                0x0000 => return self.flash.manufacturer,
                0x0001 => return self.flash.device,
                _ => {}
            },
            // terminate command (TODO: break if non-Macronix chip and not at the end of an ID call?)
            0xF0 => {
                self.flash.state = 0;
                self.flash.cmd = 0;
            }
            0xA0 | 0xB0 => {} // write and bank switching, handled in flash_write()
            cmd => debug!("GBA flash read: unknown command {cmd:02X} @ {addr:04X}"),
        }
        0xFF
    }

    // mostly ported from DeSmuME
    fn flash_write(&mut self, platform: &mut dyn Platform, addr: u32, val: u8) {
        let next = match (self.flash.state, addr, val) {
            (0x00, 0x5555, 0xF0) => {
                // reset
                self.flash.cmd = 0;
                Some(0)
            }
            (0x00, 0x5555, 0xAA) => Some(0x01),
            (0x00, 0x0000, _) if self.flash.cmd == 0xB0 => {
                // bank switching
                self.flash.bank = val;
                self.flash.cmd = 0;
                Some(0)
            }
            (0x01, 0x2AAA, 0x55) => Some(0x02),
            (0x02, 0x5555, _) => {
                // send command
                self.flash.cmd = val;
                Some(if matches!(val, 0x80 | 0x90) { val } else { 0 })
            }
            (0x80, 0x5555, 0xAA) => Some(0x81),
            (0x81, 0x2AAA, 0x55) => Some(0x82),
            (0x82, _, _) => {
                if val == 0x30 {
                    self.flash_erase(platform, addr);
                }
                self.flash.cmd = 0;
                Some(0)
            }
            (0x90, 0x5555, 0xAA) => Some(0x91),
            (0x91, 0x2AAA, 0x55) => Some(0x92),
            (0x92, _, _) => {
                self.flash.cmd = 0;
                Some(0)
            }
            _ => None,
        };
        if let Some(state) = next {
            self.flash.state = state;
            return;
        }
        // Anything unexpected ends the sequence.
        self.flash.state = 0;

        if self.flash.cmd == 0xA0 {
            self.sram_store(platform, self.flash_address(addr), val);
            self.flash.cmd = 0;
            return;
        }

        debug!("GBA flash: unknown write {val:02X} @ {addr:04X}");
    }

    fn flash_erase(&mut self, platform: &mut dyn Platform, addr: u32) {
        let start = (self.flash_address(addr) as usize).min(self.sram.len());
        let end = start.saturating_add(0x1000).min(self.sram.len());
        self.sram[start..end].fill(0xFF);
        platform.write_gba_save(&self.sram, start, end.wrapping_sub(start));
    }

    fn sram_at(&self, addr: u32) -> u8 {
        self.sram.get(addr as usize).copied().unwrap_or(0xFF)
    }

    fn sram_store(&mut self, platform: &mut dyn Platform, addr: u32, val: u8) {
        let Some(byte) = self.sram.get_mut(addr as usize) else { return };
        if *byte != val {
            *byte = val;

            // TODO: optimize this!!
            platform.write_gba_save(&self.sram, addr as usize, 1);
        }
    }

    /// Returns whether it changed the data lines' register.
    const fn gpio_write(&mut self, addr: u32, val: u16) -> bool {
        match addr & 0x01FF_FFFF {
            0xC4 => {
                let mask = self.gpio.direction;
                self.gpio.data = (self.gpio.data & !mask) | (val & mask);
                return true;
            }
            0xC6 => self.gpio.direction = val,
            0xC8 => self.gpio.control = val,
            _ => {}
        }
        false
    }
}

impl GbaCart for CartGame {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::Game
    }

    fn checksum(&self) -> u32 {
        // TODO: hash more contents?
        crc32(&self.rom[..header::SIZE], 0)
    }

    fn reset(&mut self) {
        self.gpio = Gpio::default();
    }

    fn do_savestate(&mut self, file: &mut Savestate, platform: &mut dyn Platform) {
        file.section(b"GBCS");

        file.var(&mut self.gpio.control);
        file.var(&mut self.gpio.data);
        file.var(&mut self.gpio.direction);

        let mut len = self.sram.len() as u32;
        file.var(&mut len);
        if len > MAX_SAVE_LENGTH {
            file.error = true;
            return;
        }
        // reallocate save memory if necessary
        self.sram.resize(len as usize, 0);
        if len == 0 {
            // no save data, clear the current state
            self.sram_type = SaveType::Null;
            return;
        }
        // fill save memory if data is present
        file.var_array(&mut self.sram);

        // persist some extra state info
        file.var(&mut self.flash.bank);
        file.var(&mut self.flash.cmd);
        file.var(&mut self.flash.device);
        file.var(&mut self.flash.manufacturer);
        file.var(&mut self.flash.state);

        let mut sram_type = self.sram_type as u8;
        file.var(&mut sram_type);
        self.sram_type = SaveType::ALL.get(sram_type as usize).copied().unwrap_or(SaveType::Null);

        if !file.saving() {
            platform.write_gba_save(&self.sram, 0, self.sram.len());
        }
    }

    fn rom_read(&self, addr: u32) -> u16 {
        let addr = addr & 0x01FF_FFFF;

        if self.gpio.control & 0x1 != 0 {
            match addr {
                0xC4 => return self.gpio.data,
                0xC6 => return self.gpio.direction,
                0xC8 => return self.gpio.control,
                _ => {}
            }
        }

        // CHECKME: does ROM mirror?
        let bytes = self.rom.get(addr as usize..).and_then(|rom| rom.first_chunk());
        bytes.map_or(0, |bytes| u16::from_le_bytes(*bytes))
    }

    fn rom_write(&mut self, _platform: &mut dyn Platform, addr: u32, val: u16) {
        self.gpio_write(addr, val);
    }

    fn sram_read(&mut self, _platform: &mut dyn Platform, addr: u32) -> u8 {
        let addr = addr & 0xFFFF;
        match self.sram_type {
            SaveType::Eeprom4K | SaveType::Eeprom64K => 0,
            SaveType::Flash512K | SaveType::Flash1M => self.flash_read(addr),
            SaveType::Sram256K => self.sram_at(addr),
            SaveType::Null => 0xFF,
        }
    }

    fn sram_write(&mut self, platform: &mut dyn Platform, addr: u32, val: u8) {
        let addr = addr & 0xFFFF;
        match self.sram_type {
            // TODO: could be used in homebrew?
            SaveType::Eeprom4K | SaveType::Eeprom64K | SaveType::Null => {}
            SaveType::Flash512K | SaveType::Flash1M => self.flash_write(platform, addr, val),
            SaveType::Sram256K => self.sram_store(platform, addr, val),
        }
    }

    fn rom(&self) -> Option<&[u8]> {
        Some(&self.rom)
    }

    fn save_memory(&self) -> Option<&[u8]> {
        (!self.sram.is_empty()).then_some(&self.sram)
    }

    fn set_save_memory(&mut self, platform: &mut dyn Platform, save: &[u8]) {
        self.sram = save.into();
        self.setup_save();
        platform.write_gba_save(save, 0, save.len());
    }
}

/// Boktai game cart.
pub struct CartGameSolarSensor {
    game: CartGame,
    light_edge: bool,
    light_counter: u8,
    light_sample: u8,
    /// `0..=10`
    light_level: u8,
}

impl CartGameSolarSensor {
    const LUX_LEVELS: [u8; 11] = [0, 5, 11, 18, 27, 42, 62, 84, 109, 139, 183];

    fn new(rom: Vec<u8>, sram: Vec<u8>) -> Self {
        Self {
            game: CartGame::new(rom, sram),
            light_edge: false,
            light_counter: 0,
            light_sample: 0,
            light_level: 0,
        }
    }

    /// Creates a solar sensor-enabled GBA cart without needing a real Boktai ROM.
    /// This enables the solar sensor to be used in supported games.
    /// Will not contain any SRAM.
    ///
    /// `logo` is the Nintendo logo data embedded in the headers for GBA ROMs and NDS ROMs,
    /// required for the cart to be recognized as a valid GBA cart; without it, the console
    /// takes that of the DS cartridge when it starts.
    ///
    /// Returns `None` if no game with a sensor has this `code`.
    #[must_use]
    pub fn new_stub(code: &[u8; 4], logo: Option<&[u8; 0x9C]>) -> Option<Self> {
        if !SOLAR_SENSOR_GAMECODES.contains(&code) {
            return None;
        }

        // just 256 bytes; we don't need a whole ROM!
        let mut rom = vec![0; 0x100];
        rom[header::TITLE].copy_from_slice(BOKTAI_STUB_TITLE);
        rom[header::GAME_CODE].copy_from_slice(code);
        rom[header::FIXED_VALUE] = 0x96;
        rom[header::NINTENDO_LOGO].copy_from_slice(logo.unwrap_or(&[0xFF; 0x9C]));
        Some(Self::new(rom, Vec::new()))
    }

    pub const fn set_light_level(&mut self, level: u8) {
        self.light_level = if level > 10 { 10 } else { level };
    }

    #[must_use]
    pub const fn light_level(&self) -> u8 {
        self.light_level
    }

    const fn process_gpio(&mut self) {
        let gpio = &mut self.game.gpio;
        if gpio.data & 4 != 0 {
            return; // Boktai chip select
        }
        if gpio.data & 2 != 0 {
            // Reset
            self.light_counter = 0;
            self.light_sample =
                (0xFF_u8 - 0x16).wrapping_sub(Self::LUX_LEVELS[self.light_level as usize]);
        }
        if gpio.data & 1 != 0 && self.light_edge {
            self.light_counter = self.light_counter.wrapping_add(1);
        }

        self.light_edge = gpio.data & 1 == 0;

        if gpio.control & 1 != 0 {
            let bit = if self.light_counter >= self.light_sample { 8 } else { 0 };
            gpio.data = (gpio.data & gpio.direction) | (bit & !gpio.direction);
        }
    }
}

impl GbaCart for CartGameSolarSensor {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::GameSolarSensor
    }

    fn checksum(&self) -> u32 {
        self.game.checksum()
    }

    fn reset(&mut self) {
        self.game.reset();
        self.light_edge = false;
        self.light_counter = 0;
        self.light_sample = 0xFF;
        self.light_level = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate, platform: &mut dyn Platform) {
        self.game.do_savestate(file, platform);

        file.var_bool(&mut self.light_edge);
        file.var(&mut self.light_counter);
        file.var(&mut self.light_sample);
        file.var(&mut self.light_level);
        self.set_light_level(self.light_level);
    }

    fn set_input(&mut self, input: GbaCartInput, pressed: bool) -> Option<u8> {
        if !pressed {
            return None;
        }
        self.set_light_level(match input {
            GbaCartInput::SolarSensorDown => self.light_level.saturating_sub(1),
            GbaCartInput::SolarSensorUp => self.light_level.saturating_add(1),
        });
        Some(self.light_level)
    }

    fn rom_read(&self, addr: u32) -> u16 {
        self.game.rom_read(addr)
    }

    fn rom_write(&mut self, _platform: &mut dyn Platform, addr: u32, val: u16) {
        if self.game.gpio_write(addr, val) {
            self.process_gpio();
        }
    }

    fn sram_read(&mut self, platform: &mut dyn Platform, addr: u32) -> u8 {
        self.game.sram_read(platform, addr)
    }

    fn sram_write(&mut self, platform: &mut dyn Platform, addr: u32, val: u8) {
        self.game.sram_write(platform, addr, val);
    }

    fn rom(&self) -> Option<&[u8]> {
        self.game.rom()
    }

    fn save_memory(&self) -> Option<&[u8]> {
        self.game.save_memory()
    }

    fn set_save_memory(&mut self, platform: &mut dyn Platform, save: &[u8]) {
        self.game.set_save_memory(platform, save);
    }

    fn set_stub_logo(&mut self, logo: &[u8]) {
        let rom = &mut self.game.rom;
        if rom[header::TITLE] == *BOKTAI_STUB_TITLE {
            rom[header::NINTENDO_LOGO].copy_from_slice(logo);
        }
    }
}

// ---- Accessories -----------------------------

/// RAM expansion cart (DS browser, ...).
pub struct CartRamExpansion {
    ram: Box<[u8; 0x80_0000]>,
    ram_enable: u16,
}

impl Default for CartRamExpansion {
    fn default() -> Self {
        Self { ram: boxed_array(0), ram_enable: 0 }
    }
}

impl CartRamExpansion {
    fn ram_at(&mut self, addr: u32) -> &mut [u8] {
        &mut self.ram[(addr & 0x7F_FFFE) as usize..][..2]
    }
}

impl GbaCart for CartRamExpansion {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::RamExpansion
    }

    fn reset(&mut self) {
        self.ram.fill(0xFF);
        self.ram_enable = 1;
    }

    fn do_savestate(&mut self, file: &mut Savestate, _platform: &mut dyn Platform) {
        file.section(b"GBCS");
        file.var_array(&mut *self.ram);
        file.var(&mut self.ram_enable);
    }

    fn rom_read(&self, addr: u32) -> u16 {
        match addr & 0x01FF_FFFF {
            0xB2 | 0x24_0002 => 0x0000,
            0xB4 => 0x2400,
            0xB6 => 0x2424,
            0xBE | 0x1_FFFE => 0x7FFF,
            0x24_0000 => self.ram_enable,
            addr @ 0x0100_0000..0x0180_0000 if self.ram_enable != 0 => {
                let at = (addr & 0x7F_FFFE) as usize;
                u16::from_le_bytes([self.ram[at], self.ram[at | 1]])
            }
            _ => 0xFFFF,
        }
    }

    fn rom_write(&mut self, _platform: &mut dyn Platform, addr: u32, val: u16) {
        match addr & 0x01FF_FFFF {
            0x24_0000 => self.ram_enable = val & 0x0001,
            addr @ 0x0100_0000..0x0180_0000 if self.ram_enable != 0 => {
                self.ram_at(addr).copy_from_slice(&val.to_le_bytes());
            }
            _ => {}
        }
    }
}

/// DS Rumble Pak (used in various NDS games).
#[derive(Default)]
pub struct CartRumblePak {
    rumble_state: u16,
}

impl GbaCart for CartRumblePak {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::RumblePak
    }

    fn reset(&mut self) {
        self.rumble_state = 0;
    }

    fn do_savestate(&mut self, file: &mut Savestate, _platform: &mut dyn Platform) {
        file.section(b"GBCS");
        file.var(&mut self.rumble_state);
    }

    fn rom_read(&self, _addr: u32) -> u16 {
        // A1 is pulled low on a real Rumble Pak, so return the
        // necessary detection value here,
        // and let the existing open bus implementation take care of the rest
        0xFFFD
    }

    fn rom_write(&mut self, platform: &mut dyn Platform, _addr: u32, val: u16) {
        if self.rumble_state != val {
            platform.addon_rumble_stop();
            self.rumble_state = val;
            platform.addon_rumble_start(16);
        }
    }
}

/// DS Guitar Grip (used in various NDS games).
pub struct CartGuitarGrip;

impl GbaCart for CartGuitarGrip {
    fn cart_type(&self) -> GbaCartType {
        GbaCartType::GuitarGrip
    }

    fn rom_read(&self, _addr: u32) -> u16 {
        0xF9FF
    }

    fn sram_read(&mut self, platform: &mut dyn Platform, _addr: u32) -> u8 {
        const KEYS: [(AddonKey, u8); 4] = [
            (AddonKey::GuitarGripGreen, 0x40),
            (AddonKey::GuitarGripRed, 0x20),
            (AddonKey::GuitarGripYellow, 0x10),
            (AddonKey::GuitarGripBlue, 0x08),
        ];
        let pressed = KEYS.iter().filter(|(key, _)| platform.addon_key_down(*key));
        !pressed.fold(0, |keys, (_, bit)| keys | bit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GbaAddon {
    RamExpansion,
    RumblePak,
    SolarSensorBoktai1,
    SolarSensorBoktai2,
    SolarSensorBoktai3,
    MotionPakHomebrew,
    MotionPakRetail,
    GuitarGrip,
}

/// # Panics
/// Never: the stubs have codes of games with a sensor.
#[must_use]
pub fn load_addon(addon: GbaAddon) -> Box<dyn GbaCart> {
    let stub = |code| {
        Box::new(CartGameSolarSensor::new_stub(code, None).expect("the code of a listed game"))
    };
    let mut cart: Box<dyn GbaCart> = match addon {
        GbaAddon::RamExpansion => Box::new(CartRamExpansion::default()),
        GbaAddon::RumblePak => Box::new(CartRumblePak::default()),
        GbaAddon::SolarSensorBoktai1 => stub(b"U3IE"), // US Boktai 1
        GbaAddon::SolarSensorBoktai2 => stub(b"U32E"), // US Boktai 2
        GbaAddon::SolarSensorBoktai3 => stub(b"U33J"), // JP Boktai 3
        GbaAddon::MotionPakHomebrew => Box::new(CartMotionPakHomebrew::default()),
        GbaAddon::MotionPakRetail => Box::new(CartMotionPakRetail::default()),
        GbaAddon::GuitarGrip => Box::new(CartGuitarGrip),
    };
    cart.reset();
    cart
}

/// The ROM has no complete header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GbaRomTooSmall;

impl fmt::Display for GbaRomTooSmall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the GBA ROM is too small")
    }
}

impl std::error::Error for GbaRomTooSmall {}

/// The cartridge for a GBA ROM; `sram` may be empty.
///
/// # Errors
/// If there is no complete header.
pub fn parse_gba_rom(rom: &[u8], sram: Vec<u8>) -> Result<Box<dyn GbaCart>, GbaRomTooSmall> {
    if rom.len() < header::SIZE {
        return Err(GbaRomTooSmall);
    }
    let rom = pad_to_power_of_2(rom).ok_or(GbaRomTooSmall)?;

    let solar_sensor = SOLAR_SENSOR_GAMECODES.iter().any(|code| game_code(&rom) == *code);
    let mut cart: Box<dyn GbaCart> = if solar_sensor {
        info!("GBA solar sensor support detected!");
        Box::new(CartGameSolarSensor::new(rom, sram))
    } else {
        Box::new(CartGame::new(rom, sram))
    };
    cart.reset();
    Ok(cart)
}

// ---- The slot --------------------------------

pub struct GbaCartSlot {
    nds: NdsPtr,
    cart: Option<Box<dyn GbaCart>>,
    open_bus_decay: u16,
}

impl GbaCartSlot {
    #[must_use]
    pub const fn new(nds: NdsPtr) -> Self {
        Self { nds, cart: None, open_bus_decay: 0 }
    }

    pub fn reset(&mut self) {
        if let Some(cart) = &mut self.cart {
            cart.reset();
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"GBAC"); // Game Boy Advance Cartridge

        // little state here
        // no need to save OpenBusDecay, it will be set later

        let kind =
            self.cart.as_ref().map_or([0, 0], |cart| [cart.cart_type() as u32, cart.checksum()]);
        for val in kind {
            let mut found = val;
            file.var(&mut found);
            if found != val {
                return;
            }
        }

        if let Some(cart) = &mut self.cart {
            cart.do_savestate(file, &mut *self.nds.platform);
        }
    }

    /// Replaces what is in the slot; `None` only ejects it.
    pub fn set_cart(&mut self, cart: Option<Box<dyn GbaCart>>) {
        match cart.as_ref().map(|cart| cart.rom().map(game_code)) {
            None => info!("Ejected GBA cart"),
            Some(Some(_code)) => {
                info!("Inserted GBA cart with game code: {}", String::from_utf8_lossy(_code));
            }
            Some(None) => {
                info!("Inserted GBA cart with no game code (it's probably an accessory)");
            }
        }
        self.cart = cart;
    }

    #[must_use]
    pub fn cart(&self) -> Option<&dyn GbaCart> {
        self.cart.as_deref()
    }

    #[must_use]
    pub fn eject_cart(&mut self) -> Option<Box<dyn GbaCart>> {
        self.cart.take()
    }

    /// Games with a stub in the slot check its logo against their own.
    pub fn set_stub_logo(&mut self, logo: &[u8]) {
        if let Some(cart) = &mut self.cart {
            cart.set_stub_logo(logo);
        }
    }

    pub fn set_save_memory(&mut self, save: &[u8]) {
        if let Some(cart) = &mut self.cart {
            cart.set_save_memory(&mut *self.nds.platform, save);
        }
    }

    // TODO: make more flexible, support nonbinary inputs
    pub fn set_input(&mut self, input: GbaCartInput, pressed: bool) -> Option<u8> {
        self.cart.as_mut()?.set_input(input, pressed)
    }

    /// Runs the cart's own logic, if it has any.
    pub fn run(&mut self, cycles: u32) {
        if self.cart.as_mut().is_some_and(|cart| cart.run(cycles)) {
            self.nds.set_irq(0, IRQ_GBA_SLOT);
        }
    }

    pub const fn set_open_bus_decay(&mut self, val: u16) {
        self.open_bus_decay = val;
    }

    #[must_use]
    pub fn rom_read(&self, addr: u32) -> u16 {
        match &self.cart {
            Some(cart) => cart.rom_read(addr),
            None => (addr >> 1) as u16 | self.open_bus_decay,
        }
    }

    pub fn rom_write(&mut self, addr: u32, val: u16) {
        if let Some(cart) = &mut self.cart {
            cart.rom_write(&mut *self.nds.platform, addr, val);
        }
    }

    pub fn sram_read(&mut self, addr: u32) -> u8 {
        match &mut self.cart {
            Some(cart) => cart.sram_read(&mut *self.nds.platform, addr),
            None => 0xFF,
        }
    }

    pub fn sram_write(&mut self, addr: u32, val: u8) {
        if let Some(cart) = &mut self.cart {
            cart.sram_write(&mut *self.nds.platform, addr, val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::NullPlatform;

    fn rom(code: &[u8; 4]) -> Vec<u8> {
        let mut rom: Vec<u8> = (0..0x300_u32).map(|i| i as u8).collect();
        rom[header::GAME_CODE].copy_from_slice(code);
        rom
    }

    #[test]
    fn games_are_told_apart() {
        let cart = parse_gba_rom(&rom(b"AXVE"), Vec::new()).expect("a header");
        assert_eq!(cart.cart_type(), GbaCartType::Game);
        assert_eq!(cart.rom().map(<[u8]>::len), Some(0x400));
        assert_eq!((cart.rom_read(0x0800_0210), cart.rom_read(0x0800_0400)), (0x1110, 0));
        let cart = parse_gba_rom(&rom(b"U32E"), Vec::new()).expect("a header");
        assert_eq!(cart.cart_type(), GbaCartType::GameSolarSensor);
        assert!(parse_gba_rom(&[0; 0x20], Vec::new()).is_err());
    }

    #[test]
    fn flash_commands() {
        let platform = &mut NullPlatform;
        let mut cart = parse_gba_rom(&rom(b"AXVE"), vec![0x77; 0x2_0000]).expect("a header");
        let command = |cart: &mut Box<dyn GbaCart>, platform: &mut NullPlatform, cmd| {
            cart.sram_write(platform, 0x5555, 0xAA);
            cart.sram_write(platform, 0x2AAA, 0x55);
            cart.sram_write(platform, 0x5555, cmd);
        };
        command(&mut cart, platform, 0x90);
        assert_eq!([0, 1].map(|i| cart.sram_read(platform, i)), [0x62, 0x13]);
        command(&mut cart, platform, 0xF0);

        command(&mut cart, platform, 0xB0);
        cart.sram_write(platform, 0, 1);
        command(&mut cart, platform, 0xA0);
        cart.sram_write(platform, 0x2345, 0x12);
        assert_eq!(cart.sram_read(platform, 0x2345), 0x12);
        assert_eq!(cart.save_memory().map(|save| save[0x1_2345]), Some(0x12));

        command(&mut cart, platform, 0x80);
        cart.sram_write(platform, 0x5555, 0xAA);
        cart.sram_write(platform, 0x2AAA, 0x55);
        cart.sram_write(platform, 0x2000, 0x30);
        let read = [0x1FFF, 0x2000, 0x2FFF, 0x3000].map(|i| cart.sram_read(platform, i));
        assert_eq!(read, [0x77, 0xFF, 0xFF, 0x77]);
    }

    /// Counts clocks until the sensor's bit rises, as the games do.
    #[test]
    fn solar_sensor_counts_to_the_light_level() {
        let platform = &mut NullPlatform;
        let mut cart = load_addon(GbaAddon::SolarSensorBoktai1);
        let mut measure = |cart: &mut Box<dyn GbaCart>| {
            for (addr, val) in [(0xC8, 1), (0xC6, 7), (0xC4, 2), (0xC4, 0)] {
                cart.rom_write(platform, addr, val);
            }
            let mut clocks = 0_u32;
            while cart.rom_read(0xC4) & 8 == 0 {
                cart.rom_write(platform, 0xC4, 1);
                cart.rom_write(platform, 0xC4, 0);
                clocks = clocks.wrapping_add(1);
            }
            clocks
        };
        assert_eq!(measure(&mut cart), 0xE9);
        assert_eq!(cart.set_input(GbaCartInput::SolarSensorUp, true), Some(1));
        assert_eq!(cart.set_input(GbaCartInput::SolarSensorUp, false), None);
        assert_eq!(measure(&mut cart), 0xE4);
    }

    #[test]
    fn ram_expansion_can_be_disabled() {
        let platform = &mut NullPlatform;
        let mut cart = load_addon(GbaAddon::RamExpansion);
        cart.rom_write(platform, 0x0900_0010, 0x1234);
        assert_eq!(cart.rom_read(0x0900_0010), 0x1234);
        cart.rom_write(platform, 0x0824_0000, 0);
        assert_eq!(cart.rom_read(0x0900_0010), 0xFFFF);
        assert_eq!(cart.rom_read(0x0800_00B6), 0x2424);
    }
}
