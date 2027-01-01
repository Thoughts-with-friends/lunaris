use super::*;

/// What the front end was told.
#[derive(Default, Clone)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn add(&self, line: String) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(line);
    }
    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Host for Log {
    fn write_save(&self, data: &[u8], writeoffset: u32, writelen: u32) {
        self.add(format!("save {} {writeoffset} {writelen}", data.len()));
    }
    fn signal_stop(&self, reason: i32) {
        self.add(format!("stop {reason}"));
    }
    fn mp_recv_packet(&self, data: &mut [u8], _now: u64, timestamp: &mut u64) -> Option<i32> {
        data[..2].copy_from_slice(&[7, 8]);
        *timestamp = 99;
        Some(2)
    }
    fn mp_recv_host_packet(&self, _: &mut [u8], _now: u64, _: &mut u64) -> Option<i32> {
        Some(-1)
    }
    fn mp_clock(&self, _now: u64) {
        self.add("clock".to_owned());
    }
}

/// Both CPUs loop, the ARM9 counting in r1; outside of the secure area, which
/// would be decrypted.
fn rom() -> Vec<u8> {
    let mut rom = vec![0; 0x1_0000];
    let words = [
        (0x20, 0x8000_u32),
        (0x24, 0x0200_0000),
        (0x28, 0x0200_0000),
        (0x2C, 0x100),
        (0x30, 0x9000),
        (0x34, 0x0238_0000),
        (0x38, 0x0238_0000),
        (0x3C, 0x100),
        (0x8000, 0xE281_1001), // add r1, r1, #1
        (0x8004, 0xEAFF_FFFD), // b 0x02000000
        (0x9000, 0xEAFF_FFFE), // b 0x02380000
    ];
    for (at, val) in words {
        rom[at..][..4].copy_from_slice(&val.to_le_bytes());
    }
    rom
}

fn console(instance_id: u32) -> (Nds, Log) {
    let log = Log::default();
    let Ok(mut nds) = Nds::new(&rom(), None, instance_id, Box::new(log.clone())) else {
        panic!("a valid ROM");
    };
    nds.boot();
    (nds, log)
}

#[test]
fn rejects_what_is_not_a_rom() {
    assert!(matches!(Nds::new(&[0; 0x200], None, 0, Box::new(Log::default())), Err(Error::BadRom)));
}

#[test]
fn a_dsi_boots_the_cart_on_the_free_bios() {
    let system = System::dsi(DsiSetup { dsp_hle: true, ..DsiSetup::default() });
    let Ok(mut nds) = Nds::with_system(&rom(), None, 0, Box::new(Log::default()), &system) else {
        panic!("a DSi needs no files");
    };
    assert!(nds.is_dsi());
    nds.boot();
    for _ in 0..2 {
        assert_eq!(nds.run_frame(), 263);
    }
    assert!(nds.is_running());
}

#[test]
fn only_a_dsi_has_its_battery() {
    let (mut ds, _) = console(0);
    assert_eq!(ds.dsi_battery(), None);
    let system = System::dsi(DsiSetup::default());
    let Ok(mut dsi) = Nds::with_system(&rom(), None, 0, Box::new(Log::default()), &system) else {
        panic!("a DSi needs no files");
    };
    dsi.boot();
    let half = DsiBattery { level: DSI_BATTERY_LEVELS[2], charging: true };
    dsi.set_dsi_battery(half);
    assert_eq!(dsi.dsi_battery(), Some(half));
}

#[test]
fn a_dsi_makes_its_sd_card() {
    let dir = std::env::temp_dir().join(format!("melon_core_api-sd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let image = dir.join("sd.bin");
    let card = SdCard { image: image.clone(), size: 16 << 20, ..SdCard::default() };
    let system = System::dsi(DsiSetup { sd_card: Some(card), ..DsiSetup::default() });
    let made = Nds::with_system(&rom(), None, 0, Box::new(Log::default()), &system);
    assert!(made.is_ok(), "{:?}", made.as_ref().err());
    drop(made);
    let len = std::fs::metadata(&image).map_or(0, |meta| meta.len());
    let _ = std::fs::remove_dir_all(&dir);
    // Formatted, though not grown to its size: only what is written is there.
    assert!(len > 0);
}

#[test]
fn only_homebrew_opens_its_sd_card() {
    let dir = std::env::temp_dir().join(format!("melon_core_api-dldi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let image = dir.join("dldi.bin");
    let card = SdCard { image: image.clone(), size: 16 << 20, ..SdCard::default() };
    let system = System { dldi: Some(card), ..System::DS };
    let retail = Nds::with_system(&rom(), None, 0, Box::new(Log::default()), &system);
    assert!(retail.is_ok());
    drop(retail);
    let untouched = !image.exists();
    let mut homebrew = rom();
    homebrew[0x0C..0x10].copy_from_slice(b"####");
    let made = Nds::with_system(&homebrew, None, 0, Box::new(Log::default()), &system);
    assert!(made.is_ok());
    drop(made);
    let opened = image.exists();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(untouched, "a retail cart has no SD card");
    assert!(opened, "a homebrew cart does");
}

#[test]
fn a_dsi_reports_missing_dumps() {
    let missing = std::path::PathBuf::from("no such bios.bin");
    let dumps =
        DsiDumps { arm9i_bios: missing.clone(), arm7i_bios: missing.clone(), firmware: missing };
    let system = System::dsi(DsiSetup { external: Some(dumps), ..DsiSetup::default() });
    let made = Nds::with_system(&rom(), None, 0, Box::new(Log::default()), &system);
    assert!(matches!(made, Err(Error::System(_))));
}

#[test]
fn runs_frames_on_another_thread() {
    let (mut nds, log) = console(0);
    assert!(nds.framebuffers().is_none());
    let mut nds = std::thread::spawn(move || {
        for _ in 0..2 {
            assert_eq!(nds.run_frame(), 263);
        }
        nds
    })
    .join()
    .unwrap_or_else(|_| panic!("the console's thread failed"));

    assert!(nds.is_running());
    assert_eq!(nds.frame_count(), 2);
    assert_eq!(log.lines(), ["clock"; 2]);
    assert_eq!((nds.pc() & !0xF, nds.arm7_pc() & !0xF), (0x0200_0000, 0x0238_0000));

    let queued = nds.audio_queued();
    assert!((1500..=1620).contains(&queued), "2 frames at 48 kHz, not {queued}");
    let mut samples = vec![0; 100];
    assert_eq!(nds.read_audio(&mut samples), 50);
    assert_eq!(nds.audio_queued(), queued.wrapping_sub(50));

    assert_eq!(nds.main_ram().len(), 4 << 20);
    nds.write32(0x0200_1000, 0x1234_5678);
    assert_eq!(nds.main_ram()[0x1000..0x1004], [0x78, 0x56, 0x34, 0x12]);
    assert_eq!(nds.arm7_read16(0x0200_1002), 0x1234);
}

#[test]
fn each_console_boots_with_its_own_firmware_name() {
    let (mut first, _) = console(0);
    let (mut second, _) = console(1);
    first.set_username("あか");
    second.set_username("Blue");
    first.boot();
    second.boot();
    assert_eq!(first.read16(0x027F_FC86), 0x3042);
    assert_eq!(first.read16(0x027F_FC9A), 2);
    assert_eq!(second.read16(0x027F_FC86), u16::from(b'B'));
    assert_eq!(second.read16(0x027F_FC9A), 4);
}

#[test]
fn keys_are_active_high() {
    let (mut nds, _) = console(0);
    nds.set_keys(keys::A | keys::Y);
    assert_eq!(nds.read16(0x0400_0130), 0x3FE);
    assert_eq!(nds.arm7_read16(0x0400_0136) & 3, 1);
    nds.set_keys(0);
    assert_eq!(nds.read16(0x0400_0130), 0x3FF);
    assert_eq!(nds.arm7_read16(0x0400_0136) & 3, 3);
}

#[test]
fn a_bad_savestate_changes_nothing() {
    let (mut nds, _) = console(0);
    nds.run_frame();
    let (mut state, mut again) = (Vec::new(), Vec::new());
    assert!(nds.save_state(&mut state).is_ok());

    // cut in the middle, with a header that says so
    let mut cut = state[..state.len() >> 1].to_vec();
    let len = cut.len() as u32;
    cut[8..12].copy_from_slice(&len.to_le_bytes());
    for bad in [&cut[..], &state[..100], &[]] {
        assert!(nds.load_state(bad).is_err());
        assert!(nds.save_state(&mut again).is_ok());
        assert!(again == state, "the console changed");
    }

    nds.run_frame();
    assert!(nds.load_state(&state).is_ok());
    assert!(nds.save_state(&mut again).is_ok());
    assert!(again == state, "not the saved state");
}

#[test]
fn every_console_has_its_mac() {
    let macs = [0, 1, 2].map(|id| console(id).0.core().spi.firmware_mem.firmware.mac_address());
    assert_eq!(macs[0], [0x00, 0x09, 0xBF, 0x11, 0x22, 0x33]);
    assert_eq!(macs[1], [0x00, 0x09, 0xBF, 0x12, 0x66, 0x43]);
    assert_eq!(macs[2], [0x00, 0x09, 0xBF, 0x13, 0xAA, 0x53]);
}

#[test]
fn the_core_reaches_the_host() {
    let (mut nds, log) = console(0);
    let platform = &mut nds.core().platform;
    let mut data = [0; 16];
    assert_eq!(platform.mp_recv_packet(&mut data), (2, 99));
    assert_eq!(data[..2], [7, 8]);
    assert_eq!(platform.mp_recv_host_packet(&mut data), None, "the host is gone");
    platform.write_nds_save(&[0; 32], 4, 8);
    nds.core().stop(melon_core::platform::StopReason::PowerOff);
    assert_eq!(log.lines(), ["save 32 4 8", "stop 4"]);
    assert!(!nds.is_running());
    assert_eq!(nds.run_frame(), 0);
}

#[test]
fn the_microphone_hears_noise_on_request() {
    let (mut nds, _) = console(0);
    let mut heard = [1; 64];
    assert_eq!(nds.core().platform.mic_read_input(&mut heard), 64);
    assert_eq!(heard, [0; 64]);
    nds.set_mic_level(100);
    nds.core().platform.mic_read_input(&mut heard);
    assert!(heard.iter().any(|&s| s > 0x2000) && heard.iter().any(|&s| s < -0x2000));
    nds.set_mic_level(10);
    nds.core().platform.mic_read_input(&mut heard);
    assert!(heard.iter().all(|&s| s.unsigned_abs() <= 0x0CCD), "a tenth as loud");
    assert!(heard.iter().any(|&s| s != 0));
}

/// The ROMs `test_roms.json` names (see `test_roms.example.json`), by key.
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
fn test_roms() -> Vec<(String, std::path::PathBuf)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_roms.json");
    let Ok(text) = std::fs::read_to_string(&root) else {
        panic!("no {}; copy test_roms.example.json", root.display());
    };
    // a flat object of strings: "key": "value", JSON-escaped
    let mut strings = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => s.extend(chars.next()),
                c => s.push(c),
            }
        }
        strings.push(s);
    }
    strings.as_chunks::<2>().0.iter().map(|[key, path]| (key.clone(), path.into())).collect()
}

/// Every ROM in `test_roms.json` runs under the JIT as under the interpreter:
/// it keeps running and draws. The frames themselves may differ, the JIT's
/// timing being melonDS's JIT timing; how many do is reported, with the
/// speed.
#[cfg(all(feature = "jit", target_arch = "x86_64"))]
#[test]
#[ignore = "needs the ROMs in test_roms.json"]
fn real_roms_run_under_the_jit() {
    const FRAMES: u32 = 900;
    for (key, path) in test_roms() {
        let Ok(rom) = std::fs::read(&path) else {
            println!("{key}: skipped, not on this machine");
            continue;
        };
        if Nds::new(&rom, None, 0, Box::new(Log::default())).is_err() {
            println!("{key}: skipped, the core refuses it as melonDS does");
            continue;
        }
        let mut frames = Vec::new();
        // The interpreter, the JIT without fast memory, and with it.
        for (jit, fast_memory) in [(false, false), (true, false), (true, true)] {
            let log = Log::default();
            let Ok(mut nds) = Nds::new(&rom, None, 0, Box::new(log)) else {
                panic!("{key}: not a ROM");
            };
            nds.boot();
            assert_eq!(nds.set_jit_with(jit, fast_memory), jit);
            let start = std::time::Instant::now();
            let mut last = Vec::new();
            for _ in 0..FRAMES {
                assert!(nds.run_frame() > 0, "{key}: stopped (jit {jit})");
                if let Some((top, bottom)) = nds.framebuffers() {
                    last = top.iter().chain(bottom).copied().collect();
                }
            }
            let elapsed = start.elapsed();
            println!(
                "{key}: jit {jit}, fast memory {fast_memory}: {:.2} ms/frame",
                elapsed.as_secs_f64() * 1000.0 / f64::from(FRAMES)
            );
            assert!(
                last.iter().any(|&px| px & 0xFF_FFFF != last[0] & 0xFF_FFFF),
                "{key}: a blank screen (jit {jit})"
            );
            frames.push(last);
        }
        let differing = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        println!("{key}: last frame: {} pixels differ", differing(&frames[0], &frames[1]));
        // Fast memory changes how loads and stores are compiled, not their
        // timing, so it has to draw the same.
        assert_eq!(differing(&frames[1], &frames[2]), 0, "{key}: fast memory changed the picture");
    }
}
