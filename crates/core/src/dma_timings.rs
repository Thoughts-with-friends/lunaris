//! `DMA_Timings.cpp`: how long DMA units take when main RAM is involved.
//!
//! DMA timings on the DS are normally straightforward, except in one case: when
//! main RAM is involved.
//! Main RAM to main RAM is the easy case: 16c/unit in 16bit mode, 18c/unit in
//! 32bit mode.
//! It gets more complicated when transferring from main RAM to somewhere else, or
//! vice versa: main RAM supports burst accesses, but the rules dictating how long
//! bursts can be are weird and inconsistent. Main RAM also supports parallel
//! memory operations, to some extent.
//! I haven't figured out the full logic behind it, let alone how to emulate it
//! efficiently, so for now we will use these tables.
//!
//! Burst patterns only apply when the main RAM address is incrementing. A fixed
//! or decrementing address results in nonsequential accesses.
//!
//! The GBA slot/wifi timings take into account the sequential timing setting.
//! Timings are such that the nonseq setting only matters for the first access,
//! and minor edge cases (like the last of a 0x20000-byte block).

/// The cycles of each unit in a burst; a zero ends the pattern.
pub type BurstTable = [u8; 256];

/// Expands `(cycles, units)` runs, zero-terminated.
const fn bursts(runs: &[(u8, u8)]) -> BurstTable {
    let mut table = [0; 256];
    let (mut run, mut at) = (0_usize, 0_usize);
    while run < runs.len() {
        let (cycles, units) = runs[run];
        let end = at.wrapping_add(units as usize);
        while at < end {
            table[at] = cycles;
            at = at.wrapping_add(1);
        }
        run = run.wrapping_add(1);
    }
    assert!(at < table.len(), "room for the terminator");
    table
}

pub static READ16: [BurstTable; 3] = [
    // main RAM to regular 16bit or 32bit bus (similar)
    bursts(&[(7, 1), (3, 1), (2, 117), (7, 1), (3, 1), (2, 117), (7, 1), (3, 1)]),
    // main RAM to GBA/wifi, seq=4
    bursts(&[(8, 1), (6, 1), (5, 94)]),
    // main RAM to GBA/wifi, seq=6
    bursts(&[
        (10, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
        (7, 32),
        (12, 1),
        (8, 1),
    ]),
];

pub static READ32: [BurstTable; 4] = [
    // main RAM to regular 16bit bus
    bursts(&[(9, 1), (4, 1), (3, 77), (9, 1)]),
    // main RAM to regular 32bit bus
    bursts(&[(9, 1), (3, 1), (2, 116)]),
    // main RAM to GBA/wifi, seq=4
    bursts(&[
        (14, 1),
        (10, 1),
        (9, 25),
        (13, 1),
        (10, 1),
        (9, 25),
        (13, 1),
        (10, 1),
        (9, 25),
        (13, 1),
        (10, 1),
        (9, 25),
        (13, 1),
        (10, 1),
        (9, 25),
        (13, 1),
    ]),
    // main RAM to GBA/wifi, seq=6
    bursts(&[
        (18, 1),
        (14, 1),
        (13, 17),
        (17, 1),
        (14, 1),
        (13, 17),
        (17, 1),
        (14, 1),
        (13, 17),
        (17, 1),
        (14, 1),
        (13, 17),
        (17, 1),
        (14, 1),
        (13, 17),
        (17, 1),
    ]),
];

pub static WRITE16: [BurstTable; 3] = [
    // regular 16bit or 32bit bus to main RAM (similar)
    bursts(&[(8, 1), (2, 119)]),
    // GBA/wifi to main RAM, seq=4
    bursts(&[(10, 1), (5, 47)]),
    // GBA/wifi to main RAM, seq=6
    bursts(&[(9, 1), (7, 34)]),
];

pub static WRITE32: [BurstTable; 4] = [
    // regular 16bit bus to main RAM
    bursts(&[(9, 1), (4, 59)]),
    // regular 32bit bus to main RAM
    bursts(&[(9, 1), (3, 79)]),
    // GBA/wifi to main RAM, seq=4
    bursts(&[(15, 1), (10, 23)]),
    // GBA/wifi to main RAM, seq=6
    bursts(&[(16, 1), (14, 17)]),
];
