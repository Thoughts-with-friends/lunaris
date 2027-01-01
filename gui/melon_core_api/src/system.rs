//! Which console to be, the files a DSi starts from, and the SD card of a
//! homebrew cart: what melonDS's `EmuInstance::updateConsole` and `loadROM`
//! read from its `Emu.ConsoleType`, `DSi.*` and `DLDI.*` settings.

use std::{
    fs::File,
    path::{Path, PathBuf},
};

use melon_core::{
    debug::GdbArgs,
    dsi::DSI_BIOS_SIZE,
    dsi_nand::{DsiFirmwareSystemSettings, DsiKey, NandImage, NandMount},
    fat_storage::{FatStorage, FatStorageArgs, utc_fat_time},
    free_bios,
    nds::Nds as Core,
    nds_header::NdsHeader,
    spi_firmware::Firmware,
};

use crate::Error;

/// The console to emulate.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct System {
    /// A DSi, set up so; `None` is a DS.
    pub dsi: Option<Box<DsiSetup>>,
    /// melonDS's `DLDI` settings: the SD card a homebrew cart gets, or an R4.
    pub dldi: Option<SdCard>,
    /// melonDS's `GDBArgs`: the CPUs' GDB stubs, which the JIT turns off.
    pub gdb: Option<GdbArgs>,
}

impl System {
    /// A DS, with no SD card for homebrew.
    pub const DS: Self = Self { dsi: None, dldi: None, gdb: None };

    /// A DSi set up so.
    pub fn dsi(setup: DsiSetup) -> Self {
        Self { dsi: Some(Box::new(setup)), dldi: None, gdb: None }
    }

    /// melonDS's `ConsoleType`: 0 for a DS, 1 for a DSi.
    pub const fn console_type(&self) -> u32 {
        if self.dsi.is_some() { 1 } else { 0 }
    }

    /// The SD card for `rom`'s cart: only homebrew and the R4 take one, and
    /// the image is only opened for them, as melonDS's `CartSD` does.
    pub(crate) fn dldi_for(
        &self,
        rom: &[u8],
    ) -> Result<Option<Box<dyn melon_core::nds_cart::sd::SdCard>>, Error> {
        let Some(card) = &self.dldi else { return Ok(None) };
        if rom.len() < 0x1000 {
            return Ok(None);
        }
        let header = NdsHeader::new(rom);
        let title = header.game_title();
        let r4 = title.first() == Some(&0)
            && title[1..].starts_with(b"SD/TF-NDS")
            && header.game_code().to_le_bytes() == *b"ASMA";
        if !header.is_homebrew() && !r4 {
            return Ok(None);
        }
        Ok(Some(Box::new(open_sd_card(card, "DLDI SD card")?)))
    }
}

/// What a DSi starts from. Without a NAND it boots the cart directly, as
/// melonDS does.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DsiSetup {
    /// `DSi.ExternalBIOSEnable`: dumps in place of the free BIOS and the
    /// generated firmware.
    pub external: Option<DsiDumps>,
    /// `DSi.NANDPath`. Its key is in the ARM7i BIOS, so it only opens with a
    /// dumped one.
    pub nand: Option<PathBuf>,
    /// `DSi.SD`, when enabled.
    pub sd_card: Option<SdCard>,
    /// `DSi.DSP.HLE`: stand-ins for the SDK's DSP microcodes, in place of the
    /// emulated DSP.
    pub dsp_hle: bool,
}

/// The files of `DSi.BIOS9Path`, `DSi.BIOS7Path` and `DSi.FirmwarePath`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DsiDumps {
    pub arm9i_bios: PathBuf,
    pub arm7i_bios: PathBuf,
    pub firmware: PathBuf,
}

/// An SD card image, melonDS's `FATStorageArgs`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SdCard {
    /// Made, and formatted, if it is not there.
    pub image: PathBuf,
    /// In bytes, or 0 to go by the image, or by the folder for a new one.
    pub size: u64,
    pub read_only: bool,
    /// A directory whose files are copied in at boot and back out when the
    /// console goes.
    pub folder: Option<PathBuf>,
}

/// Where the ARM7i BIOS keeps the key of the NAND's encryption.
const NAND_KEY: usize = 0x8308;

fn read(path: &Path, what: &str) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|e| Error::System(format!("{what} {}: {e}", path.display())))
}

/// `EmuInstance::loadDSiARM9BIOS` and `loadDSiARM7BIOS`.
fn read_bios(path: &Path, what: &str) -> Result<Box<[u8; DSI_BIOS_SIZE]>, Error> {
    let data = read(path, what)?;
    let bios: Option<Box<[u8; DSI_BIOS_SIZE]>> = data.into_boxed_slice().try_into().ok();
    bios.ok_or_else(|| {
        Error::System(format!("{what} {} is not {DSI_BIOS_SIZE} bytes", path.display()))
    })
}

/// Sets up `core`, a new DSi, as `setup` asks.
pub(crate) fn install_dsi(core: &mut Core, setup: &DsiSetup) -> Result<(), Error> {
    let (arm9i, arm7i) = match &setup.external {
        Some(dumps) => (
            read_bios(&dumps.arm9i_bios, "ARM9i BIOS")?,
            read_bios(&dumps.arm7i_bios, "ARM7i BIOS")?,
        ),
        None => (Box::new(free_bios::TWL_ARM9), Box::new(free_bios::TWL_ARM7)),
    };
    if let Some(dumps) = &setup.external {
        let firmware = read(&dumps.firmware, "DSi firmware")?;
        core.spi.firmware_mem.firmware = Firmware::from_bytes(&firmware);
    }
    core.set_arm9i_bios(&arm9i);
    core.set_arm7i_bios(&arm7i);
    let nand = match &setup.nand {
        Some(path) => Some(load_nand(path, &arm7i)?),
        None => None,
    };
    core.sdmmc.set_nand(nand);
    let sd_card = match &setup.sd_card {
        Some(card) => Some(open_sd_card(card, "DSi SD card")?),
        None => None,
    };
    core.sdmmc.set_sd_card(sd_card);
    core.set_dsp_hle(setup.dsp_hle);
    Ok(())
}

/// `EmuInstance::loadSDCard`.
fn open_sd_card(card: &SdCard, what: &str) -> Result<FatStorage, Error> {
    FatStorage::new(FatStorageArgs {
        filename: card.image.clone(),
        size: card.size,
        read_only: card.read_only,
        source_dir: card.folder.clone(),
        clock: utc_fat_time,
    })
    .map_err(|e| Error::System(format!("{what} {}: {e}", card.image.display())))
}

/// `EmuInstance::loadNAND`, with the touch screen calibrated the way the
/// emulated one reports.
fn load_nand(path: &Path, arm7i_bios: &[u8; DSI_BIOS_SIZE]) -> Result<NandImage, Error> {
    let file = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| Error::System(format!("DSi NAND {}: {e}", path.display())))?;
    let key: &DsiKey = arm7i_bios[NAND_KEY..].first_chunk().ok_or(Error::Nand)?;
    let mut image = NandImage::new(file, key).ok_or(Error::Nand)?;
    edit_user_data(&mut image, |settings| {
        let mut calibration = [0; 12];
        calibration[6..8].copy_from_slice(&(255_u16 << 4).to_le_bytes());
        calibration[8..10].copy_from_slice(&(191_u16 << 4).to_le_bytes());
        calibration[10] = 255;
        calibration[11] = 191;
        settings.set_touch_calibration(&calibration);
    })?;
    Ok(image)
}

/// Changes the NAND's user settings and writes them back with their hash.
pub(crate) fn edit_user_data(
    image: &mut NandImage,
    edit: impl FnOnce(&mut DsiFirmwareSystemSettings),
) -> Result<(), Error> {
    let mut mount = NandMount::new(image).ok_or(Error::Nand)?;
    let mut settings = DsiFirmwareSystemSettings::default();
    if !mount.read_user_data(&mut settings) {
        return Err(Error::Nand);
    }
    edit(&mut settings);
    settings.update_hash();
    if mount.apply_user_data(&settings) { Ok(()) } else { Err(Error::Nand) }
}
