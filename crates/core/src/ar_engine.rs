//! `AREngine.cpp`: runs Action Replay codes.
//!
//! The real one hijacks the ARM7's `VBlank` handler, so the codes run as that
//! interrupt is taken, and access memory as the ARM7.

use crate::{
    ar_code::ArCode,
    logging::{error, warn},
    nds::{Nds, NdsPtr},
};

pub struct ArEngine {
    nds: NdsPtr,
    /// Those not enabled are skipped.
    pub cheats: Vec<ArCode>,
}

/// The state of a running code.
#[derive(Clone, Copy)]
struct State {
    /// Index of the next instruction, two words each.
    pos: usize,
    offset: u32,
    data: u32,
    cond: bool,
    /// The outer conditions, the innermost in bit 0.
    cond_stack: u32,

    loop_start: usize,
    loop_count: u32,
    loop_cond: bool,
    loop_cond_stack: u32,

    // TODO: does anything reset this??
    c5_count: u32,
}

impl State {
    const START: Self = Self {
        pos: 0,
        offset: 0,
        data: 0,
        cond: true,
        cond_stack: 0,
        loop_start: 0,
        loop_count: 0,
        loop_cond: true,
        loop_cond_stack: 0,
        c5_count: 0,
    };

    const fn push_cond(&mut self, cond: bool) {
        self.cond_stack = (self.cond_stack << 1) | self.cond as u32;
        self.cond = cond;
    }

    /// Goes back to the start of the loop, or returns that it is over.
    const fn loop_done(&mut self) -> bool {
        if self.loop_count == 0 {
            return true;
        }
        self.loop_count = self.loop_count.wrapping_sub(1);
        self.pos = self.loop_start;
        false
    }

    /// Passes the instructions occupied by `len` bytes of data.
    const fn skip_data(&mut self, len: u32) {
        self.pos = self.pos.saturating_add(len.div_ceil(8) as usize);
    }

    fn data_op(&mut self, op: u32, b: u32) {
        self.data = match op & 0xFF {
            0x00 => self.data.wrapping_add(b),
            0x01 => self.data | b,
            0x02 => self.data & b,
            0x03 => self.data ^ b,
            0x04 => self.data.checked_shl(b & 0xFF).unwrap_or(0),
            0x05 => self.data.checked_shr(b & 0xFF).unwrap_or(0),
            0x06 => self.data.rotate_right(b & 0x1F),
            0x07 => {
                let shift = (b & 0xFF).min(31);
                self.data.cast_signed().wrapping_shr(shift).cast_unsigned()
            }
            0x08 => self.data.wrapping_mul(b),
            _ => {
                warn!("!! bad AR D4 opcode {op:08X} {b:08X}");
                self.data
            }
        };
    }
}

/// Writes the first `len` bytes of `data` to `addr`.
fn write_data(nds: &mut Nds, data: &[[u32; 2]], addr: u32, len: u32) {
    // TODO: check for bad alignment of dstaddr
    let words = data.as_flattened();
    let words_end = len & !3;
    for (at, word) in (0..words_end).step_by(4).zip(words) {
        nds.arm7_write(addr.wrapping_add(at), *word);
    }
    let rest = words.get((len >> 2) as usize).copied().unwrap_or_default().to_le_bytes();
    for (at, byte) in (words_end..len).zip(rest) {
        nds.arm7_write(addr.wrapping_add(at), byte);
    }
}

fn copy_data(nds: &mut Nds, src: u32, dst: u32, len: u32) {
    // TODO: check for bad alignment of srcaddr/dstaddr
    let words_end = len & !3;
    for at in (0..words_end).step_by(4) {
        let word = nds.arm7_read::<u32>(src.wrapping_add(at));
        nds.arm7_write(dst.wrapping_add(at), word);
    }
    for at in words_end..len {
        let byte = nds.arm7_read::<u8>(src.wrapping_add(at));
        nds.arm7_write(dst.wrapping_add(at), byte);
    }
}

#[expect(clippy::too_many_lines, reason = "one arm per opcode")]
fn run_cheat(nds: &mut Nds, code: &[[u32; 2]]) {
    let mut state = State::START;

    while let Some(&[a, b]) = code.get(state.pos) {
        state.pos = state.pos.wrapping_add(1);
        let op = a >> 24;

        if !state.cond && !matches!(op, 0xC5 | 0xD0..=0xD2) {
            if op & 0xF0 == 0xE0 {
                state.skip_data(b);
            }
            continue;
        }

        let address = a & 0x0FFF_FFFF;
        // of conditions
        let source = if address == 0 { state.offset } else { address };
        let dst = address.wrapping_add(state.offset);
        let indexed = b.wrapping_add(state.offset);
        match op {
            0x00..=0x0F => nds.arm7_write(dst, b),
            0x10..=0x1F => nds.arm7_write(dst, b as u16),
            0x20..=0x2F => nds.arm7_write(dst, b as u8),

            // IF b ? u32[a]
            0x30..=0x6F => {
                let val: u32 = nds.arm7_read(source);
                state.push_cond(match op >> 4 {
                    0x3 => b > val,
                    0x4 => b < val,
                    0x5 => b == val,
                    _ => b != val,
                });
            }

            // IF b.l ? ((~b.h) & u16[a])
            0x70..=0xAF => {
                let val: u16 = nds.arm7_read(source);
                let (val, b) = (val & !((b >> 16) as u16), b as u16);
                state.push_cond(match op >> 4 {
                    0x7 => b > val,
                    0x8 => b < val,
                    0x9 => b == val,
                    _ => b != val,
                });
            }

            // offset = u32[a + offset]
            0xB0..=0xBF => state.offset = nds.arm7_read(dst),

            // FOR 0..b
            0xC0 => {
                state.loop_start = state.pos; // the first opcode after the FOR
                state.loop_count = b;
                state.loop_cond = state.cond; // checkme
                state.loop_cond_stack = state.cond_stack; // (GBAtek is not very clear there)
            }

            // offset = pointer to C4000000 opcode
            0xC4 => {
                // theoretically used for safe storage, by accessing [offset+4]
                // in practice could be used for a self-modifying AR code
                // could be implemented with some hackery, but, does anything even
                // use it??
                error!("AR: !! THE FUCKING C4000000 OPCODE. TELL ARISOTURA.");
                return;
            }

            // count++ / IF (count & b.l) == b.h
            0xC5 => {
                // with weird condition checking, apparently
                // oh well
                state.c5_count = state.c5_count.wrapping_add(1);
                if state.cond {
                    state.push_cond(state.c5_count & b & 0xFFFF == b >> 16);
                }
            }

            // u32[b] = offset
            0xC6 => nds.arm7_write(b, state.offset),

            // ENDIF
            0xD0 => {
                state.cond = state.cond_stack & 0x1 != 0;
                state.cond_stack >>= 1;
            }

            // NEXT
            0xD1 => {
                if state.loop_done() {
                    state.cond = state.loop_cond;
                    state.cond_stack = state.loop_cond_stack;
                }
            }

            // NEXT+FLUSH
            0xD2 => {
                if state.loop_done() {
                    state.offset = 0;
                    state.data = 0;
                    state.cond_stack = 0;
                    state.cond = true;
                }
            }

            0xD3 => state.offset = b,
            0xD4 => state.data_op(a, b),
            0xD5 => state.data = b,

            // [b+offset] = datareg / offset += size
            0xD6 => {
                nds.arm7_write(indexed, state.data);
                state.offset = state.offset.wrapping_add(4);
            }
            0xD7 => {
                nds.arm7_write(indexed, state.data as u16);
                state.offset = state.offset.wrapping_add(2);
            }
            0xD8 => {
                nds.arm7_write(indexed, state.data as u8);
                state.offset = state.offset.wrapping_add(1);
            }

            // datareg = [b+offset]
            0xD9 => state.data = nds.arm7_read(indexed),
            0xDA => state.data = nds.arm7_read::<u16>(indexed).into(),
            0xDB => state.data = nds.arm7_read::<u8>(indexed).into(),

            0xDC => state.offset = indexed,

            // copy b param bytes to address a+offset
            0xE0..=0xEF => {
                write_data(nds, code.get(state.pos..).unwrap_or_default(), dst, b);
                state.skip_data(b);
            }

            // copy b bytes from address offset to address a
            0xF0..=0xFF => copy_data(nds, state.offset, address, b),

            _ => {
                warn!("!! bad AR opcode {a:08X} {b:08X}");
                return;
            }
        }
    }
}

impl ArEngine {
    #[must_use]
    pub const fn new(nds: NdsPtr) -> Self {
        Self { nds, cheats: Vec::new() }
    }

    /// Runs those that are enabled.
    pub fn run_cheats(&mut self) {
        for cheat in self.cheats.iter().filter(|cheat| cheat.enabled) {
            run_cheat(&mut self.nds, cheat.code.as_chunks().0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus_script::{BusScript, Rng, compare};

    const RAM: u32 = 0x0200_0000;

    fn run(nds: &mut Nds, code: &[[u32; 2]]) {
        let code = code.as_flattened().into();
        nds.ar_engine.cheats = vec![ArCode { enabled: true, code, ..ArCode::default() }];
        nds.ar_engine.run_cheats();
    }

    #[test]
    fn conditions_and_pointers() {
        let mut nds = Nds::new_for_test();
        nds.arm7_write(RAM, 5_u32);
        nds.arm7_write(RAM | 0x10, RAM | 0x100);
        run(
            &mut nds,
            &[
                [0x5200_0000, 5], // if it is 5
                [0xB200_0010, 0], // follow the pointer
                [0x1000_0002, 0x1234],
                [0xD200_0000, 0],
                [0x6200_0000, 5], // if not
                [0xE200_0000, 8], // data that looks like code
                [0x0200_0000, 1], //
                [0x0200_0000, 2],
                [0xD000_0000, 0],
            ],
        );
        assert_eq!(nds.arm7_read::<u16>(RAM | 0x102), 0x1234);
        assert_eq!(nds.arm7_read::<u32>(RAM), 5);
    }

    #[test]
    fn loops_fill_memory() {
        let mut nds = Nds::new_for_test();
        run(
            &mut nds,
            &[
                [0xD500_0000, 7],
                [0xC000_0000, 3], // 4 times
                [0xD600_0000, RAM],
                [0xD400_0000, 1],
                [0xD200_0000, 0],
                [0xE200_0020, 7],
                [0x4433_2211, 0x8877_6655],
            ],
        );
        let words = (0..5).map(|i| nds.arm7_read::<u32>(RAM | (i << 2)));
        assert_eq!(words.collect::<Vec<_>>(), [7, 8, 9, 10, 0]);
        assert_eq!(nds.arm7_read::<u32>(RAM | 0x24), 0x77_6655);
    }

    const OPS: [u32; 34] = [
        0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xA0, 0xB0, 0xC0, 0xC5, 0xC6,
        0xD0, 0xD0, 0xD0, 0xD1, 0xD2, 0xD2, 0xD3, 0xD4, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA,
        0xDB, 0xDC, 0xE0, 0xF0,
    ];

    fn random_code(rng: &mut Rng) -> Vec<u32> {
        let mut code = Vec::new();
        // not empty: the original reads before the start of such a code
        for _ in 0..=rng.below(24) {
            let op = rng.pick(&OPS);
            let at = RAM | rng.below(0x400);
            let data_len = if op == 0xE0 { rng.below(12) } else { 0 };
            let a = match op {
                0xD4 => rng.below(9),
                0x00..=0xAF if rng.one_in(6) => 0,
                0xC0..=0xDF => at & 0xFF_FFFF, // no part of the opcode
                _ => at,
            };
            let b = match op {
                0xC0 => rng.below(4),
                0xC5 => 1 | (rng.below(2) << 16),
                0xC6 | 0xD6..=0xDB => at ^ rng.below(16),
                0xD3 => rng.pick(&[0, 4, at]),
                0xD4 => rng.below(0x30),
                0xDC => rng.below(8) << 2,
                0xD5 => rng.next(),
                0xE0 => data_len,
                0xF0 => rng.below(0x20),
                0x30..=0xAF => rng.below(4),
                _ => at ^ (rng.next() & 0xFF),
            };
            code.extend([(op << 24) | a, b]);
            (0..data_len.div_ceil(8) << 1).for_each(|_| code.push(rng.next()));
        }
        code
    }

    fn cheat_script(index: u32) -> BusScript {
        let rng = &mut Rng::new(index);
        let mut script = BusScript::default();
        for _ in 0..40 {
            for at in (0..0x400).step_by(4) {
                let values = [rng.below(4), rng.below(4), RAM | rng.below(0x400), rng.next()];
                script.write32_7(RAM | at, rng.pick(&values));
            }
            script.run_cheat(&random_code(rng));
            for at in (0..0x420).step_by(4) {
                script.read32_7(RAM | at);
            }
        }
        script.audio_frame();
        script
    }

    #[test]
    fn cheats_match_melonds_reference() {
        compare("ar_engine", 64, include_str!("reference/ar_engine.txt"), cheat_script);
    }
}
