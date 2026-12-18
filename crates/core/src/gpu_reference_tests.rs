//! Compares whole frames with melonDS's, see `bus_script`: random 2D scenes,
//! and 3D scenes sent through the GXFIFO DMA.

use crate::bus_script::{BusScript, Rng, compare};

const FRAMES: u32 = 4;
const LIST: u32 = 0x0200_0000;
const HBLANK_TABLE: u32 = 0x0220_0000;

/// VRAM banks: control register, LCDC address, size
const BANKS: [(u32, u32, u32); 9] = [
    (0x0400_0240, 0x0680_0000, 0x2_0000),
    (0x0400_0241, 0x0682_0000, 0x2_0000),
    (0x0400_0242, 0x0684_0000, 0x2_0000),
    (0x0400_0243, 0x0686_0000, 0x2_0000),
    (0x0400_0244, 0x0688_0000, 0x1_0000),
    (0x0400_0245, 0x0689_0000, 0x4000),
    (0x0400_0246, 0x0689_4000, 0x4000),
    (0x0400_0248, 0x0689_8000, 0x8000),
    (0x0400_0249, 0x068A_0000, 0x4000),
];

fn fill(script: &mut BusScript, rng: &mut Rng, start: u32, len: u32) {
    for block in (0..len).step_by(512) {
        let kind = rng.below(6);
        for offset in (0..512).step_by(4) {
            let val = rng.next();
            let val = match kind {
                0 => 0,
                1 => val & rng.next() & rng.next(), // sparse
                2 => val & 0x33FF_13FF,             // tile numbers
                3 => val | 0x8000_8000,             // opaque direct colors
                _ => val,
            };
            if val != 0 {
                script.write32(start.wrapping_add(block).wrapping_add(offset), val);
            }
        }
    }
}

fn fill_memory(script: &mut BusScript, rng: &mut Rng) {
    for (cnt, addr, len) in BANKS {
        script.write8(cnt, 0x80);
        fill(script, rng, addr, len);
    }
    for offset in (0..0x800).step_by(4) {
        script.write32(0x0500_0000 | offset, rng.next());
    }
    for offset in (0..0x300).step_by(4) {
        script.write32(HBLANK_TABLE | offset, rng.next());
    }
}

fn oam(script: &mut BusScript, rng: &mut Rng) {
    for offset in (0..0x800).step_by(8) {
        let mut attr = rng.next();
        if rng.one_in(2) {
            attr &= !0x0C00; // no window or bitmap sprite
        }
        if rng.one_in(2) {
            attr = (attr & !0x00FF) | rng.below(192);
        }
        script.write32(0x0700_0000 | offset, attr);
        // The other half is a rotation parameter around 1.0.
        let param = if rng.one_in(8) { rng.next() } else { rng.below(0x300) };
        script.write32(0x0700_0004 | offset, (rng.next() & 0xFFFF) | (param << 16));
    }
}

fn map_vram(script: &mut BusScript, rng: &mut Rng) {
    const COMMON: [[u32; 9]; 5] = [
        [0x83, 0x8B, 0x84, 0x84, 0x83, 0x81, 0x82, 0x81, 0x82],
        [0x83, 0x81, 0x84, 0x80, 0x83, 0x82, 0x85, 0x82, 0x82],
        [0x81, 0x82, 0x80, 0x9B, 0x84, 0x83, 0x8B, 0x81, 0x83],
        [0x81, 0x89, 0x91, 0x99, 0x82, 0x84, 0x8C, 0x82, 0x81],
        [0x80, 0x80, 0x84, 0x84, 0x81, 0x85, 0x83, 0x81, 0x82],
    ];
    let common = rng.pick(&COMMON);
    for ((cnt, ..), common) in BANKS.into_iter().zip(common) {
        let val = if rng.one_in(6) { 0x80 | rng.below(0x20) } else { common };
        script.write8(cnt, val);
    }
}

fn engine(script: &mut BusScript, rng: &mut Rng, base: u32, with_3d: bool) {
    let mut disp_cnt = rng.next() & !0x0003_0080;
    disp_cnt |= if base == 0 { rng.pick(&[1, 1, 1, 1, 1, 2, 3, 0]) << 16 } else { 1 << 16 };
    if rng.one_in(2) {
        disp_cnt &= !0xE000; // no windows
    }
    if rng.one_in(16) {
        disp_cnt |= 0x80;
    }
    if base == 0 && with_3d {
        disp_cnt |= 0x108;
    }
    script.write32(0x0400_0000 | base, disp_cnt);
    for offset in (0x8..0x10).step_by(2) {
        script.write16(0x0400_0000 | base | offset, rng.next());
    }
    for offset in (0x10..0x20).step_by(2) {
        script.write16(0x0400_0000 | base | offset, rng.next());
    }
    for offset in (0x20..0x40).step_by(2) {
        // rotation around 1.0, reference points
        let val = match offset & 0xE {
            0x8 | 0xC => rng.next(),
            0xA | 0xE if rng.one_in(2) => 0,
            _ => rng.around(0x180).cast_unsigned(),
        };
        script.write16(0x0400_0000 | base | offset, val);
    }
    for offset in (0x40..0x54).step_by(2) {
        script.write16(0x0400_0000 | base | offset, rng.next());
    }
    script.write16(0x0400_0054 | base, rng.next() & 0x1F);
    let brightness = if rng.one_in(4) { rng.next() & 0xC01F } else { 0 };
    script.write16(0x0400_006C | base, brightness);
}

fn registers(script: &mut BusScript, rng: &mut Rng, with_3d: bool) {
    engine(script, rng, 0, with_3d);
    engine(script, rng, 0x1000, false);
    let power = rng.pick(&[0x820F, 0x820F, 0x820F, 0x020F, 0x800F, 0x8205, 0x820B]);
    script.write16(0x0400_0304, if with_3d { power | 0xF } else { power });
    if rng.one_in(2) {
        script.write32(0x0400_0064, rng.next() | 0x8000_0000);
    }

    // scroll on each line
    if rng.one_in(2) {
        script.write32(0x0400_00C4, 0);
        script.write32(0x0400_00BC, HBLANK_TABLE);
        script.write32(0x0400_00C0, 0x0400_0010 | (rng.below(2) << 12));
        script.write32(0x0400_00C4, 0x9660_0004);
    }
    // main memory display
    script.write32(0x0400_00D0, 0);
    script.write32(0x0400_00C8, 0x0210_0000);
    script.write32(0x0400_00CC, 0x0400_0068);
    script.write32(0x0400_00D0, 0xA640_0004);
}

/// A display list: command words with the parameters after them.
struct List {
    words: Vec<u32>,
    cmds: Vec<(u8, Vec<u32>)>,
}

impl List {
    fn push(&mut self, cmd: u8, params: &[u32]) {
        self.cmds.push((cmd, params.to_vec()));
    }

    fn pack(&mut self, rng: &mut Rng) {
        let mut cmds = std::mem::take(&mut self.cmds).into_iter().peekable();
        while cmds.peek().is_some() {
            let count = rng.pick(&[1, 1, 2, 3, 4, 4]);
            let group: Vec<_> = cmds.by_ref().take(count).collect();
            let word = group.iter().rev().fold(0, |word, (cmd, _)| (word << 8) | u32::from(*cmd));
            self.words.push(word);
            self.words.extend(group.into_iter().flat_map(|(_, params)| params));
        }
    }
}

/// 1.0 in the 20.12 fixed-point format
const ONE: i32 = 0x1000;

fn matrix(rng: &mut Rng) -> [i32; 12] {
    let mut m = [0; 12];
    for (i, val) in m.iter_mut().enumerate() {
        let unit = i < 9 && i.is_multiple_of(4);
        *val = rng.around(if i < 9 { 0x400 } else { 0x1000 });
        *val = val.wrapping_add(if unit { ONE } else { 0 });
    }
    m
}

fn projection(rng: &mut Rng) -> [i32; 16] {
    let one = if rng.one_in(8) { rng.around(0x3000) } else { ONE };
    if rng.one_in(3) {
        [one, 0, 0, 0, 0, ONE, 0, 0, 0, 0, -0x800, 0, 0, 0, 0, ONE]
    } else {
        // near 0.25, far 16
        [one, 0, 0, 0, 0, 0x1555, 0, 0, 0, 0, -0x1082, -ONE, 0, 0, -0x820, 0]
    }
}

fn params(vals: &[i32]) -> Vec<u32> {
    vals.iter().map(|val| val.cast_unsigned()).collect()
}

fn vertex(list: &mut List, rng: &mut Rng, center: [i32; 3], size: i32) {
    let pos = center.map(|coord| coord.wrapping_add(rng.around(size)).cast_unsigned());
    let [x, y, z] = pos.map(|coord| coord & 0xFFFF);
    match rng.below(8) {
        0 => list.push(0x24, &[((x >> 6) & 0x3FF) | (((y >> 6) & 0x3FF) << 10) | ((z >> 6) << 20)]),
        1 => list.push(0x25, &[x | (y << 16)]),
        2 => list.push(0x26, &[x | (z << 16)]),
        3 => list.push(0x27, &[y | (z << 16)]),
        4 => list.push(0x28, &[rng.next() & 0x0FF3_FCFF]),
        _ => list.push(0x23, &[x | (y << 16), z]),
    }
}

fn attributes(list: &mut List, rng: &mut Rng) {
    if rng.one_in(2) {
        let mut attr = rng.next() & 0x3F1F_F8FF;
        if !rng.one_in(6) {
            attr |= 0xC0; // both sides
        }
        match rng.below(4) {
            0 => {}
            1 => attr = (attr & !0x1F_0000) | 0x10_0000,
            _ => attr |= 0x1F_0000,
        }
        if !rng.one_in(6) {
            attr &= !0x30; // modulation
        }
        list.push(0x29, &[attr]);
    }
    if rng.one_in(2) {
        let mut tex = rng.next();
        if !rng.one_in(3) {
            tex &= !0x0240_0000; // 64x64 or less
        }
        list.push(0x2A, &[tex]);
        list.push(0x2B, &[rng.next() & 0x1FFF]);
    }
    if rng.one_in(8) {
        list.push(0x30, &[rng.next()]);
        list.push(0x31, &[rng.next()]);
        list.push(0x32, &[rng.next()]);
        list.push(0x33, &[rng.next() & 0xC000_7FFF]);
    }
}

fn transform(list: &mut List, rng: &mut Rng) {
    match rng.below(14) {
        0 => list.push(0x11, &[]),
        1 => list.push(0x12, &[rng.around(2).cast_unsigned() & 0x3F]),
        2 => list.push(0x13, &[rng.below(31)]),
        3 => list.push(0x14, &[rng.below(31)]),
        4 => list.push(0x15, &[]),
        5 => list.push(0x17, &params(&matrix(rng))),
        6 => list.push(0x19, &params(&matrix(rng))),
        7 => list.push(0x1A, &params(&matrix(rng)[..9])),
        8 => {
            let scale: [i32; 3] = std::array::from_fn(|_| rng.around(0x400).wrapping_add(ONE));
            list.push(0x1B, &params(&scale));
        }
        9 => {
            let offset: [i32; 3] = std::array::from_fn(|_| rng.around(0x800));
            list.push(0x1C, &params(&offset));
        }
        10 => {
            let m = matrix(rng);
            let column = |i: usize| m[i..].first_chunk::<3>().expect("12 values");
            let [a, b, c, d] = [0, 3, 6, 9].map(column);
            let m: Vec<_> = [(a, 0), (b, 0), (c, 0), (d, ONE)]
                .iter()
                .flat_map(|(col, w)| [col[0], col[1], col[2], *w])
                .collect();
            list.push(rng.pick(&[0x16, 0x18]), &params(&m));
        }
        11 => {
            list.push(0x10, &[3]); // texture matrix
            list.push(0x17, &params(&matrix(rng)));
            list.push(0x10, &[2]);
        }
        12 => list.push(0x10, &[rng.pick(&[1, 2, 2])]),
        _ => {
            list.push(0x70, &[rng.next(), rng.next() & 0x0FFF_0FFF, rng.next() & 0x0FFF_0FFF]);
            list.push(0x71, &[rng.next(), rng.next()]);
            list.push(0x72, &[rng.next()]);
        }
    }
}

fn scene(rng: &mut Rng) -> Vec<u32> {
    let mut list = List { words: Vec::new(), cmds: Vec::new() };
    let viewport = if rng.one_in(4) {
        let (x, y) = (rng.below(128), rng.below(96));
        x | (y << 8) | ((128 | rng.below(128)) << 16) | ((96 | rng.below(96)) << 24)
    } else {
        0xBFFF_0000
    };
    list.push(0x60, &[viewport]);
    list.push(0x10, &[0]);
    list.push(0x16, &params(&projection(rng)));
    list.push(0x10, &[2]);
    list.push(0x15, &[]);
    for light in 0..4_u32 {
        list.push(0x32, &[(rng.next() >> 2) | (light << 30)]);
        list.push(0x33, &[(rng.next() & 0x7FFF) | (light << 30)]);
    }
    if rng.one_in(2) {
        let table: [u32; 32] = std::array::from_fn(|_| rng.next());
        list.push(0x34, &table);
    }

    let polygons = rng.pick(&[4, 40, 150, 400]);
    let size = rng.pick(&[0x300, 0x800, 0x1800]);
    for _ in 0..polygons {
        attributes(&mut list, rng);
        if rng.one_in(6) {
            transform(&mut list, rng);
        }
        if rng.one_in(6) {
            list.push(0x10, &[0]);
            list.push(0x16, &params(&projection(rng)));
            list.push(0x10, &[2]);
            list.push(0x15, &[]);
        }
        let kind = rng.below(4);
        list.push(0x40, &[kind]);
        let vertices = match kind {
            0 => 3,
            1 => 4,
            _ => rng.pick(&[4, 6, 10]),
        };
        let depth = rng.around(0x1800).wrapping_sub(0x2000);
        let center = [rng.around(0x1800), rng.around(0x1800), depth];
        for _ in 0..vertices {
            match rng.below(4) {
                0 => list.push(0x21, &[rng.next() & 0x3FFF_FFFF]),
                1 | 2 => list.push(0x20, &[rng.next() & 0x7FFF]),
                _ => {}
            }
            let (s, t) = (rng.around(0x600), rng.around(0x600));
            list.push(0x22, &[(s.cast_unsigned() & 0xFFFF) | (t.cast_unsigned() << 16)]);
            vertex(&mut list, rng, center, size);
        }
        if rng.one_in(2) {
            list.push(0x41, &[]);
        }
    }
    list.push(0x50, &[rng.below(4)]);
    list.pack(rng);
    list.words
}

fn registers_3d(script: &mut BusScript, rng: &mut Rng) {
    script.write16(0x0400_0060, rng.next() & 0x4FFF);
    for offset in (0x330..0x340).step_by(2) {
        script.write16(0x0400_0000 | offset, rng.next());
    }
    script.write16(0x0400_0340, rng.below(0x20));
    script.write32(0x0400_0350, rng.next() & 0x3F1F_FFFF);
    script.write16(0x0400_0354, if rng.one_in(3) { rng.next() } else { 0x7FFF });
    script.write16(0x0400_0356, rng.next());
    script.write32(0x0400_0358, rng.next());
    script.write16(0x0400_035C, rng.next() & 0x7FFF);
    let mut density = 0_u32;
    for offset in 0..0x20 {
        density = density.wrapping_add(rng.below(8)).min(0x7F);
        script.write8(0x0400_0360 | offset, density);
    }
    for offset in (0..0x40).step_by(2) {
        script.write16(0x0400_0380 | offset, rng.next());
    }
}

fn frame_script(index: u32) -> BusScript {
    let mut script = BusScript::default();
    let rng = &mut Rng::new(index);
    let with_3d = index & 1 != 0;

    script.write16(0x0400_0304, 0x820F);
    fill_memory(&mut script, rng);
    for frame in 0..FRAMES {
        if frame == 0 || rng.one_in(3) {
            map_vram(&mut script, rng);
        }
        registers(&mut script, rng, with_3d);
        if index & 3 == 3 {
            // nothing over the 3D scene
            script.write32(0x0400_0000, 0x1_0108);
            script.write16(0x0400_0010, 0);
            script.write32(0x0400_00C4, 0);
            script.write16(0x0400_0050, 0);
            script.write16(0x0400_006C, 0);
        }
        oam(&mut script, rng);
        if with_3d {
            registers_3d(&mut script, rng);
            script.write32(0x0400_00B8, 0);
            let words = scene(rng);
            for (addr, word) in (LIST..).step_by(4).zip(&words) {
                script.write32(addr, *word);
            }
            script.write32(0x0400_00B0, LIST);
            script.write32(0x0400_00B4, 0x0400_0400);
            script.write32(0x0400_00B8, 0xBC40_0000 | words.len() as u32);
        }
        script.frame();
        for addr in [0x0400_0004, 0x0400_0600, 0x0400_0604, 0x0400_0620, 0x0400_0630] {
            script.read32(addr);
        }
        for offset in (0..0x64).step_by(4) {
            script.read32(0x0400_0640 | offset);
        }
        for offset in (0..0x2_0000).step_by(0x1234) {
            script.read32(0x0680_0000 | offset);
        }
    }
    script.frame();
    script
}

#[test]
fn frames_match_melonds_reference() {
    compare("gpu", 96, include_str!("reference/gpu.txt"), frame_script);
}
