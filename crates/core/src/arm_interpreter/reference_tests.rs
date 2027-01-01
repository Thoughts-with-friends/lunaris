//! Compares the CPUs with melonDS's own interpreter: random instructions on
//! random registers, hashing the state after each.
//!
//! `cpu_reference.txt` comes from `melonds_ref/cpu_reference.cpp`, which does
//! the same on the original; keep the two in step. To find the first
//! difference in a chunk, diff the output of the two commands:
//!
//! ```text
//! cpu_reference <cpu> <chunk> | grep -v '^!!'
//! TRACE_CHUNK=<cpu>,<chunk> cargo test -q -p melon_core reference -- --nocapture
//! ```

use std::fmt::Write;

use crate::{
    arm::{ArmCpu, Armv5},
    mem::{ARM7_BIOS_SIZE, ARM9_BIOS_SIZE},
    nds::{Nds, NdsPtr},
};

const CASES: u32 = 4096;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn pick(&mut self, vals: &[u32; 8]) -> u32 {
        vals[(self.next() & 7) as usize]
    }

    /// a register value, most often a usable address
    fn reg(&mut self) -> u32 {
        let (kind, val) = (self.next() & 7, self.next());
        match kind {
            0 => val,
            1 => val & 0xFF,
            2 => val & 0xFFFF,
            3 => 0x0300_0000 | (val & 0xFF_FFFF),
            _ => 0x0200_0000 | (val & 0x3F_FFFF),
        }
    }

    fn psr(&mut self, mask: u32) -> u32 {
        const MODES: [u32; 8] = [0x10, 0x11, 0x12, 0x13, 0x17, 0x1B, 0x1F, 0x1F];
        (self.next() & mask) | self.pick(&MODES)
    }

    fn bios<const N: usize>(&mut self) -> [u8; N] {
        let mut bios = [0; N];
        for word in bios.chunks_mut(4) {
            word.copy_from_slice(&self.next().to_le_bytes());
        }
        bios
    }
}

fn setup_cp15(cpu: &mut Armv5, rng: &mut Rng, chunk: u32) {
    const RIGHTS: [u32; 8] = [3, 3, 3, 3, 1, 2, 5, 6];
    const DTCMS: [u32; 4] = [0x0200_000A, 0x0300_000A, 0x0080_000C, 0x027C_0010];
    const REGIONS: [u32; 8] = [
        0x0000_0037,
        0x0400_0033,
        0x0200_002B,
        0x0800_0035,
        0x0300_001B,
        0x0000_0000,
        0xFFFF_001D,
        0x027F_F017,
    ];

    cpu.cp15_write(0x910, DTCMS[(chunk & 3) as usize]);
    cpu.cp15_write(0x911, if chunk & 4 != 0 { 0x20 } else { 0x0C });
    for id in [0x200, 0x201, 0x300] {
        cpu.cp15_write(id, rng.next() & 0xFF);
    }
    for id in [0x502, 0x503] {
        let val = (0..8).fold(0, |val, _| (val << 4) | rng.pick(&RIGHTS));
        cpu.cp15_write(id, val);
    }
    for (i, region) in REGIONS.into_iter().enumerate() {
        cpu.cp15_write(0x600 | ((i as u32) << 4), region);
    }
    let mut control = rng.next() & 0x5_7005;
    if chunk.is_multiple_of(3) {
        control &= !1;
    }
    cpu.cp15_write(0x100, control);
}

struct Runner {
    hash: u64,
    trace: bool,
}

impl Runner {
    const fn add(&mut self, word: u32) {
        self.hash = (self.hash ^ word as u64).wrapping_mul(0x0100_0000_01B3);
    }

    fn add_mem(&mut self, mem: &[u8]) {
        let (words, _) = mem.as_chunks();
        words.iter().for_each(|word| self.add(u32::from_le_bytes(*word)));
    }

    fn case<C: ArmCpu>(&mut self, cpu: &mut C, rng: &mut Rng, index: u32, execute: fn(&mut C)) {
        let mut nds: NdsPtr = cpu.nds;
        (nds.arm9_timestamp, nds.arm7_timestamp) = (0, 0);
        (nds.arm9_target, nds.arm7_target) = (1, 1);
        (cpu.cycles, cpu.halted, cpu.irq) = (0, 0, false);
        (cpu.data_cycles, cpu.data_region) = (0, 0);

        cpu.cpsr = rng.psr(0xF800_00C0);
        cpu.r[..15].fill_with(|| rng.reg());
        cpu.r_fiq[..7].fill_with(|| rng.reg());
        let arm = &mut **cpu;
        for bank in [&mut arm.r_svc, &mut arm.r_abt, &mut arm.r_irq, &mut arm.r_und] {
            *bank = [rng.reg(), rng.reg(), rng.psr(0xF800_00E0)];
        }
        cpu.r_fiq[7] = rng.psr(0xF800_00E0);
        let spsr_abt = cpu.r_abt[2];

        let (kind, addr) = (rng.next(), rng.next());
        let addr = if kind & 7 != 0 {
            0x0200_0000 | (addr & 0x1_FFFC)
        } else {
            0x0300_0000 | (addr & 0x7FFC)
        };
        let (mut instr, next) = (rng.next(), rng.next());
        let thumb = kind & 8 != 0;
        if !thumb && kind & 0x30 != 0 {
            instr = (instr & 0x0FFF_FFFF) | 0xE000_0000;
        }
        cpu.select_pu_map(cpu.cpsr & 0x1F == 0x10);
        for (addr, val) in [(addr, instr), (addr.wrapping_add(4), next)] {
            if C::NUM == 0 {
                nds.arm9_write(addr, val);
            } else {
                nds.arm7_write(addr, val);
            }
        }
        cpu.r[15] = addr ^ 0xFF00_0000;
        cpu.jump_to(if thumb { addr | ((kind >> 8) & 2) | 1 } else { addr }, false);
        execute(cpu);

        let state = if cpu.r_abt[2] == spsr_abt {
            let timestamp = if C::NUM == 0 { nds.arm9_timestamp } else { nds.arm7_timestamp };
            [
                &cpu.r[..],
                &[cpu.cpsr],
                &cpu.r_fiq,
                &cpu.r_svc,
                &cpu.r_abt,
                &cpu.r_irq,
                &cpu.r_und,
                &[cpu.cycles.cast_unsigned(), cpu.halted.into()],
                &cpu.next_instr,
                &[cpu.code_cycles.cast_unsigned(), cpu.data_cycles.cast_unsigned()],
                &[cpu.exception_base, timestamp as u32],
            ]
            .concat()
        } else {
            // After an abort, some of melonDS's loads use an uninitialised value or
            // even jump to it, so only compare that there was one.
            vec![0]
        };
        if self.trace {
            let set = if thumb { 'T' } else { 'A' };
            let mut line = format!("{index} {addr:08X} {set} {instr:08X}:");
            state.iter().for_each(|word| write!(line, " {word:X}").expect("a string"));
            println!("{line}");
        }
        state.into_iter().for_each(|word| self.add(word));
    }

    fn chunk(mut self, cpu: u32, chunk: u32) -> u64 {
        let seed = chunk.wrapping_mul(2).wrapping_add(cpu).wrapping_add(1);
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed.into()));

        let mut nds = Nds::new_for_test();
        nds.set_arm9_bios(&rng.bios::<ARM9_BIOS_SIZE>());
        nds.set_arm7_bios(&rng.bios::<ARM7_BIOS_SIZE>());
        nds.reset();
        nds.map_shared_wram((chunk >> 1) as u8 & 3);
        nds.arm7_bios_prot = 0x1204;
        if cpu == 0 {
            setup_cp15(&mut nds.arm9, &mut rng, chunk);
        }

        for i in 0..CASES {
            if cpu == 0 {
                self.case(&mut nds.arm9, &mut rng, i, |cpu| cpu.execute::<false>());
            } else {
                self.case(&mut nds.arm7, &mut rng, i, |cpu| cpu.execute::<false>());
            }
        }

        self.add_mem(&nds.main_ram.bytes()[..0x40_0000]);
        self.add_mem(nds.shared_wram.bytes());
        self.add_mem(nds.arm7_wram.bytes());
        self.add_mem(&*nds.arm9.itcm);
        self.add_mem(nds.arm9.dtcm.bytes());
        for id in [0x100, 0x200, 0x201, 0x300, 0x502, 0x503, 0x910, 0x911, 0xD01] {
            self.add(nds.arm9.cp15_read(id));
        }
        self.hash
    }
}

const FNV_BASIS: u64 = 0xCBF2_9CE4_8422_2325;

#[test]
fn matches_melonds() {
    if let Ok(chunk) = std::env::var("TRACE_CHUNK") {
        let (cpu, chunk) = chunk.split_once(',').expect("<cpu>,<chunk>");
        let (cpu, chunk) = (cpu.parse().expect("a number"), chunk.parse().expect("a number"));
        Runner { hash: FNV_BASIS, trace: true }.chunk(cpu, chunk);
        return;
    }

    let mut wrong = Vec::new();
    // All of them take a minute without optimisation.
    let step = if cfg!(debug_assertions) { 7 } else { 1 };
    for line in include_str!("cpu_reference.txt").lines().step_by(step) {
        let mut fields = line.split(' ');
        let mut number = |radix| {
            let field = fields.next().expect("three fields");
            u64::from_str_radix(field, radix).expect("a number")
        };
        let (cpu, chunk, hash) = (number(10) as u32, number(10) as u32, number(16));
        if (Runner { hash: FNV_BASIS, trace: false }).chunk(cpu, chunk) != hash {
            wrong.push((cpu, chunk));
        }
    }
    assert!(wrong.is_empty(), "(cpu, chunk) differing from melonDS: {wrong:?}");
}
