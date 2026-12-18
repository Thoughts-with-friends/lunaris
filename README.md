# Lunaris

<div align="center">
  <a href="https://github.com/Thoughts-with-friends/lunaris/releases">
    <img src="./docs/icons/icon.svg" alt="Lunaris"/>
  </a>

  <!-- Release Badges -->
  <p>
    <a href="https://github.com/Thoughts-with-friends/lunaris/releases/latest">
      <img src="https://img.shields.io/github/v/release/Thoughts-with-friends/lunaris?style=flat-square" alt="Latest Release">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/releases">
      <img src="https://img.shields.io/github/downloads/Thoughts-with-friends/lunaris/total?style=flat-square" alt="Total Downloads">
    </a>
    <!-- <a href="https://github.com/Thoughts-with-friends/lunaris/actions/workflows/release-gui.yaml">
      <img src="https://github.com/Thoughts-with-friends/lunaris/actions/workflows/release-gui.yaml/badge.svg?style=flat-square" alt="Release GUI Status">
    </a> -->
    <a href="https://opensource.org/licenses/GPL-3.0">
      <img src="https://img.shields.io/badge/License-GPLv3-blue.svg?style=flat-square" alt="License: GPL v3">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/stargazers">
      <img src="https://img.shields.io/github/stars/Thoughts-with-friends/lunaris?style=social" alt="GitHub Stars">
    </a>
  </p>

  <!-- Development Badges -->
  <p>
    <a href="https://github.com/Thoughts-with-friends/lunaris/actions/workflows/build-emu.yaml">
      <img src="https://github.com/Thoughts-with-friends/lunaris/actions/workflows/build-emu.yaml/badge.svg?style=flat-square" alt="Build & Test Status">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/issues">
      <img src="https://img.shields.io/github/issues/Thoughts-with-friends/lunaris?style=flat-square" alt="Open Issues">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/pulls">
      <img src="https://img.shields.io/github/issues-pr/Thoughts-with-friends/lunaris?style=flat-square" alt="Open PRs">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/commits/main">
      <img src="https://img.shields.io/github/last-commit/Thoughts-with-friends/lunaris?style=flat-square" alt="Last Commit">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris/graphs/contributors">
      <img src="https://img.shields.io/github/contributors/Thoughts-with-friends/lunaris?style=flat-square" alt="Contributors">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris">
      <img src="https://img.shields.io/github/languages/top/Thoughts-with-friends/lunaris?style=flat-square" alt="Top Language">
    </a>
    <a href="https://github.com/Thoughts-with-friends/lunaris">
      <img src="https://img.shields.io/github/languages/code-size/Thoughts-with-friends/lunaris?style=flat-square" alt="Code Size">
    </a>
  </p>
</div>

A Nintendo DS emulator - Rust-based

The emulation core (`crates/core`) is a port of [melonDS](https://github.com/melonDS-emu/melonDS)
to Rust, including the C libraries it uses. No C or C++ compiler is needed.

## Quick Start

```shell
# The emulator (the dev profile is opt-level 3: full speed without LTO's build time)
cargo run --package lunaris

# With melonDS's JIT recompiler (x86-64; switched on in Emulation > Settings > Emulation)
cargo run --features jit --package lunaris

# The block-design debugger (see gui/designer/README.md)
cargo run --package designer

# The emulator with its locales/ in a folder, as a package ships it (JIT, no console
# window); --release adds LTO and drops the Visual C++ runtime dependency
cargo install-bin ./lunaris
cargo install-bin ./lunaris --release
```

## Crates

```text
 gui/egui       lunaris.exe  ─┐
 gui/designer   designer.exe ─┴─> gui/melon_core_api ──> crates/core ──> crates/{blip_buf, fatfs}
   │                                                          ^
   ├─> gui/{audio, rom_library}                               │
   ├─> gui/{melon_lan, remote}   (egui: LAN, Remote Desktop)  │
   └─> crates/fpga               (designer: Slot-2 boards) ───┘
```

### Multiplayer

Host User:
1. Run the lunaris.exe.
2. The host launches the ROM, then clicks System > Remote Desktop > Host Remote Desktop game.

Client User:
1. Run the lunaris.exe.
2. Config -> WiFi Settings: Select the WiFi network you want to connect to (VPN is also supported).
3. The client clicks System > Remote Desktop > Join Remote Desktop game to connect.

<p align="center">
  <img src="./docs/img/multiplay.png" alt="Multiplay Settings" width="300"/>
  <img src="./docs/img/remote.png" alt="Remote Desktop" width="600"/>
</p>



## How to Design NDS Emulator?

Further details regarding the design of the NDS emulator are summarized in the following document.

[NDS Emulator Development Docs](docs/ref-gbatek/)

## Todo List

- [x] **Phase 0 (100%)**: FreeBIOS Development
- [ ] **Phase 1 (90%)**: Optimization / Debugging
  - [x] **Phase 1-1 (100%)**: Support Controller Input
  - [x] **Phase 1-2 (100%)**: Save Data System (.sav)
  - [x] **Phase 1-3 (100%)**: 2D Graphics
  - [x] **Phase 1-4 (100%)**: 3D Graphics
  - [ ] **Phase 1-5 (70%)**: Loading Any ROM
- [ ] **Phase 2 (80%)**: WiFi / Networking
- [x] **Phase 3 (100%)**: VPN Network support
- [ ] **Phase 4 (0%)**: Performance (CPU/GPU RAM)

## UI Images

<p align="center">
  <img src="./docs/img/ui_kh365.png" alt="Lunaris GUI" width="600"/>
  <img src="./docs/img/ui_sora.png" alt="Lunaris GUI" width="600"/>
  <!-- <img src="./docs/img/ui_pkhg1.png" alt="Lunaris GUI" width="600"/> -->
  <img src="./docs/img/ui_pkhg2.png" alt="Lunaris GUI" width="600"/>
</p>

## CI Tests

Our CI tests are run using [GitHub Actions](https://github.com/Thoughts-with-friends/lunaris/actions).

## References

This project is a modified/extended version based on NDS-Emulator.

- Emulators
  - [NDS Emulator](https://github.com/Ace314159/NDS-Emulator/tree/e7c8a317db7e1d370f90a17637b338782737b528): A Nintendo DS Emulator written in Rust
  - [dust](https://github.com/kelpsyberry/dust): A Nintendo DS emulator written in Rust
  - [CorgiDS](https://github.com/PSI-Rockin/CorgiDS): A dog-themed DS emulator
  - [desmume](https://github.com/TASEmulators/desmume): Nintendo DS emulator written in C and C++
  - [melonDS](https://github.com/melonDS-emu/melonDS): DS emulator high performance, low memory usage (the core here is a port of it)

- Technical Information
  - [Nintendo DS Architecture](https://www.copetti.org/writings/consoles/nintendo-ds/): An overview of the NDS
  - [GBATEK](https://problemkaputt.de/gbatek.htm): GBA / Nintendo DS / DSi / 3DS - Technical Info
  - [GBATEK-md](https://mgba-emu.github.io/gbatek/#dstechnicaldata): GBA / Nintendo DS / DSi / 3DS - Technical Info
  - [BlocksDS](https://blocksds.skylyrac.net/tutorial/): Details on the NDS, focusing on easy-to-understand specifications at the implementation stage
  - [TinyFB.nds](https://imrannazar.com/The-Smallest-NDS-File): The smallest Nintendo DS file
