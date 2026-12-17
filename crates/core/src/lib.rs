// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! Port of the melonDS core (`src/*.cpp`), one module per melonDS source file.
//!
//! ```text
//!   Nds (nds.rs) owns every component
//!    ├─ Armv5, Armv4 ──┐
//!    ├─ Gpu, Rtc, Dma  ├── each keeps an NdsPtr back to its owner, as
//!    └─ ...          ──┘   melonDS's components keep `NDS&`
//! ```
//!
//! The components reach each other through raw pointers for now; accuracy
//! first, ownership later. Integer arithmetic always names its overflow
//! behaviour (`wrapping_*` where melonDS relies on `-fwrapv`).

pub mod ar_code;
pub mod ar_database;
pub mod ar_engine;
pub mod arm;
pub mod arm_interpreter;
pub mod bitfield;
#[cfg(test)]
mod bus_script;
mod cp15;
pub mod crc32;
pub mod dma;
mod dma_timings;
pub mod fat_storage;
pub mod fifo;
pub mod free_bios;
pub mod gba_cart;
pub mod gpu;
pub mod gpu2d;
pub mod gpu2d_soft;
pub mod gpu3d;
pub mod gpu3d_soft;
mod gpu_color_op;
#[cfg(test)]
mod gpu_reference_tests;
pub mod gpu_soft;
mod logging;
pub mod mem;
pub mod mic;
pub mod nds;
pub mod nds_cart;
#[cfg(test)]
mod nds_cart_reference_tests;
pub mod nds_header;
mod nds_io;
pub mod platform;
pub mod rom_list;
pub mod rtc;
pub mod savestate;
pub mod spi;
pub mod spi_firmware;
pub mod spu;
#[cfg(test)]
mod spu_reference_tests;
pub mod utils;
pub mod wifi;
pub mod wifi_ap;
#[cfg(test)]
mod wifi_reference_tests;
