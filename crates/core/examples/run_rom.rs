//! Runs a ROM from a direct boot and prints hashes of every frame.
//! `melonds_ref/run_rom.cpp` does the same on the original, so that the two
//! outputs can be compared with `diff`.
//!
//! ```text
//! run_rom <rom> <frames> [<file> <frame>...]     also writes these frames
//! ```
//!
//! The file gets both screens of each as 256x384 pixels of 4 bytes.

use std::{fs, io::Write};

use melon_core::{
    nds::Nds,
    nds_cart::{NdsCartArgs, parse_rom},
    platform::NullPlatform,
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [rom, frames, dump @ ..] = &args[..] else {
        return Err("run_rom <rom> <frames> [<file> <frame>...]".into());
    };
    let frames: u32 = frames.parse()?;
    let mut file = dump.first().map(fs::File::create).transpose()?;
    let wanted: Vec<u32> =
        dump.iter().skip(1).map(|frame| frame.parse()).collect::<Result<_, _>>()?;

    let mut nds = Nds::new(0, Box::new(NullPlatform));
    nds.set_nds_cart(Some(parse_rom(fs::read(rom)?, NdsCartArgs::default())?));
    nds.reset();
    nds.setup_direct_boot("rom.nds");
    nds.start();

    let start = std::time::Instant::now();
    for frame in 0..frames {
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
