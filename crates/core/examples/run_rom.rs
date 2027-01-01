//! Runs a ROM from a direct boot and prints hashes of every frame.
//! `melonds_ref/run_rom.cpp` does the same on the original, so that the two
//! outputs can be compared with `diff`.
//!
//! ```text
//! run_rom <rom> <frames> [<file> <frame>...]     also writes these frames
//! ```
//!
//! With `SAVESTATE_FRAME` set, the state is saved before that frame and loaded
//! back 30 frames later; its hash goes to stderr, and `SAVESTATE_FILE` gets it.
//!
//! The file gets both screens of each as 256x384 pixels of 4 bytes.
//!
//! `CONSOLE=1` runs it on a DSi with the free TWL BIOS and no NAND, as the
//! frontend does without external BIOS files; `DSP_HLE=1` then stands in for
//! the DSP microcodes.

use std::{fs, io::Write};

use melon_core::{
    free_bios,
    nds::Nds,
    nds_cart::{NdsCartArgs, parse_rom},
    platform::NullPlatform,
    savestate::Savestate,
};

fn hash(words: impl Iterator<Item = u32>) -> u64 {
    words.fold(0xCBF2_9CE4_8422_2325, |hash, word| {
        (hash ^ u64::from(word)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Taps the screen and presses A or Start now and then, to get past menus.
fn input(nds: &mut Nds, frame: u32) {
    let keys = match frame.wrapping_rem(120) {
        20..30 => 0xFFE,
        60..70 => 0xFF7,
        _ => 0xFFF,
    };
    nds.set_key_mask(keys);
    if matches!(frame.wrapping_rem(120), 90..100) {
        nds.touch_screen(128, 96);
    } else {
        nds.release_screen();
    }
}

fn save_state(nds: &mut Nds) -> Result<Vec<u8>, &'static str> {
    let mut file = Savestate::new_saving();
    nds.do_savestate(&mut file);
    let state = file.finish().ok_or("cannot save the state")?;
    eprintln!("state: {} bytes, {:016X}", state.len(), hash(state.iter().copied().map(u32::from)));
    Ok(state)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [rom, frames, dump @ ..] = &args[..] else {
        return Err("run_rom <rom> <frames> [<file> <frame>...]".into());
    };
    let frames: u32 = frames.parse()?;
    let mut file = dump.first().map(fs::File::create).transpose()?;
    let wanted: Vec<u32> =
        dump.iter().skip(1).map(|frame| frame.parse()).collect::<Result<_, _>>()?;

    let console: u32 =
        std::env::var("CONSOLE").ok().map(|console| console.parse()).transpose()?.unwrap_or(0);
    let mut nds = Nds::new(console, Box::new(NullPlatform));
    if console == 1 {
        nds.set_arm9i_bios(&free_bios::TWL_ARM9);
        nds.set_arm7i_bios(&free_bios::TWL_ARM7);
        nds.set_dsp_hle(std::env::var("DSP_HLE").is_ok_and(|hle| hle == "1"));
    }
    nds.set_nds_cart(Some(parse_rom(fs::read(rom)?, NdsCartArgs::default())?));
    nds.reset();
    nds.setup_direct_boot("rom.nds");
    nds.start();

    let state_frame: Option<u32> =
        std::env::var("SAVESTATE_FRAME").ok().map(|frame| frame.parse()).transpose()?;
    let mut state = Vec::new();

    let start = std::time::Instant::now();
    for frame in 0..frames {
        if state_frame == Some(frame) {
            state = save_state(&mut nds)?;
            if let Ok(path) = std::env::var("SAVESTATE_FILE") {
                fs::write(path, &state)?;
            }
        } else if state_frame == frame.checked_sub(30)
            && state_frame.is_some()
            && !nds.do_savestate(&mut Savestate::new_loading(std::mem::take(&mut state)))
        {
            return Err("cannot load the state".into());
        }
        input(&mut nds, frame);
        nds.run_frame();

        let screens = nds.gpu.framebuffers().ok_or("no picture")?;
        let picture = hash(screens.iter().flat_map(|screen| screen.iter().copied()));
        if let Some(file) = &mut file
            && wanted.contains(&frame)
        {
            let pixels = screens.iter().flat_map(|screen| screen.iter());
            let bytes: Vec<u8> = pixels.flat_map(|pixel| pixel.to_le_bytes()).collect();
            file.write_all(&bytes)?;
        }

        let mut samples = [0; 2 * 2048];
        let count = nds.spu.read_output(&mut samples);
        let samples = samples.as_chunks::<2>().0[..count].as_flattened();
        let sound = hash(samples.iter().map(|sample| u32::from(sample.cast_unsigned())));
        println!(
            "{frame} {picture:016X} {sound:016X} {} {} {:08X} {:08X}",
            nds.arm9_timestamp,
            nds.arm7_timestamp,
            nds.pc(0),
            nds.pc(1)
        );
    }
    eprintln!("{:.3} ms/frame", start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames));
    Ok(())
}
