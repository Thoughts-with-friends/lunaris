//! Compares the GBA slot and the transceiver with melonDS's, see `bus_script`.

use crate::{
    bus_script::{BusScript, Rng, compare},
    wifi::reg::*,
    wifi_ap::AP_MAC,
};

// ---- GBA slot --------------------------------

/// What is in the slot: nothing, an accessory, or a ROM with this code and
/// this much save memory.
#[derive(Clone, Copy)]
enum Slot {
    Addon(u32),
    Game(&'static [u8; 4], u32),
}

const SLOTS: [Slot; 16] = [
    Slot::Addon(0),
    Slot::Addon(1),
    Slot::Addon(2),
    Slot::Addon(3),
    Slot::Addon(4),
    Slot::Addon(5),
    Slot::Addon(6),
    Slot::Addon(7),
    Slot::Addon(8),
    Slot::Game(b"AXVE", 0),
    Slot::Game(b"AXVE", 512),
    Slot::Game(b"AXVE", 8192),
    Slot::Game(b"AXVE", 32768),
    Slot::Game(b"AXVE", 65536),
    Slot::Game(b"AXVE", 131_072),
    Slot::Game(b"U3IJ", 131_072),
];

/// Accesses go to the CPU that has the slot, mostly.
fn gba_access(script: &mut BusScript, rng: &mut Rng, arm7: bool, addr: u32, val: Option<u32>) {
    let arm7 = arm7 ^ rng.one_in(20);
    let wide = rng.one_in(3);
    match (val, arm7, wide) {
        (None, false, false) => script.read16(addr),
        (None, false, true) => script.read32(addr),
        (None, true, false) => script.read16_7(addr),
        (None, true, true) => script.read32_7(addr),
        (Some(val), false, false) => script.write16(addr, val),
        (Some(val), false, true) => script.write32(addr, val),
        (Some(val), true, false) => script.write16_7(addr, val),
        (Some(val), true, true) => script.write32_7(addr, val),
    }
}

/// Save memory is accessed byte by byte.
fn sram_access(script: &mut BusScript, arm7: bool, addr: u32, val: Option<u32>) {
    let addr = 0x0A00_0000 | addr;
    match (val, arm7) {
        (None, false) => script.read8(addr),
        (None, true) => script.read8_7(addr),
        (Some(val), false) => script.write8(addr, val),
        (Some(val), true) => script.write8_7(addr, val),
    }
}

fn flash_command(script: &mut BusScript, rng: &mut Rng, arm7: bool, bank_mask: u32) {
    let mut unlock = |script: &mut BusScript, cmd: u32| {
        sram_access(script, arm7, 0x5555, Some(0xAA));
        sram_access(script, arm7, if rng.one_in(20) { 0x2AAB } else { 0x2AAA }, Some(0x55));
        sram_access(script, arm7, 0x5555, Some(cmd));
        (rng.next() & 0xFFFF, rng.next())
    };
    let (addr, val) = unlock(script, 0xF0);
    match val >> 8 & 3 {
        0 => {
            unlock(script, 0x90);
            (0..3).for_each(|i| sram_access(script, arm7, i, None));
            unlock(script, 0xF0);
        }
        1 => {
            unlock(script, 0xA0);
            sram_access(script, arm7, addr, Some(val));
        }
        2 => {
            unlock(script, 0x80);
            unlock(script, 0x30);
            unlock(script, 0x80);
            sram_access(script, arm7, 0x5555, Some(0xAA));
            sram_access(script, arm7, 0x2AAA, Some(0x55));
            sram_access(script, arm7, addr & 0xF000, Some(0x30));
        }
        _ => {
            unlock(script, 0xB0);
            sram_access(script, arm7, 0, Some(val & bank_mask));
        }
    }
    for at in [addr, addr & 0xF000, addr ^ 1, 0x5555, 0x2AAA] {
        sram_access(script, arm7, at, None);
    }
}

fn gba_script(index: u32) -> BusScript {
    let rng = &mut Rng::new(index);
    let mut script = BusScript::default();
    let slot = SLOTS[index.wrapping_rem(16) as usize];
    let mut bank_mask = 0;
    match slot {
        Slot::Addon(kind) => script.insert_gba_addon(kind),
        Slot::Game(code, save) => {
            let len = 0x400 | rng.below(0x400);
            let mut rom: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            rom[0xAC..0xB0].copy_from_slice(code);
            let sram = (0..save).map(|_| rng.next() as u8).collect();
            script.insert_gba_rom(rom, sram);
            bank_mask = save >> 17;
        }
    }
    let flash = matches!(slot, Slot::Game(_, 65536..));

    for _ in 0..12 {
        let cnt = rng.next() & 0x7F;
        let arm7 = rng.one_in(2);
        script.write16(0x0400_0204, 0x6000 | cnt | if arm7 { 0x80 } else { 0 });
        script.write16_7(0x0400_0204, rng.next() & 0x7F);

        for _ in 0..40 {
            let (kind, at) = (rng.below(8), rng.next());
            let addr = match kind {
                0 => 0x0800_0000 | (at & 0x01FF_FFFE),
                1 => 0x0800_00B0 | (at & 0xE),
                2 => 0x0801_FFF8 | (at & 0x6),
                3 => 0x0824_0000 | (at & 0x2),
                4 => 0x0900_0000 | (at & 0x00FF_FFFE),
                5 => 0x0800_00C0 | (at & 0xE),
                6 => 0x0800_0000 | (at & 0x7FE),
                _ => 0x0A00_0000 | (at & 0x1FFFE),
            };
            // A flash chip in the middle of a command has other ideas of reads.
            let write = rng.one_in(3).then(|| rng.next() & rng.next());
            let enable = kind == 3 && write.is_some();
            let write = if enable { Some(u32::from(!rng.one_in(4))) } else { write };
            gba_access(&mut script, rng, arm7, addr, write);
            gba_access(&mut script, rng, arm7, addr, None);
            script.read8(addr);
            script.read8_7(addr | 1);
        }
        // the sensor's protocol
        for (reg, val) in [(0x0800_00C8, 1), (0x0800_00C6, 7), (0x0800_00C4, 2), (0x0800_00C4, 0)] {
            if arm7 { script.write16_7(reg, val) } else { script.write16(reg, val) }
        }
        for i in 0..0x200_u32 {
            let reg = 0x0800_00C4;
            if arm7 {
                script.write16_7(reg, i & 1)
            } else {
                script.write16(reg, i & 1)
            }
            script.read16(reg);
            script.read16_7(reg);
        }
        for _ in 0..24 {
            let at = rng.pick(&[0, 0, 0, 2, 4, 6, 8, 10, 12]);
            sram_access(&mut script, arm7, at, None);
        }
        if flash {
            (0..20).for_each(|_| flash_command(&mut script, rng, arm7, bank_mask));
        }
    }
    script.audio_frame();
    script
}

#[test]
fn gba_slot_matches_melonds_reference() {
    compare("gba_cart", 32, include_str!("reference/gba_cart.txt"), gba_script);
}

// ---- Wifi ------------------------------------

const BASE: u32 = 0x0480_0000;
const RAM: u32 = BASE | 0x4000;

/// Registers written at random, with the bits they get.
const REGS: [(u32, u32); 45] = [
    (W_MODE_RESET, 0xFFFF),
    (W_MODE_WEP, 0xFFFF),
    (W_TX_STAT_CNT, 0xFFFF),
    (W_IF, 0xFFFF),
    (W_IE, 0xFFFF),
    (W_IF_SET, 0xFFFF),
    (W_AID_LOW, 0xFFFF),
    (W_AID_FULL, 0xFFFF),
    (W_WEP_CNT, 0xFFFF),
    (W_POWER_US, 0x0002),
    (W_POWER_TX, 0xFFFF),
    (W_POWER_STATE, 0xFFFF),
    (W_POWER_FORCE, 0xFFFF),
    (W_POWER_DOWN_CTRL, 0xFFFF),
    (W_RX_BUF_WRITE_ADDR, 0xFFFF),
    (W_RX_BUF_READ_ADDR, 0xFFFF),
    (W_RX_BUF_READ_CURSOR, 0xFFFF),
    (W_RX_BUF_COUNT, 0x000F),
    (W_RX_BUF_GAP_ADDR, 0xFFFF),
    (W_RX_BUF_GAP_SIZE, 0x003F),
    (W_TX_BUF_WRITE_ADDR, 0xFFFF),
    (W_TX_BUF_COUNT, 0x000F),
    (W_TX_BUF_GAP_ADDR, 0xFFFF),
    (W_TX_BUF_GAP_SIZE, 0x003F),
    (W_LISTEN_COUNT, 0x0007),
    (W_LISTEN_INTERVAL, 0x0007),
    (W_BEACON_INTERVAL, 0x003F),
    (W_TX_REQ_RESET, 0x000F),
    (W_TX_SLOT_RESET, 0x00CF),
    (W_PREAMBLE, 0xFFFF),
    (W_CMD_REPLY_TIME, 0x00FF),
    (W_RX_FILTER, 0xFFFF),
    (W_RX_FILTER2, 0xFFFF),
    (W_RX_LEN_CROP, 0x0303),
    (W_US_COUNT_CNT, 0xFFFF),
    (W_US_COMPARE_CNT, 0xFFFF),
    (W_CMD_COUNT_CNT, 0xFFFF),
    (W_CONTENT_FREE, 0xFFFF),
    (W_PRE_BEACON, 0x3FFF),
    (W_CMD_COUNT, 0xFFFF),
    (W_BEACON_COUNT1, 0x001F),
    (W_BEACON_COUNT2, 0x001F),
    (W_TX_HEADER_CNT, 0xFFFF),
    (W_TX_SEQ_NO, 0xFFFF),
    (W_RX_STAT_INC_IF, 0xFFFF),
];

fn write(script: &mut BusScript, addr: u32, val: u32) {
    script.write16_7(BASE | addr, val);
}

/// As the games start it, on the access point's channel.
fn wifi_init(script: &mut BusScript, rng: &mut Rng) {
    for (addr, val) in [
        (W_POWER_US, 0),
        (W_MODE_RESET, 0x6001),
        (W_POWER_FORCE, if rng.one_in(2) { 0x8000 } else { 0 }),
        (W_POWER_TX, 0),
        (W_MODE_WEP, 3),
        (W_POWER_STATE, 2),
        (W_IE, 0xFFFF),
        (W_WEP_CNT, 0x8000),
        (W_MAC_ADDR0, 0x0900),
        (W_MAC_ADDR1, 0x11BF),
        (W_MAC_ADDR2, 0x3322),
        (W_BSSID0, u32::from(u16::from_le_bytes([AP_MAC[0], AP_MAC[1]]))),
        (W_BSSID1, u32::from(u16::from_le_bytes([AP_MAC[2], AP_MAC[3]]))),
        (W_BSSID2, u32::from(u16::from_le_bytes([AP_MAC[4], AP_MAC[5]]))),
        (W_RX_BUF_BEGIN, 0x4C00),
        (W_RX_BUF_END, 0x5F60),
        (W_RX_BUF_WRITE_ADDR, 0x0600),
        (W_RX_CNT, 0x8001),
        (W_RX_FILTER, 0xFFFF),
        (W_RX_FILTER2, 0x0000),
        (W_TX_STAT_CNT, rng.next()),
        (W_US_COUNT_CNT, 1),
        (W_US_COMPARE_CNT, 1),
        (W_BEACON_INTERVAL, 100),
        (W_RF_DATA1, 0x014C),
        (W_RF_DATA2, 5),
        (W_RF_DATA1, 0x0245),
        (W_RF_DATA2, 5),
    ] {
        write(script, addr, val);
    }
}

/// A frame in the RAM, and the register that sends it.
fn wifi_send(script: &mut BusScript, rng: &mut Rng) {
    // association, probe, deassociation, authentication, deauthentication; data
    let control = rng.pick(&[0x0000, 0x0040, 0x00A0, 0x00B0, 0x00B0, 0x00C0, 0x0108, 0x4108]);
    let slot = rng.below(6);
    let addr = slot.wrapping_mul(0x180);
    let len = 28 | rng.below(0x100);

    let mut frame = vec![rng.next() & 0xFF, 0, rng.pick(&[0, 0, 1, 255]), 0];
    frame.extend([rng.pick(&[0x0A, 0x14]), len]);
    frame.extend([control, 0]);
    let ap = AP_MAC.as_chunks().0.iter().map(|word| u32::from(u16::from_le_bytes(*word)));
    frame.extend(ap.clone());
    frame.extend([0x0900, 0x11BF, 0x3322]);
    frame.extend(ap);
    frame.push(rng.next());
    // For commands these are the reply time and the clients.
    frame.extend([0xAAAA, 0x0003, 0x0000, 0x0008]);
    (0..8).for_each(|_| frame.push(rng.next()));
    for (at, word) in (addr..).step_by(2).zip(frame) {
        script.write16_7(RAM | at, word);
    }

    let port = [
        W_TX_SLOT_LOC1,
        W_TX_SLOT_CMD,
        W_TX_SLOT_LOC2,
        W_TX_SLOT_LOC3,
        W_TX_SLOT_BEACON,
        W_TX_SLOT_REPLY1,
    ][slot as usize];
    if port == W_TX_SLOT_CMD {
        write(script, W_CMD_COUNT_CNT, 1);
        write(script, W_CMD_COUNT, rng.below(0x200));
        write(script, W_CMD_REPLY_TIME, rng.below(0x60));
    }
    write(script, W_TX_REQ_SET, 0x000F);
    write(script, port, 0x8000 | (addr >> 1) | if rng.one_in(6) { 0x4000 } else { 0 });
}

/// Everything there is to see.
fn wifi_look(script: &mut BusScript, rng: &mut Rng) {
    for reg in (0..0x280).step_by(2) {
        // Reading these changes something.
        if reg != W_RX_BUF_DATA_READ || rng.one_in(3) {
            script.read16_7(BASE | reg);
        }
    }
    for at in (0..0x900).step_by(0x180).chain([0xC00, 0xC40, 0xC80]) {
        (0..0x40).step_by(4).for_each(|i| script.read32_7(RAM | at | i));
    }
    (0..8).for_each(|_| script.read32_7(RAM | (rng.next() & 0x1FFC)));
}

fn wifi_script(index: u32) -> BusScript {
    let rng = &mut Rng::new(index);
    let mut script = BusScript::default();
    script.write16_7(0x0400_0304, 2);
    wifi_init(&mut script, rng);
    for _ in 0..30 {
        if rng.one_in(6) {
            wifi_init(&mut script, rng);
        }
        for _ in 0..rng.below(4) {
            let (reg, mask) = rng.pick(&REGS);
            let val = rng.next();
            let val = if rng.one_in(2) { val & rng.next() } else { val };
            write(&mut script, reg, val & mask);
        }
        match rng.below(8) {
            0 => {
                let (id, val) = (rng.below(0x100), rng.next() & 0xFF);
                write(&mut script, W_BB_WRITE, val);
                write(&mut script, W_BB_CNT, 0x5000 | id);
                write(&mut script, W_BB_CNT, 0x6000 | id);
                script.read16_7(BASE | W_BB_READ);
            }
            1 => {
                write(&mut script, W_RF_DATA1, rng.next() & 0x3FFF);
                write(&mut script, W_RF_DATA2, rng.pick(&[5, 6, 6]));
            }
            2 => {
                for _ in 0..rng.below(20) {
                    write(&mut script, W_TX_BUF_DATA_WRITE, rng.next());
                    script.read16_7(BASE | W_RX_BUF_DATA_READ);
                }
            }
            3 => {
                let reg = rng.pick(&[W_US_COUNT0, W_US_COMPARE0]);
                let part = rng.below(4) << 1;
                write(&mut script, reg | part, if part == 0 { rng.next() } else { rng.below(2) });
            }
            4 => script.write8_7(BASE | (rng.next() & 0xFFE), rng.next()),
            5 => script.write32_7(RAM | (rng.next() & 0x1FFC), rng.next()),
            _ => (0..rng.below(3)).for_each(|_| wifi_send(&mut script, rng)),
        }
        if !rng.one_in(3) {
            script.audio_frame();
        }
        wifi_look(&mut script, rng);
    }
    script.audio_frame();
    script
}

#[test]
fn wifi_matches_melonds_reference() {
    compare("wifi", 96, include_str!("reference/wifi.txt"), wifi_script);
}
