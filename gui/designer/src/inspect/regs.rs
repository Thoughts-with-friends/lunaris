//! Live registers of every block: I/O address, name, width, a reader and
//! the bit fields to decode it with (GBATEK names and layouts).
//!
//! Registers are read the way their CPU reads them, except for those whose
//! reading does something (KEYINPUT ends a lag frame) or that cannot be read
//! (the BG offsets): these come from the core's fields. FIFO and cartridge
//! data ports are not in the catalogue, so inspecting consumes nothing.

use std::collections::HashMap;

use melon_core::nds::Nds;

use crate::{console::Console, diagram::hw::Cpu};

/// Bits `lo..=hi` of a register.
pub struct Field {
    pub lo: u8,
    pub hi: u8,
    pub name: &'static str,
}

impl Field {
    pub const fn extract(&self, value: u32) -> u32 {
        let width = self.hi - self.lo + 1;
        let mask = if width >= 32 { u32::MAX } else { (1 << width) - 1 };
        (value >> self.lo) & mask
    }
}

pub type Reader = Box<dyn Fn(&mut Console) -> u32>;

pub struct Reg {
    /// I/O address; 0 for core-internal state (CPU registers...).
    pub addr: u32,
    pub name: String,
    /// 8, 16 or 32.
    pub bits: u8,
    pub read: Reader,
    pub fields: &'static [Field],
}

const fn f(lo: u8, hi: u8, name: &'static str) -> Field {
    Field { lo, hi, name }
}

fn reg(
    addr: u32,
    name: impl Into<String>,
    bits: u8,
    read: impl Fn(&mut Nds) -> u32 + 'static,
    fields: &'static [Field],
) -> Reg {
    let read = Box::new(move |console: &mut Console| read(console.core()));
    Reg { addr, name: name.into(), bits, read, fields }
}

/// The register at `addr` as `cpu` reads it.
fn io(cpu: Cpu, addr: u32, name: impl Into<String>, bits: u8, fields: &'static [Field]) -> Reg {
    let read = move |nds: &mut Nds| match (cpu, bits) {
        (Cpu::Arm9, 8) => nds.arm9_read::<u8>(addr).into(),
        (Cpu::Arm9, 16) => nds.arm9_read::<u16>(addr).into(),
        (Cpu::Arm9, _) => nds.arm9_read::<u32>(addr),
        (Cpu::Arm7, 8) => nds.arm7_read::<u8>(addr).into(),
        (Cpu::Arm7, 16) => nds.arm7_read::<u16>(addr).into(),
        (Cpu::Arm7, _) => nds.arm7_read::<u32>(addr),
    };
    reg(addr, name, bits, read, fields)
}

const DISPCNT: &[Field] = &[
    f(0, 2, "BG mode"),
    f(3, 3, "BG0 is 3D"),
    f(4, 4, "tile OBJ 1D"),
    f(7, 7, "forced blank"),
    f(8, 8, "BG0 on"),
    f(9, 9, "BG1 on"),
    f(10, 10, "BG2 on"),
    f(11, 11, "BG3 on"),
    f(12, 12, "OBJ on"),
    f(13, 13, "WIN0"),
    f(14, 14, "WIN1"),
    f(15, 15, "OBJ window"),
    f(16, 17, "display mode"),
    f(18, 19, "LCDC VRAM block"),
    f(20, 21, "tile OBJ boundary"),
    f(22, 22, "bitmap OBJ boundary"),
    f(23, 23, "OBJ in HBlank"),
    f(24, 26, "char base (64K)"),
    f(27, 29, "screen base (64K)"),
    f(30, 30, "BG ext palettes"),
    f(31, 31, "OBJ ext palettes"),
];
const BGCNT: &[Field] = &[
    f(0, 1, "priority"),
    f(2, 5, "char base (16K)"),
    f(6, 6, "mosaic"),
    f(7, 7, "256 colours"),
    f(8, 12, "screen base (2K)"),
    f(13, 13, "ext pal slot / wrap"),
    f(14, 15, "size"),
];
const POWCNT1: &[Field] = &[
    f(0, 0, "LCDs"),
    f(1, 1, "2D A"),
    f(2, 2, "3D render"),
    f(3, 3, "3D geometry"),
    f(9, 9, "2D B"),
    f(15, 15, "A on top LCD"),
];
const VRAMCNT: &[Field] = &[f(0, 2, "MST"), f(3, 4, "offset"), f(7, 7, "enable")];
const IRQ9: &[Field] = &[
    f(0, 0, "VBlank"),
    f(1, 1, "HBlank"),
    f(2, 2, "VCount"),
    f(3, 3, "TM0"),
    f(4, 4, "TM1"),
    f(5, 5, "TM2"),
    f(6, 6, "TM3"),
    f(8, 8, "DMA0"),
    f(9, 9, "DMA1"),
    f(10, 10, "DMA2"),
    f(11, 11, "DMA3"),
    f(12, 12, "keypad"),
    f(13, 13, "GBA slot"),
    f(16, 16, "IPC sync"),
    f(17, 17, "IPC send empty"),
    f(18, 18, "IPC recv not empty"),
    f(19, 19, "card done"),
    f(20, 20, "card IREQ"),
    f(21, 21, "GX FIFO"),
];
const IRQ7: &[Field] = &[
    f(0, 0, "VBlank"),
    f(1, 1, "HBlank"),
    f(2, 2, "VCount"),
    f(3, 3, "TM0"),
    f(4, 4, "TM1"),
    f(5, 5, "TM2"),
    f(6, 6, "TM3"),
    f(7, 7, "RTC / SIO"),
    f(8, 8, "DMA0"),
    f(9, 9, "DMA1"),
    f(10, 10, "DMA2"),
    f(11, 11, "DMA3"),
    f(12, 12, "keypad"),
    f(13, 13, "GBA slot"),
    f(16, 16, "IPC sync"),
    f(17, 17, "IPC send empty"),
    f(18, 18, "IPC recv not empty"),
    f(19, 19, "card done"),
    f(20, 20, "card IREQ"),
    f(22, 22, "screens unfolding"),
    f(23, 23, "SPI"),
    f(24, 24, "Wi-Fi"),
];
const EXMEMCNT: &[Field] = &[
    f(0, 1, "Slot-2 SRAM wait"),
    f(7, 7, "Slot-2 to ARM7"),
    f(11, 11, "Slot-1 to ARM7"),
    f(15, 15, "main RAM priority"),
];
const DMACNT: &[Field] = &[
    f(5, 6, "dest ctrl"),
    f(7, 8, "src ctrl"),
    f(9, 9, "repeat"),
    f(10, 10, "32-bit"),
    f(11, 13, "start mode"),
    f(14, 14, "IRQ"),
    f(15, 15, "enable"),
];
const TMCNT: &[Field] =
    &[f(0, 1, "prescaler"), f(2, 2, "count-up"), f(6, 6, "IRQ"), f(7, 7, "start")];
const IPCSYNC: &[Field] =
    &[f(0, 3, "data in"), f(8, 11, "data out"), f(13, 13, "send IRQ"), f(14, 14, "IRQ enable")];
const IPCFIFOCNT: &[Field] = &[
    f(0, 0, "send empty"),
    f(1, 1, "send full"),
    f(2, 2, "send empty IRQ"),
    f(8, 8, "recv empty"),
    f(9, 9, "recv full"),
    f(10, 10, "recv IRQ"),
    f(14, 14, "error"),
    f(15, 15, "enable"),
];
const SOUNDCNT: &[Field] = &[
    f(0, 6, "master volume"),
    f(8, 9, "left output"),
    f(10, 11, "right output"),
    f(12, 12, "ch1 not mixed"),
    f(13, 13, "ch3 not mixed"),
    f(15, 15, "enable"),
];
const SOUNDXCNT: &[Field] = &[
    f(0, 6, "volume"),
    f(8, 9, "divider"),
    f(15, 15, "hold"),
    f(16, 22, "panning"),
    f(24, 26, "PSG duty"),
    f(27, 28, "repeat"),
    f(29, 30, "format"),
    f(31, 31, "busy"),
];
const KEYINPUT: &[Field] = &[
    f(0, 0, "A (0=down)"),
    f(1, 1, "B"),
    f(2, 2, "Select"),
    f(3, 3, "Start"),
    f(4, 4, "Right"),
    f(5, 5, "Left"),
    f(6, 6, "Up"),
    f(7, 7, "Down"),
    f(8, 8, "R"),
    f(9, 9, "L"),
];
const EXTKEYIN: &[Field] = &[
    f(0, 0, "X (0=down)"),
    f(1, 1, "Y"),
    f(3, 3, "debug"),
    f(6, 6, "pen up"),
    f(7, 7, "hinge closed"),
];
const SPICNT: &[Field] = &[
    f(0, 1, "baudrate"),
    f(7, 7, "busy"),
    f(8, 9, "device"),
    f(10, 10, "16-bit"),
    f(11, 11, "hold CS"),
    f(14, 14, "IRQ"),
    f(15, 15, "enable"),
];
const AUXSPICNT: &[Field] = &[
    f(0, 1, "baudrate"),
    f(6, 6, "hold CS"),
    f(7, 7, "busy"),
    f(13, 13, "SPI mode"),
    f(14, 14, "IRQ"),
    f(15, 15, "enable"),
];
const ROMCTRL: &[Field] = &[
    f(0, 12, "KEY1 gap1"),
    f(13, 13, "KEY2 data"),
    f(22, 22, "KEY2 cmd"),
    f(23, 23, "data ready"),
    f(24, 26, "block size"),
    f(27, 27, "clock"),
    f(29, 29, "release reset"),
    f(30, 30, "write"),
    f(31, 31, "busy"),
];
const GXSTAT: &[Field] = &[
    f(0, 0, "test busy"),
    f(1, 1, "box test result"),
    f(8, 12, "pos/vec stack"),
    f(13, 13, "proj stack"),
    f(14, 14, "stack busy"),
    f(15, 15, "stack error"),
    f(16, 24, "FIFO entries"),
    f(25, 25, "FIFO full"),
    f(26, 26, "less than half"),
    f(27, 27, "FIFO empty"),
    f(28, 28, "busy"),
    f(30, 31, "FIFO IRQ"),
];
const DISP3DCNT: &[Field] = &[
    f(0, 0, "textures"),
    f(1, 1, "highlight"),
    f(2, 2, "alpha test"),
    f(3, 3, "alpha blend"),
    f(4, 4, "anti-alias"),
    f(5, 5, "edge marking"),
    f(6, 6, "fog alpha only"),
    f(7, 7, "fog"),
    f(8, 11, "fog shift"),
    f(14, 14, "rear bitmap"),
];
const MASTER_BRIGHT: &[Field] = &[f(0, 4, "factor"), f(14, 15, "mode")];
const DISPSTAT: &[Field] = &[
    f(0, 0, "VBlank"),
    f(1, 1, "HBlank"),
    f(2, 2, "VCount match"),
    f(3, 3, "VBlank IRQ"),
    f(4, 4, "HBlank IRQ"),
    f(5, 5, "VCount IRQ"),
    f(7, 15, "VCount setting"),
];
const POWCNT2: &[Field] = &[f(0, 0, "speakers"), f(1, 1, "Wi-Fi")];
const DIVCNT: &[Field] = &[f(0, 1, "mode"), f(14, 14, "divide by zero"), f(15, 15, "busy")];
const CPSR: &[Field] = &[
    f(0, 4, "mode"),
    f(5, 5, "Thumb"),
    f(6, 6, "FIQ off"),
    f(7, 7, "IRQ off"),
    f(28, 28, "V"),
    f(29, 29, "C"),
    f(30, 30, "Z"),
    f(31, 31, "N"),
];
const NONE: &[Field] = &[];

fn cpu_regs(cpu: Cpu) -> Vec<Reg> {
    let arm = move |nds: &mut Nds| match cpu {
        Cpu::Arm9 => (nds.arm9.arm.r, nds.arm9.arm.cpsr, nds.arm9.arm.halted),
        Cpu::Arm7 => (nds.arm7.arm.r, nds.arm7.arm.cpsr, nds.arm7.arm.halted),
    };
    let mut regs: Vec<Reg> = (0..16)
        .map(|i| {
            let name = match i {
                13 => "SP".to_owned(),
                14 => "LR".to_owned(),
                15 => "PC".to_owned(),
                _ => format!("R{i}"),
            };
            reg(0, name, 32, move |nds| arm(nds).0[i], NONE)
        })
        .collect();
    regs.push(reg(0, "CPSR", 32, move |nds| arm(nds).1, CPSR));
    regs.push(reg(0, "HALTED", 8, move |nds| arm(nds).2.into(), NONE));
    regs
}

fn engine_2d(engine: usize) -> Vec<Reg> {
    let base = 0x0400_0000 + 0x1000 * engine as u32;
    let mut regs = vec![io(Cpu::Arm9, base, "DISPCNT", 32, DISPCNT)];
    for i in 0..4 {
        regs.push(io(Cpu::Arm9, base + 8 + 2 * i, format!("BG{i}CNT"), 16, BGCNT));
    }
    for i in 0..4 {
        let at = base + 0x10 + 4 * i as u32;
        regs.push(reg(
            at,
            format!("BG{i}HOFS"),
            16,
            move |nds| nds.gpu.gpu2d[engine].bg_x_pos[i].into(),
            NONE,
        ));
        regs.push(reg(
            at + 2,
            format!("BG{i}VOFS"),
            16,
            move |nds| nds.gpu.gpu2d[engine].bg_y_pos[i].into(),
            NONE,
        ));
    }
    for (at, name, fields) in [
        (0x48, "WININ", NONE),
        (0x4A, "WINOUT", NONE),
        (0x50, "BLDCNT", NONE),
        (0x52, "BLDALPHA", NONE),
        (0x6C, "MASTER_BRIGHT", MASTER_BRIGHT),
    ] {
        regs.push(io(Cpu::Arm9, base + at, name, 16, fields));
    }
    if engine == 0 {
        regs.push(io(Cpu::Arm9, 0x0400_0064, "DISPCAPCNT", 32, NONE));
    }
    regs
}

fn dma(cpu: Cpu) -> Vec<Reg> {
    (0..4)
        .flat_map(|ch| {
            let base = 0x0400_00B0 + 12 * ch;
            [
                io(cpu, base, format!("DMA{ch}SAD"), 32, NONE),
                io(cpu, base + 8, format!("DMA{ch}CNT_L"), 16, NONE),
                io(cpu, base + 10, format!("DMA{ch}CNT_H"), 16, DMACNT),
            ]
        })
        .collect()
}

fn timers(cpu: Cpu) -> Vec<Reg> {
    (0..4)
        .flat_map(|t| {
            let base = 0x0400_0100 + 4 * t;
            [
                io(cpu, base, format!("TM{t}CNT_L"), 16, NONE),
                io(cpu, base + 2, format!("TM{t}CNT_H"), 16, TMCNT),
            ]
        })
        .collect()
}

fn irq(cpu: Cpu) -> Vec<Reg> {
    let fields = match cpu {
        Cpu::Arm9 => IRQ9,
        Cpu::Arm7 => IRQ7,
    };
    vec![
        io(cpu, 0x0400_0208, "IME", 32, NONE),
        io(cpu, 0x0400_0210, "IE", 32, fields),
        io(cpu, 0x0400_0214, "IF", 32, fields),
    ]
}

/// A cheap fingerprint of a memory, so the design can show it is in use.
fn sample(mem: &[u8]) -> u32 {
    mem.chunks(4096)
        .fold(0u32, |acc, c| acc.rotate_left(5) ^ u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
}

/// Registers of every block, built once.
pub struct Catalog {
    map: HashMap<&'static str, Vec<Reg>>,
}

impl Catalog {
    pub fn new() -> Self {
        use Cpu::{Arm7, Arm9};

        let vramcnt = |bank: u32| {
            let name = format!("VRAMCNT_{}", (b'A' + bank as u8) as char);
            io(Arm9, 0x0400_0240 + bank + u32::from(bank >= 7), name, 8, VRAMCNT)
        };
        let lcd = || {
            vec![
                io(Arm9, 0x0400_0004, "DISPSTAT", 16, DISPSTAT),
                io(Arm9, 0x0400_0006, "VCOUNT", 16, NONE),
                io(Arm9, 0x0400_0304, "POWCNT1", 16, POWCNT1),
            ]
        };
        let memory = |addr, read: fn(&Nds) -> &[u8]| {
            reg(addr, "content sample", 32, move |nds| sample(read(nds)), NONE)
        };
        let extkeyin = || io(Arm7, 0x0400_0136, "EXTKEYIN (ARM7)", 16, EXTKEYIN);
        let soundcnt = || io(Arm7, 0x0400_0500, "SOUNDCNT", 16, SOUNDCNT);
        let powcnt2 = || io(Arm7, 0x0400_0304, "POWCNT2 (ARM7)", 16, POWCNT2);

        let mut spu = vec![
            soundcnt(),
            io(Arm7, 0x0400_0504, "SOUNDBIAS", 16, NONE),
            io(Arm7, 0x0400_0508, "SNDCAPCNT", 16, NONE),
        ];
        spu.extend(
            (0..16)
                .map(|ch| io(Arm7, 0x0400_0400 + 16 * ch, format!("SOUND{ch}CNT"), 32, SOUNDXCNT)),
        );
        let mut vram: Vec<Reg> = (0..9).map(vramcnt).collect();
        vram.push(io(Arm7, 0x0400_0240, "VRAMSTAT (ARM7)", 8, NONE));
        let fpga_accesses = Reg {
            addr: 0,
            name: "FPGA accesses".to_owned(),
            bits: 32,
            read: Box::new(|console| console.fpga().map_or(0, |fpga| fpga.accesses as u32)),
            fields: NONE,
        };

        let map = HashMap::from([
            ("arm9", cpu_regs(Arm9)),
            ("arm7", cpu_regs(Arm7)),
            ("irq9", irq(Arm9)),
            ("irq7", irq(Arm7)),
            ("dma9", dma(Arm9)),
            ("dma7", dma(Arm7)),
            ("timers9", timers(Arm9)),
            ("timers7", timers(Arm7)),
            (
                "ic9",
                vec![
                    io(Arm9, 0x0400_0204, "EXMEMCNT", 16, EXMEMCNT),
                    io(Arm9, 0x0400_0300, "POSTFLG", 8, NONE),
                ],
            ),
            ("ic7", vec![io(Arm7, 0x0400_0300, "POSTFLG", 8, NONE)]),
            (
                "math",
                vec![
                    io(Arm9, 0x0400_0280, "DIVCNT", 16, DIVCNT),
                    io(Arm9, 0x0400_0290, "DIV_NUMER_L", 32, NONE),
                    io(Arm9, 0x0400_0294, "DIV_NUMER_H", 32, NONE),
                    io(Arm9, 0x0400_0298, "DIV_DENOM_L", 32, NONE),
                    io(Arm9, 0x0400_029C, "DIV_DENOM_H", 32, NONE),
                    io(Arm9, 0x0400_02A0, "DIV_RESULT_L", 32, NONE),
                    io(Arm9, 0x0400_02A8, "DIVREM_RESULT_L", 32, NONE),
                    io(Arm9, 0x0400_02B0, "SQRTCNT", 16, NONE),
                    io(Arm9, 0x0400_02B4, "SQRT_RESULT", 32, NONE),
                    io(Arm9, 0x0400_02B8, "SQRT_PARAM_L", 32, NONE),
                ],
            ),
            (
                "ipc",
                vec![
                    io(Arm9, 0x0400_0180, "IPCSYNC (ARM9)", 16, IPCSYNC),
                    io(Arm9, 0x0400_0184, "IPCFIFOCNT (ARM9)", 16, IPCFIFOCNT),
                    io(Arm7, 0x0400_0180, "IPCSYNC (ARM7)", 16, IPCSYNC),
                    io(Arm7, 0x0400_0184, "IPCFIFOCNT (ARM7)", 16, IPCFIFOCNT),
                ],
            ),
            ("main_ram", vec![memory(0x0200_0000, |nds| nds.main_ram.bytes())]),
            (
                "wram",
                vec![
                    io(Arm9, 0x0400_0247, "WRAMCNT", 8, NONE),
                    memory(0x0300_0000, |nds| nds.shared_wram.bytes()),
                ],
            ),
            ("wram7", vec![memory(0x0380_0000, |nds| nds.arm7_wram.bytes())]),
            ("vram", vram),
            (
                "slot1",
                vec![
                    io(Arm9, 0x0400_01A0, "AUXSPICNT", 16, AUXSPICNT),
                    io(Arm9, 0x0400_01A2, "AUXSPIDATA", 8, NONE),
                    io(Arm9, 0x0400_01A4, "ROMCTRL", 32, ROMCTRL),
                ],
            ),
            ("slot2", vec![io(Arm9, 0x0400_0204, "EXMEMCNT", 16, EXMEMCNT), fpga_accesses]),
            (
                "keypad",
                vec![
                    reg(0x0400_0130, "KEYINPUT", 16, |nds| nds.key_input & 0x3FF, KEYINPUT),
                    extkeyin(),
                ],
            ),
            ("spu", spu),
            ("speaker", vec![soundcnt(), powcnt2()]),
            (
                "spi",
                vec![
                    io(Arm7, 0x0400_01C0, "SPICNT", 16, SPICNT),
                    io(Arm7, 0x0400_01C2, "SPIDATA", 8, NONE),
                ],
            ),
            ("pmic", vec![powcnt2()]),
            ("tsc", vec![extkeyin()]),
            ("rtc", vec![io(Arm7, 0x0400_0138, "RTC", 16, NONE)]),
            (
                "wifi",
                vec![reg(0, "W clock (us, low)", 32, |nds| nds.wifi.us_timestamp() as u32, NONE)],
            ),
            (
                "ge3d",
                vec![
                    io(Arm9, 0x0400_0600, "GXSTAT", 32, GXSTAT),
                    io(Arm9, 0x0400_0604, "RAM_COUNT", 32, NONE),
                ],
            ),
            ("re3d", vec![io(Arm9, 0x0400_0060, "DISP3DCNT", 16, DISP3DCNT)]),
            ("eng2d_a", engine_2d(0)),
            ("eng2d_b", engine_2d(1)),
            ("lcd_top", lcd()),
            ("lcd_bottom", lcd()),
        ]);
        Self { map }
    }

    pub fn registers(&self, block: &str) -> &[Reg] {
        self.map.get(block).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagram::hw::BLOCKS;

    /// Every register of every block can be read, and reading twice gives the
    /// same: nothing in the catalogue consumes what it shows.
    #[test]
    fn every_register_reads_without_side_effects() {
        let catalog = Catalog::new();
        let mut console = Console::placeholder();
        for block in BLOCKS {
            for reg in catalog.registers(block.id) {
                let first = (reg.read)(&mut console);
                assert_eq!((reg.read)(&mut console), first, "{} {}", block.id, reg.name);
            }
        }
    }
}
