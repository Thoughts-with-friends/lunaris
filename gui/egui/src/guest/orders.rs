//! Carrying out the second console's menu commands, between frames.
//!
//! The UI thread only *queues* a [`Command`]; this runs on the console's own
//! thread at the top of every loop pass, because every core call for this
//! console must happen here. Results come back to the UI as notes
//! ([`Shared::say`]).

use super::*;

/// Perform every command queued since the last pass.
///
/// The queue is emptied under its lock and acted on outside it, so a slow
/// savestate does not block the UI thread from posting the next command.
pub(crate) fn perform_commands(
    emu: &mut Emu,
    shared: &Shared,
    undo: &mut Option<Vec<u8>>,
    stepping: &mut u32,
    host_frame: &AtomicU32,
) -> Outcome {
    let queued: Vec<Command> = match shared.commands.lock() {
        Ok(mut commands) => std::mem::take(&mut *commands),
        Err(_) => return Outcome::Continue,
    };
    for command in queued {
        match command {
            Command::OpenRom(cart) => {
                let Some((_, mp)) = emu.seat.clone() else { continue };
                emu.flush_save();
                match cart.boot(mp) {
                    Ok(mut next) => {
                        next.nds.set_frame_count(host_frame.load(Ordering::Relaxed));
                        *emu = next;
                        *undo = None;
                        *stepping = 0;
                        if let Ok(mut output) = shared.output.lock() {
                            output.opened = Some(cart.rom.clone());
                            output.cart = Some(CartStatus::of(emu));
                        }
                        shared.say(Note::new(K::RomLoaded, &[&cart.rom.display()]));
                    }
                    Err(error) => {
                        shared.say(Note::new(K::RomLoadFailed, &[&cart.rom.display(), &error]))
                    }
                }
            }
            Command::Reset(username) => {
                emu.username = username;
                emu.nds.set_username(&emu.username);
                emu.nds.boot();
                emu.nds.set_frame_count(host_frame.load(Ordering::Relaxed));
                shared.say(Note::new(K::ResetDone, &[]));
            }
            Command::FrameStep => *stepping += 1,
            Command::SaveState(slot, path) => {
                let Some(path) = path.or_else(|| slot.map(|slot| emu.state_path(slot))) else {
                    continue;
                };
                shared.say(match emu.save_state_to(&path) {
                    Ok(bytes) => {
                        let mib = format!("{:.1}", bytes as f64 / (1024.0 * 1024.0));
                        Note::new(K::StateSaved, &[&path.display(), &mib])
                    }
                    Err(error) => Note::new(K::StateSaveFailed, &[&error]),
                });
            }
            Command::LoadState(slot, path) => {
                let Some(path) = path.or_else(|| slot.map(|slot| emu.state_path(slot))) else {
                    continue;
                };
                shared.say(match emu.load_state_from(&path) {
                    Ok(before) => {
                        *undo = before;
                        Note::new(K::StateLoaded, &[&path.display()])
                    }
                    Err(error) => Note::new(K::StateLoadFailed, &[&error]),
                });
            }
            Command::UndoStateLoad => {
                let Some(before) = undo.take() else {
                    shared.say(Note::new(K::NothingToUndo, &[]));
                    continue;
                };
                shared.say(match emu.nds.load_state(&before) {
                    Ok(()) => Note::new(K::StateLoadUndone, &[]),
                    Err(error) => Note::new(K::UndoFailed, &[&error]),
                });
            }
            Command::ImportSave(data) => {
                shared.say(match emu.import_save(&data) {
                    Ok(()) => Note::new(K::GuestSaveImported, &[]),
                    Err(error) => Note::new(K::ImportFailed, &[&error]),
                });
            }
            Command::ExportSave(path) => {
                shared.say(match emu.export_save_to(&path) {
                    Ok(bytes) => Note::new(K::Exported, &[&path.display(), &bytes]),
                    Err(error) => Note::new(K::ExportFailed, &[&error]),
                });
            }
            Command::SetCheats(rom, cheats) => {
                if rom == emu.rom_path {
                    emu.nds.set_cheats(cheats.as_slice());
                }
            }
            Command::FlushSave => emu.flush_save(),
            Command::SetClock(clock) => emu.set_clock(clock),
            Command::SetLid(closed) => emu.nds.set_lid_closed(closed),
            Command::SetBattery(okay) => emu.nds.set_battery_okay(okay),
            Command::Tune(tuning) => {
                emu.nds.set_jit_with(tuning.jit, tuning.fast_memory);
                emu.nds.set_render_settings(melon_core_api::RenderSettings {
                    threaded: tuning.threaded_3d,
                    ..melon_core_api::RenderSettings::default()
                });
            }
            Command::Stop => {
                emu.flush_save();
                finish(shared, Note::new(K::GuestStoppedByUser, &[]));
                return Outcome::Stopped;
            }
        }
    }
    Outcome::Continue
}
