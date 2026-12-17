// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! Port of the melonDS core (`src/*.cpp`), one module per melonDS source file.
//!
//! ```text
//!   Nds (nds.rs) owns every component
//!    ├─ Armv5, Armv4 ──┐
//!    ├─ Rtc            ├── each keeps an NdsPtr back to its owner, as
//!    └─ ...          ──┘   melonDS's components keep `NDS&`
//! ```
//!
//! The components reach each other through raw pointers for now; accuracy
//! first, ownership later. Integer arithmetic always names its overflow
//! behaviour (`wrapping_*` where melonDS relies on `-fwrapv`).

pub mod arm;
pub mod arm_interpreter;
mod cp15;
pub mod crc32;
pub mod dma;
mod dma_timings;
pub mod fifo;
mod logging;
pub mod mem;
pub mod nds;
mod nds_io;
pub mod platform;
pub mod rtc;
pub mod savestate;
pub mod utils;
