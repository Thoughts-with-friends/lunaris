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

#### Two consoles on this PC

Launch the second console from **Multiplayer**, then use **File → Open ROM**
in its own window to choose a different game. Both consoles stay on the same
local wireless link. Each reads its own saves, states and cheats. A missing
save starts a new game. Existing files, including copies made by previous
versions, are left in place.

**Settings → General** lets you edit both DS usernames and the LAN player name.
Reset the corresponding console to apply a DS username. The second window
follows the first window's language until you choose a different language in
its **Interface** settings.

#### Remote Desktop

Use the same build on both PCs. Allow **TCP and UDP** on the configured Remote
Desktop port between the two machines. TCP carries encrypted save data. The
video, sound and controls still use UDP. Use a private network or VPN.

1. On the host, open the ROM and select **Multiplayer → Remote Desktop → Host Remote Desktop game**.
2. On the client, set the host address in **Settings → Network**, then select
   **Multiplayer → Remote Desktop → Join Remote Desktop game**.
3. Choose a local save, import a file, or start a new game.
   Both PCs look for matching saves using Recent and the ROM folder. The
   picker also suggests standalone `.sav` files by cartridge title or game
   code and size. Check the edition before selecting a suggested file.
   If you have no save, select **Ask the host for a copy of a save**.
   The host can decline or pick a matching file to share. The client receives
   a separate copy and the original stays on the host.
   Trust the host only if you want it to receive saves on future
   connections. The host runs the game and can read the save you send.
4. Use **File → Import savefile** to restart the streamed console with a file
   from the client. **Export savefile** writes a raw copy to the client.
   Neither action changes the host's first console.
5. To play a different game, select **File → Request a ROM change** on the client.
   A prompt appears at the bottom of the host's first window. The host can
   decline or open a local file picker. After selection, the client saves the
   previous game and selects a save for the new ROM on the same connection.
   The client cannot browse the host's files.
6. When the client leaves, the host returns to waiting for a player. Select
   **Join Remote Desktop game** again to reconnect. To close the room, select
   **End Remote Desktop session** on the host.

The DS wireless connection can end and restart while the room stays open.
During fast motion the host sends JPEG pictures for the affected screen.
Static areas return to RGB565 detail as the tile refresh runs.

The host stamps pictures and sound with one clock, and the client shows each
picture when its sound is heard. The client scales the picture (xBRZ) to 2K at
most, so that it stays smooth. **Multiplayer → Remote Desktop → Network
settings** opens the addresses, frame rate and bit rate limit. The host's frame
rate and bit rate are the ones used. Changes apply during the session, except
the port.

### Remote saves

The client reads and writes the same `.sav` as local play in the configured
save directory (default `instances/instance1/saves/`). Without a matching ROM,
a new save uses the cartridge code. The client remembers the selected path in
`instances/instance1/remote/saves/<game-code>/<ROM-SHA-256>/metadata.json`.
That directory also holds backups. Old standalone remote saves are ignored.
Save changes
are checked every two seconds and synced after two matching snapshots. Wait
for the game to finish saving before disconnecting. A normal disconnect takes
a final snapshot. **Settings → Network → Remote save data** controls syncing,
backup retention (five by default), restore and trusted hosts.

Automatic import uses a single matching save on a trusted host.
Multiple candidates or an interrupted session open the picker. After an interruption, reconnect to the same host to
check for a recovery copy in `instances/instance2/remote/sessions/`.
Keep each PC's `instances/instance1/remote/identity.key` private and stable.
Sharing this file also shares that PC's identity. Losing it can prevent
recovery of an interrupted session. An exported save can be imported manually.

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
