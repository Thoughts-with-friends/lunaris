//! Tests that compare the hardware with melonDS's: a script of bus accesses is
//! run here with both CPUs halted, and what it sees is hashed.
//!
//! The expected hashes come from `melonds_ref/bus_replay.cpp`, which runs the
//! same scripts on the original:
//!
//! ```text
//! SCRIPT_DIR=<dir> cargo test -q -p melon_core reference
//! bus_replay <dir>/<name>_*.bin > src/reference/<name>.txt
//! ```
//!
//! With `SCRIPT_DIR` each test also writes everything it hashed, for comparing
//! that with the output of `bus_replay -d`.

use std::{fs, path::Path};

use crate::{
    ar_code::ArCode,
    arm::ArmCpu,
    gba_cart::{GbaAddon, load_addon, parse_gba_rom},
    nds::Nds,
    nds_cart::{NdsCartArgs, parse_rom},
    spu::AudioInterpolation,
};

/// xorshift64
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(u64::from(seed).wrapping_add(1)))
    }

    pub const fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    /// `0..end`
    pub fn below(&mut self, end: u32) -> u32 {
        self.next().checked_rem(end).expect("not 0")
    }

    /// True once in `n`.
    pub fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    pub fn pick<T: Copy>(&mut self, vals: &[T]) -> T {
        vals[self.below(vals.len() as u32) as usize]
    }

    /// `-range..=range`
    pub fn around(&mut self, range: i32) -> i32 {
        let width = range.cast_unsigned().wrapping_mul(2).wrapping_add(1);
        self.below(width).cast_signed().wrapping_sub(range)
    }
}

pub const INTERPOLATIONS: [AudioInterpolation; 5] = [
    AudioInterpolation::None,
    AudioInterpolation::Linear,
    AudioInterpolation::Cosine,
    AudioInterpolation::Cubic,
    AudioInterpolation::SnesGaussian,
];

/// By melonDS's numbers, from 1 on.
const GBA_ADDONS: [GbaAddon; 8] = [
    GbaAddon::RamExpansion,
    GbaAddon::RumblePak,
    GbaAddon::SolarSensorBoktai1,
    GbaAddon::SolarSensorBoktai2,
    GbaAddon::SolarSensorBoktai3,
    GbaAddon::MotionPakHomebrew,
    GbaAddon::MotionPakRetail,
    GbaAddon::GuitarGrip,
];

#[derive(Default)]
pub struct BusScript {
    ops: Vec<[u32; 3]>,
    /// Whether to boot it directly, and the ROM.
    nds_rom: Option<(bool, Vec<u8>)>,
    /// The ROM and its save memory.
    gba_rom: Option<(Vec<u8>, Vec<u8>)>,
}

impl BusScript {
    /// Starts with `rom` in the DS slot.
    pub fn insert_nds_rom(&mut self, rom: Vec<u8>, direct_boot: bool) {
        self.nds_rom = Some((direct_boot, rom));
    }

    /// Starts with `rom` in the GBA slot.
    pub fn insert_gba_rom(&mut self, rom: Vec<u8>, sram: Vec<u8>) {
        self.gba_rom = Some((rom, sram));
    }

    /// Replaces what is in the GBA slot with an accessory; 0 for none.
    pub fn insert_gba_addon(&mut self, addon: u32) {
        self.ops.push([18, addon, 0]);
    }

    /// Takes a `VBlank` interrupt on the ARM7 with this Action Replay code on:
    /// op 19 and its size, then the code in operations of its own.
    pub fn run_cheat(&mut self, code: &[u32]) {
        self.ops.push([19, code.len() as u32, 0]);
        self.ops.extend(code.chunks(3).map(|words| {
            let mut op = [0; 3];
            op[..words.len()].copy_from_slice(words);
            op
        }));
    }

    /// The registers of both CPUs.
    pub fn cpu_registers(&mut self) {
        self.ops.push([16, 0, 0]);
    }

    pub fn read8_7(&mut self, addr: u32) {
        self.ops.push([9, addr, 0]);
    }

    pub fn read8(&mut self, addr: u32) {
        self.ops.push([6, addr, 0]);
    }

    /// The operations after the cartridges: op 15 or 17, the sizes, then the bytes.
    fn file(&self) -> Vec<u8> {
        let mut words = Vec::new();
        let mut rom: &[u8] = &[];
        if let Some((direct_boot, bytes)) = &self.nds_rom {
            words.extend([15, bytes.len() as u32, u32::from(*direct_boot)]);
            rom = bytes;
        }
        let ops = self.ops.as_flattened();
        let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let gba = self.gba_rom.as_ref().map_or(Vec::new(), |(rom, sram)| {
            [&bytes(&[17, rom.len() as u32, sram.len() as u32]), &rom[..], sram].concat()
        });
        [bytes(&words), rom.into(), gba, bytes(ops)].concat()
    }

    pub fn read16(&mut self, addr: u32) {
        self.ops.push([7, addr, 0]);
    }

    pub fn read16_7(&mut self, addr: u32) {
        self.ops.push([10, addr, 0]);
    }

    pub fn write8(&mut self, addr: u32, val: u32) {
        self.ops.push([0, addr, val & 0xFF]);
    }

    pub fn write16(&mut self, addr: u32, val: u32) {
        self.ops.push([1, addr, val & 0xFFFF]);
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        self.ops.push([2, addr, val]);
    }

    pub fn read32(&mut self, addr: u32) {
        self.ops.push([8, addr, 0]);
    }

    pub fn frame(&mut self) {
        self.ops.push([12, 0, 0]);
    }

    pub fn write32_7(&mut self, addr: u32, val: u32) {
        self.ops.push([5, addr, val]);
    }

    pub fn write16_7(&mut self, addr: u32, val: u32) {
        self.ops.push([4, addr, val & 0xFFFF]);
    }

    pub fn write8_7(&mut self, addr: u32, val: u32) {
        self.ops.push([3, addr, val & 0xFF]);
    }

    pub fn read32_7(&mut self, addr: u32) {
        self.ops.push([11, addr, 0]);
    }

    /// A frame of which the sound is looked at instead of the picture.
    pub fn audio_frame(&mut self) {
        self.ops.push([13, 0, 0]);
    }

    pub fn set_interpolation(&mut self, interpolation: AudioInterpolation) {
        self.ops.push([14, 0, interpolation as u32]);
    }

    /// The hash after each frame, and everything hashed.
    fn run(&self) -> (Vec<u64>, Vec<u32>) {
        let mut nds = Nds::new_for_test();
        if let Some((direct_boot, rom)) = &self.nds_rom {
            let cart = parse_rom(rom.clone(), NdsCartArgs::default()).expect("a valid ROM");
            nds.set_nds_cart(Some(cart));
            nds.reset();
            if *direct_boot {
                nds.setup_direct_boot("test.nds");
            }
        }
        if let Some((rom, sram)) = &self.gba_rom {
            nds.set_gba_cart(Some(parse_gba_rom(rom, sram.clone()).expect("a valid ROM")));
        }
        (nds.arm9.halted, nds.arm7.halted) = (1, 1);
        nds.start();

        let (mut frames, mut words) = (Vec::new(), Vec::new());
        let (mut hash, mut hashed) = (0xCBF2_9CE4_8422_2325_u64, 0);
        let mut ops = self.ops.iter();
        while let Some(&[op, addr, val]) = ops.next() {
            match op {
                0 => nds.arm9_write(addr, val as u8),
                1 => nds.arm9_write(addr, val as u16),
                2 => nds.arm9_write(addr, val),
                3 => nds.arm7_write(addr, val as u8),
                4 => nds.arm7_write(addr, val as u16),
                5 => nds.arm7_write(addr, val),
                6 => words.push(nds.arm9_read::<u8>(addr).into()),
                7 => words.push(nds.arm9_read::<u16>(addr).into()),
                8 => words.push(nds.arm9_read(addr)),
                9 => words.push(nds.arm7_read::<u8>(addr).into()),
                10 => words.push(nds.arm7_read::<u16>(addr).into()),
                11 => words.push(nds.arm7_read(addr)),
                14 => nds.spu.set_interpolation(INTERPOLATIONS[val as usize]),
                18 => {
                    let addon = addr.checked_sub(1).map(|i| GBA_ADDONS[i as usize]);
                    nds.set_gba_cart(addon.map(load_addon));
                }
                19 => {
                    let words = ops.by_ref().take(addr.div_ceil(3) as usize);
                    let code = words.flatten().copied().take(addr as usize).collect();
                    nds.ar_engine.cheats =
                        vec![ArCode { enabled: true, code, ..ArCode::default() }];
                    nds.arm7.cpsr = 0x1F;
                    (nds.ie[1], nds.if_[1]) = (1, 1);
                    nds.arm7.trigger_irq();
                }
                16 => {
                    let (arm9, arm7) = (&nds.arm9, &nds.arm7);
                    for arm in [&arm9.arm, &arm7.arm] {
                        words.extend(arm.r);
                        words.extend([arm.cpsr, arm.r_irq[0], arm.r_svc[0]]);
                    }
                }
                _ => {
                    let frame = nds.run_frame();
                    if op == 13 {
                        let mut data = [0; 2 * 2048];
                        let count = nds.spu.read_output(&mut data);
                        words.push(count as u32);
                        let samples = data.as_chunks().0[..count].iter();
                        words.extend(samples.map(|[l, r]: &[i16; 2]| {
                            u32::from(l.cast_unsigned()) | (u32::from(r.cast_unsigned()) << 16)
                        }));
                    } else {
                        words.push(frame);
                        words.extend([nds.arm9_timestamp as u32, nds.arm7_timestamp as u32]);
                        let screens = nds.gpu.framebuffers().expect("the software renderer");
                        screens.iter().for_each(|screen| words.extend_from_slice(screen));
                    }
                    for word in &words[hashed..] {
                        hash = (hash ^ u64::from(*word)).wrapping_mul(0x0100_0000_01B3);
                    }
                    hashed = words.len();
                    frames.push(hash);
                }
            }
        }
        (frames, words)
    }
}

/// Runs `script(0)`, `script(1)`… against the lines of `expected`.
///
/// # Panics
/// If a hash differs.
pub fn compare(name: &str, count: u32, expected: &str, script: impl Fn(u32) -> BusScript) {
    let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
    let dir = std::env::var_os("SCRIPT_DIR");
    let mut lines = expected.lines();
    let mut wrong = Vec::new();
    // All of them take too long without optimisation.
    let step = if cfg!(debug_assertions) && dir.is_none() { 8 } else { 1 };
    for i in (0..count).step_by(step) {
        let line = if i == 0 { lines.next() } else { lines.nth(step.wrapping_sub(1)) };
        let script = script(i);
        let (frames, words) = script.run();
        if let Some(dir) = &dir {
            let path = |ext| Path::new(dir).join(format!("{name}_{i:03}.{ext}"));
            fs::write(path("bin"), script.file()).expect("a writable directory");
            fs::write(path("out"), bytes(&words)).expect("a writable directory");
        }
        let expected = line.unwrap_or_default().split_whitespace();
        let expected: Vec<_> = expected.map(|hash| u64::from_str_radix(hash, 16)).collect();
        let right = frames.iter().zip(&expected).take_while(|(a, b)| Ok(**a) == **b).count();
        if right != frames.len() || right != expected.len() {
            wrong.push((i, right));
        }
    }
    assert!(wrong.is_empty(), "{name}: (script, frame) differing from melonDS: {wrong:?}");
}
