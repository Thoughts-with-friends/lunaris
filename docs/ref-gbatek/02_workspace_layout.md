# 2. Workspace and Code Layout

Before diving into hardware, it is worth knowing where everything lives.

> The code excerpts and file links of the other chapters come from Lunaris's
> first core, which has been replaced by a port of melonDS. What they say about
> the hardware holds; for the code, use the table below.

---

## 2.1 The crate graph

The rule that shapes the tree: **`crates/core` knows nothing about windows, file
pickers, sockets or audio devices.** It is a state machine with a `run_frame()`
button, and asks for what it needs through the `Platform` trait.

```text
   gui/egui (lunaris.exe)     gui/designer (designer.exe)      programs
        │    │    │                 │     │    │
        │    │    └─ gui/audio ─────┘     │    └── crates/fpga   Slot-2 boards
        │    └─ gui/{melon_lan, remote, rom_library}     │
        ▼                                 ▼              │
   gui/melon_core_api    one console: files, screens, callbacks
        ▼                                                ▼
   crates/core (melon_core)   the DS, structured like melonDS
        ▼
   crates/{blip_buf, fatfs}   the C libraries melonDS uses, ported
```

| Crate            | Path                                        | Role                                                    |
| ---------------- | ------------------------------------------- | ------------------------------------------------------- |
| `melon_core`     | [crates/core/](../../crates/core/)                   | The emulator: CPUs, GPU, SPU, Wi-Fi, cartridges.        |
| `melon_blip_buf` | [crates/blip_buf/](../../crates/blip_buf/)           | Band-limited resampling of the SPU output.              |
| `melon_fatfs`    | [crates/fatfs/](../../crates/fatfs/)                 | FAT volumes for SD card images.                         |
| `ds_fpga`        | [crates/fpga/](../../crates/fpga/)                   | FPGA blocks on the GBA slot (not part of melonDS).      |
| `melon_core_api` | [gui/melon_core_api/](../../gui/melon_core_api/)     | What the front ends use of the core.                    |
| `lunaris`        | [gui/egui/](../../gui/egui/)                         | The front end (`default-members`).                      |
| `designer`       | [gui/designer/](../../gui/designer/)                 | Block-design view and hardware debugger.                |
| `xtask`          | [xtask/src/main.rs](../../xtask/src/main.rs)         | `cargo xtask` build/run dispatcher.                     |

---

## 2.2 Inside `crates/core`

Files carry the names of their melonDS counterparts, so either can be read
beside the other.

| Topic                         | File (`crates/core/src/`)                         | Chapter |
| ----------------------------- | ------------------------------------------------- | ------- |
| The console, its scheduler    | `nds.rs`, `nds_io.rs` (I/O registers)             | 5, 6, 7 |
| CPUs                          | `arm.rs`, `arm_interpreter/`, `cp15.rs`           | 3, 4    |
| DMA                           | `dma.rs`, `dma_timings.rs`                        | 8       |
| Video timing, VRAM, capture   | `gpu.rs`, `gpu_soft.rs`                           | 12      |
| 2D                            | `gpu2d.rs`, `gpu2d_soft.rs`                       | 9       |
| 3D                            | `gpu3d.rs` (geometry), `gpu3d_soft.rs` (raster)   | 10, 11  |
| Sound                         | `spu.rs`, `mic.rs`                                | 13      |
| Cartridges and saves          | `nds_cart.rs`, `nds_cart/`, `gba_cart.rs`         | 14, 15  |
| Firmware, touchscreen, power  | `spi.rs`, `spi_firmware.rs`                       | 16      |
| Clock                         | `rtc.rs`                                          | 17      |
| Wi-Fi                         | `wifi.rs`, `wifi_ap.rs`                           | 18      |
| Savestates                    | `savestate.rs`                                    | 19      |
| Action Replay                 | `ar_engine.rs`, `ar_code.rs`, `ar_database.rs`    | 20      |

Two conventions hold everywhere in `crates/`:

- Integer arithmetic says what happens on overflow: `wrapping_*`, `checked_*` or
  `saturating_*`. Clippy rejects plain operators.
- Log lines go through `crate::logging`, whose macros compile to nothing without
  the `log` feature.

---

## 2.3 Building and running

```text
  cargo run                            →  gui/egui (default-members)
  cargo xtask run   --gui designer     →  gui/designer
  cargo xtask build --release          →  one self-contained lunaris.exe
```

---

[← 1. Building a Nintendo DS Emulator](01_emulator_architecture.md) | [Next: 3. The ARM CPU Cores →](03_arm_cpu.md)
