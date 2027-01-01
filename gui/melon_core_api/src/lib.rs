//! What the front ends use of `melon_core`, the Rust port of melonDS: one
//! console with the files, screens and callbacks around it.
//!
//! ```text
//!   front end ── Nds / Host / keys / Cheat ... ──┐   gui/egui, gui/designer,
//!                                                v   gui/melon_lan
//!   this crate:  Nds    ──> melon_core::Nds
//!                Bridge <── melon_core::Platform (saves, stop, Wi-Fi, mic)
//!                  └──> Host, the front end's callbacks
//! ```
//!
//! OpenGL draws in the front end's context: [`gl_load`] hands it over on the
//! thread it is current on, and the console has to run there while it uses
//! that renderer. The compute renderer needs compute shaders on top
//! ([`gl_supports_compute`]); without them the front end greys it out, and
//! asking for it anyway gets the regular OpenGL renderer.

use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU8, Ordering},
    },
};

use glow::HasContext;
use melon_core::{
    ar_code::ArCode,
    gpu::RendererSettings,
    gpu_opengl::GlRenderer,
    nds::Nds as Core,
    nds_cart::{NdsCartArgs, parse_rom},
    platform::DateTime,
    savestate::Savestate,
    spi_firmware::header,
};

mod aac;
mod bridge;
mod clock;
mod system;
use bridge::Bridge;
pub use clock::utc_now;
pub use melon_core::{
    debug::GdbArgs,
    spi_firmware::{DEFAULT_USERNAME, nickname_prefix},
};
pub use system::{DsiDumps, DsiSetup, SdCard, System};

/// Which back end this is.
pub const BACKEND: &str = "melon_core";

/// Key bits for [`Nds::set_keys`] (active-high).
pub mod keys {
    pub const A: u32 = 1 << 0;
    pub const B: u32 = 1 << 1;
    pub const SELECT: u32 = 1 << 2;
    pub const START: u32 = 1 << 3;
    pub const RIGHT: u32 = 1 << 4;
    pub const LEFT: u32 = 1 << 5;
    pub const UP: u32 = 1 << 6;
    pub const DOWN: u32 = 1 << 7;
    pub const R: u32 = 1 << 8;
    pub const L: u32 = 1 << 9;
    pub const X: u32 = 1 << 10;
    pub const Y: u32 = 1 << 11;
}

pub const SCREEN_WIDTH: usize = 256;
pub const SCREEN_HEIGHT: usize = 192;

/// What the console calls back into : save writes,
/// stop, and the local-multiplayer medium. Every method has a default.
#[allow(unused_variables)]
pub trait Host: Send {
    fn write_save(&self, data: &[u8], writeoffset: u32, writelen: u32) {}
    fn signal_stop(&self, reason: i32) {}

    fn mp_begin(&self) {}
    fn mp_end(&self) {}
    fn mp_send_packet(&self, data: &[u8], timestamp: u64) -> i32 {
        data.len() as i32
    }
    fn mp_recv_packet(&self, data: &mut [u8], now: u64, timestamp: &mut u64) -> Option<i32> {
        Some(0)
    }
    fn mp_send_cmd(&self, data: &[u8], timestamp: u64) -> i32 {
        data.len() as i32
    }
    fn mp_send_reply(&self, data: &[u8], timestamp: u64, aid: u16) -> i32 {
        data.len() as i32
    }
    fn mp_send_ack(&self, data: &[u8], timestamp: u64) -> i32 {
        data.len() as i32
    }
    fn mp_recv_host_packet(&self, data: &mut [u8], now: u64, timestamp: &mut u64) -> Option<i32> {
        None
    }
    fn mp_recv_replies(&self, data: &mut [u8], now: u64, timestamp: u64, aidmask: u16) -> u16 {
        0
    }
    fn mp_clock(&self, now: u64) {}
}

/// One Action Replay code.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Cheat {
    pub name: String,
    pub code: Vec<u32>,
    pub enabled: bool,
}

/// The DSi's battery, as its power chip (BPTWL) reports it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DsiBattery {
    /// 0 to 15; melonDS's dialog offers [`DSI_BATTERY_LEVELS`].
    pub level: u8,
    pub charging: bool,
}

/// `DSi_BPTWL`'s almost empty, low, half, three quarters and full.
pub const DSI_BATTERY_LEVELS: [u8; 5] = [0x1, 0x3, 0x7, 0xB, 0xF];

/// Rasteriser choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Renderer {
    #[default]
    Software,
    OpenGl,
    Compute,
}

impl Renderer {
    pub const fn is_gl(self) -> bool {
        matches!(self, Self::OpenGl | Self::Compute)
    }
}

/// Video settings (melonds `RenderSettings`). `threaded` moves the software
/// 3D rasteriser to a thread of its own; `scale` and `better_polygons` are for
/// OpenGL.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RenderSettings {
    pub renderer: Renderer,
    pub scale: u32,
    pub threaded: bool,
    pub hires_coordinates: bool,
    pub better_polygons: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            renderer: Renderer::Software,
            scale: 1,
            threaded: false,
            hires_coordinates: false,
            better_polygons: false,
        }
    }
}

/// Where the OpenGL renderer left its picture: an array texture with the top
/// screen as layer 0, the bottom as layer 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GlOutput {
    pub texture: u32,
    pub width: u32,
    pub height: u32,
}

/// OpenGL 3.2 for `glFramebufferTexture`; the shaders are GLSL 1.40.
const GL_VERSION: (u32, u32) = (3, 2);

thread_local! {
    /// The context consoles on this thread draw in with OpenGL.
    static GL: RefCell<Option<Arc<glow::Context>>> = const { RefCell::new(None) };
}

fn gl() -> Option<Arc<glow::Context>> {
    GL.with_borrow(Clone::clone)
}

/// Makes the OpenGL renderer draw in `gl`, which has to be current on this
/// thread from now on whenever a console with that renderer runs. Returns
/// whether the context is new enough.
pub fn gl_load(gl: Arc<glow::Context>) -> bool {
    let version = gl.version();
    let ok = (version.major, version.minor) >= GL_VERSION && !version.is_embedded;
    GL.set(ok.then_some(gl));
    ok
}

/// Whether the context of [`gl_load`] runs the compute renderer, which needs
/// OpenGL 4.3 (or a driver that offers its compute shaders as an extension).
pub fn gl_supports_compute() -> bool {
    gl().is_some_and(|gl| {
        let version = gl.version();
        (version.major, version.minor) >= (4, 3)
            || gl.supported_extensions().contains("GL_ARB_compute_shader")
    })
}

/// What the context of [`gl_load`] is.
pub fn gl_info() -> Option<String> {
    let gl = gl()?;
    let info = unsafe {
        let renderer = gl.get_parameter_string(glow::RENDERER);
        let version = gl.get_parameter_string(glow::VERSION);
        format!("{renderer}, {version}")
    };
    Some(info)
}

#[derive(Debug)]
pub enum Error {
    BadRom,
    Savestate,
    /// A file a DSi starts from could not be read.
    System(String),
    /// The DSi NAND could not be opened with the ARM7i BIOS's key.
    Nand,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadRom => "cart rejected (not a parseable NDS ROM)",
            Self::Savestate => "savestate failed",
            Self::System(reason) => reason.as_str(),
            Self::Nand => "the DSi NAND cannot be read (it needs the dumped ARM7i BIOS)",
        })
    }
}

impl std::error::Error for Error {}

/// The host, shared by the core's callbacks and [`Nds::run_frame`].
type SharedHost = Arc<Mutex<Box<dyn Host>>>;

fn lock(host: &SharedHost) -> MutexGuard<'_, Box<dyn Host>> {
    host.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The MAC address of console `instance_id`, made unique the way melonDS's
/// front end does.
const fn instance_mac(mut mac: [u8; 6], instance_id: u32) -> [u8; 6] {
    let id = instance_id as u8;
    mac[3] = mac[3].wrapping_add(id);
    mac[4] = mac[4].wrapping_add(id.wrapping_mul(0x44));
    mac[5] = mac[5].wrapping_add(id.wrapping_mul(0x10));
    mac
}

/// Whether this build has melonDS's JIT recompiler: the `jit` feature, on
/// x86-64.
pub const JIT_AVAILABLE: bool = cfg!(all(feature = "jit", target_arch = "x86_64"));

/// One emulated DS (melonds `Nds`) on the ported core.
pub struct Nds {
    core: Box<Core>,
    host: SharedHost,
    mic_level: Arc<AtomicU8>,
    top: Vec<u32>,
    bottom: Vec<u32>,
    have_frame: bool,
    /// `set_render`: whether the framebuffers are updated at all.
    render: bool,
    /// `set_displayed_screens`: bit 0 top, bit 1 bottom.
    screens: u8,
    renderer: Renderer,
}

// SAFETY: the pointers in the core only lead back into its own box, which moves
// along without changing its address; its callbacks (`Bridge`) and its
// cartridge, made in `new`, share nothing with another thread but what is
// behind locks and atomics.
#[allow(clippy::non_send_fields_in_send_ty)]
unsafe impl Send for Nds {}

impl Nds {
    /// A console with `rom` in the slot and `save` in its save chip.
    /// `instance_id` makes the Wi-Fi MAC unique for a linked pair.
    ///
    /// # Errors
    ///
    /// [`Error::BadRom`] when `rom` is not a cartridge's.
    pub fn new(
        rom: &[u8],
        save: Option<&[u8]>,
        instance_id: u32,
        host: Box<dyn Host>,
    ) -> Result<Self, Error> {
        Self::with_system(rom, save, instance_id, host, &System::DS)
    }

    /// [`Self::new`] as the console `system` asks for.
    ///
    /// # Errors
    ///
    /// [`Error::BadRom`] when `rom` is not a cartridge's; [`Error::System`] or
    /// [`Error::Nand`] when a file the DSi starts from is missing or wrong.
    pub fn with_system(
        rom: &[u8],
        save: Option<&[u8]>,
        instance_id: u32,
        host: Box<dyn Host>,
        system: &System,
    ) -> Result<Self, Error> {
        let args = NdsCartArgs { sd_card: system.dldi_for(rom)?, ..NdsCartArgs::default() };
        let cart = parse_rom(rom.to_vec(), args).map_err(|_| Error::BadRom)?;
        let mut nds = Self::console(instance_id, host, system)?;
        nds.core.set_nds_cart(Some(cart));
        nds.core.set_nds_save(save.unwrap_or_default());
        Ok(nds)
    }

    /// A DS with nothing in the slot.
    pub fn without_cart(instance_id: u32, host: Box<dyn Host>) -> Self {
        match Self::console(instance_id, host, &System::DS) {
            Ok(nds) => nds,
            Err(_) => unreachable!("a DS needs no files"),
        }
    }

    fn console(instance_id: u32, host: Box<dyn Host>, system: &System) -> Result<Self, Error> {
        let host = Arc::new(Mutex::new(host));
        let mic_level = Arc::new(AtomicU8::new(0));
        let bridge = Bridge::new(Arc::clone(&host), Arc::clone(&mic_level));
        let mut core = Core::new(system.console_type(), Box::new(bridge));
        if let Some(setup) = &system.dsi {
            system::install_dsi(&mut core, setup)?;
        }
        core.set_gdb_args(system.gdb);

        let firmware = &mut core.spi.firmware_mem.firmware;
        let mac = instance_mac(firmware.mac_address(), instance_id);
        firmware.header_mut()[header::MAC_ADDRESS..][..6].copy_from_slice(&mac);
        firmware.update_checksums();

        Ok(Self {
            core,
            host,
            mic_level,
            top: vec![0; SCREEN_WIDTH.wrapping_mul(SCREEN_HEIGHT)],
            bottom: vec![0; SCREEN_WIDTH.wrapping_mul(SCREEN_HEIGHT)],
            have_frame: false,
            render: true,
            screens: 3,
            renderer: Renderer::Software,
        })
    }

    /// Whether this is a DSi.
    pub const fn is_dsi(&self) -> bool {
        self.core.console_type == 1
    }

    /// The core itself, for what the melonds API does not cover.
    pub fn core(&mut self) -> &mut Core {
        &mut self.core
    }

    /// Set the DS profile name before the next direct boot; on a DSi with a
    /// NAND, also its own settings' nickname, as melonDS's
    /// `Firmware.OverrideSettings` does.
    pub fn set_username(&mut self, name: &str) {
        self.core.spi.firmware_mem.firmware.set_username(name);
        if let Some(image) = self.core.sdmmc.nand_mut() {
            let name = if name.trim().is_empty() { DEFAULT_USERNAME } else { name };
            let nickname: String = name.chars().take(10).collect();
            // A NAND that mounted once mounts again; if not, it keeps its name.
            let _ = system::edit_user_data(image, |settings| settings.set_nickname(&nickname));
        }
    }

    /// Reset and direct-boot into the cart (keeping the save memory).
    pub fn boot(&mut self) {
        self.core.reset();
        self.core.setup_direct_boot("rom.nds");
        self.core.start();
        self.have_frame = false;
    }

    /// Runs one video frame; returns the number of scanlines (263).
    pub fn run_frame(&mut self) -> u32 {
        if !self.core.is_running() {
            return 0;
        }
        // The other consoles only wait for one that shows it is running.
        lock(&self.host).mp_clock(self.core.wifi.us_timestamp());

        let lines = self.core.run_frame();
        if self.renderer.is_gl()
            && let Some(gl) = gl()
        {
            GlRenderer::unbind(&gl);
        }

        // The core always renders (display capture depends on it); what is
        // not wanted is just not copied out.
        if self.render
            && let Some([top, bottom]) = self.core.gpu.framebuffers()
        {
            if self.screens & 1 != 0 {
                self.top.copy_from_slice(top);
            }
            if self.screens & 2 != 0 {
                self.bottom.copy_from_slice(bottom);
            }
            self.have_frame = true;
        }
        lines
    }

    pub const fn is_running(&mut self) -> bool {
        self.core.is_running()
    }

    pub const fn frame_count(&mut self) -> u32 {
        self.core.num_frames
    }

    pub const fn set_frame_count(&mut self, frames: u32) {
        self.core.num_frames = frames;
    }

    pub fn set_lid_closed(&mut self, closed: bool) {
        self.core.set_lid_closed(closed);
    }

    pub const fn lid_closed(&mut self) -> bool {
        self.core.is_lid_closed()
    }

    pub const fn set_battery_okay(&mut self, okay: bool) {
        self.core.spi.power_man.set_battery_level_okay(okay);
    }

    pub const fn battery_okay(&mut self) -> bool {
        self.core.spi.power_man.battery_level_okay()
    }

    /// The DSi's battery; `None` on a DS.
    pub const fn dsi_battery(&mut self) -> Option<DsiBattery> {
        if !self.is_dsi() {
            return None;
        }
        let bptwl = &self.core.i2c.bptwl;
        Some(DsiBattery { level: bptwl.battery_level(), charging: bptwl.battery_charging() })
    }

    /// Sets the DSi's battery, as melonDS's Power management dialog does; a
    /// level at or below "almost empty" raises the chip's interrupt, so it is
    /// only written when it changes. Nothing on a DS.
    pub fn set_dsi_battery(&mut self, battery: DsiBattery) {
        let Some(now) = self.dsi_battery() else { return };
        let bptwl = &mut self.core.i2c.bptwl;
        if now.level != battery.level {
            bptwl.set_battery_level(battery.level);
        }
        bptwl.set_battery_charging(battery.charging);
    }

    /// Sets the RTC to this date/time; it keeps running from there.
    pub fn set_rtc(
        &mut self,
        year: i32,
        month: i32,
        day: i32,
        hour: i32,
        minute: i32,
        second: i32,
    ) {
        self.core.rtc.set_date_time(DateTime { year, month, day, hour, minute, second });
    }

    /// Held keys (active-high, see [`keys`]).
    pub fn set_keys(&mut self, k: u32) {
        self.core.set_key_mask(!k & 0xFFF);
    }

    pub fn touch(&mut self, x: u16, y: u16) {
        self.core.touch_screen(x, y);
    }

    pub fn release_screen(&mut self) {
        self.core.release_screen();
    }

    /// Mic input as white noise at `percent` loudness, 0 for silence (set per frame).
    pub fn set_mic_level(&mut self, percent: u8) {
        self.mic_level.store(percent.min(100), Ordering::Relaxed);
    }

    /// Whether the framebuffers follow the console (off: they hold the
    /// last picture; emulation is unchanged).
    pub const fn set_render(&mut self, enabled: bool) {
        self.render = enabled;
    }

    /// Which framebuffers anyone looks at: bit 0 top, bit 1 bottom.
    pub const fn set_displayed_screens(&mut self, screens: u8) {
        self.screens = screens;
    }

    /// Top and bottom screens, 0xAARRGGBB, 256x192 each.
    pub fn framebuffers(&mut self) -> Option<(&[u32], &[u32])> {
        self.have_frame.then_some((&self.top[..], &self.bottom[..]))
    }

    /// Takes up to `out.len() / 2` stereo pairs at 48 kHz; returns pairs.
    pub fn read_audio(&mut self, out: &mut [i16]) -> usize {
        self.core.spu.read_output(out)
    }

    pub fn audio_queued(&mut self) -> usize {
        self.core.spu.output().lock().unwrap_or_else(PoisonError::into_inner).size()
    }

    /// The 4 MiB main RAM.
    pub fn main_ram(&mut self) -> &mut [u8] {
        let last = self.core.main_ram_mask as usize;
        &mut self.core.main_ram.bytes_mut()[..=last]
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        self.core.arm9_read(addr)
    }
    pub fn read16(&mut self, addr: u32) -> u16 {
        self.core.arm9_read(addr)
    }
    pub fn read8(&mut self, addr: u32) -> u8 {
        self.core.arm9_read(addr)
    }
    pub fn write32(&mut self, addr: u32, val: u32) {
        self.core.arm9_write(addr, val);
    }
    pub fn write16(&mut self, addr: u32, val: u16) {
        self.core.arm9_write(addr, val);
    }
    pub fn write8(&mut self, addr: u32, val: u8) {
        self.core.arm9_write(addr, val);
    }

    pub fn arm7_read32(&mut self, addr: u32) -> u32 {
        self.core.arm7_read(addr)
    }
    pub fn arm7_read16(&mut self, addr: u32) -> u16 {
        self.core.arm7_read(addr)
    }
    pub fn arm7_read8(&mut self, addr: u32) -> u8 {
        self.core.arm7_read(addr)
    }
    pub fn arm7_write32(&mut self, addr: u32, val: u32) {
        self.core.arm7_write(addr, val);
    }
    pub fn arm7_write16(&mut self, addr: u32, val: u16) {
        self.core.arm7_write(addr, val);
    }
    pub fn arm7_write8(&mut self, addr: u32, val: u8) {
        self.core.arm7_write(addr, val);
    }

    pub const fn pc(&mut self) -> u32 {
        self.core.pc(0)
    }

    pub const fn arm7_pc(&mut self) -> u32 {
        self.core.pc(1)
    }

    /// A savestate in melonDS's format.
    ///
    /// # Errors
    ///
    /// [`Error::Savestate`] when the core fails to serialize its state.
    pub fn save_state(&mut self, buf: &mut Vec<u8>) -> Result<(), Error> {
        let mut file = Savestate::new_saving();
        if !self.core.do_savestate(&mut file) {
            return Err(Error::Savestate);
        }
        *buf = file.finish().ok_or(Error::Savestate)?;
        Ok(())
    }

    /// Restores a savestate written by [`Self::save_state`]. If that fails, the
    /// console is as it was before.
    ///
    /// # Errors
    ///
    /// [`Error::Savestate`] when `buf` is not a valid state for this console.
    pub fn load_state(&mut self, buf: &[u8]) -> Result<(), Error> {
        let mut file = Savestate::new_loading(buf.to_vec());
        if file.error {
            return Err(Error::Savestate);
        }
        let mut before = Vec::new();
        self.save_state(&mut before)?;

        if !self.core.do_savestate(&mut file) {
            self.core.do_savestate(&mut Savestate::new_loading(before));
            return Err(Error::Savestate);
        }
        if !self.core.is_running() {
            self.core.start();
        }
        Ok(())
    }

    /// The cart's save memory.
    pub fn save_memory(&mut self) -> Vec<u8> {
        self.core.nds_cart_slot.save_memory().unwrap_or_default().to_vec()
    }

    /// Installs the Action Replay codes (only enabled ones run).
    pub fn set_cheats(&mut self, cheats: &[Cheat]) {
        let code = |cheat: &Cheat| ArCode {
            name: cheat.name.clone(),
            description: String::new(),
            enabled: cheat.enabled,
            code: cheat.code.clone(),
        };
        self.core.ar_engine.cheats = cheats.iter().map(code).collect();
    }

    /// melonDS's "Enable JIT", with its default block size and optimisations.
    /// Returns whether the JIT is on, which it never is without
    /// [`JIT_AVAILABLE`].
    // const only in a build without the JIT
    #[allow(clippy::missing_const_for_fn)]
    pub fn set_jit(&mut self, on: bool) -> bool {
        self.set_jit_with(on, true)
    }

    /// [`Self::set_jit`], choosing whether the JIT uses fast memory (melonDS's
    /// "JIT ▸ Fast memory"): guest memory mapped into the host's address space
    /// so loads and stores skip the memory map.
    #[allow(clippy::missing_const_for_fn)]
    pub fn set_jit_with(&mut self, on: bool, fast_memory: bool) -> bool {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        {
            self.core.set_jit_args(on.then(|| melon_core::armjit::JitArgs {
                fast_memory,
                ..melon_core::armjit::JitArgs::default()
            }));
            self.core.is_jit_enabled()
        }
        #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
        {
            let _ = (on, fast_memory);
            false
        }
    }

    /// Installs the renderer asked for and returns the one installed: software
    /// when OpenGL cannot start, OpenGL when compute shaders cannot.
    pub fn set_render_settings(&mut self, settings: RenderSettings) -> Renderer {
        let mut wanted = settings.renderer;
        if wanted == Renderer::Compute && !gl_supports_compute() {
            wanted = Renderer::OpenGl;
        }
        if wanted.is_gl() && wanted != self.renderer {
            wanted = match gl() {
                Some(gl) => {
                    let compute = wanted == Renderer::Compute;
                    match GlRenderer::new(&mut self.core, &gl, compute) {
                        Ok(renderer) => {
                            self.core.gpu.set_renderer(Box::new(renderer));
                            GlRenderer::unbind(&gl);
                            wanted
                        }
                        Err(_) => Renderer::Software,
                    }
                }
                None => Renderer::Software,
            };
        }
        if wanted == Renderer::Software && self.renderer.is_gl() {
            self.core.gpu.set_software_renderer();
        }
        self.renderer = wanted;
        self.have_frame = false;

        self.core.gpu.renderer().set_render_settings(&RendererSettings {
            scale_factor: settings.scale.cast_signed(),
            threaded: settings.threaded,
            hires_coordinates: settings.hires_coordinates,
            better_polygons: settings.better_polygons,
        });
        if let (true, Some(gl)) = (wanted.is_gl(), gl()) {
            GlRenderer::unbind(&gl);
        }
        wanted
    }

    pub const fn renderer(&mut self) -> Renderer {
        self.renderer
    }

    pub fn gl_output(&mut self) -> Option<GlOutput> {
        let (texture, scale) = self.core.gpu.gl_framebuffer()?;
        let scale = scale.cast_unsigned();
        Some(GlOutput {
            texture: texture.get(),
            width: 256_u32.wrapping_mul(scale),
            height: 192_u32.wrapping_mul(scale),
        })
    }

    /// Builds the next shader of the compute renderer, which compiles them in
    /// steps; returns which and how many, or `None` when all are built.
    pub fn gl_shader_compile_step(&mut self) -> Option<(u32, u32)> {
        let step = self.core.gpu.shader_compile_step();
        if step.is_some()
            && let Some(gl) = gl()
        {
            GlRenderer::unbind(&gl);
        }
        step
    }

    /// Reads a screen of the OpenGL renderer at its size into `out` as BGRA;
    /// returns the pixels read.
    pub fn gl_read_output(&mut self, screen: u8, out: &mut [u32]) -> usize {
        if !self.renderer.is_gl() {
            return 0;
        }
        let pixels = self.core.gpu.read_gl_framebuffer(screen.into());
        let len = pixels.len().min(out.len());
        out[..len].copy_from_slice(&pixels[..len]);
        len
    }
}

#[cfg(test)]
mod tests;
