//! `NDS.cpp`: the console. Scheduler, interrupts, timers, the maths hardware
//! and both CPUs' memory maps.
//!
//! ```text
//!   main loop, per iteration (at most 64 bus cycles):
//!     target = next_target()      earliest event
//!     ARM9 (or its DMA) ───────► target, timers 0-3
//!     ARM7 (or its DMA) ───────► where the ARM9 stopped, timers 4-7
//!     run_system()                events that are due
//! ```

use std::{
    marker::PhantomPinned,
    ops::{Deref, DerefMut},
    ptr::NonNull,
};

use crate::{
    ar_engine::ArEngine,
    arm::{ArmCpu, Armv4, Armv5},
    crc32::crc32,
    debug::GdbArgs,
    dma::Dma,
    dsi::{Dsi, NWRAM_SIZE},
    dsi_aes::DsiAes,
    dsi_camera::DsiCamModule,
    dsi_dsp::DsiDsp,
    dsi_i2c::DsiI2cHost,
    dsi_i2s::DsiI2s,
    dsi_ndma::DsiNdma,
    dsi_sd::DsiSdHost,
    fifo::Fifo,
    free_bios,
    gba_cart::{GbaCart, GbaCartSlot},
    gpu::Gpu,
    logging::{debug, error, info, warn},
    mem::{
        ARM7_BIOS_CRC32, ARM7_BIOS_SIZE, ARM7_WRAM_SIZE, ARM9_BIOS_CRC32, ARM9_BIOS_SIZE, BusWord,
        HeapMem, MAIN_RAM_MAX_SIZE, MemRegion, SHARED_WRAM_SIZE, boxed_array,
    },
    mic::Mic,
    nds_cart::{NdsCartSlot, common::Cart},
    nds_header::read_u32_padded,
    platform::{Platform, StopReason},
    rtc::Rtc,
    savestate::Savestate,
    spi::SpiHost,
    spi_firmware::Firmware,
    spu::Spu,
    wifi::Wifi,
};

pub const EVENT_LCD: usize = 0;
pub const EVENT_SPU: usize = 1;
pub const EVENT_WIFI: usize = 2;
pub const EVENT_RTC: usize = 3;
pub const EVENT_DISPLAY_FIFO: usize = 4;
pub const EVENT_CART_ROM_TRANSFER9: usize = 5;
pub const EVENT_CART_SPI_TRANSFER9: usize = 6;
pub const EVENT_CART_ROM_TRANSFER7: usize = 7;
pub const EVENT_CART_SPI_TRANSFER7: usize = 8;
pub const EVENT_SPI_TRANSFER: usize = 9;
pub const EVENT_DIV: usize = 10;
pub const EVENT_SQRT: usize = 11;
// DSi
pub const EVENT_DSI_SDMMC_TRANSFER: usize = 12;
pub const EVENT_DSI_SDIO_TRANSFER: usize = 13;
pub const EVENT_DSI_NWIFI: usize = 14;
pub const EVENT_DSI_CAM_IRQ: usize = 15;
pub const EVENT_DSI_CAM_TRANSFER: usize = 16;
pub const EVENT_DSI_DSP: usize = 17;
pub const EVENT_DSI_DSP_HLE: usize = 18;
pub const EVENT_DSI_CART2_ROM_TRANSFER9: usize = 19;
pub const EVENT_DSI_CART2_SPI_TRANSFER9: usize = 20;
pub const EVENT_DSI_CART2_ROM_TRANSFER7: usize = 21;
pub const EVENT_DSI_CART2_SPI_TRANSFER7: usize = 22;
pub const EVENT_DSI_CART1_POWER: usize = 23;
pub const EVENT_DSI_CART2_POWER: usize = 24;
pub const EVENT_MAX: usize = 25;

const MAX_EVENT_FUNCTIONS: usize = 3;

/// melonDS passes the component as `void*`; here it is reached through `Nds`.
pub type EventFunc = fn(&mut Nds, u32);

#[derive(Clone, Copy)]
struct SchedEvent {
    funcs: [EventFunc; MAX_EVENT_FUNCTIONS],
    timestamp: u64,
    func_id: u32,
    param: u32,
}

pub const IRQ_VBLANK: u32 = 0;
pub const IRQ_HBLANK: u32 = 1;
pub const IRQ_VCOUNT: u32 = 2;
pub const IRQ_TIMER0: u32 = 3;
pub const IRQ_RTC: u32 = 7;
pub const IRQ_DMA0: u32 = 8;
pub const IRQ_KEYPAD: u32 = 12;
pub const IRQ_GBA_SLOT: u32 = 13;
pub const IRQ_IPC_SYNC: u32 = 16;
pub const IRQ_IPC_SEND_DONE: u32 = 17;
pub const IRQ_IPC_RECV: u32 = 18;
pub const IRQ_CART_XFER_DONE: u32 = 19;
/// IRQ triggered by game cart (example: Pokémon Typing Adventure, BT controller)
pub const IRQ_CART_IREQMC: u32 = 20;
pub const IRQ_GXFIFO: u32 = 21;
pub const IRQ_LID_OPEN: u32 = 22;
pub const IRQ_SPI: u32 = 23;
pub const IRQ_WIFI: u32 = 24;
// DSi, sharing the numbers the DS leaves unused
pub const IRQ_DSI_DSP: u32 = 24;

/// The savestate config word's bits (`SC_*`).
pub const SC_CONSOLE_DSI: u32 = 1 << 0;
pub const SC_DSI_DSPHLE: u32 = 1 << 16;
pub const IRQ_DSI_CAMERA: u32 = 25;
pub const IRQ_DSI_CART2_XFER_DONE: u32 = 26;
pub const IRQ_DSI_CART2_IREQMC: u32 = 27;
pub const IRQ_DSI_NDMA0: u32 = 28;
pub const IRQ_DSI_NDMA1: u32 = 29;
pub const IRQ_DSI_NDMA2: u32 = 30;
pub const IRQ_DSI_NDMA3: u32 = 31;

// DSi, the ARM7's second IRQ register (IE2/IF2)
pub const IRQ2_DSI_GPIO18_0: u32 = 0;
pub const IRQ2_DSI_GPIO18_1: u32 = 1;
pub const IRQ2_DSI_GPIO18_2: u32 = 2;
pub const IRQ2_DSI_UNUSED3: u32 = 3;
pub const IRQ2_DSI_GPIO33_0: u32 = 4;
pub const IRQ2_DSI_HEADPHONE: u32 = 5;
pub const IRQ2_DSI_BPTWL: u32 = 6;
/// "sound enable input"
pub const IRQ2_DSI_GPIO33_3: u32 = 7;
pub const IRQ2_DSI_SDMMC: u32 = 8;
pub const IRQ2_DSI_SD_DATA1: u32 = 9;
pub const IRQ2_DSI_SDIO: u32 = 10;
pub const IRQ2_DSI_SDIO_DATA1: u32 = 11;
pub const IRQ2_DSI_AES: u32 = 12;
pub const IRQ2_DSI_I2C: u32 = 13;
pub const IRQ2_DSI_MIC_EXT: u32 = 14;

/// `NDMAModes` (DSi.cpp): the NDMA start mode matching each DMA start mode,
/// the ARM7's from 0x10; 0xFF where there is none.
const NDMA_MODES: [u32; 0x14] = [
    // ARM9
    0x10, // immediate
    0x06, // VBlank
    0x07, // HBlank
    0x08, // scanline start
    0x09, // mainmem FIFO
    0x04, // DS cart slot
    0xFF, // GBA cart slot
    0x0A, // GX FIFO
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // ARM7
    0x30, // immediate
    0x26, // VBlank
    0x24, // DS cart slot
    0xFF, // wifi / GBA cart slot (TODO)
];

fn ndma_mode(mode: u32) -> u32 {
    NDMA_MODES.get(mode as usize).copied().unwrap_or(0xFF)
}

/// One bit per channel: 0-3 DMA, 4-7 NDMA.
pub const CPU_STOP_DMA9: u32 = 0xFFF;
pub const CPU_STOP_DMA7: u32 = 0xFFF << 16;
pub const CPU_STOP_WAKEUP: u32 = 1 << 29;
pub const CPU_STOP_SLEEP: u32 = 1 << 30;
pub const CPU_STOP_GXSTALL: u32 = 1 << 31;

pub const MEM9_ITCM: u32 = 0x0000_0001;
pub const MEM9_DTCM: u32 = 0x0000_0002;
pub const MEM9_BIOS: u32 = 0x0000_0004;
pub const MEM9_MAIN_RAM: u32 = 0x0000_0008;
pub const MEM9_WRAM: u32 = 0x0000_0010;
pub const MEM9_IO: u32 = 0x0000_0020;
pub const MEM9_PAL: u32 = 0x0000_0040;
pub const MEM9_OAM: u32 = 0x0000_0080;
pub const MEM9_VRAM: u32 = 0x0000_0100;
pub const MEM9_GBA_ROM: u32 = 0x0002_0000;
pub const MEM9_GBA_RAM: u32 = 0x0004_0000;

pub const MEM7_BIOS: u32 = 0x0000_0001;
pub const MEM7_MAIN_RAM: u32 = 0x0000_0002;
pub const MEM7_WRAM: u32 = 0x0000_0004;
pub const MEM7_IO: u32 = 0x0000_0008;
pub const MEM7_WIFI0: u32 = 0x0000_0010;
pub const MEM7_WIFI1: u32 = 0x0000_0020;
pub const MEM7_VRAM: u32 = 0x0000_0040;
pub const MEM7_GBA_ROM: u32 = 0x0000_0100;
pub const MEM7_GBA_RAM: u32 = 0x0000_0200;

/// max cycles a CPU runs before the other gets to
const MAX_ITERATION_CYCLES: u64 = 64;
/// how much later than that an event may be and still end the iteration
const ITERATION_CYCLE_MARGIN: u64 = 8;

#[derive(Debug, Clone, Copy, Default)]
pub struct Timer {
    pub reload: u16,
    pub cnt: u16,
    /// The count, with 10 fractional bits; overflows at bit 26.
    pub counter: u32,
    pub cycle_shift: u32,
}

/// A component's way back to the console that owns it.
///
/// `Nds` is boxed and never moves, and drops its components with itself, so
/// the pointer is valid while any component is. It cannot be null.
///
/// There is no lifetime (`PhantomData<&'a mut Nds>`): the pointer leads to
/// the struct that holds it, a borrow of itself that no lifetime can name.
/// What keeps it valid is that [`Nds::new`] only hands out the box. Nor does
/// it own the `Nds`, so no `PhantomData<Nds>` for the drop check either.
#[derive(Clone, Copy)]
pub struct NdsPtr(pub(crate) NonNull<Nds>);

impl NdsPtr {
    /// The console `nds`.
    #[inline(always)]
    pub(crate) fn new(nds: &mut Nds) -> Self {
        Self(NonNull::from(nds))
    }

    /// A pointer to no console, for tests of a part that never reaches it.
    #[cfg(test)]
    pub(crate) const fn dangling() -> Self {
        Self(NonNull::dangling())
    }
}

/// `ARMJIT_Memory::memregion_*`, for the writes that check for code.
pub(crate) const JIT_MAIN_RAM: u32 = 4;
const JIT_SHARED_WRAM: u32 = 5;
pub(crate) const JIT_VRAM: u32 = 7;
const JIT_WRAM7: u32 = 9;
const JIT_VWRAM: u32 = 12;

impl Deref for NdsPtr {
    type Target = Nds;
    #[inline(always)]
    fn deref(&self) -> &Nds {
        // SAFETY: see the type; the box outlives every component.
        unsafe { self.0.as_ref() }
    }
}

impl DerefMut for NdsPtr {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Nds {
        // SAFETY: as for `deref`.
        unsafe { self.0.as_mut() }
    }
}

pub struct Nds {
    pub platform: Box<dyn Platform>,

    /// 0 = DS, 1 = DSi
    pub console_type: u32,
    /// The CPU whose timestamp is the current time.
    pub cur_cpu: u32,

    sched_list: [SchedEvent; EVENT_MAX],
    sched_list_mask: u32,

    /// Per 16 KiB; CPU then DMA, each N16/S16/N32/S32.
    pub arm9_mem_timings: Box<[[u8; 8]; 0x4_0000]>,
    pub arm9_regions: Box<[u32; 0x4_0000]>,
    /// Per 32 KiB: N16/S16/N32/S32.
    pub arm7_mem_timings: Box<[[u8; 4]; 0x2_0000]>,
    pub arm7_regions: Box<[u32; 0x2_0000]>,

    pub num_frames: u32,
    pub num_lag_frames: u32,
    pub lag_frame_flag: bool,

    // no need to worry about those overflowing, they can keep going for atleast 4350 years
    pub arm9_timestamp: u64,
    pub arm9_target: u64,
    pub arm7_timestamp: u64,
    pub arm7_target: u64,
    /// ARM9 cycles per bus cycle, as a shift.
    pub arm9_clock_shift: u32,
    sys_timestamp: u64,
    last_sys_clock_cycles: u64,
    frame_start_timestamp: u64,

    pub ime: [u32; 2],
    pub ie: [u32; 2],
    pub if_: [u32; 2],
    pub ie2: u32,
    pub if2: u32,

    pub timers: [Timer; 8],
    timer_check_mask: [u8; 2],
    timer_timestamp: [u64; 2],

    /// 0-3: ARM9, 4-7: ARM7
    pub dmas: [Dma; 8],
    /// DSi: the new DMA, `DSi::NDMAs`; idle on a DS.
    pub ndmas: [DsiNdma; 8],
    /// DSi: `DSi::I2S`; idle on a DS.
    pub dsp: DsiDsp,
    pub i2s: DsiI2s,
    /// DSi: `DSi::I2C`; idle on a DS.
    pub i2c: DsiI2cHost,
    /// DSi: `DSi::CamModule`; idle on a DS.
    pub cam_module: DsiCamModule,
    /// DSi: `DSi::AES`; idle on a DS.
    pub aes: DsiAes,
    /// DSi: `DSi::SDMMC`, the SD card and the NAND; idle on a DS.
    pub sdmmc: DsiSdHost,
    /// DSi: `DSi::SDIO`, the wifi; idle on a DS.
    pub sdio: DsiSdHost,
    /// DSi: what `DSi` adds that is not a component; idle on a DS.
    pub dsi: Dsi,
    /// DSi: `DSi::NDSCartSlot2`, the second cartridge interface, which has
    /// no slot but works all the same; idle on a DS.
    pub nds_cart_slot2: NdsCartSlot,
    /// DSi: whether `SCFG_MC` swaps the two cartridge interfaces, so that
    /// `NDSCartSlots[0]` is the second; see [`Self::cart_slot`].
    pub(crate) nds_cart_slots_swapped: bool,
    pub dma9_fill: [u32; 4],

    pub cpu_stop: u32,
    pub power_control9: u16,
    pub power_control7: u16,
    pub post_flag9: u8,
    pub post_flag7: u8,
    pub ex_mem_cnt: [u16; 2],
    pub wifi_wait_cnt: u16,
    pub wram_cnt: u8,

    pub(crate) arm9_bios: HeapMem,
    arm7_bios: HeapMem,
    arm9_bios_native: bool,
    arm7_bios_native: bool,
    pub arm7_bios_prot: u16,

    pub main_ram: HeapMem,
    pub main_ram_mask: u32,
    pub shared_wram: HeapMem,
    pub arm7_wram: HeapMem,
    pub swram_arm9: MemRegion,
    pub swram_arm7: MemRegion,

    pub key_input: u32,
    pub key_cnt: [u16; 2],
    pub rcnt: u16,

    pub ipc_sync: [u16; 2],
    pub ipc_fifo_cnt: [u16; 2],
    /// By the CPU that writes to it.
    pub ipc_fifo: [Fifo<u32, 16>; 2],

    pub div_cnt: u16,
    pub div_numerator: u64,
    pub div_denominator: u64,
    pub div_quotient: u64,
    pub div_remainder: u64,
    pub sqrt_cnt: u16,
    pub sqrt_val: u64,
    pub sqrt_res: u32,

    running: bool,
    running_game: bool,

    pub arm9: Armv5,
    pub arm7: Armv4,
    pub gpu: Gpu,
    pub spu: Spu,
    pub mic: Mic,
    pub spi: SpiHost,
    pub rtc: Rtc,
    pub nds_cart_slot: NdsCartSlot,
    pub gba_cart_slot: GbaCartSlot,
    pub wifi: Wifi,
    pub ar_engine: ArEngine,
    /// `JIT`, while it is enabled (`EnableJIT`).
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub jit: Option<Box<crate::armjit::ArmJit>>,
    /// The CPUs run their GDB interpreter.
    pub enable_gdb_stub: bool,
    /// `JIT.Memory`: the block main RAM, the shared WRAM, the ARM7's WRAM
    /// and the DTCM live in, which fast memory maps into the address
    /// spaces; it exists with or without the JIT running, as in melonDS.
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub(crate) jit_memory: Box<crate::armjit_memory::ArmJitMemory>,

    _pin: PhantomPinned,
}

#[cfg(all(feature = "jit", target_arch = "x86_64"))]
impl Drop for Nds {
    fn drop(&mut self) {
        // The JIT unmaps what it mapped while the rest of the console is
        // still there to say where.
        self.jit = None;
    }
}

/// N16/S16/N32/S32 of a region with these access times.
const fn access_timings(bus_width: u32, nonseq: u8, seq: u8) -> [u8; 4] {
    if bus_width == 16 {
        [nonseq, seq, nonseq.wrapping_add(seq), seq.wrapping_add(seq)]
    } else {
        [nonseq, seq, nonseq, seq]
    }
}

/// `*dst = value`, the sign extended over both words.
const fn sign_extended(val: i32) -> u64 {
    (val as i64).cast_unsigned()
}

impl Nds {
    /// A powered-off console with replacement BIOS images; see [`Self::set_arm9_bios`],
    /// [`Self::set_arm7_bios`] and [`Self::reset`].
    #[must_use]
    pub fn new(console_type: u32, platform: Box<dyn Platform>) -> Box<Self> {
        let no_event = SchedEvent {
            funcs: [|_, _| {}; MAX_EVENT_FUNCTIONS],
            timestamp: 0,
            func_id: 0,
            param: 0,
        };

        let mut place = Box::<Self>::new_uninit();
        // The components only store this; nothing reads through it until the
        // box is filled.
        let ptr = NdsPtr(NonNull::from(&mut *place).cast());
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        let jit_memory = crate::armjit_memory::ArmJitMemory::new(ptr);
        // `JIT.Memory.GetMainRAM()` and so on: the RAM lives in the JIT's block
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        let (main_ram, shared_wram, arm7_wram) = unsafe {
            (
                HeapMem::borrowed(jit_memory.main_ram(), MAIN_RAM_MAX_SIZE),
                HeapMem::borrowed(jit_memory.shared_wram(), SHARED_WRAM_SIZE),
                HeapMem::borrowed(jit_memory.arm7_wram(), ARM7_WRAM_SIZE),
            )
        };
        #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
        let (main_ram, shared_wram, arm7_wram) = (
            HeapMem::new(MAIN_RAM_MAX_SIZE),
            HeapMem::new(SHARED_WRAM_SIZE),
            HeapMem::new(ARM7_WRAM_SIZE),
        );
        // `JIT.Memory.GetNWRAM_A()` and so on
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        let nwram = unsafe {
            [
                HeapMem::borrowed(jit_memory.nwram(0), NWRAM_SIZE),
                HeapMem::borrowed(jit_memory.nwram(1), NWRAM_SIZE),
                HeapMem::borrowed(jit_memory.nwram(2), NWRAM_SIZE),
            ]
        };
        #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
        let nwram = std::array::from_fn(|_| HeapMem::new(NWRAM_SIZE));
        let mut nds = Box::write(
            place,
            Self {
                platform,
                console_type,
                cur_cpu: 0,
                sched_list: [no_event; EVENT_MAX],
                sched_list_mask: 0,
                arm9_mem_timings: boxed_array([0; 8]),
                arm9_regions: boxed_array(0),
                arm7_mem_timings: boxed_array([0; 4]),
                arm7_regions: boxed_array(0),
                num_frames: 0,
                num_lag_frames: 0,
                lag_frame_flag: false,
                arm9_timestamp: 0,
                arm9_target: 0,
                arm7_timestamp: 0,
                arm7_target: 0,
                arm9_clock_shift: 1,
                sys_timestamp: 0,
                last_sys_clock_cycles: 0,
                frame_start_timestamp: 0,
                ime: [0; 2],
                ie: [0; 2],
                if_: [0; 2],
                ie2: 0,
                if2: 0,
                timers: [Timer::default(); 8],
                timer_check_mask: [0; 2],
                timer_timestamp: [0; 2],
                dmas: std::array::from_fn(|i| Dma::new((i >> 2) as u32, (i & 3) as u32, ptr)),
                ndmas: std::array::from_fn(|i| DsiNdma::new((i >> 2) as u32, (i & 3) as u32, ptr)),
                dsp: DsiDsp::new(ptr),
                i2s: DsiI2s::new(ptr),
                i2c: DsiI2cHost::new(ptr),
                cam_module: DsiCamModule::new(ptr),
                aes: DsiAes::new(ptr),
                sdmmc: DsiSdHost::new(ptr, 0),
                sdio: DsiSdHost::new(ptr, 1),
                dsi: Dsi::new(nwram),
                nds_cart_slot2: NdsCartSlot::new(ptr, 1),
                nds_cart_slots_swapped: false,
                dma9_fill: [0; 4],
                cpu_stop: 0,
                power_control9: 0,
                power_control7: 0,
                post_flag9: 0,
                post_flag7: 0,
                ex_mem_cnt: [0; 2],
                wifi_wait_cnt: 0,
                wram_cnt: 0xFF, // so that the first mapping is a change
                arm9_bios: HeapMem::new(ARM9_BIOS_SIZE),
                arm7_bios: HeapMem::new(ARM7_BIOS_SIZE),
                arm9_bios_native: false,
                arm7_bios_native: false,
                arm7_bios_prot: 0,
                main_ram,
                main_ram_mask: 0x3F_FFFF,
                shared_wram,
                arm7_wram,
                swram_arm9: MemRegion::NONE,
                swram_arm7: MemRegion::NONE,
                key_input: 0,
                key_cnt: [0; 2],
                rcnt: 0,
                ipc_sync: [0; 2],
                ipc_fifo_cnt: [0; 2],
                ipc_fifo: [Fifo::default(), Fifo::default()],
                div_cnt: 0,
                div_numerator: 0,
                div_denominator: 0,
                div_quotient: 0,
                div_remainder: 0,
                sqrt_cnt: 0,
                sqrt_val: 0,
                sqrt_res: 0,
                running: false,
                running_game: false,
                arm9: Armv5::new(ptr),
                arm7: Armv4::new(ptr),
                gpu: Gpu::new(ptr),
                spu: Spu::new(ptr, 48000.0),
                mic: Mic::new(ptr),
                spi: SpiHost::new(ptr, Firmware::new(console_type), console_type),
                rtc: Rtc::new(ptr),
                nds_cart_slot: NdsCartSlot::new(ptr, 0),
                gba_cart_slot: GbaCartSlot::new(ptr),
                wifi: Wifi::new(ptr),
                ar_engine: ArEngine::new(ptr),
                #[cfg(all(feature = "jit", target_arch = "x86_64"))]
                jit: None,
                enable_gdb_stub: false,
                #[cfg(all(feature = "jit", target_arch = "x86_64"))]
                jit_memory,
                _pin: PhantomPinned,
            },
        );
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        {
            let dtcm = nds.jit_memory.arm9_dtcm();
            nds.arm9.dtcm = unsafe { HeapMem::borrowed(dtcm, crate::mem::DTCM_PHYSICAL_SIZE) };
        }
        nds.register_event_funcs(EVENT_DIV, &[Self::div_done]);
        nds.register_event_funcs(EVENT_SQRT, &[Self::sqrt_done]);
        Gpu::register_events(&mut nds);
        Spu::register_events(&mut nds);
        SpiHost::register_events(&mut nds);
        NdsCartSlot::register_events(&mut nds);
        Wifi::register_events(&mut nds);
        DsiCamModule::register_events(&mut nds);
        DsiSdHost::register_events(&mut nds);
        nds.dsi_register_events();
        nds.register_event_funcs(EVENT_RTC, &[|nds, param| nds.rtc.clock_timer(param)]);
        nds.set_arm9_bios(&free_bios::NTR_ARM9);
        nds.set_arm7_bios(&free_bios::NTR_ARM7);
        if console_type == 1 {
            // `DSi::DSi`: `SetDSPHLE(args.DSPHLE)`, off by default
            nds.dsp.set_dsp_hle(false);
        }
        nds
    }

    /// What the components have.
    #[cfg(test)]
    pub(crate) fn test_ptr(&mut self) -> NdsPtr {
        NdsPtr::new(self)
    }

    #[cfg(test)]
    pub(crate) fn new_for_test() -> Box<Self> {
        let mut nds = Self::new(0, Box::new(crate::platform::NullPlatform));
        nds.set_arm9_bios(&[0; ARM9_BIOS_SIZE]);
        nds.set_arm7_bios(&[0; ARM7_BIOS_SIZE]);
        nds.reset();
        nds
    }

    /// Timings and kind of the ARM9 pages `start..end`, in units of 4 KiB.
    pub fn set_arm9_region_timings(
        &mut self,
        start: u32,
        end: u32,
        region: u32,
        bus_width: u32,
        nonseq: u8,
        seq: u8,
    ) {
        let pages = (start >> 2) as usize..(end >> 2) as usize;
        let [n16, s16, n32, s32] = access_timings(bus_width, nonseq, seq);

        // nonseq accesses on the CPU get a 3-cycle penalty for all regions except main RAM
        let cpu_n = if region == MEM9_MAIN_RAM { 0 } else { 3 };

        self.arm9_mem_timings[pages.clone()].fill([
            n16.wrapping_add(cpu_n),
            s16,
            n32.wrapping_add(cpu_n),
            s32,
            n16,
            s16,
            n32,
            s32,
        ]);
        self.arm9_regions[pages].fill(region);
        self.arm9.update_region_timings(start, end);
    }

    /// The same for the ARM7, whose CPU and DMA timings are equal.
    pub fn set_arm7_region_timings(
        &mut self,
        start: u32,
        end: u32,
        region: u32,
        bus_width: u32,
        nonseq: u8,
        seq: u8,
    ) {
        let pages = (start >> 3) as usize..(end >> 3) as usize;
        self.arm7_mem_timings[pages.clone()].fill(access_timings(bus_width, nonseq, seq));
        self.arm7_regions[pages].fill(region);
    }

    fn init_timings(&mut self) {
        // TODO, eventually:
        // VRAM is initially unmapped. The timings should be those of void regions.
        // Similarly for any unmapped VRAM area.
        // Need to check whether supporting these timing characteristics would impact performance
        // (especially wrt VRAM mirroring and overlapping and whatnot).
        // Also, each VRAM bank is its own memory region. This would matter when DMAing from a VRAM
        // bank to another (if this is a thing) for example.

        // TODO: check in detail how WRAM works, although it seems to be one region.

        // TODO: DSi-specific timings!!

        self.set_arm9_region_timings(0x00000, 0x10_0000, 0, 32, 1, 1); // void

        self.set_arm9_region_timings(0xFFFF0, 0x10_0000, MEM9_BIOS, 32, 1, 1);
        self.set_arm9_region_timings(0x02000, 0x03000, MEM9_MAIN_RAM, 16, 8, 1);
        self.set_arm9_region_timings(0x03000, 0x04000, MEM9_WRAM, 32, 1, 1);
        self.set_arm9_region_timings(0x04000, 0x05000, MEM9_IO, 32, 1, 1);
        self.set_arm9_region_timings(0x05000, 0x06000, MEM9_PAL, 16, 1, 1);
        self.set_arm9_region_timings(0x06000, 0x07000, MEM9_VRAM, 16, 1, 1);
        self.set_arm9_region_timings(0x07000, 0x08000, MEM9_OAM, 32, 1, 1);

        self.set_arm7_region_timings(0x00000, 0x10_0000, 0, 32, 1, 1); // void

        self.set_arm7_region_timings(0x00000, 0x00010, MEM7_BIOS, 32, 1, 1);
        self.set_arm7_region_timings(0x02000, 0x03000, MEM7_MAIN_RAM, 16, 8, 1);
        self.set_arm7_region_timings(0x03000, 0x04000, MEM7_WRAM, 32, 1, 1);
        self.set_arm7_region_timings(0x04000, 0x04800, MEM7_IO, 32, 1, 1);
        self.set_arm7_region_timings(0x06000, 0x07000, MEM7_VRAM, 16, 1, 1);

        // handled later: GBA slot, wifi
    }

    /// Like pressing the reset button; the console does not run before
    /// [`Self::start`].
    pub fn reset(&mut self) {
        self.running_game = false;
        self.last_sys_clock_cycles = 0;

        // BIOS files are now loaded by the frontend

        if self.console_type == 1 {
            self.dsi_check_full_bios_boot();
        }

        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if let Some(jit) = self.jit.as_mut() {
            jit.reset();
        }

        if self.console_type == 1 {
            self.arm9_clock_shift = 2;
            self.main_ram_mask = 0xFF_FFFF;
        } else {
            self.arm9_clock_shift = 1;
            self.main_ram_mask = 0x3F_FFFF;
        }
        // has to be called before InitTimings
        // otherwise some PU settings are completely
        // unitialised on the first run
        self.arm9.cp15_reset();

        self.arm9_timestamp = 0;
        self.arm9_target = 0;
        self.arm7_timestamp = 0;
        self.arm7_target = 0;
        self.sys_timestamp = 0;

        self.init_timings();

        self.main_ram.bytes_mut()[..=self.main_ram_mask as usize].fill(0);
        self.shared_wram.bytes_mut().fill(0);
        self.arm7_wram.bytes_mut().fill(0);

        self.map_shared_wram(0);

        // TODO FIX THOSE VALUES
        // TODO figure out what they should be
        self.ex_mem_cnt = [0x6000; 2];
        self.set_gba_slot_timings();

        self.ime = [0; 2];
        self.ie = [0; 2];
        self.if_ = [0; 2];
        self.ie2 = 0;
        self.if2 = 0;

        self.post_flag9 = 0;
        self.post_flag7 = 0;
        self.power_control9 = 0;
        self.power_control7 = 0;

        self.wifi_wait_cnt = 0xFFFF; // temp
        self.set_wifi_wait_cnt(0);

        self.arm7_bios_prot = 0;

        self.ipc_sync = [0; 2];
        self.ipc_fifo_cnt = [0; 2];
        for fifo in &mut self.ipc_fifo {
            fifo.clear();
        }

        self.div_cnt = 0;
        self.sqrt_cnt = 0;

        self.arm9.reset();
        self.arm7.reset();

        self.cpu_stop = 0;

        self.timers = [Timer::default(); 8];
        self.timer_check_mask = [0; 2];
        self.timer_timestamp = [0; 2];

        for dma in &mut self.dmas {
            dma.reset();
        }
        self.dma9_fill = [0; 4];

        for event in &mut self.sched_list {
            event.timestamp = 0;
            event.func_id = 0;
            event.param = 0;
        }
        self.sched_list_mask = 0;

        self.key_input = 0x007F_03FF;
        self.key_cnt = [0; 2];
        self.rcnt = 0;

        self.nds_cart_slot.reset();
        self.gba_cart_slot.reset();
        self.gpu.reset();
        self.spu.reset();
        self.mic.reset();
        self.spi.reset();
        self.rtc.reset();
        self.wifi.reset();

        if self.console_type == 1 {
            self.dsi_reset();
        }
    }

    pub fn start(&mut self) {
        self.running = true;

        if self.console_type == 0
            && let Some(cart) = self.nds_cart_slot.cart()
        {
            // Copy the Nintendo logo from the NDS ROM to a stub GBA ROM, if there is one.
            // Otherwise, the GBA cart won't be recognized.
            self.gba_cart_slot.set_stub_logo(cart.common().header.nintendo_logo());
        }
    }

    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running
    }

    /// Stop the emulator.
    pub fn stop(&mut self, reason: StopReason) {
        match reason {
            StopReason::External | StopReason::PowerOff => {
                info!("Stopping emulated console (Reason: {reason:?})");
            }
            StopReason::GbaModeNotSupported | StopReason::BadExceptionRegion => {
                error!("Stopping emulated console (Reason: {reason:?})");
            }
            StopReason::Unknown => warn!("Stopping emulated console (Reason: {reason:?})"),
        }
        self.running = false;
        self.platform.signal_stop(reason);
        self.gpu.stop();
        self.spu.stop();
        self.mic.stop_all();
        if self.console_type == 1 {
            // DSi::Stop
            self.cam_module.stop();
        }
    }

    /// Saves or loads everything, returning whether that worked.
    /// `GetSavestateConfig`, and `DSi::GetSavestateConfig` for a DSi: what a
    /// savestate must have been made with to load.
    #[must_use]
    pub fn get_savestate_config(&self) -> u32 {
        let mut ret = 0;

        if self.console_type == 1 {
            ret |= SC_CONSOLE_DSI;

            if self.dsp.get_dsp_hle() {
                ret |= SC_DSI_DSPHLE;
            }
        }

        ret
    }

    /// `DSi::SetDSPHLE`
    pub fn set_dsp_hle(&mut self, hle: bool) {
        self.dsp.set_dsp_hle(hle);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) -> bool {
        file.section(b"NDSG");

        let config = self.get_savestate_config();
        let mut found = config;
        file.var(&mut found);
        if found != config {
            error!("savestate: Expected config word {config:08X}, got {found:08X}. cannot load.");
            return false;
        }

        file.var_array(self.main_ram.bytes_mut());
        file.var_array(self.shared_wram.bytes_mut());
        file.var_array(self.arm7_wram.bytes_mut());

        file.var(&mut self.ex_mem_cnt);
        file.var(&mut self.wifi_wait_cnt);

        file.var(&mut self.ime);
        file.var(&mut self.ie);
        file.var(&mut self.if_);
        file.var(&mut self.ie2);
        file.var(&mut self.if2);

        file.var(&mut self.post_flag9);
        file.var(&mut self.post_flag7);
        file.var(&mut self.power_control9);
        file.var(&mut self.power_control7);

        file.var(&mut self.arm7_bios_prot);

        file.var(&mut self.ipc_sync);
        file.var(&mut self.ipc_fifo_cnt);
        for fifo in &mut self.ipc_fifo {
            fifo.do_savestate(file);
        }

        file.var(&mut self.div_cnt);
        file.var(&mut self.sqrt_cnt);

        file.var(&mut self.cpu_stop);

        for timer in &mut self.timers {
            file.var(&mut timer.reload);
            file.var(&mut timer.cnt);
            file.var(&mut timer.counter);
            file.var(&mut timer.cycle_shift);
        }
        file.var(&mut self.timer_check_mask);
        file.var(&mut self.timer_timestamp);

        file.var(&mut self.dma9_fill);

        for event in &mut self.sched_list {
            file.var(&mut event.timestamp);
            file.var(&mut event.func_id);
            file.var(&mut event.param);
        }
        file.var(&mut self.sched_list_mask);
        file.var(&mut self.arm9_timestamp);
        file.var(&mut self.arm9_target);
        file.var(&mut self.arm7_timestamp);
        file.var(&mut self.arm7_target);
        file.var(&mut self.sys_timestamp);
        file.var(&mut self.last_sys_clock_cycles);
        file.var(&mut self.frame_start_timestamp);
        file.var(&mut self.num_frames);
        file.var(&mut self.num_lag_frames);
        file.bool32(&mut self.lag_frame_flag);

        // TODO: save KeyInput????
        file.var(&mut self.key_cnt);
        file.var(&mut self.rcnt);

        let mut wram_cnt = self.wram_cnt;
        file.var(&mut wram_cnt);

        file.bool32(&mut self.running_game);

        if !file.saving() {
            // 'dept of redundancy dept'
            // but we do need to update the mappings
            self.map_shared_wram(wram_cnt);

            self.init_timings();
            self.set_gba_slot_timings();
            self.update_wifi_timings();
        }

        for dma in &mut self.dmas {
            dma.do_savestate(file);
        }
        self.arm9.do_savestate(file);
        self.arm7.do_savestate(file);
        self.nds_cart_slot.do_savestate(file);
        if self.console_type == 0 {
            self.gba_cart_slot.do_savestate(file);
        }
        self.gpu.do_savestate(file);
        self.spu.do_savestate(file);
        self.mic.do_savestate(file);
        self.spi.do_savestate(file);
        self.rtc.do_savestate(file);
        self.wifi.do_savestate(file);

        // Handles DSi state if applicable
        if self.console_type == 1 {
            self.dsi_do_savestate(file);
        }

        if !file.saving() {
            self.gpu.set_power_cnt(self.power_control9);
            self.spu.set_power_cnt(self.power_control7 & 0x0001 != 0);
            self.wifi.set_power_cnt(self.power_control7 & 0x0002 != 0);

            #[cfg(all(feature = "jit", target_arch = "x86_64"))]
            if let Some(jit) = self.jit.as_mut() {
                jit.reset();
            }
        }

        !file.error
    }

    /// Whether the ARM9 BIOS image is a known dump of a native DS-compatible one.
    #[must_use]
    pub const fn is_loaded_arm9_bios_known_native(&self) -> bool {
        self.arm9_bios_native
    }

    #[must_use]
    pub const fn is_loaded_arm7_bios_known_native(&self) -> bool {
        self.arm7_bios_native
    }

    pub fn set_arm9_bios(&mut self, bios: &[u8; ARM9_BIOS_SIZE]) {
        self.arm9_bios.bytes_mut().copy_from_slice(bios);
        self.arm9_bios_native = crc32(bios, 0) == ARM9_BIOS_CRC32;
    }

    pub fn set_arm7_bios(&mut self, bios: &[u8; ARM7_BIOS_SIZE]) {
        self.arm7_bios.bytes_mut().copy_from_slice(bios);
        self.arm7_bios_native = crc32(bios, 0) == ARM7_BIOS_CRC32;
    }

    #[must_use]
    pub const fn arm7_bios(&self) -> &[u8] {
        self.arm7_bios.bytes()
    }

    // ---- Cartridges --------------------------

    /// Replaces the DS cartridge; `None` only ejects it.
    pub fn set_nds_cart(&mut self, cart: Option<Box<dyn Cart>>) {
        self.nds_cart_slot.set_cart(cart);
        // The existing cart will always be ejected;
        // if cart is null, then that's equivalent to ejecting a cart
        // without inserting a new one.

        if self.console_type == 1 {
            self.set_cart_inserted(self.nds_cart_slot.cart().is_some());
        }
    }

    /// `EjectCart`: takes the DS cartridge out.
    pub fn eject_cart(&mut self) -> Option<Box<dyn Cart>> {
        let oldcart = self.nds_cart_slot.eject_cart();

        if self.console_type == 1 {
            self.set_cart_inserted(false);
        }

        oldcart
    }

    pub fn set_nds_save(&mut self, save: &[u8]) {
        if !save.is_empty() {
            self.nds_cart_slot.set_save_memory(save);
        }
    }

    /// Replaces what is in the GBA slot; `None` only ejects it. Does nothing on
    /// the `DSi`, which has no such slot.
    pub fn set_gba_cart(&mut self, cart: Option<Box<dyn GbaCart>>) {
        if self.console_type == 0 {
            self.gba_cart_slot.set_cart(cart);
        }
    }

    pub fn set_gba_save(&mut self, save: &[u8]) {
        if self.console_type == 0 && !save.is_empty() {
            self.gba_cart_slot.set_save_memory(save);
        }
    }

    /// Whether the firmware cannot be used to boot.
    #[must_use]
    pub fn needs_direct_boot(&self) -> bool {
        if self.console_type == 1 {
            return self.dsi_needs_direct_boot();
        }
        // DSi/3DS firmwares aren't bootable, neither is the generated firmware
        // FreeBIOS requires direct boot (it can't boot firmware)
        !self.spi.firmware_mem.firmware.is_bootable()
            || !self.arm9_bios_native
            || !self.arm7_bios_native
    }

    /// What the BIOS and the firmware do to memory and the protection unit.
    fn setup_direct_boot_memory(&mut self, cart: &dyn Cart) {
        const CP15_REGISTERS: [(u32, u32); 24] = [
            (0x100, 0x0005_2078),
            (0x200, 0x0000_0042),
            (0x201, 0x0000_0042),
            (0x300, 0x0000_0002),
            (0x502, 0x1511_1011),
            (0x503, 0x0510_0011),
            (0x600, 0x0400_0033),
            (0x601, 0x0400_0033),
            (0x610, 0x0200_002B),
            (0x611, 0x0200_002B),
            (0x620, 0x0000_0000),
            (0x621, 0x0000_0000),
            (0x630, 0x0800_0035),
            (0x631, 0x0800_0035),
            (0x640, 0x0300_001B),
            (0x641, 0x0300_001B),
            (0x650, 0x0000_0000),
            (0x651, 0x0000_0000),
            (0x660, 0xFFFF_001D),
            (0x661, 0xFFFF_001D),
            (0x670, 0x027F_F017),
            (0x671, 0x027F_F017),
            (0x910, 0x0300_000A),
            (0x911, 0x0000_0020),
        ];

        let cart = cart.common();
        let (header, rom, cart_id) = (&cart.header, &cart.rom, cart.chip_id);
        self.map_shared_wram(3);

        // Copy the Nintendo logo from the NDS ROM header to the ARM9 BIOS if using FreeBIOS
        // Games need this for DS<->GBA comm to work
        if !self.arm9_bios_native {
            let logo = header.nintendo_logo();
            self.arm9_bios.bytes_mut()[0x20..][..logo.len()].copy_from_slice(logo);
        }

        // setup main RAM data

        for i in (0..0x170).step_by(4) {
            let word = read_u32_padded(rom, i as usize);
            self.arm9_write(0x027F_FE00_u32.wrapping_add(i), word);
        }

        for base in [0x027F_F800_u32, 0x027F_FC00] {
            self.arm9_write(base, cart_id);
            self.arm9_write(base | 0x4, cart_id);
            self.arm9_write(base | 0x8, header.header_crc16());
            self.arm9_write(base | 0xA, header.secure_area_crc16());
        }
        self.arm9_write(0x027F_F850, 0x5835_u16);
        self.arm9_write(0x027F_FC10, 0x5835_u16);
        self.arm9_write(0x027F_FC30, 0xFFFF_u16);
        self.arm9_write(0x027F_FC40, 0x0001_u16);

        // load the ARM9 secure area
        let (arm9_rom, arm9_ram) = (header.arm9_rom_offset(), header.arm9_ram_address());
        let mut arm9_start = 0;
        if (0x4000..0x8000).contains(&arm9_rom) {
            let secure_area = self.nds_cart_slot.decrypt_secure_area();
            for word in secure_area.as_chunks().0 {
                self.arm9_write(arm9_ram.wrapping_add(arm9_start), u32::from_le_bytes(*word));
                arm9_start = arm9_start.wrapping_add(4);
            }
        }

        // CHECKME: firmware seems to load this in 0x200 byte chunks

        for i in (arm9_start..header.arm9_size()).step_by(4) {
            let word = read_u32_padded(rom, arm9_rom.wrapping_add(i) as usize);
            self.arm9_write(arm9_ram.wrapping_add(i), word);
        }
        for i in (0..header.arm7_size()).step_by(4) {
            let word = read_u32_padded(rom, header.arm7_rom_offset().wrapping_add(i) as usize);
            self.arm7_write(header.arm7_ram_address().wrapping_add(i), word);
        }

        self.arm7_bios_prot = 0x1204;

        self.spi.firmware_mem.setup_direct_boot();

        for (id, val) in CP15_REGISTERS {
            self.arm9.cp15_write(id, val);
        }
    }

    /// Starts the game without the BIOS and the firmware. Does nothing without
    /// a cartridge; call it after [`Self::reset`].
    pub fn setup_direct_boot(&mut self, rom_name: &str) {
        // melonDS reads the cart in the slot while changing the rest.
        let this = NdsPtr::new(self);
        let Some(cart) = this.nds_cart_slot.cart() else { return };
        if self.console_type == 1 {
            self.dsi_setup_direct_boot();
        } else {
            self.setup_direct_boot_memory(cart);
        }
        let header = &cart.common().header;
        let (entry9, entry7) = (header.arm9_entry_address(), header.arm7_entry_address());

        self.nds_cart_slot.setup_direct_boot(rom_name);

        self.arm9.r[12] = entry9;
        self.arm9.r[13] = 0x0300_2F7C;
        self.arm9.r[14] = entry9;
        self.arm9.r_irq[0] = 0x0300_3F80;
        self.arm9.r_svc[0] = 0x0300_3FC0;

        self.arm7.r[12] = entry7;
        self.arm7.r[13] = 0x0380_FD80;
        self.arm7.r[14] = entry7;
        self.arm7.r_irq[0] = 0x0380_FF80;
        self.arm7.r_svc[0] = 0x0380_FFC0;

        self.arm9.jump_to(entry9, false);
        self.arm7.jump_to(entry7, false);

        self.set_ex_mem_cnt(0, 0xE880, 0xFFFF);
        self.set_ex_mem_cnt(1, 0x0080, 0x00FF);

        self.post_flag9 = 0x01;
        self.post_flag7 = 0x01;

        self.power_control9 = 0x820F;
        self.gpu.set_power_cnt(self.power_control9);

        self.power_control7 = 0x0001;
        self.spu.set_power_cnt(true);
        self.wifi.set_power_cnt(false);

        // checkme
        self.rcnt = 0x8000;

        // TODO CHECK ME
        //NDSCartSlot.SetSPICnt(0x8000);
        self.nds_cart_slot.write_spi_cnt(0, 0x8000, 0xFFFF);
        self.nds_cart_slot.write_spi_cnt(1, 0x8000, 0xFFFF);

        self.spu.set_bias(0x200);

        self.set_wifi_wait_cnt(0x0030);
    }

    // ---- Scheduler ---------------------------

    /// Scheduled events by their bit, as of now.
    fn scheduled(mask: u32) -> impl Iterator<Item = usize> {
        (0..EVENT_MAX).filter(move |id| mask.wrapping_shr(*id as u32) & 1 != 0)
    }

    /// When the next iteration of the main loop ends.
    #[must_use]
    pub fn next_target(&self) -> u64 {
        let mut mask = self.sched_list_mask;
        let mut min_event = u64::MAX;
        while mask != 0 {
            min_event = min_event.min(self.sched_list[mask.trailing_zeros() as usize].timestamp);
            mask &= mask.wrapping_sub(1);
        }

        let max = self.sys_timestamp.wrapping_add(MAX_ITERATION_CYCLES);
        if min_event < max.wrapping_add(ITERATION_CYCLE_MARGIN) { min_event } else { max }
    }

    fn run_event(&mut self, id: usize) {
        self.cancel_event(id);
        let event = self.sched_list[id];
        event.funcs[event.func_id as usize](self, event.param);
    }

    /// Moves the time to `timestamp` and runs what is due. Events scheduled
    /// meanwhile have to wait for the next call.
    pub fn run_system(&mut self, timestamp: u64) {
        self.sys_timestamp = timestamp;
        for id in Self::scheduled(self.sched_list_mask) {
            if self.sched_list[id].timestamp <= timestamp {
                self.run_event(id);
            }
        }
    }

    #[must_use]
    pub fn next_target_sleep(&self) -> u64 {
        [EVENT_SPU, EVENT_RTC]
            .into_iter()
            .filter(|id| self.sched_list_mask & 1_u32.wrapping_shl(*id as u32) != 0)
            .map(|id| self.sched_list[id].timestamp)
            .min()
            .unwrap_or(u64::MAX)
    }

    /// [`Self::run_system`] for sleep mode: only the RTC runs, the rest is
    /// postponed.
    pub fn run_system_sleep(&mut self, timestamp: u64) {
        let offset = timestamp.wrapping_sub(self.sys_timestamp);
        self.sys_timestamp = timestamp;
        for id in Self::scheduled(self.sched_list_mask) {
            let event = &mut self.sched_list[id];
            if event.timestamp > timestamp {
                continue;
            }
            if id == EVENT_RTC {
                self.run_event(id);
            } else {
                event.timestamp = event.timestamp.wrapping_add(offset);
            }
        }
    }

    /// Stops the running CPU early if `target` is before its own.
    fn reschedule(&mut self, target: u64) {
        if self.cur_cpu == 0 {
            if target < self.arm9_target >> self.arm9_clock_shift {
                self.arm9_target = target.wrapping_shl(self.arm9_clock_shift);
            }
        } else if target < self.arm7_target {
            self.arm7_target = target;
        }
    }

    pub fn register_event_funcs(&mut self, id: usize, funcs: &[EventFunc]) {
        self.sched_list[id].funcs[..funcs.len()].copy_from_slice(funcs);
    }

    /// The current time, in bus cycles, as the running CPU sees it.
    const fn current_timestamp(&self) -> u64 {
        if self.cur_cpu == 0 {
            self.arm9_timestamp.wrapping_shr(self.arm9_clock_shift)
        } else {
            self.arm7_timestamp
        }
    }

    /// `delay` counts from now, or from the event's last time if `periodic`.
    pub fn schedule_event(
        &mut self,
        id: usize,
        periodic: bool,
        delay: i32,
        func_id: u32,
        param: u32,
    ) {
        let bit = 1_u32.wrapping_shl(id as u32);
        if self.sched_list_mask & bit != 0 {
            debug!("!! EVENT {id} ALREADY SCHEDULED");
            return;
        }

        let base = if periodic { self.sched_list[id].timestamp } else { self.current_timestamp() };
        let timestamp = base.wrapping_add_signed(delay.into());

        let event = &mut self.sched_list[id];
        event.timestamp = timestamp;
        event.func_id = func_id;
        event.param = param;
        self.sched_list_mask |= bit;

        self.reschedule(timestamp);
    }

    pub const fn cancel_event(&mut self, id: usize) {
        self.sched_list_mask &= !1_u32.wrapping_shl(id as u32);
    }

    // ---- Frames ------------------------------

    /// Runs until the GPU finishes a frame, or the console stops. Returns the
    /// number of scanlines.
    pub fn run_frame(&mut self) -> u32 {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if self.jit.is_some() {
            return self.run_frame_mode::<false>();
        }
        if self.enable_gdb_stub {
            self.run_frame_mode::<true>()
        } else {
            self.run_frame_mode::<false>()
        }
    }

    /// `RunFrame<mode>`; `GDB` is `InterpreterGDB`.
    fn run_frame_mode<const GDB: bool>(&mut self) -> u32 {
        self.frame_start_timestamp = self.sys_timestamp;

        self.gpu.total_scanlines = 0;

        self.lag_frame_flag = true;
        while self.running {
            if self.cpu_stop & CPU_STOP_SLEEP != 0 {
                self.run_sleep();
            } else {
                if GDB {
                    crate::arm::gdb_check_a(&mut self.arm9);
                    crate::arm::gdb_check_a(&mut self.arm7);
                }

                if self.cpu_stop & CPU_STOP_WAKEUP == 0 {
                    self.gpu.start_frame();
                }
                self.cpu_stop &= !CPU_STOP_WAKEUP;

                while self.running && self.gpu.total_scanlines == 0 {
                    self.run_iteration::<GDB>();
                    if self.cpu_stop & CPU_STOP_SLEEP != 0 {
                        break;
                    }
                }
            }

            if self.gpu.total_scanlines != 0 {
                break;
            }
        }

        self.spu.buffer_audio();

        // In the context of TASes, frame count is traditionally the primary measure of emulated time,
        // so it needs to be tracked even if NDS is powered off.
        self.num_frames = self.num_frames.wrapping_add(1);
        if self.lag_frame_flag {
            self.num_lag_frames = self.num_lag_frames.wrapping_add(1);
        }

        if self.running { self.gpu.total_scanlines.into() } else { 263 }
    }

    /// we are running in sleep mode
    /// we still need to run the RTC during this mode
    /// we also keep outputting audio, so that frontends using audio sync don't skyrocket to 1000+FPS
    fn run_sleep(&mut self) {
        let frametarget = self.sys_timestamp.wrapping_add(560_190);
        while self.running && self.sys_timestamp < frametarget {
            let target = self.next_target_sleep().min(frametarget);

            self.arm9_timestamp = target.wrapping_shl(self.arm9_clock_shift);
            self.arm7_timestamp = target;
            self.timer_timestamp = [target; 2];
            self.gpu.gpu3d.timestamp = target;
            self.run_system_sleep(target);

            if self.cpu_stop & CPU_STOP_SLEEP == 0 {
                break;
            }
        }

        if self.sys_timestamp >= frametarget {
            self.gpu.blank_frame();
        }
    }

    /// Both CPUs up to the next event.
    fn run_iteration<const GDB: bool>(&mut self) {
        let target = self.next_target();
        self.arm9_target = target.wrapping_shl(self.arm9_clock_shift);
        self.cur_cpu = 0;

        if self.cpu_stop & CPU_STOP_GXSTALL != 0 {
            // GXFIFO stall
            let cycles = u64::from(self.gpu.gpu3d.cycles_to_run_for().cast_unsigned());
            self.arm9_timestamp = self
                .arm9_timestamp
                .wrapping_add(cycles.wrapping_shl(self.arm9_clock_shift))
                .min(self.arm9_target);
        } else if self.cpu_stop & CPU_STOP_DMA9 != 0 {
            for i in 0..4 {
                if i == 0 || self.cpu_stop & CPU_STOP_GXSTALL == 0 {
                    self.dmas[i].run();
                }
            }
            if self.console_type == 1 {
                self.run_ndmas(0);
            }
        } else {
            self.arm9_execute::<GDB>();
        }

        self.run_timers(0);
        self.gpu.gpu3d.run();

        let target = self.arm9_timestamp.wrapping_shr(self.arm9_clock_shift);
        self.cur_cpu = 1;

        while self.arm7_timestamp < target {
            self.arm7_target = target; // might be changed by a reschedule

            if self.cpu_stop & CPU_STOP_DMA7 != 0 {
                for dma in &mut self.dmas[4..] {
                    dma.run();
                }
                if self.console_type == 1 {
                    self.run_ndmas(1);
                }
            } else {
                self.arm7_execute::<GDB>();
            }

            self.run_timers(1);
        }

        self.run_system(target);
    }

    // ---- Keys --------------------------------

    fn check_key_irq(&mut self, cpu: u32, old_key: u32, new_key: u32) {
        let cnt = u32::from(self.key_cnt[cpu as usize]);
        if cnt & (1 << 14) == 0 {
            return; // IRQ disabled
        }

        let mask = cnt & 0x03FF;
        let matches = |key: u32| {
            if cnt & (1 << 15) != 0 {
                key & mask == 0 // logical AND
            } else {
                key & mask != mask // logical OR
            }
        };
        if !matches(old_key) && matches(new_key) {
            self.set_irq(cpu, IRQ_KEYPAD);
        }
    }

    /// A, B, Select, Start, Right, Left, Up, Down, R, L, X, Y; 0 = pressed.
    pub fn touch_screen(&mut self, x: u16, y: u16) {
        self.spi.tsc.set_touch_coords(x, y);
    }

    pub fn release_screen(&mut self) {
        self.spi.tsc.set_touch_coords(0x000, 0xFFF);
    }

    pub fn set_key_mask(&mut self, mask: u32) {
        let key_lo = mask & 0x3FF;
        let key_hi = (mask >> 10) & 0x3;

        let old_key = self.key_input;
        self.key_input = (old_key & 0xFFFC_FC00) | key_lo | (key_hi << 16);

        self.check_key_irq(0, old_key, self.key_input);
        self.check_key_irq(1, old_key, self.key_input);
    }

    #[must_use]
    pub const fn is_lid_closed(&self) -> bool {
        self.key_input & (1 << 23) != 0
    }

    pub fn set_lid_closed(&mut self, closed: bool) {
        if closed {
            self.key_input |= 1 << 23;
        } else {
            self.key_input &= !(1 << 23);
            self.set_irq(1, IRQ_LID_OPEN);
        }
    }

    // ---- Memory control ----------------------

    pub fn set_ex_mem_cnt(&mut self, cpu: u32, val: u16, mask: u16) {
        let val = val & mask;
        if cpu == 0 {
            let old = self.ex_mem_cnt[0];

            // DSi has one extra bit (access rights for second cart slot)
            let rw_mask = if self.console_type == 1 { 0x8CFF } else { 0x88FF };

            // bit13/14 are read-only
            self.ex_mem_cnt[0] = (old & (!mask | 0x6000)) | (val & rw_mask);
            self.ex_mem_cnt[1] = (self.ex_mem_cnt[0] & 0xFF80) | (self.ex_mem_cnt[1] & 0x007F);
            if (old ^ self.ex_mem_cnt[0]) & 0xFF != 0 {
                self.set_gba_slot_timings();
            }
            let diff = old ^ self.ex_mem_cnt[0];
            if diff & (1 << 11) != 0 {
                let sel = (self.ex_mem_cnt[0] >> 11) as u8 & 0x1;
                self.cart_slot(0).set_cpu_select(sel);
            }

            if self.console_type == 1 && diff & (1 << 10) != 0 {
                let sel = (self.ex_mem_cnt[0] >> 10) as u8 & 0x1;
                self.cart_slot(1).set_cpu_select(sel);
            }
        } else {
            if mask & 0xFF == 0 {
                return;
            }
            let old = self.ex_mem_cnt[1];
            self.ex_mem_cnt[1] = (old & 0xFF80) | (val & 0x007F);
            if (old ^ self.ex_mem_cnt[1]) & 0xFF != 0 {
                self.set_gba_slot_timings();
            }
        }
    }

    pub fn map_shared_wram(&mut self, val: u8) {
        if val == self.wram_cnt {
            return;
        }
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        self.jit_memory.remap_swram();
        self.wram_cnt = val;

        let all = self.shared_wram.region();
        let lower = MemRegion { mask: 0x3FFF, ..all };
        // SAFETY: the block is 0x8000 bytes.
        let upper = MemRegion { mem: unsafe { all.mem.add(0x4000) }, mask: 0x3FFF };
        (self.swram_arm9, self.swram_arm7) = match val & 0x3 {
            0 => (all, MemRegion::NONE),
            1 => (upper, lower),
            2 => (lower, upper),
            _ => (MemRegion::NONE, all),
        };
    }

    pub(crate) fn update_wifi_timings(&mut self) {
        const N_TIMINGS: [u8; 4] = [10, 8, 6, 18];
        if self.power_control7 & 0x0002 != 0 {
            let val = self.wifi_wait_cnt;
            let n0 = N_TIMINGS[(val & 0x3) as usize];
            let s0 = if val & 0x4 != 0 { 4 } else { 6 };
            let n1 = N_TIMINGS[((val >> 3) & 0x3) as usize];
            let s1 = if val & 0x20 != 0 { 4 } else { 10 };
            self.set_arm7_region_timings(0x04800, 0x04808, MEM7_WIFI0, 16, n0, s0);
            self.set_arm7_region_timings(0x04808, 0x04810, MEM7_WIFI1, 16, n1, s1);
        } else {
            self.set_arm7_region_timings(0x04800, 0x04808, MEM7_WIFI0, 32, 1, 1);
            self.set_arm7_region_timings(0x04808, 0x04810, MEM7_WIFI1, 32, 1, 1);
        }
    }

    pub fn set_wifi_wait_cnt(&mut self, val: u16) {
        if self.wifi_wait_cnt != val {
            self.wifi_wait_cnt = val;
            self.update_wifi_timings();
        }
    }

    fn set_gba_slot_timings(&mut self) {
        const N_TIMINGS: [u8; 4] = [10, 8, 6, 18];
        const OPEN_BUS: [u16; 4] = [0xFE08, 0x0000, 0x0000, 0xFFFF];

        let cur_cpu = (self.ex_mem_cnt[0] >> 7) & 0x1;
        let cur_cnt = self.ex_mem_cnt[cur_cpu as usize];
        let ram_n = N_TIMINGS[(cur_cnt & 0x3) as usize];
        let rom_n = N_TIMINGS[((cur_cnt >> 2) & 0x3) as usize];
        let rom_s = if cur_cnt & 0x10 != 0 { 4 } else { 6 };

        // GBA slot timings only apply on the selected side
        if cur_cpu == 0 {
            self.set_arm9_region_timings(0x08000, 0x0A000, MEM9_GBA_ROM, 16, rom_n, rom_s);
            self.set_arm9_region_timings(0x0A000, 0x0B000, MEM9_GBA_RAM, 8, ram_n, ram_n);

            self.set_arm7_region_timings(0x08000, 0x0A000, 0, 32, 1, 1);
            self.set_arm7_region_timings(0x0A000, 0x0B000, 0, 32, 1, 1);
        } else {
            self.set_arm9_region_timings(0x08000, 0x0A000, 0, 32, 1, 1);
            self.set_arm9_region_timings(0x0A000, 0x0B000, 0, 32, 1, 1);

            self.set_arm7_region_timings(0x08000, 0x0A000, MEM7_GBA_ROM, 16, rom_n, rom_s);
            self.set_arm7_region_timings(0x0A000, 0x0B000, MEM7_GBA_RAM, 8, ram_n, ram_n);
        }

        // this open-bus implementation is a rough way of simulating the way values
        // lingering on the bus decay after a while, which is visible at higher waitstates
        // for example, the Cartridge Construction Kit relies on this to determine that
        // the GBA slot is empty
        let decay = OPEN_BUS[((cur_cnt >> 2) & 0x3) as usize];
        self.gba_cart_slot.set_open_bus_decay(decay);
    }

    // ---- Interrupts --------------------------

    pub fn update_irq(&mut self, cpu: u32) {
        let i = cpu as usize;
        let irq = self.ime[i] & 0x1 != 0
            && (self.ie[i] & self.if_[i] != 0
                || (self.console_type == 1 && cpu != 0 && self.ie2 & self.if2 != 0));
        if cpu == 0 {
            self.arm9.irq = irq;
        } else {
            self.arm7.irq = irq;
        }
    }

    pub fn set_irq(&mut self, cpu: u32, irq: u32) {
        let bit = 1_u32.wrapping_shl(irq);
        self.if_[cpu as usize] |= bit;
        self.update_irq(cpu);

        if cpu == 1 && self.cpu_stop & CPU_STOP_SLEEP != 0 && self.ie[1] & bit != 0 {
            self.cpu_stop &= !CPU_STOP_SLEEP;
            self.cpu_stop |= CPU_STOP_WAKEUP;
            self.gpu.restart_3d_frame();
        }
    }

    pub fn clear_irq(&mut self, cpu: u32, irq: u32) {
        self.if_[cpu as usize] &= !1_u32.wrapping_shl(irq);
        self.update_irq(cpu);
    }

    pub fn set_irq2(&mut self, irq: u32) {
        self.if2 |= 1_u32.wrapping_shl(irq);
        self.update_irq(1);
    }

    pub fn clear_irq2(&mut self, irq: u32) {
        self.if2 &= !1_u32.wrapping_shl(irq);
        self.update_irq(1);
    }

    /// Whether a halted CPU should wake up.
    #[must_use]
    pub const fn halt_interrupted(&self, cpu: u32) -> bool {
        if cpu == 0 && self.ime[0] & 0x1 == 0 {
            return false;
        }
        self.if_[cpu as usize] & self.ie[cpu as usize] != 0
            || (self.console_type == 1 && cpu != 0 && self.if2 & self.ie2 != 0)
    }

    pub const fn stop_cpu(&mut self, cpu: u32, mask: u32) {
        if cpu != 0 {
            self.cpu_stop |= mask << 16;
            self.arm7.arm.halt(2);
        } else {
            self.cpu_stop |= mask;
            self.arm9.arm.halt(2);
        }
    }

    pub const fn resume_cpu(&mut self, cpu: u32, mask: u32) {
        self.cpu_stop &= !(if cpu != 0 { mask << 16 } else { mask });
    }

    pub fn gxfifo_stall(&mut self) {
        if self.cpu_stop & CPU_STOP_GXSTALL != 0 {
            return;
        }
        self.cpu_stop |= CPU_STOP_GXSTALL;
        if self.cur_cpu == 1 {
            self.arm9.arm.halt(2);
        } else {
            for dma in &mut self.dmas[..4] {
                dma.stall_if_running();
            }
            if self.console_type == 1 {
                self.stall_ndmas();
            }
        }
    }

    pub const fn gxfifo_unstall(&mut self) {
        self.cpu_stop &= !CPU_STOP_GXSTALL;
    }

    pub const fn enter_sleep_mode(&mut self) {
        if self.cpu_stop & CPU_STOP_SLEEP != 0 {
            return;
        }
        self.cpu_stop |= CPU_STOP_SLEEP;
        self.arm7.arm.halt(2);
    }

    #[must_use]
    pub const fn pc(&self, cpu: u32) -> u32 {
        if cpu != 0 { self.arm7.arm.r[15] } else { self.arm9.arm.r[15] }
    }

    // ---- Debugging ---------------------------

    /// 0 = total, 1 = since the last such call, 2 = since the frame started.
    pub const fn sys_clock_cycles(&mut self, num: u32) -> u64 {
        match num {
            1 => {
                let last = self.last_sys_clock_cycles;
                self.last_sys_clock_cycles = self.current_timestamp();
                last
            }
            2 => self.current_timestamp().wrapping_sub(self.frame_start_timestamp),
            _ => self.current_timestamp(),
        }
    }

    /// Logs the string at `addr`, expanding no$gba's `%r0%`-style parameters.
    pub fn nocash_print(&mut self, cpu: u32, addr: u32, append_newline: bool) {
        const MAX_INPUT: u32 = 120;

        // A string is at most `MAX_INPUT` long, however many commands it holds.
        let mut pos = 0_u32;
        let mut next = |nds: &mut Self| {
            let at = addr.wrapping_add(pos);
            pos = pos.wrapping_add(1);
            let ch = if cpu != 0 { nds.arm7_read::<u8>(at) } else { nds.arm9_read::<u8>(at) };
            (ch, pos >= MAX_INPUT)
        };

        let mut output = Vec::<u8>::new();
        loop {
            let (ch, mut done) = next(self);
            if ch == b'%' {
                let mut cmd = Vec::new();
                while cmd.len() < 15 {
                    let (ch, end) = next(self);
                    done = end;
                    if end || ch == b'%' {
                        break;
                    }
                    cmd.push(ch);
                }
                output.extend_from_slice(self.nocash_param(cpu, &cmd).as_bytes());
            } else if ch == 0 {
                break;
            } else {
                output.push(ch);
            }
            if done {
                break;
            }
        }
        // The `log` crate ends every record with a newline.
        let _ = append_newline;
        debug!("{}", String::from_utf8_lossy(&output));
    }

    fn nocash_param(&mut self, cpu: u32, cmd: &[u8]) -> String {
        let r = if cpu != 0 { &self.arm7.r } else { &self.arm9.r };
        let reg = match cmd {
            b"sp" => Some(13),
            b"lr" => Some(14),
            b"pc" => Some(15),
            [b'r', num @ ..] => {
                str::from_utf8(num).ok().and_then(|num| num.parse().ok()).filter(|r| *r < 16_usize)
            }
            _ => None,
        };
        if let Some(reg) = reg {
            return format!("{:08X}", r[reg]);
        }
        match cmd {
            b"frame" => self.num_frames.to_string(),
            b"scanline" => self.gpu.vcount.to_string(),
            b"totalclks" => self.sys_clock_cycles(0).to_string(),
            b"lastclks" => self.sys_clock_cycles(1).to_string(),
            b"zeroclks" => {
                self.sys_clock_cycles(1);
                String::new()
            }
            _ => String::new(),
        }
    }

    pub fn monitor_arm9_jump(&mut self, addr: u32) {
        // checkme: can the entrypoint addr be THUMB?
        // also TODO: make it work in DSi mode
        if !self.running_game
            && let Some(cart) = self.nds_cart_slot.cart()
            && addr == cart.common().header.arm9_entry_address()
        {
            info!("Game is now booting");
            self.running_game = true;
        }
    }

    // ---- Timers ------------------------------

    fn handle_timer_overflow(&mut self, mut tid: usize) {
        let timer = &mut self.timers[tid];
        timer.counter = timer.counter.wrapping_add(u32::from(timer.reload) << 10);
        self.timer_irq(tid);

        // Count-up timers count the overflows of the one before them.
        while tid & 0x3 != 3 {
            tid = tid.wrapping_add(1);
            let timer = &mut self.timers[tid];
            if timer.cnt & 0x84 != 0x84 {
                break;
            }
            timer.counter = timer.counter.wrapping_add(1 << 10);
            if timer.counter >> 26 == 0 {
                break;
            }
            timer.counter = u32::from(timer.reload) << 10;
            self.timer_irq(tid);
        }
    }

    fn timer_irq(&mut self, tid: usize) {
        if self.timers[tid].cnt & (1 << 6) != 0 {
            let tid = tid as u32;
            self.set_irq(tid >> 2, IRQ_TIMER0.wrapping_add(tid & 0x3));
        }
    }

    fn run_timer(&mut self, tid: usize, cycles: i32) {
        let timer = &mut self.timers[tid];
        let count = cycles.cast_unsigned().wrapping_shl(timer.cycle_shift);
        timer.counter = timer.counter.wrapping_add(count);
        while self.timers[tid].counter >> 26 != 0 {
            self.timers[tid].counter = self.timers[tid].counter.wrapping_sub(1 << 26);
            self.handle_timer_overflow(tid);
        }
    }

    /// Brings a CPU's timers up to its current time.
    pub fn run_timers(&mut self, cpu: u32) {
        let now = if cpu == 0 {
            self.arm9_timestamp.wrapping_shr(self.arm9_clock_shift)
        } else {
            self.arm7_timestamp
        };
        let i = cpu as usize;
        let cycles = now.wrapping_sub(self.timer_timestamp[i]) as i32;

        let mask = self.timer_check_mask[i];
        for timer in 0..4_usize {
            if mask.wrapping_shr(timer as u32) & 1 != 0 {
                self.run_timer((i << 2) | timer, cycles);
            }
        }
        self.timer_timestamp[i] = self.timer_timestamp[i].wrapping_add_signed(cycles.into());
    }

    pub fn timer_get_counter(&mut self, timer: usize) -> u16 {
        self.run_timers((timer >> 2) as u32);
        (self.timers[timer].counter >> 10) as u16
    }

    pub fn timer_start(&mut self, id: usize, cnt: u16) {
        /// Counter units per cycle for prescalers 1, 64, 256 and 1024.
        const CYCLE_SHIFTS: [u32; 4] = [10, 4, 2, 0];

        let was_started = self.timers[id].cnt & (1 << 7) != 0;
        self.run_timers((id >> 2) as u32);

        let timer = &mut self.timers[id];
        timer.cnt = cnt;
        timer.cycle_shift = CYCLE_SHIFTS[(cnt & 0x03) as usize];
        if !was_started && cnt & (1 << 7) != 0 {
            timer.counter = u32::from(timer.reload) << 10;
        }

        let bit = 1_u8.wrapping_shl((id & 0x3) as u32);
        if cnt & 0x84 == 0x80 {
            self.timer_check_mask[id >> 2] |= bit;
        } else {
            self.timer_check_mask[id >> 2] &= !bit;
        }
    }

    // ---- DMA ---------------------------------

    fn dmas_of(cpu: u32) -> std::ops::Range<usize> {
        if cpu == 0 { 0..4 } else { 4..8 }
    }

    #[must_use]
    pub fn dmas_in_mode(&self, cpu: u32, mode: u32) -> bool {
        if self.dmas[Self::dmas_of(cpu)].iter().any(|dma| dma.is_in_mode(mode)) {
            return true;
        }
        // DSi::DMAsInMode
        self.console_type == 1 && self.ndmas_in_mode(cpu, ndma_mode(mode))
    }

    #[must_use]
    pub fn dmas_running(&self, cpu: u32) -> bool {
        if self.dmas[Self::dmas_of(cpu)].iter().any(Dma::is_running) {
            return true;
        }
        // DSi::DMAsRunning
        self.console_type == 1 && self.ndmas_running(cpu)
    }

    pub fn check_dmas(&mut self, cpu: u32, mode: u32) {
        for dma in &mut self.dmas[Self::dmas_of(cpu)] {
            dma.start_if_needed(mode);
        }
        // DSi::CheckDMAs
        if self.console_type == 1 {
            self.check_ndmas(cpu, ndma_mode(mode));
        }
    }

    pub fn stop_dmas(&mut self, cpu: u32, mode: u32) {
        for dma in &mut self.dmas[Self::dmas_of(cpu)] {
            dma.stop_if_needed(mode);
        }
        // DSi::StopDMAs
        if self.console_type == 1 {
            self.stop_ndmas(cpu, ndma_mode(mode));
        }
    }

    // ---- DSi NDMA (DSi.cpp) ------------------

    /// `DSi::RunNDMAs`.
    pub fn run_ndmas(&mut self, cpu: u32) {
        // TODO: round-robin mode (requires DMA channels to have a subblock delay set)

        if cpu == 0 {
            if self.arm9_timestamp >= self.arm9_target {
                return;
            }
            for i in 0..4 {
                if self.cpu_stop & CPU_STOP_GXSTALL == 0 {
                    self.ndmas[i].run();
                }
            }
        } else {
            if self.arm7_timestamp >= self.arm7_target {
                return;
            }
            for ndma in &mut self.ndmas[4..] {
                ndma.run();
            }
        }
    }

    /// `DSi::StallNDMAs`.
    pub const fn stall_ndmas(&mut self) {
        // TODO
    }

    #[must_use]
    pub fn ndmas_in_mode(&self, cpu: u32, mode: u32) -> bool {
        self.ndmas[Self::dmas_of(cpu)].iter().any(|ndma| ndma.is_in_mode(mode))
    }

    #[must_use]
    pub fn ndmas_running(&self, cpu: u32) -> bool {
        self.ndmas[Self::dmas_of(cpu)].iter().any(DsiNdma::is_running)
    }

    pub fn check_ndmas(&mut self, cpu: u32, mode: u32) {
        for ndma in &mut self.ndmas[Self::dmas_of(cpu)] {
            ndma.start_if_needed(mode);
        }
    }

    pub fn stop_ndmas(&mut self, cpu: u32, mode: u32) {
        for ndma in &mut self.ndmas[Self::dmas_of(cpu)] {
            ndma.stop_if_needed(mode);
        }
    }

    // ---- Maths hardware ----------------------

    fn div_done(&mut self, _param: u32) {
        self.div_cnt &= !0xC000;

        if self.div_cnt & 0x0003 == 0 {
            let num = (self.div_numerator as u32).cast_signed();
            let den = (self.div_denominator as u32).cast_signed();
            match (num.checked_div(den), num.checked_rem(den)) {
                (Some(quotient), Some(remainder)) => {
                    self.div_quotient = sign_extended(quotient);
                    self.div_remainder = sign_extended(remainder);
                }
                _ if den == 0 => {
                    // ±1, its upper half inverted
                    self.div_quotient =
                        if num < 0 { 0xFFFF_FFFF_0000_0001 } else { 0x0000_0000_FFFF_FFFF };
                    self.div_remainder = sign_extended(num);
                }
                // -0x80000000 / -1; the remainder stays what it was
                _ => self.div_quotient = 0x8000_0000,
            }
        } else {
            let num = self.div_numerator.cast_signed();
            let den = if self.div_cnt & 0x0003 == 2 {
                self.div_denominator.cast_signed()
            } else {
                i64::from((self.div_denominator as u32).cast_signed())
            };
            let (quotient, remainder) = match (num.checked_div(den), num.checked_rem(den)) {
                (Some(quotient), Some(remainder)) => (quotient, remainder),
                _ if den == 0 => (if num < 0 { 1 } else { -1 }, num),
                // the lowest number / -1
                _ => (num, 0),
            };
            self.div_quotient = quotient.cast_unsigned();
            self.div_remainder = remainder.cast_unsigned();
        }

        if self.div_denominator == 0 {
            self.div_cnt |= 0x4000;
        }
    }

    pub fn start_div(&mut self) {
        self.cancel_event(EVENT_DIV);
        self.div_cnt |= 0x8000;
        let delay = if self.div_cnt & 0x3 == 0 { 18 } else { 34 };
        self.schedule_event(EVENT_DIV, false, delay, 0, 0);
    }

    // melonDS computes it bit by bit; both give the integer part.
    fn sqrt_done(&mut self, _param: u32) {
        self.sqrt_cnt &= !0x8000;
        let val =
            if self.sqrt_cnt & 0x0001 != 0 { self.sqrt_val } else { self.sqrt_val & 0xFFFF_FFFF };
        self.sqrt_res = val.isqrt() as u32;
    }

    pub fn start_sqrt(&mut self) {
        self.cancel_event(EVENT_SQRT);
        self.sqrt_cnt |= 0x8000;
        self.schedule_event(EVENT_SQRT, false, 13, 0, 0);
    }

    // ---- 16-bit buses ------------------------

    /// An access of any size to a bus that only has 16-bit ones.
    #[inline(always)]
    fn read_halves<T: BusWord>(addr: u32, mut read: impl FnMut(u32) -> u16) -> T {
        T::from_u32(match size_of::<T>() {
            1 => u32::from(read(addr & !1)).wrapping_shr((addr & 1) << 3),
            2 => read(addr).into(),
            _ => {
                let low = u32::from(read(addr));
                low | (u32::from(read(addr | 2)) << 16)
            }
        })
    }

    /// 8-bit writes have no effect.
    #[inline(always)]
    fn write_halves<T: BusWord>(addr: u32, val: T, mut write: impl FnMut(u32, u16)) {
        let val = val.into();
        match size_of::<T>() {
            1 => debug!("8-bit write to a 16-bit bus {addr:08X} {val:02X}"),
            2 => write(addr, val as u16),
            _ => {
                write(addr, val as u16);
                write(addr | 2, (val >> 16) as u16);
            }
        }
    }

    /// Whether the GBA slot belongs to `cpu`.
    const fn gba_slot_selected(&self, cpu: u16) -> bool {
        (self.ex_mem_cnt[0] >> 7) & 1 == cpu
    }

    fn gba_slot_read<T: BusWord>(&mut self, cpu: u16, addr: u32) -> T {
        if !self.gba_slot_selected(cpu) {
            return T::from_u32(0); // deselected CPU is 00h-filled
        }
        let slot = &mut self.gba_cart_slot;
        if addr & 0x0F00_0000 == 0x0A00_0000 {
            let bytes = (0..size_of::<T>() as u32)
                .map(|i| u32::from(slot.sram_read(addr | i)).wrapping_shl(i << 3));
            return T::from_u32(bytes.fold(0, |val, byte| val | byte));
        }
        Self::read_halves(addr, |addr| slot.rom_read(addr))
    }

    fn gba_slot_write<T: BusWord>(&mut self, cpu: u16, addr: u32, val: T) {
        if !self.gba_slot_selected(cpu) {
            return; // deselected CPU, skip the write
        }
        let slot = &mut self.gba_cart_slot;
        if addr & 0x0F00_0000 == 0x0A00_0000 {
            for i in 0..size_of::<T>() as u32 {
                slot.sram_write(addr | i, val.into().wrapping_shr(i << 3) as u8);
            }
        } else {
            Self::write_halves(addr, val, |addr, val| slot.rom_write(addr, val));
        }
    }

    fn wifi_read<T: BusWord>(&mut self, addr: u32) -> T {
        if self.power_control7 & (1 << 1) == 0 {
            return T::from_u32(0);
        }
        Self::read_halves(addr, |addr| self.wifi.read(addr))
    }

    fn wifi_write<T: BusWord>(&mut self, addr: u32, val: T) {
        if self.power_control7 & (1 << 1) != 0 {
            Self::write_halves(addr, val, |addr, val| self.wifi.write(addr, val));
        }
    }

    // ---- ARM9 memory map ---------------------

    // melonDS writes each access size out; the only differences are in IO and
    // the buses narrower than 32 bits. Addresses need not be aligned.

    /// Whether the engine whose palette or OAM is at `addr` is on.
    #[inline(always)]
    const fn gpu2d_powered(&self, addr: u32) -> bool {
        self.power_control9 & if addr & 0x400 != 0 { 1 << 9 } else { 1 << 1 } != 0
    }

    pub fn arm9_read<T: BusWord>(&mut self, addr: u32) -> T {
        if self.console_type == 1
            && let Some(val) = self.dsi_arm9_read(addr)
        {
            return val;
        }
        let addr = T::align(addr);

        if addr & 0xFFFF_F000 == 0xFFFF_0000 {
            return unsafe { self.arm9_bios.region().read(addr) };
        }

        match addr & 0xFF00_0000 {
            0x0200_0000 => return unsafe { self.main_ram_region().read(addr) },
            0x0300_0000 if !self.swram_arm9.mem.is_null() => {
                return unsafe { self.swram_arm9.read(addr) };
            }
            0x0400_0000 => return self.arm9_io_read(addr),
            0x0500_0000 => {
                if self.gpu2d_powered(addr) {
                    return self.gpu.read_palette(addr);
                }
            }
            0x0600_0000 => return self.gpu.arm9_read_vram(addr),
            0x0700_0000 => {
                if self.gpu2d_powered(addr) {
                    return self.gpu.read_oam(addr);
                }
            }
            0x0800_0000 | 0x0900_0000 | 0x0A00_0000 => return self.gba_slot_read(0, addr),
            _ => debug!("unknown arm9 read{} {addr:08X}", size_of::<T>() << 3),
        }
        T::from_u32(0)
    }

    pub fn arm9_write<T: BusWord>(&mut self, addr: u32, val: T) {
        if self.console_type == 1 && self.dsi_arm9_write(addr, val) {
            return;
        }
        let addr = T::align(addr);

        match addr & 0xFF00_0000 {
            0x0200_0000 => {
                self.jit_check_and_invalidate(0, JIT_MAIN_RAM, addr);
                unsafe { self.main_ram_region().write(addr, val) };
            }
            0x0300_0000 => {
                if !self.swram_arm9.mem.is_null() {
                    self.jit_check_and_invalidate(0, JIT_SHARED_WRAM, addr);
                    unsafe { self.swram_arm9.write(addr, val) };
                }
            }
            0x0400_0000 => self.arm9_io_write(addr, val),
            // there are no 8-bit writes
            0x0500_0000 | 0x0600_0000 | 0x0700_0000 if size_of::<T>() == 1 => {}
            0x0500_0000 => {
                if self.gpu2d_powered(addr) {
                    self.gpu.write_palette(addr, val);
                }
            }
            0x0600_0000 => {
                self.jit_check_and_invalidate(0, JIT_VRAM, addr);
                self.gpu.arm9_write_vram(addr, val);
            }
            0x0700_0000 => {
                if self.gpu2d_powered(addr) {
                    self.gpu.write_oam(addr, val);
                }
            }
            0x0800_0000 | 0x0900_0000 | 0x0A00_0000 => self.gba_slot_write(0, addr, val),
            _ => {
                debug!("unknown arm9 write{} {addr:08X} {:X}", size_of::<T>() << 3, val.into());
            }
        }
    }

    /// The block behind `addr`, if it is plain memory.
    #[must_use]
    pub const fn arm9_get_mem_region(&self, addr: u32, write: bool) -> Option<MemRegion> {
        if self.console_type == 1 {
            return self.dsi_arm9_get_mem_region(addr, write);
        }
        match addr & 0xFF00_0000 {
            0x0200_0000 => Some(self.main_ram_region()),
            0x0300_0000 if !self.swram_arm9.mem.is_null() => Some(self.swram_arm9),
            _ if addr & 0xFFFF_F000 == 0xFFFF_0000 && !write => Some(self.arm9_bios.region()),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) const fn main_ram_region(&self) -> MemRegion {
        MemRegion { mem: self.main_ram.region().mem, mask: self.main_ram_mask }
    }

    // ---- ARM7 memory map ---------------------

    /// Only code in the BIOS can read it, and its start only from there.
    const fn arm7_bios_readable(&self, addr: u32) -> bool {
        let pc = self.arm7.arm.r[15];
        let prot = self.arm7_bios_prot as u32;
        pc < ARM7_BIOS_SIZE as u32 && (addr >= prot || pc < prot)
    }

    /// What is at 03000000 for the ARM7.
    #[inline(always)]
    const fn arm7_lower_wram(&self) -> MemRegion {
        if self.swram_arm7.mem.is_null() { self.arm7_wram.region() } else { self.swram_arm7 }
    }

    pub fn arm7_read<T: BusWord>(&mut self, addr: u32) -> T {
        if self.console_type == 1
            && let Some(val) = self.dsi_arm7_read(addr)
        {
            return val;
        }
        let addr = T::align(addr);

        if addr < ARM7_BIOS_SIZE as u32 {
            // TODO: check the boundary? is it 4000 or higher on regular DS?
            if !self.arm7_bios_readable(addr) {
                return T::from_u32(0xFFFF_FFFF);
            }
            return unsafe { self.arm7_bios.region().read(addr) };
        }

        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 => return unsafe { self.main_ram_region().read(addr) },
            0x0300_0000 => return unsafe { self.arm7_lower_wram().read(addr) },
            0x0380_0000 => return unsafe { self.arm7_wram.region().read(addr) },
            0x0400_0000 => return self.arm7_io_read(addr),
            0x0480_0000 if addr < 0x0481_0000 => return self.wifi_read(addr),
            0x0600_0000 | 0x0680_0000 => return self.gpu.read_vram_arm7(addr),
            0x0800_0000..=0x0A80_0000 => return self.gba_slot_read(1, addr),
            _ => {
                debug!(
                    "unknown arm7 read{} {addr:08X} {:08X}",
                    size_of::<T>() << 3,
                    self.arm7.r[15]
                );
            }
        }
        T::from_u32(0)
    }

    pub fn arm7_write<T: BusWord>(&mut self, addr: u32, val: T) {
        if self.console_type == 1 && self.dsi_arm7_write(addr, val) {
            return;
        }
        let addr = T::align(addr);

        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 => {
                self.jit_check_and_invalidate(1, JIT_MAIN_RAM, addr);
                unsafe { self.main_ram_region().write(addr, val) };
            }
            0x0300_0000 => {
                if self.swram_arm7.mem.is_null() {
                    self.jit_check_and_invalidate(1, JIT_WRAM7, addr);
                } else {
                    self.jit_check_and_invalidate(1, JIT_SHARED_WRAM, addr);
                }
                unsafe { self.arm7_lower_wram().write(addr, val) };
            }
            0x0380_0000 => {
                self.jit_check_and_invalidate(1, JIT_WRAM7, addr);
                unsafe { self.arm7_wram.region().write(addr, val) };
            }
            0x0400_0000 => self.arm7_io_write(addr, val),
            0x0480_0000 if addr < 0x0481_0000 => self.wifi_write(addr, val),
            0x0600_0000 | 0x0680_0000 => {
                self.jit_check_and_invalidate(1, JIT_VWRAM, addr);
                self.gpu.write_vram_arm7(addr, val);
            }
            0x0800_0000..=0x0A80_0000 => self.gba_slot_write(1, addr, val),
            // The ARM7 BIOS itself writes there.
            0x0000_0000 | 0x0080_0000 => {}
            _ => debug!(
                "unknown arm7 write{} {addr:08X} {:X} @ {:08X}",
                size_of::<T>() << 3,
                val.into(),
                self.arm7.r[15]
            ),
        }
    }

    /// `JIT.CheckAndInvalidate<num, region>`, when the JIT is on.
    #[inline(always)]
    #[allow(clippy::unused_self)]
    pub(crate) fn jit_check_and_invalidate(&mut self, num: u32, region: u32, addr: u32) {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if let Some(jit) = self.jit.as_mut() {
            jit.check_and_invalidate(num, region, addr);
        }
        #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
        let _ = (num, region, addr);
    }

    /// `ARM9.Execute<mode>()`, with the JIT when it is on.
    fn arm9_execute<const GDB: bool>(&mut self) {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if self.jit.is_some() {
            self.arm9.execute_jit();
            return;
        }
        self.arm9.execute::<GDB>();
    }

    /// `ARM7.Execute<mode>()`, with the JIT when it is on.
    fn arm7_execute<const GDB: bool>(&mut self) {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if self.jit.is_some() {
            self.arm7.execute_jit();
            return;
        }
        self.arm7.execute::<GDB>();
    }

    /// `NDS::SetGdbArgs`: `None` closes both CPUs' stubs.
    pub fn set_gdb_args(&mut self, args: Option<GdbArgs>) {
        self.arm9.set_gdb_args(args);
        self.arm7.set_gdb_args(args);
        self.enable_gdb_stub = args.is_some();
    }

    #[must_use]
    pub const fn is_gdb_stub_enabled(&self) -> bool {
        self.enable_gdb_stub
    }

    /// `NDS::SetJITArgs`: `None` turns the JIT off.
    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    pub fn set_jit_args(&mut self, args: Option<crate::armjit::JitArgs>) {
        match (args, self.jit.as_mut()) {
            // If we want to turn the JIT on...
            (Some(args), Some(jit)) => jit.set_jit_args(args),
            (Some(args), None) => {
                let nds = NdsPtr::new(self);
                self.jit = Some(crate::armjit::ArmJit::new(nds, args));
            }
            // Else if we want to turn the JIT off, and it wasn't already off...
            (None, Some(_)) => {
                self.jit = None;
                // the JIT doesn't really pipeline; the interpreter picks up
                // from a filled pipeline, as with a JIT savestate
                self.arm9.fill_pipeline();
                self.arm7.fill_pipeline();
            }
            (None, None) => {}
        }
        // The interpreter's pipeline and the JIT's lookup are each other's
        // stale state.
        self.arm9.fast_block_lookup_start = 0;
        self.arm9.fast_block_lookup_size = 0;
        self.arm7.fast_block_lookup_start = 0;
        self.arm7.fast_block_lookup_size = 0;
    }

    #[cfg(all(feature = "jit", target_arch = "x86_64"))]
    #[must_use]
    pub const fn is_jit_enabled(&self) -> bool {
        self.jit.is_some()
    }

    #[must_use]
    pub const fn arm7_get_mem_region(&self, addr: u32, write: bool) -> Option<MemRegion> {
        if self.console_type == 1 {
            return self.dsi_arm7_get_mem_region(addr);
        }
        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 => Some(self.main_ram_region()),
            // note on this, and why we can only cover it in one particular case:
            // it is typical for games to map all shared WRAM to the ARM7
            // then access all the WRAM as one contiguous block starting at 0x037F8000
            // this case needs a bit of a hack to cover
            // it's not really worth bothering anyway
            0x0300_0000 if self.swram_arm7.mem.is_null() => Some(self.arm7_wram.region()),
            0x0380_0000 => Some(self.arm7_wram.region()),
            // BIOS. ARM7 PC has to be within range.
            _ if addr < ARM7_BIOS_SIZE as u32 && !write && self.arm7_bios_readable(addr) => {
                Some(self.arm7_bios.region())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both CPUs looping in main RAM.
    fn running_console() -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.arm9_write::<u32>(0x0200_0000, 0xEAFF_FFFE); // B .
        nds.arm9.jump_to(0x0200_0000, false);
        nds.arm7.jump_to(0x0200_0000, false);
        nds.start();
        nds
    }

    #[test]
    fn frames_have_263_scanlines_and_interrupt() {
        let mut nds = running_console();
        nds.arm9_write::<u16>(0x0400_0304, 0x820F);
        nds.arm9_write::<u16>(0x0400_0004, 1 << 3); // VBlank interrupt
        nds.arm9_write::<u32>(0x0400_0000, 0x1_0000);
        nds.arm9_write::<u16>(0x0500_0000, 0x001F);
        for frame in 1..=3_u32 {
            assert_eq!(nds.run_frame(), 263);
            assert_eq!((nds.num_frames, nds.num_lag_frames), (frame, frame));
            assert_eq!(nds.if_, [1, 0]);
            nds.arm9_write::<u32>(0x0400_0214, 1);
        }
        // 263 lines of 355 dots, 6 cycles each
        assert!(nds.sys_clock_cycles(0).abs_diff(3 * 263 * 355 * 6) < 100);

        let [top, bottom] = nds.gpu.framebuffers().expect("software renderer");
        assert!(top.iter().all(|pixel| *pixel == 0xFFFB_0000), "{:08X}", top[0]);
        assert!(bottom.iter().all(|pixel| *pixel == 0xFFFF_FFFF), "{:08X}", bottom[0]);
    }

    /// Lets the ARM9 idle until `time` and runs the events up to it.
    fn advance(nds: &mut Nds, time: u64) {
        nds.arm9_timestamp = time << 1;
        nds.run_system(time);
    }

    #[test]
    fn division_results_and_delay() {
        let cases: [(u16, u64, u64, u64, u64); 7] = [
            (0, 0xFFFF_FFF9, 2, 0xFFFF_FFFF_FFFF_FFFD, 0xFFFF_FFFF_FFFF_FFFF), // -7 / 2
            (0, 5, 0, 0x0000_0000_FFFF_FFFF, 5),
            (0, 0xFFFF_FFFB, 0, 0xFFFF_FFFF_0000_0001, 0xFFFF_FFFF_FFFF_FFFB), // -5 / 0
            (0, 0x8000_0000, 0xFFFF_FFFF, 0x8000_0000, 0x55), // keeps the remainder
            (1, 0x1_0000_0000, 0x7_0000_0003, 0x5555_5555, 1),
            (2, 1 << 63, u64::MAX, 1 << 63, 0),
            (3, 10, 0, u64::MAX, 10),
        ];
        for (mode, num, den, quotient, remainder) in cases {
            let mut nds = Nds::new_for_test();
            nds.div_cnt = mode;
            (nds.div_numerator, nds.div_denominator, nds.div_remainder) = (num, den, 0x55);
            nds.start_div();
            let (busy, done) = if mode == 0 { (17, 18) } else { (33, 34) };
            advance(&mut nds, busy);
            assert_eq!(nds.div_cnt, 0x8000 | mode, "still busy");
            advance(&mut nds, done);
            assert_eq!((nds.div_quotient, nds.div_remainder), (quotient, remainder), "mode {mode}");
            assert_eq!(nds.div_cnt, mode | if den == 0 { 0x4000 } else { 0 });
        }
    }

    #[test]
    fn square_root() {
        for (cnt, val, res) in [(0, 0xFFFF_FFFF_0000_0010, 4), (1, u64::MAX, u32::MAX), (1, 99, 9)]
        {
            let mut nds = Nds::new_for_test();
            (nds.sqrt_cnt, nds.sqrt_val) = (cnt, val);
            nds.start_sqrt();
            advance(&mut nds, 13);
            assert_eq!((nds.sqrt_cnt, nds.sqrt_res), (cnt, res));
        }
    }

    #[test]
    fn timers_cascade_and_interrupt() {
        let mut nds = Nds::new_for_test();
        nds.ime[0] = 1;
        nds.ie[0] = 1 << IRQ_TIMER0.wrapping_add(1);
        nds.timers[0].reload = 0xFFFF;
        nds.timers[1].reload = 0xFFFE;
        nds.timer_start(0, 0x80 | 1); // every 64 cycles
        nds.timer_start(1, 0x80 | 0x40 | 0x04); // count-up, IRQ

        nds.arm9_timestamp = 127 << 1;
        nds.run_timers(0);
        assert_eq!(nds.timer_get_counter(1), 0xFFFF);
        assert!(!nds.arm9.irq);
        nds.arm9_timestamp = 128 << 1;
        nds.run_timers(0);
        assert_eq!(nds.timer_get_counter(1), 0xFFFE);
        assert!(nds.arm9.irq);
    }

    #[test]
    fn shared_wram_mapping() {
        let mut nds = Nds::new_for_test();
        nds.map_shared_wram(0);
        nds.arm9_write(0x0300_0000, 0x1111_u16);
        nds.arm9_write(0x0300_4000, 0x2222_u16);
        nds.arm7_write(0x0300_0000, 0x3333_u16); // its own WRAM
        assert_eq!(nds.arm7_read::<u16>(0x0380_0000), 0x3333);

        nds.map_shared_wram(1);
        assert_eq!(nds.arm9_read::<u16>(0x0300_0000), 0x2222);
        assert_eq!(nds.arm7_read::<u16>(0x0300_4000), 0x1111);
        nds.map_shared_wram(3);
        assert_eq!(nds.arm9_read::<u16>(0x0300_0000), 0);
        assert_eq!(nds.arm7_read::<u16>(0x0300_4000), 0x2222);
    }

    #[test]
    fn arm7_bios_is_protected() {
        let mut nds = Nds::new_for_test();
        nds.set_arm7_bios(&[0x12; ARM7_BIOS_SIZE]);
        nds.arm7_bios_prot = 0x1204;
        nds.arm7.r[15] = 0x2000;
        assert_eq!(nds.arm7_read::<u32>(0x1200), u32::MAX);
        assert_eq!(nds.arm7_read::<u32>(0x1204), 0x1212_1212);
        nds.arm7.r[15] = 0x0200_0000;
        assert_eq!(nds.arm7_read::<u8>(0x1204), 0xFF);
    }

    #[test]
    fn keypad_interrupt() {
        let mut nds = Nds::new_for_test();
        nds.key_cnt = [0x4001, 0xC003]; // A; A and B
        nds.set_key_mask(0xFFE);
        assert_eq!(nds.if_, [1 << IRQ_KEYPAD, 0]);
        nds.set_key_mask(0xFFC);
        assert_eq!(nds.if_[1], 1 << IRQ_KEYPAD);
    }

    #[test]
    fn halted_cpu_wakes_up_for_an_interrupt() {
        let mut nds = Nds::new_for_test();
        nds.ie = [1 << IRQ_RTC; 2];
        nds.ime = [1; 2];
        nds.arm9.halt(1);
        nds.arm9.cpsr = 0x1F;
        nds.arm9_target = 100;
        nds.arm9.execute::<false>();
        assert_eq!(nds.arm9_timestamp, 100, "slept through");

        nds.set_irq(0, IRQ_RTC);
        nds.arm9_target = 101;
        nds.arm9.execute::<false>();
        assert_eq!((nds.arm9.cpsr & 0xFF, nds.arm9.r_irq[2]), (0xD2, 0x1F));
        assert_eq!(nds.arm9.halted, 0);
    }

    #[test]
    fn savestate_round_trip() {
        let mut nds = Nds::new_for_test();
        nds.arm9_write(0x0200_1234, 0xCAFE_F00D_u32);
        nds.map_shared_wram(2);
        nds.arm9.cp15_write(0x910, 0x0300_000A);
        nds.arm9.cp15_write(0x100, 0x0001_2078);
        nds.arm9.r[5] = 77;
        nds.start_sqrt();
        let mut file = Savestate::new_saving();
        assert!(nds.do_savestate(&mut file));
        let state = file.finish().expect("saved");

        let mut nds = Nds::new_for_test();
        assert!(nds.do_savestate(&mut Savestate::new_loading(state)));
        assert_eq!(nds.arm9_read::<u32>(0x0200_1234), 0xCAFE_F00D);
        assert_eq!((nds.arm9.r[5], nds.arm9.dtcm_base, nds.wram_cnt), (77, 0x0300_0000, 2));
        advance(&mut nds, 13);
        assert_eq!(nds.sqrt_cnt, 0, "the event came along");
    }
}
