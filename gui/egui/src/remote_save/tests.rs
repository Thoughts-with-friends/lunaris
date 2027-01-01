use std::{
    net::TcpListener,
    time::{Duration, Instant},
};

use client::{Command, Event, Source};

use super::*;

pub(super) fn demo() -> Game {
    Game {
        code: "ABCD".into(),
        title: "Test".into(),
        revision: 0,
        rom_sha256: hash(b"rom"),
        size: 512,
        recovery: None,
    }
}

#[test]
fn rejects_path_components_and_distinguishes_revisions() {
    let mut game = demo();
    game.validate().unwrap();
    let dir = game.directory();
    game.rom_sha256 = hash(b"other");
    assert_ne!(game.directory(), dir);
    game.code = "../A".into();
    assert!(game.validate().is_err());
    game = demo();
    game.rom_sha256 = "../".repeat(22);
    assert!(game.validate().is_err());
}

#[test]
fn save_rotation_preserves_current_on_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut meta = Metadata {
        game: demo(),
        save_sha256: String::new(),
        host_key: String::new(),
        last_sync: timestamp(),
        clean_disconnect: false,
        local_path: dir.join("Test.sav"),
    };
    for i in 0..6 {
        let data = vec![i; 512];
        meta.save_sha256 = hash(&data);
        store(dir, &meta, &data, 2, None).unwrap();
    }
    assert_eq!(backups(&dir.join("backups")).unwrap().len(), 2);
    assert!(store(dir, &meta, &[7; 512], 2, None).is_err());
    assert!(store(dir, &meta, &[], 2, None).is_err());
    assert_eq!(fs::read(dir.join("Test.sav")).unwrap(), vec![5; 512]);
}

// Run in a child so the instance resolver never sees the user's live directories.
#[test]
fn remote_save_round_trip() {
    let Some(rom) = std::env::var_os("MELON_TEST_ROM").map(PathBuf::from) else { return };
    let marker = "LUNARIS_SYNC_TEST_CHILD";
    if std::env::var_os(marker).is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "remote_save::tests::remote_save_round_trip", "--nocapture"])
            .env(crate::file::settings::INSTANCES_ENV, tmp.path())
            .env(marker, tmp.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    assert_eq!(
        PathBuf::from(std::env::var_os(marker).unwrap()),
        crate::file::settings::instances_dir()
    );
    let key = remote::control::new_key().unwrap();
    let mut data = Vec::new();
    for round in 0..3 {
        let dir = session_dir().unwrap();
        let mut emu = crate::emu::Emu::boot_with(&rom, Some(&dir), None).unwrap();
        let len = emu.nds.save_memory().len();
        assert!(len > 0);
        let addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let server = remote::control::ControlServer::start_with_key(addr, addr.ip(), key).unwrap();
        let mut host = HostSave::default();
        let mut client = Sync::default();
        client.connect(addr, LocalSaves::default());
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut ready = false;
        let mut done = false;
        while !done {
            assert!(Instant::now() < deadline, "timeout in round {round}");
            if let Some(p) = server.take() {
                let result = host.answer(&mut emu, p.peer, &p.request, false).unwrap();
                p.reply(Ok(result));
            }
            if let Ok(event) = client.rx.as_ref().unwrap().try_recv() {
                match event {
                    Event::Switching | Event::Declined => panic!("unexpected switch"),
                    Event::Choose(game, _, trusted, _, _) => {
                        assert_ne!(round, 1, "clean reconnect should use the previous save");
                        if round == 0 {
                            assert!(!trusted);
                            write(&game.directory().join("save.sav"), &vec![0x11; len]).unwrap();
                            data = vec![0x35; len];
                            let file = root().join("original.sav");
                            write(&file, &data).unwrap();
                            client.send(Command::Start(Source::File(file), true));
                        } else {
                            assert!(trusted && game.recovery.is_some());
                            client.send(Command::Start(Source::Recover, false));
                        }
                    }
                    Event::Ready(_) => {
                        assert!(emu.nds.save_memory() == data);
                        ready = true;
                        if round == 0 {
                            data.fill(0x69);
                            emu.import_save(&data).unwrap();
                        } else if round == 1 {
                            data.fill(0x42);
                            emu.import_save(&data).unwrap();
                            client.reset();
                            done = true;
                        } else {
                            client.send(Command::Finish);
                        }
                    }
                    Event::Saved(_) if ready && round == 0 => {
                        let file = root().join("export.sav");
                        if file.exists() {
                            assert!(fs::read(file).unwrap() == data);
                            client.send(Command::Finish);
                            ready = false;
                        } else {
                            client.send(Command::Export(file));
                        }
                    }
                    Event::Saved(_) => {}
                    Event::Error(e) => panic!("{e}"),
                    Event::End(result) => {
                        result.unwrap();
                        done = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(dir.exists(), round == 1);
        if round == 0 {
            let saves = LocalSaves::default().directory();
            let mut local = crate::emu::Emu::boot_with(&rom, Some(&saves), None).unwrap();
            assert_eq!(local.saves.path.parent(), Some(saves.as_path()));
            assert!(local.nds.save_memory() == data);
            // The next automatic remote import must pick up local progress.
            data.fill(0x77);
            local.import_save(&data).unwrap();
        }
    }
    streamed_guest(&rom, key);
}

// Exercise the real UDP handshake, guest command pump and host-initiated stop.
fn streamed_guest(rom: &Path, key: [u8; 32]) {
    use std::sync::{Arc, atomic::AtomicBool};
    let addr = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let accepting = std::thread::spawn(move || {
        remote::RemoteHost::accept_with_key(addr, Default::default(), &AtomicBool::new(false), key)
            .unwrap()
    });
    let _display = remote::RemoteClient::connect(
        "127.0.0.1:0".parse().unwrap(),
        addr,
        Default::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let host = Arc::new(accepting.join().unwrap());
    let dir = session_dir().unwrap();
    let air = crate::mp::Airwaves::new();
    let guest = crate::guest::Guest::spawn(
        crate::guest::Cart {
            rom: rom.to_owned(),
            save_dir: dir.clone(),
            state_dir: dir.clone(),
            username: "Test".into(),
            system: melon_core_api::System::Ds,
            cheats_enabled: false,
            instance: 2,
        },
        air.client(1),
        0,
        Some(host.clone()),
        // A stalled first console must neither block the stream nor wait for it.
        Some(Arc::new(std::sync::atomic::AtomicU32::new(0))),
    );
    assert!(guest.follower().is_none());
    let mut client = Sync::default();
    client.options.auto_import = false;
    client.connect(addr, LocalSaves::default());
    let deadline = Instant::now() + Duration::from_secs(45);
    #[derive(Debug, PartialEq, Eq)]
    enum Stage {
        Sharing,
        Running,
        DeclineRom,
        AcceptRom,
        Switching,
        Finishing,
    }
    let mut stage = Stage::Sharing;
    let second = std::env::var_os("MELON_TEST_SECOND_ROM").map(PathBuf::from);
    let second_dir = session_dir().unwrap();
    loop {
        assert!(Instant::now() < deadline);
        if guest.frame_count() >= 3 && stage == Stage::Running {
            client.send(Command::RequestRom);
            stage = Stage::DeclineRom;
        }
        {
            use crate::guest::RomSwitch;
            let mut out = guest.output.lock().unwrap();
            if matches!(out.switch, RomSwitch::SaveRequested(_)) {
                assert_eq!(stage, Stage::Sharing);
                out.switch = RomSwitch::SaveSelected(root().join("original.sav"));
            }
            if matches!(out.switch, RomSwitch::Requested) {
                if stage == Stage::DeclineRom {
                    out.switch = RomSwitch::Declined;
                } else {
                    assert_eq!(stage, Stage::AcceptRom);
                    out.switch = RomSwitch::Selected(crate::guest::Cart {
                        rom: second.clone().unwrap_or_else(|| rom.to_owned()),
                        save_dir: second_dir.clone(),
                        state_dir: second_dir.clone(),
                        username: "Guest".into(),
                        system: melon_core_api::System::Ds,
                        cheats_enabled: false,
                        instance: 2,
                    });
                }
            }
        }
        if let Ok(event) = client.rx.as_ref().unwrap().try_recv() {
            match event {
                Event::Declined => {
                    assert_eq!(stage, Stage::DeclineRom);
                    assert!(dir.exists());
                    stage = Stage::AcceptRom;
                    client.send(Command::RequestRom);
                }
                Event::Switching => {
                    assert_eq!(stage, Stage::AcceptRom);
                    stage = Stage::Switching;
                }
                Event::Choose(..) if stage == Stage::Sharing => {
                    client.send(Command::RequestSave(false))
                }
                Event::Choose(..) if stage == Stage::Switching => {
                    client.send(Command::Start(Source::Fresh, false))
                }
                Event::Ready(game) if stage == Stage::Sharing => {
                    stage = Stage::Running;
                    assert_eq!(
                        hash(
                            &fs::read(
                                LocalSaves::default()
                                    .directory()
                                    .join(format!("{}.sav", game.code))
                            )
                            .unwrap()
                        ),
                        hash(&fs::read(root().join("original.sav")).unwrap())
                    );
                }
                Event::Choose(..) => panic!("unexpected save prompt"),
                Event::Ready(game) if stage == Stage::Switching => {
                    assert_eq!(
                        game.rom_sha256,
                        hash(&fs::read(second.as_deref().unwrap_or(rom)).unwrap())
                    );

                    stage = Stage::Finishing;
                    host.request_finish();
                }
                Event::Error(e) => panic!("{e}"),
                Event::End(result) => {
                    result.unwrap();
                    break;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!dir.exists());
    assert!(!second_dir.exists());
    assert_eq!(stage, Stage::Finishing);
}
