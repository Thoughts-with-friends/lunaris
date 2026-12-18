//! Compares the DS cartridge slot and the direct boot with melonDS's, see
//! `bus_script`.

use crate::{
    bus_script::{BusScript, Rng, compare},
    nds::Nds,
    nds_cart::CartHost,
    nds_header::read_u32_padded,
};

const BUFFER: u32 = 0x0210_0000;

const KEY2_COMMANDS: [u8; 6] = [0xB7, 0xB7, 0xB7, 0xB8, 0x9F, 0x3C];
const NAND_COMMANDS: [u8; 11] = [0xB7, 0xB2, 0x85, 0x81, 0x81, 0x81, 0x82, 0xD6, 0x94, 0x8B, 0x84];
/// Where the save memory of the NAND cartridge starts.
const NAND_BASE: u32 = 0x10_0000;

/// Random contents with the header of a game.
fn random_rom(rng: &mut Rng, code: &[u8; 4]) -> Vec<u8> {
    let len = 0x1_0000 | rng.below(0x1_0000);
    let mut rom: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
    let mut word = |at: usize, val: u32| rom[at..][..4].copy_from_slice(&val.to_le_bytes());
    word(0x0C, u32::from_le_bytes(*code));
    word(0x10, 0);
    word(0x20, if code == b"####" { 0x2000 } else { 0x4000 });
    word(0x24, 0x0200_0000 | (rng.next() & 0xFFC));
    word(0x28, 0x0200_0000 | (rng.next() & 0xF_FFFC));
    word(0x2C, 0x800 | rng.below(0x2000));
    word(0x30, 0x9000 | (rng.below(0x800) << 1));
    word(0x34, 0x0238_0000 | (rng.next() & 0xFFC));
    word(0x38, rng.pick(&[0x0238_0000, 0x037F_8000]));
    word(0x3C, rng.below(0x2000));
    word(0x94, NAND_BASE >> 17 << 16);
    if rng.one_in(2) {
        // a decrypted secure area
        word(0x4000, 0xE7FF_DEFF);
        word(0x4004, 0xE7FF_DEFF);
    }
    rom
}

/// One CPU's side of the slot.
struct Port {
    arm7: bool,
}

impl Port {
    fn write8(&self, script: &mut BusScript, addr: u32, val: u32) {
        if self.arm7 { script.write8_7(addr, val) } else { script.write8(addr, val) }
    }

    fn write16(&self, script: &mut BusScript, addr: u32, val: u32) {
        if self.arm7 { script.write16_7(addr, val) } else { script.write16(addr, val) }
    }

    fn write32(&self, script: &mut BusScript, addr: u32, val: u32) {
        if self.arm7 { script.write32_7(addr, val) } else { script.write32(addr, val) }
    }

    fn read32(&self, script: &mut BusScript, addr: u32) {
        if self.arm7 { script.read32_7(addr) } else { script.read32(addr) }
    }

    /// A command whose data goes through DMA, mostly.
    fn command(&self, script: &mut BusScript, rng: &mut Rng, cmd: [u8; 8], cnt: u32) {
        let send = cnt & (1 << 30) != 0;
        let dma = if self.arm7 { 0x0400_00D4 } else { 0x0400_00B0 };
        let (src, dst) = if send { (BUFFER, 0x0410_0010) } else { (0x0410_0010, BUFFER) };
        self.write32(script, dma | 0x8, 0);
        if !rng.one_in(8) {
            let mode = if self.arm7 { 2 << 28 } else { 5 << 27 };
            let fixed = if send { 2 << 21 } else { 2 << 23 };
            self.write32(script, dma, src);
            self.write32(script, dma.wrapping_add(4), dst);
            self.write32(script, dma.wrapping_add(8), 0x8600_0001 | mode | fixed);
        }
        if rng.one_in(2) {
            let halves = cmd.as_chunks().0.iter().map(|word| u32::from_le_bytes(*word));
            (0x0400_01A8..).step_by(4).zip(halves).for_each(|(at, val)| {
                self.write32(script, at, val);
            });
        } else {
            (0x0400_01A8..).zip(cmd).for_each(|(at, val)| self.write8(script, at, val.into()));
        }
        if rng.one_in(2) {
            self.write32(script, 0x0400_01A4, cnt);
        } else {
            self.write16(script, 0x0400_01A4, cnt);
            self.write16(script, 0x0400_01A6, cnt >> 16);
        }
        script.audio_frame();
        self.read32(script, 0x0400_01A0);
        self.read32(script, 0x0400_01A4);
        self.read32(script, 0x0410_0010);
        self.read32(script, 0x0400_0214);
        self.write32(script, 0x0400_0214, u32::MAX);
        for at in (0..0x1000).step_by(0x3C) {
            script.read32(BUFFER | at);
        }
    }

    /// One byte to the save memory.
    fn spi(&self, script: &mut BusScript, rng: &mut Rng, val: u32, hold: bool) {
        let cnt = 0xA000 | rng.below(4) | if hold { 0x40 } else { 0 };
        self.write16(script, 0x0400_01A0, cnt);
        self.read32(script, 0x0400_01A0);
        if rng.one_in(2) {
            self.write8(script, 0x0400_01A2, val);
        } else {
            self.write16(script, 0x0400_01A2, val);
        }
        self.read32(script, 0x0400_01A0);
        script.audio_frame();
        for addr in 0x0400_01A0..0x0400_01A3 {
            if self.arm7 {
                script.read8_7(addr);
            } else {
                script.read8(addr);
            }
        }
    }
}

fn random_cnt(rng: &mut Rng) -> u32 {
    (rng.next() & 0x183F_00FF) | (rng.below(5) << 24) | 0xA000_0000
}

/// The commands the BIOS gives, encrypted as it does.
fn boot_protocol(script: &mut BusScript, rng: &mut Rng, port: &Port, rom: &[u8]) {
    let mut nds = Nds::new_for_test();
    let mut host = CartHost::new(nds.test_ptr());
    host.key1_init_keycode(false, read_u32_padded(rom, 0xC), 2);

    for cmd in [0x9F, 0x00, 0x90, 0x00, 0x3C] {
        let cmd = [cmd, 0, 0, rng.below(16) as u8, rng.next() as u8 & 0xFC, 0, 0, 0];
        let cnt = random_cnt(rng);
        port.command(script, rng, cmd, cnt);
    }
    for kind in [0x10, 0x40, 0x10, 0x20, 0x20, 0xA0_u64] {
        let low = u64::from(rng.next()) | (u64::from(rng.next() & 0xFFF) << 32);
        let cmd = (kind << 56) | (u64::from(rng.below(8)) << 44) | low;
        let mut data = [cmd as u32, (cmd >> 32) as u32];
        host.key1_encrypt(&mut data);
        let cmd = u64::from(data[0]) | (u64::from(data[1]) << 32);
        let cnt = random_cnt(rng);
        port.command(script, rng, cmd.to_be_bytes(), cnt);
    }
}

fn rom_commands(script: &mut BusScript, rng: &mut Rng, port: &Port, nand: bool) {
    for _ in 0..16 {
        let cmd = rng.pick(if nand { &NAND_COMMANDS } else { &KEY2_COMMANDS });
        let addr = if nand && !rng.one_in(6) {
            NAND_BASE | (rng.next() & 0x1_F9FC) | (rng.below(4) << 20)
        } else {
            rng.next() & 0x3_FFFF & if rng.one_in(3) { !0 } else { !3 }
        };
        let [a, b, c, d] = addr.to_be_bytes();
        let send = if cmd == 0x81 || rng.one_in(10) { 1 << 30 } else { 0 };
        let cnt = random_cnt(rng) | send;
        port.command(script, rng, [cmd, a, b, c, d, 0, 0, 0], cnt);
    }
}

/// Writes a page of the save memory as games do, and reads it back.
fn nand_write(script: &mut BusScript, rng: &mut Rng, port: &Port) {
    let window = NAND_BASE | (rng.below(8) << 17) | (rng.below(8) << 20);
    let addr = window | (rng.below(0x40) << 11);
    let size = rng.pick(&[2 << 24, 3 << 24, 3 << 24]) | 0xA000_0000;
    let mut command = |cmd: u8, addr: u32, cnt: u32| {
        let [a, b, c, d] = addr.to_be_bytes();
        port.command(script, rng, [cmd, a, b, c, d, 0, 0, 0], cnt);
    };
    command(0xB2, window, 0xA000_0000);
    command(0x85, 0, 0xA000_0000);
    command(0xD6, 0, 0xA700_0000);
    for _ in 0..4 {
        command(0x81, addr, size | (1 << 30));
    }
    command(0x82, 0, 0xA000_0000);
    command(0xB7, addr | 0x104, size);
    command(0x94, 0, 0xA100_0000);
    command(0x8B, 0, 0xA000_0000);
    command(0xB7, addr, size);
}

fn save_commands(script: &mut BusScript, rng: &mut Rng, port: &Port, infrared: bool) {
    for _ in 0..8 {
        let write = rng.pick(&[0x02, 0x0A, 0x0A, 0xDB, 0xD8, 0x01]);
        let read = rng.pick(&[0x03, 0x0B, 0x03, 0x05, 0x9F]);
        let addr = [0, rng.below(2), rng.below(4)];
        for cmd in [0x06, write, 0x05, read] {
            if infrared {
                port.spi(script, rng, 0, true);
            }
            port.spi(script, rng, cmd, cmd != 0x06);
            if cmd == 0x06 {
                continue;
            }
            for val in addr {
                port.spi(script, rng, val, true);
            }
            let len = rng.below(5);
            for i in 0..=len {
                let val = rng.next();
                port.spi(script, rng, val & 0xFF, i < len);
            }
        }
    }
}

fn cart_script(index: u32) -> BusScript {
    // EEPROM by default, ROM list entries with each type of memory, NAND, infrared
    let codes = [b"ZZZZ", b"A2DE", b"ADAE", b"IPKE", b"UORE", b"####"];
    let code = codes[index.wrapping_rem(6) as usize];
    let (nand, infrared) = (code == b"UORE", code[0] == b'I');

    let mut script = BusScript::default();
    let rng = &mut Rng::new(index);
    let rom = random_rom(rng, code);
    let direct_boot = !rng.one_in(3);
    script.insert_nds_rom(rom.clone(), direct_boot);

    if direct_boot {
        script.cpu_registers();
        for at in (0..0x800).step_by(4) {
            script.read32(0x027F_F800 | at);
        }
        for at in (0..0x40_0000).step_by(0x74) {
            script.read32(0x0200_0000 | at);
        }
        for at in (0..0x1_8000).step_by(0x24) {
            script.read32_7(0x037F_8000_u32.wrapping_add(at));
        }
    }
    for at in (0..0x1000).step_by(4) {
        script.write32(BUFFER | at, rng.next());
    }

    let port = Port { arm7: rng.one_in(2) };
    let selected = u32::from(port.arm7) ^ u32::from(rng.one_in(12));
    script.write16(0x0400_0204, 0x6000 | (selected << 11));
    port.write16(&mut script, 0x0400_01A0, 0x8000 | (rng.below(2) << 14));
    port.write32(&mut script, 0x0400_01A4, 1 << 29);
    if !direct_boot {
        boot_protocol(&mut script, rng, &port, &rom);
    }
    rom_commands(&mut script, rng, &port, nand);
    if nand {
        (0..3).for_each(|_| nand_write(&mut script, rng, &port));
    }
    save_commands(&mut script, rng, &port, infrared);
    script.audio_frame();
    script
}

#[test]
fn cart_matches_melonds_reference() {
    compare("nds_cart", 48, include_str!("reference/nds_cart.txt"), cart_script);
}
