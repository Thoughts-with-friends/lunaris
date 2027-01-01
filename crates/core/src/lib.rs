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
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
pub mod arm_instr_info;
pub mod arm_interpreter;
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
pub mod armjit;
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
mod armjit_memory;
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
mod armjit_register_cache;
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
mod armjit_x64;
pub mod bitfield;
#[cfg(test)]
mod bus_script;
mod cp15;
pub mod crc32;
pub mod debug;
pub mod dma;
mod dma_timings;
pub mod dsi;
pub mod dsi_aes;
pub mod dsi_camera;
pub mod dsi_dsp;
pub mod dsi_i2c;
pub mod dsi_i2s;
pub mod dsi_nand;
pub mod dsi_ndma;
pub mod dsi_nwifi;
pub mod dsi_sd;
pub mod dsi_spi_tsc;
pub mod dsi_tmd;
pub mod dsp_hle;
pub mod fat_storage;
pub mod fifo;
pub mod free_bios;
pub mod gba_cart;
pub mod gpu;
pub mod gpu2d;
#[cfg(feature = "opengl")]
mod gpu2d_opengl;
pub mod gpu2d_soft;
pub mod gpu3d;
#[cfg(feature = "opengl")]
mod gpu3d_compute;
#[cfg(feature = "opengl")]
mod gpu3d_opengl;
pub mod gpu3d_soft;
#[cfg(feature = "opengl")]
pub mod gpu3d_texcache;
mod gpu_color_op;
#[cfg(feature = "opengl")]
pub mod gpu_opengl;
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
#[cfg(feature = "opengl")]
mod opengl_support;
pub mod platform;
pub mod rom_list;
pub mod rtc;
pub mod savestate;
pub mod sha1;
pub mod spi;
pub mod spi_firmware;
pub mod spu;
#[cfg(test)]
mod spu_reference_tests;
pub mod teakra;
pub mod tiny_aes;
pub mod utils;
pub mod wifi;
pub mod wifi_ap;
#[cfg(test)]
mod wifi_reference_tests;
