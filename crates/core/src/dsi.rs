//! `DSi.cpp`: what the DSi adds to the DS. Its components are `Nds` fields
//! that sit idle on a DS; this file has the system control registers (SCFG),
//! the new shared WRAM (NWRAM), the DSi's memory map and I/O ports, and the
//! ways it boots.
//!
//! melonDS's `DSi` derives from `NDS` and overrides the memory map; here the
//! `Nds` functions call the `dsi_*` ones first when `console_type` is 1, and
//! go on with their own when those decline the address.
//!
//! What is marked TODO(port) below waits for the DSi component it names.

use std::io::{Read, Seek, SeekFrom};

use crate::{
    arm::ArmCpu,
    crc32::crc32,
    dsi_aes::{DsiAes, bswap128},
    dsi_dsp::DsiDsp,
    dsi_nand::{DsiFirmwareSystemSettings, DsiHardwareInfoN, DsiSerialData, NandImage, NandMount},
    logging::{debug, error, info, warn},
    mem::{BusWord, HeapMem, MemRegion},
    nds::{
        EVENT_DSI_CART1_POWER, EVENT_DSI_CART2_POWER, JIT_MAIN_RAM, JIT_VRAM, MEM7_VRAM, MEM9_VRAM,
        Nds, NdsPtr,
    },
    nds_cart::NdsCartSlot,
    nds_io::{byte_at, high, low},
    savestate::Savestate,
    spi_firmware::header::WIFI_BOARD,
    tiny_aes::AesCtx,
};

/// `NWRAMSize`: each of the three banks.
pub const NWRAM_SIZE: usize = 0x4_0000;
/// `DSiBIOSSize`: each of the ARM9i and ARM7i BIOS images.
pub const DSI_BIOS_SIZE: usize = 0x1_0000;

pub const ARM7I_BIOS_LOW_CRC32: u32 = 0x5434_691D;
pub const ARM9I_BIOS_LOW_CRC32: u32 = 0x11E7_C1EA;
pub const ARM7I_BIOS_CRC32: u32 = 0x4316_CC42;
pub const ARM9I_BIOS_CRC32: u32 = 0xBAE8_4F6C;

/// `SCFG_DSiLoaderHack`: a bit of `SCFG_EXT[0]` the hardware does not have.
pub const SCFG_DSI_LOADER_HACK: u32 = 1 << 30;

/// `memregion_NewSharedWRAM_A` to `_C`, for the JIT.
const JIT_NWRAM: [u32; 3] = [15, 16, 17];

/// `WifiBoard::W015`.
const WIFI_BOARD_W015: u8 = 0x1;

/// The state `DSi` adds to `NDS` that is not a component of its own.
pub struct Dsi {
    pub scfg_bios: u16,
    pub scfg_clock9: u16,
    pub scfg_clock7: u16,
    pub scfg_ext: [u32; 2],
    pub scfg_mc: u16,
    pub scfg_cart_insert_delay: u16,
    pub scfg_cart_power_off_delay: u16,
    pub scfg_rst: u16,

    /// Whether both DSi BIOS images are whole, so that the console boots
    /// from them rather than from boot2 loaded out of the NAND.
    pub full_bios_boot: bool,

    pub arm9i_bios: HeapMem,
    pub arm7i_bios: HeapMem,

    /// `NWRAM_A`, `NWRAM_B`, `NWRAM_C`.
    pub nwram: [HeapMem; 3],
    /// `NWRAMMap_A` to `_C`: by bank, then by who sees it (ARM9, ARM7, DSP),
    /// the part of the bank each slot shows. Bank A has 4 slots of 64 KiB,
    /// for the CPUs only; B and C have 8 of 32 KiB.
    nwram_map: [[[Option<u8>; 8]; 3]; 3],
    /// By CPU, then by bank.
    nwram_start: [[u32; 3]; 2],
    nwram_end: [[u32; 3]; 2],
    nwram_mask: [[u32; 3]; 2],

    /// `MBK`, by CPU: MBK1 to MBK9. MBK1-5 and MBK9 are the same for both.
    pub mbk: [[u32; 9]; 2],

    /// `NDMACnt`, by CPU.
    pub ndma_cnt: [u32; 2],

    gpio_data: u8,
    gpio_dir: u8,
    gpio_iedge_sel: u8,
    gpio_ie: u8,
    gpio_wifi: u16,
}

impl Dsi {
    /// `nwram` is where the banks live: `JIT.Memory`'s block, or the heap.
    #[must_use]
    pub fn new(nwram: [HeapMem; 3]) -> Self {
        Self {
            scfg_bios: 0,
            scfg_clock9: 0,
            scfg_clock7: 0,
            scfg_ext: [0; 2],
            scfg_mc: 0,
            scfg_cart_insert_delay: 0,
            scfg_cart_power_off_delay: 0,
            scfg_rst: 0,
            full_bios_boot: false,
            arm9i_bios: HeapMem::new(DSI_BIOS_SIZE),
            arm7i_bios: HeapMem::new(DSI_BIOS_SIZE),
            nwram,
            nwram_map: [[[None; 8]; 3]; 3],
            nwram_start: [[0; 3]; 2],
            nwram_end: [[0; 3]; 2],
            nwram_mask: [[0; 3]; 2],
            mbk: [[0; 9]; 2],
            ndma_cnt: [0; 2],
            gpio_data: 0,
            gpio_dir: 0,
            gpio_iedge_sel: 0,
            gpio_ie: 0,
            gpio_wifi: 0,
        }
    }
}

/// Bank `bank`'s slot size as a shift, its number of parts, and the first
/// MBK word that maps them.
const fn nwram_bank_layout(bank: usize) -> (u32, usize, usize) {
    match bank {
        0 => (16, 4, 0),
        1 => (15, 8, 1),
        _ => (15, 8, 3),
    }
}

/// The 16 bytes at `addr` in `mem`.
fn block_at(mem: &[u8], addr: usize) -> [u8; 16] {
    let mut out = [0; 16];
    out.copy_from_slice(&mem[addr..][..16]);
    out
}

/// Reads `buf` from `pos` in the file, leaving what cannot be read as it is.
fn read_at(file: &mut std::fs::File, pos: u64, buf: &mut [u8]) {
    if file.seek(SeekFrom::Start(pos)).is_ok() {
        let _ = file.read_exact(buf);
    }
}

impl Nds {
    // ---- BIOS images -------------------------

    pub fn set_arm9i_bios(&mut self, bios: &[u8; DSI_BIOS_SIZE]) {
        self.dsi.arm9i_bios.bytes_mut().copy_from_slice(bios);
    }

    pub fn set_arm7i_bios(&mut self, bios: &[u8; DSI_BIOS_SIZE]) {
        self.dsi.arm7i_bios.bytes_mut().copy_from_slice(bios);
    }

    #[must_use]
    pub const fn arm9i_bios(&self) -> &[u8] {
        self.dsi.arm9i_bios.bytes()
    }

    #[must_use]
    pub const fn arm7i_bios(&self) -> &[u8] {
        self.dsi.arm7i_bios.bytes()
    }

    /// `GetConsoleID`: from the NAND, or 0 without one.
    #[must_use]
    pub fn console_id(&self) -> u64 {
        self.sdmmc.nand().map_or(0, NandImage::console_id)
    }

    // ---- Cartridge slots ---------------------

    /// `NDSCartSlots[num]`: the slot the I/O ports, IRQs and DMA triggers of
    /// cartridge slot `num` reach, which `SCFG_MC` bit 15 can swap.
    pub const fn cart_slot(&mut self, num: usize) -> &mut NdsCartSlot {
        if (num == 1) == self.nds_cart_slots_swapped {
            &mut self.nds_cart_slot
        } else {
            &mut self.nds_cart_slot2
        }
    }

    pub(crate) fn dsi_register_events(&mut self) {
        self.register_event_funcs(EVENT_DSI_CART1_POWER, &[Self::cart_power_off_event]);
        self.register_event_funcs(EVENT_DSI_CART2_POWER, &[Self::cart_power_off_event]);
        DsiDsp::register_events(self);
    }

    // ---- Reset -------------------------------

    /// The start of `DSi::Reset`, before `NDS::Reset`.
    pub(crate) fn dsi_check_full_bios_boot(&mut self) {
        // determine if we can do a full BIOS boot
        // if we have incomplete BIOS dumps, we need to manually load boot2 from NAND

        let (bios9, bios7) = (self.dsi.arm9i_bios.bytes(), self.dsi.arm7i_bios.bytes());
        let crc_low = [crc32(&bios9[..0x8000], 0), crc32(&bios7[..0x8000], 0)];
        let crc_full = [crc32(bios9, 0), crc32(bios7, 0)];

        let bios9full = crc_low[0] != ARM9I_BIOS_LOW_CRC32 || crc_full[0] == ARM9I_BIOS_CRC32;
        let bios7full = crc_low[1] != ARM7I_BIOS_LOW_CRC32 || crc_full[1] == ARM7I_BIOS_CRC32;
        self.dsi.full_bios_boot = bios9full && bios7full;
        debug!("DSi: full BIOS boot = {}", u8::from(self.dsi.full_bios_boot));
    }

    /// The rest of `DSi::Reset`, after `NDS::Reset`.
    pub(crate) fn dsi_reset(&mut self) {
        // The SOUNDBIAS register does nothing on DSi
        self.spu.set_apply_bias(false);
        self.key_input &= !(1 << (16 + 6));
        self.map_shared_wram(3);

        self.nds_cart_slot2.reset();

        self.dsi.ndma_cnt = [0; 2];
        for ndma in &mut self.ndmas {
            ndma.reset();
        }

        self.i2c.reset();
        self.i2s.reset();
        self.cam_module.reset();
        self.dsp.reset();

        self.load_nand();

        self.sdmmc.reset();
        self.sdio.reset();

        self.aes.reset();

        if self.dsi.full_bios_boot {
            self.dsi.scfg_bios = 0x0000;
            self.arm7_bios_prot = 0;
        } else {
            self.dsi.scfg_bios = 0x0101;
            self.arm7_bios_prot = 0x20;
        }

        self.dsi.scfg_clock9 = 0x0187; // CHECKME
        self.dsi.scfg_clock7 = 0x0187;
        self.dsi.scfg_ext = [0x8307_F100, 0x93FF_FB06];
        self.dsi.scfg_mc = 0x0010 | u16::from(self.nds_cart_slot.cart().is_none());
        self.dsi.scfg_cart_insert_delay = 0xFFFF;
        self.dsi.scfg_cart_power_off_delay = 0xFFFF;
        self.dsi.scfg_rst = 0;

        self.dsp.set_rst_line(false);

        self.dsi.gpio_data = 0xFF; // these actually initialize to high after reset
        self.dsi.gpio_dir = 0x80; // enable sound out, all others input
        self.dsi.gpio_iedge_sel = 0;
        self.dsi.gpio_ie = 0;
        self.dsi.gpio_wifi = 0;

        // LCD init flag
        self.gpu.disp_stat[0] |= 1 << 6;
        self.gpu.disp_stat[1] |= 1 << 6;

        self.update_vram_timings();
    }

    /// `DoSavestateExtra`.
    pub(crate) fn dsi_do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"DSIG");

        for bank in &mut self.dsi.nwram {
            file.var_array(bank.bytes_mut());
        }

        file.var(&mut self.dsi.scfg_bios);
        file.var(&mut self.dsi.scfg_clock9);
        file.var(&mut self.dsi.scfg_clock7);
        file.var(&mut self.dsi.scfg_ext);
        file.var(&mut self.dsi.scfg_mc);
        file.var(&mut self.dsi.scfg_cart_insert_delay);
        file.var(&mut self.dsi.scfg_cart_power_off_delay);
        file.var(&mut self.dsi.scfg_rst);

        if file.saving() {
            file.var_array(&mut self.dsi.mbk[0][..8]);
            file.var_array(&mut self.dsi.mbk[1][5..8]);
            file.var(&mut self.dsi.mbk[0][8]);
        } else {
            self.set_scfg_clock9(self.dsi.scfg_clock9);
            //SetScfgMC(SCFG_MC, 0xFFFF);

            self.dsi.mbk[0][8] = 0;
            self.dsi.mbk[1][8] = 0;

            let mut mbk = [0_u32; 12];
            file.var(&mut mbk);
            self.apply_mbk(&mbk);
        }

        self.nds_cart_slot2.do_savestate(file);

        for ndma in &mut self.ndmas {
            ndma.do_savestate(file);
        }

        self.aes.do_savestate(file);
        self.dsp.do_savestate(file);
        self.i2c.do_savestate(file);
        self.i2s.do_savestate(file);
        self.cam_module.do_savestate(file);
        self.sdmmc.do_savestate(file);
        self.sdio.do_savestate(file);

        self.update_vram_timings();
    }

    /// Maps the new WRAM as the 12 words from MBK1 to MBK9 say, as savestates,
    /// DSi headers and the NAND keep them.
    fn apply_mbk(&mut self, mbk: &[u32; 12]) {
        for (num, byte) in (0..).zip(mbk[0].to_le_bytes()) {
            self.map_nwram_a(num, byte);
        }
        for (num, byte) in (0..).zip(mbk[1].to_le_bytes().into_iter().chain(mbk[2].to_le_bytes())) {
            self.map_nwram_b(num, byte);
        }
        for (num, byte) in (0..).zip(mbk[3].to_le_bytes().into_iter().chain(mbk[4].to_le_bytes())) {
            self.map_nwram_c(num, byte);
        }

        for (num, val) in (0..).zip(&mbk[5..8]) {
            self.map_nwram_range(0, num, *val);
        }
        for (num, val) in (0..).zip(&mbk[8..11]) {
            self.map_nwram_range(1, num, *val);
        }

        let mbk9 = mbk[11] & 0x00FF_FF0F;
        self.dsi.mbk[0][8] = mbk9;
        self.dsi.mbk[1][8] = mbk9;
    }

    /// `SetCartInserted`.
    pub fn set_cart_inserted(&mut self, inserted: bool) {
        // update SCFG_MC
        // if ejecting a cart, we should also switch to power state 3, and schedule the power-off timer

        if inserted {
            self.dsi.scfg_mc &= !(1 << 0);
        } else {
            let delay = i32::from(self.dsi.scfg_cart_power_off_delay) << 9;
            self.schedule_event(EVENT_DSI_CART1_POWER, false, delay, 0, 0);
            self.dsi.scfg_mc |= (1 << 0) | (3 << 2);
            self.nds_cart_slot.set_power_state(3);
        }
    }

    // ---- Direct boot -------------------------

    /// `DSi::NeedsDirectBoot`.
    pub(crate) fn dsi_needs_direct_boot(&self) -> bool {
        // If no NAND is present, direct boot is required.
        self.sdmmc.nand().is_none()
    }

    /// `DSi::DecryptModcryptArea`.
    fn decrypt_modcrypt_area(&mut self, offset: u32, size: u32, iv: &[u8; 16]) {
        if offset == 0 || size == 0 {
            return;
        }

        let Some(cart) = self.nds_cart_slot.cart() else { return };
        let header = cart.common().header.clone();
        let hb = header.bytes();

        let tmp = if (hb[0x1C] & (1 << 4)) != 0 || (hb[0x1BF] & (1 << 7)) != 0 {
            // dev key
            // melonDS copies it into the key, then overwrites that from a
            // block this branch never sets; the dev key is what is meant.
            block_at(&cart.common().rom, 0)
        } else {
            let game_code = header.game_code().to_le_bytes();
            let mut key_x = [0; 16];
            key_x[0..4].copy_from_slice(&0x746E_694E_u32.to_le_bytes());
            key_x[4..8].copy_from_slice(&0x6F64_6E65_u32.to_le_bytes());
            key_x[8..12].copy_from_slice(&game_code);
            for (dst, src) in key_x[12..16].iter_mut().zip(game_code.iter().rev()) {
                *dst = *src;
            }

            let key_y = block_at(hb, 0x350);

            DsiAes::derive_normal_key(&key_x, &key_y)
        };

        let key = bswap128(&tmp);
        let mut ctx = AesCtx::default();
        ctx.init_iv(&key, &bswap128(iv));

        // find a matching binary area

        let rounded_size = size.wrapping_add(0xF) & !0xF;

        // CHECKME: GBAtek says the modcrypt area should be the same size, or bigger,
        // than the binary area being considered
        // but I have seen modcrypt areas smaller than the ARM9i binary
        let binary_good = |rom_offset: u32, bin_size: u32| {
            offset >= rom_offset
                && offset.wrapping_add(rounded_size)
                    <= rom_offset.wrapping_add(bin_size.wrapping_add(0xF) & !0xF)
        };

        let (binary_addr, _binary_size) =
            if binary_good(header.arm9_rom_offset(), header.arm9_size()) {
                (header.arm9_ram_address(), header.arm9_size())
            } else if binary_good(header.arm7_rom_offset(), header.arm7_size()) {
                (header.arm7_ram_address(), header.arm7_size())
            } else if binary_good(header.dsi_arm9i_rom_offset(), header.dsi_arm9i_size()) {
                (header.dsi_arm9i_ram_address(), header.dsi_arm9i_size())
            } else if binary_good(header.dsi_arm7i_rom_offset(), header.dsi_arm7i_size()) {
                (header.dsi_arm7i_ram_address(), header.dsi_arm7i_size())
            } else {
                return;
            };

        for i in (0..size).step_by(16) {
            let addr = binary_addr.wrapping_add(i);
            let mut data = [0_u8; 16];
            for (j, word) in (0..).zip(data.as_chunks_mut::<4>().0) {
                *word = self.arm9_read::<u32>(addr.wrapping_add(j << 2)).to_le_bytes();
            }

            let mut tmp = bswap128(&data);
            ctx.ctr_xcrypt_buffer(&mut tmp);
            let data = bswap128(&tmp);

            for (j, word) in (0..).zip(data.as_chunks::<4>().0) {
                self.arm9_write(addr.wrapping_add(j << 2), u32::from_le_bytes(*word));
            }
        }
    }

    /// `DSi::SetupDirectBoot`, in place of `NDS::SetupDirectBoot`.
    pub(crate) fn dsi_setup_direct_boot(&mut self) {
        // melonDS reads the cart in the slot while changing the rest.
        let this = NdsPtr(self);
        let Some(cart) = this.nds_cart_slot.cart() else { return };
        let common = cart.common();
        let (header, rom, cart_id) = (&common.header, &common.rom, common.chip_id);
        let hb = header.bytes();
        let word_at =
            |offset: usize| u32::from_le_bytes(*rom[offset..].first_chunk().unwrap_or(&[0; 4]));

        // TODO properly setup SCFG_EXT

        // TODO: add controls for forcing DS or DSi mode?
        let dsmode = header.unit_code() & 0x02 == 0;

        if dsmode {
            self.dsi.scfg_bios = 0x0303;

            // no NWRAM Mapping
            for i in 0..4 {
                self.map_nwram_a(i, 0);
            }
            for i in 0..8 {
                self.map_nwram_b(i, 0);
            }
            for i in 0..8 {
                self.map_nwram_c(i, 0);
            }

            // No NWRAM Window
            for i in 0..3 {
                self.map_nwram_range(0, i, 0);
                self.map_nwram_range(1, i, 0);
            }

            self.map_shared_wram(3);

            self.spi.tsc.set_mode(0x00);
            self.set_scfg_clock9(0x0000);

            self.dsi.scfg_ext[0] &= !0xC000;
            self.apply_new_ram_size(0);
        } else {
            self.dsi.scfg_bios = 0x0101;

            // WRAM mapping

            self.dsi.mbk[0][8] = 0;
            self.dsi.mbk[1][8] = 0;

            let mbk: [u32; 12] = std::array::from_fn(|i| word_at(0x180_usize.wrapping_add(i << 2)));
            self.apply_mbk(&mbk);

            self.map_shared_wram((mbk[11] >> 24) as u8);

            if hb[0x1BF] & (1 << 0) == 0 {
                self.spi.tsc.set_mode(0x00);
            }
        }

        // setup main RAM data
        // TODO: verify what changes when loading a DS-mode ROM

        if dsmode {
            for i in (0..0x170_u32).step_by(4) {
                self.arm9_write(0x027F_FE00_u32.wrapping_add(i), word_at(i as usize));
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
        } else {
            // CHECKME: some of these are 'only for NDS ROM', presumably
            // only for when loading a cart? (as opposed to DSiWare)

            for i in (0..0x160_u32).step_by(4) {
                let word = word_at(i as usize);
                self.arm9_write(0x02FF_FA80_u32.wrapping_add(i), word);
                self.arm9_write(0x02FF_FE00_u32.wrapping_add(i), word);
            }

            for i in (0..0x1000_u32).step_by(4) {
                let word = word_at(i as usize);
                self.arm9_write(0x02FF_C000_u32.wrapping_add(i), word);
                self.arm9_write(0x02FF_E000_u32.wrapping_add(i), word);
            }

            // If a NAND image is installed, and it's valid...
            let nand_data = self.sdmmc.nand_mut().and_then(NandMount::new).map(|mut nand| {
                let mut userdata = DsiFirmwareSystemSettings([0; 432]);
                nand.read_user_data(&mut userdata);
                let mut hwinfo_s = DsiSerialData([0; 164]);
                nand.read_serial_data(&mut hwinfo_s);
                let mut hwinfo_n: DsiHardwareInfoN = [0; 0x9C];
                nand.read_hardware_info_n(&mut hwinfo_n);
                (userdata, hwinfo_s, hwinfo_n)
            });
            if let Some((userdata, hwinfo_s, hwinfo_n)) = nand_data {
                let regions: [(u32, &[u8]); 3] = [
                    (0x0200_0400, &userdata.0[0x88..][..0x128]),
                    (0x0200_0600, &hwinfo_n[0x88..][..0x14]),
                    (0x02FF_FD68, &hwinfo_s.0[0x88..][..0x18]),
                ];
                for (base, bytes) in regions {
                    for (i, word) in (0..).zip(bytes.as_chunks::<4>().0) {
                        self.arm9_write(base.wrapping_add(i << 2), u32::from_le_bytes(*word));
                    }
                }
            }

            let nwifiver = self.spi.firmware_mem.firmware.header()[WIFI_BOARD];
            self.arm9_write(0x0200_05E0, nwifiver);

            // TODO: these should be taken from the wifi firmware in NAND
            // but, hey, this works too.
            if nwifiver == WIFI_BOARD_W015 {
                self.arm9_write(0x0200_05E2, 0xB57E_u16);
                self.arm9_write(0x0200_05E4, 0x0050_0400_u32);
                self.arm9_write(0x0200_05E8, 0x0050_0000_u32);
                self.arm9_write(0x0200_05EC, 0x0002_E000_u32);
            } else {
                self.arm9_write(0x0200_05E2, 0x5BCA_u16);
                self.arm9_write(0x0200_05E4, 0x0052_0000_u32);
                self.arm9_write(0x0200_05E8, 0x0052_0000_u32);
                self.arm9_write(0x0200_05EC, 0x0002_0000_u32);
            }

            // TODO: the shit at 02FFD7B0..02FFDC00
            // and some other extra shit?

            self.arm9_write(0x02FF_FC00, cart_id);
            self.arm9_write(0x02FF_FC40, 0x0001_u16); // boot indicator

            self.arm9_write(0x02FF_FDFA, self.i2c.bptwl.boot_flag() | 0x80);
            self.arm9_write(0x02FF_FDFB, 0x01_u8);
        }

        let mut arm9_start = 0;

        // load the ARM9 secure area
        let (arm9_rom, arm9_ram) = (header.arm9_rom_offset(), header.arm9_ram_address());
        if (0x4000..0x8000).contains(&arm9_rom) {
            let secure_area = self.nds_cart_slot.decrypt_secure_area();
            for word in secure_area.as_chunks().0 {
                self.arm9_write(arm9_ram.wrapping_add(arm9_start), u32::from_le_bytes(*word));
                arm9_start = arm9_start.wrapping_add(4);
            }
        }

        for i in (arm9_start..header.arm9_size()).step_by(4) {
            self.arm9_write(arm9_ram.wrapping_add(i), word_at(arm9_rom.wrapping_add(i) as usize));
        }

        for i in (0..header.arm7_size()).step_by(4) {
            let word = word_at(header.arm7_rom_offset().wrapping_add(i) as usize);
            self.arm7_write(header.arm7_ram_address().wrapping_add(i), word);
        }

        if !dsmode && hb[0x1C] & (1 << 0) != 0 {
            // load DSi-specific regions

            for i in (0..header.dsi_arm9i_size()).step_by(4) {
                let word = word_at(header.dsi_arm9i_rom_offset().wrapping_add(i) as usize);
                self.arm9_write(header.dsi_arm9i_ram_address().wrapping_add(i), word);
            }

            for i in (0..header.dsi_arm7i_size()).step_by(4) {
                let word = word_at(header.dsi_arm7i_rom_offset().wrapping_add(i) as usize);
                self.arm7_write(header.dsi_arm7i_ram_address().wrapping_add(i), word);
            }

            // decrypt any modcrypt areas

            if hb[0x1C] & (1 << 1) != 0 {
                let field = |offset: usize| {
                    u32::from_le_bytes(*hb[offset..].first_chunk().unwrap_or(&[0; 4]))
                };
                self.decrypt_modcrypt_area(field(0x220), field(0x224), &block_at(hb, 0x300));
                self.decrypt_modcrypt_area(field(0x228), field(0x22C), &block_at(hb, 0x314));
            }
        }

        self.arm7_bios_prot = 0x20;

        self.spi.firmware_mem.setup_direct_boot();

        self.dsi.scfg_mc = 0x0018;
        self.dsi.scfg_cart_insert_delay = 0x1988;
        self.dsi.scfg_cart_power_off_delay = 0x264C;

        self.i2s.write_snd_ex_cnt(0x8008, 0xFFFF);

        self.dsi.scfg_ext =
            if dsmode { [0x0200_0000, 0x92A0_0000] } else { [0x8307_F100, 0x93FB_FB06] };

        const CP15_REGISTERS: [(u32, u32); 24] = [
            (0x100, 0x0005_6078),
            (0x200, 0x0000_004A),
            (0x201, 0x0000_004A),
            (0x300, 0x0000_000A),
            (0x502, 0x1511_1011),
            (0x503, 0x0510_1011),
            (0x600, 0x0400_0033),
            (0x601, 0x0400_0033),
            (0x610, 0x0200_0031),
            (0x611, 0x0200_0031),
            (0x620, 0x0000_0000),
            (0x621, 0x0000_0000),
            (0x630, 0x0800_0033),
            (0x631, 0x0800_0033),
            (0x640, 0x0E00_001B),
            (0x641, 0x0E00_001B),
            (0x650, 0x0000_0000),
            (0x651, 0x0000_0000),
            (0x660, 0xFFFF_001D),
            (0x661, 0xFFFF_001D),
            (0x670, 0x02FF_C01B),
            (0x671, 0x02FF_C01B),
            (0x910, 0x0E00_000A),
            (0x911, 0x0000_0020),
        ];
        for (id, val) in CP15_REGISTERS {
            self.arm9.cp15_write(id, val);
        }

        self.update_vram_timings();
    }

    /// `DSi::SoftReset`.
    pub fn soft_reset(&mut self) {
        // TODO: check exactly what is reset
        // presumably, main RAM isn't reset, since the DSi can be told
        // to boot a specific title this way
        // BPTWL state wouldn't be reset either since BPTWL[0x70] is
        // the warmboot flag

        // also, BPTWL[0x70] could be abused to quickly boot specific titles

        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if let Some(jit) = self.jit.as_mut() {
            jit.reset();
            jit.check_and_invalidate_itcm();
        }

        self.arm9.reset();
        self.arm7.reset();

        self.arm9.cp15_reset();

        self.map_shared_wram(3);

        // TODO: is this actually reset?
        self.i2s.reset();

        // TODO: does the DSP get reset? NWRAM doesn't, so I'm assuming no
        // *HOWEVER*, the bootrom (which does get rerun) does remap NWRAM, and thus
        // the DSP most likely gets reset
        self.dsp.reset();

        self.load_nand();

        self.sdmmc.reset();
        self.sdio.reset();

        self.aes.reset();

        self.dsi.scfg_bios = if self.dsi.full_bios_boot { 0x0000 } else { 0x0101 };

        self.dsi.scfg_clock9 = 0x0187; // CHECKME
        self.dsi.scfg_clock7 = 0x0187;
        self.dsi.scfg_ext = [0x8307_F100, 0x93FF_FB06];
        self.dsi.scfg_mc = 0x0010 | u16::from(self.nds_cart_slot.cart().is_none());
        // TODO: is this actually reset?
        self.dsi.scfg_rst = 0;
        self.dsp.set_rst_line(false);

        // LCD init flag
        self.gpu.disp_stat[0] |= 1 << 6;
        self.gpu.disp_stat[1] |= 1 << 6;

        self.update_vram_timings();
    }

    /// `DSi::LoadNAND`: maps the new WRAM and loads boot2 as the boot ROM
    /// would, or points the CPUs at the boot ROM if it is whole.
    pub fn load_nand(&mut self) -> bool {
        let Some(image) = self.sdmmc.nand_mut() else {
            error!("No NAND image loaded");
            return false;
        };
        info!("Loading DSi NAND");

        if NandMount::new(image).is_none() {
            error!("Failed to load DSi NAND");
            return false;
        }

        // Make sure NWRAM is accessible.
        // The Bits are set to the startup values in Reset() and we might
        // still have them on default (0) or some bits cleared by the previous
        // run.
        self.dsi.scfg_ext[0] |= 1 << 25;
        self.dsi.scfg_ext[1] |= 1 << 25;

        for bank in &mut self.dsi.nwram {
            bank.bytes_mut().fill(0);
        }

        self.dsi.mbk = [[0; 9]; 2];
        self.dsi.nwram_map = [[[None; 8]; 3]; 3];
        self.dsi.nwram_start = [[0; 3]; 2];
        self.dsi.nwram_end = [[0; 3]; 2];
        self.dsi.nwram_mask = [[0; 3]; 2];

        let mut bootparams = [0_u32; 8];
        if self.dsi.full_bios_boot {
            // TODO: figure out default MBK mapping
            // MBK1..5: disable mappings
            for i in 0..8 {
                if i < 4 {
                    self.map_nwram_a(i, 0);
                }
                self.map_nwram_b(i, 0);
                self.map_nwram_c(i, 0);
            }
            // MBK6..8: address mappings: nothing mapped
            for i in 0..6 {
                self.map_nwram_range(i & 1, i >> 1, 0);
            }
            // MBK9: ARM9 allowed to write
            self.dsi.mbk[0][8] = 0;
            self.dsi.mbk[1][8] = 0;
        } else {
            let mut raw = [0_u8; 0x30];
            let mut mbk_raw = [0_u8; 0x30];
            if let Some(image) = self.sdmmc.nand_mut() {
                read_at(image.file(), 0x220, &mut raw[..0x20]);
                read_at(image.file(), 0x380, &mut mbk_raw);
            }
            for (param, word) in bootparams.iter_mut().zip(raw.as_chunks::<4>().0) {
                *param = u32::from_le_bytes(*word);
            }

            debug!(
                "ARM9: offset={:08X} size={:08X} RAM={:08X} size_aligned={:08X}",
                bootparams[0], bootparams[1], bootparams[2], bootparams[3]
            );
            debug!(
                "ARM7: offset={:08X} size={:08X} RAM={:08X} size_aligned={:08X}",
                bootparams[4], bootparams[5], bootparams[6], bootparams[7]
            );

            // read and apply new-WRAM settings

            self.dsi.mbk[0][8] = 0;
            self.dsi.mbk[1][8] = 0;

            let mbk: [u32; 12] =
                std::array::from_fn(|i| u32::from_le_bytes(mbk_raw.as_chunks::<4>().0[i]));
            // TODO: find out why it is 0xFF000000
            self.apply_mbk(&mbk);

            // load boot2 binaries

            const BOOT2_KEY: [u8; 16] = [
                0xAD, 0x34, 0xEC, 0xF9, 0x62, 0x6E, 0xC2, 0x3A, 0xF6, 0xB4, 0x6C, 0x00, 0x80, 0x80,
                0xEE, 0x98,
            ];

            for cpu in 0..2_usize {
                let params = &bootparams[cpu << 2..][..4];
                let (offset, dst, size) = (params[0], params[2], params[3]);

                let mut tmp = [0_u8; 16];
                tmp[0..4].copy_from_slice(&size.to_le_bytes());
                tmp[4..8].copy_from_slice(&size.wrapping_neg().to_le_bytes());
                tmp[8..12].copy_from_slice(&(!size).to_le_bytes());
                let mut ctx = AesCtx::default();
                ctx.init_iv(&BOOT2_KEY, &bswap128(&tmp));

                if let Some(image) = self.sdmmc.nand_mut() {
                    let _ = image.file().seek(SeekFrom::Start(offset.into()));
                }
                let mut dstaddr = dst;
                for _ in (0..size).step_by(16) {
                    let mut data = [0_u8; 16];
                    if let Some(image) = self.sdmmc.nand_mut() {
                        let _ = image.file().read_exact(&mut data);
                    }

                    let mut tmp = bswap128(&data);
                    ctx.ctr_xcrypt_buffer(&mut tmp);
                    let data = bswap128(&tmp);

                    for word in data.as_chunks::<4>().0 {
                        let word = u32::from_le_bytes(*word);
                        if cpu == 0 {
                            self.arm9_write(dstaddr, word);
                        } else {
                            self.arm7_write(dstaddr, word);
                        }
                        dstaddr = dstaddr.wrapping_add(4);
                    }
                }
            }
        }

        let (emmc_cid, console_id) = match self.sdmmc.nand() {
            Some(image) => (*image.emmc_cid(), image.console_id()),
            None => ([0; 16], 0),
        };
        debug!(
            "eMMC CID: {:016X}{:016X}",
            u64::from_le_bytes(*emmc_cid.first_chunk().unwrap_or(&[0; 8])),
            u64::from_le_bytes(*emmc_cid.last_chunk().unwrap_or(&[0; 8]))
        );
        debug!("Console ID: {console_id:x}");

        if self.dsi.full_bios_boot {
            // point CPUs to boot ROM reset vectors
            self.arm9.jump_to(0xFFFF_0000, false);
            self.arm7.jump_to(0x0000_0000, false);
        } else {
            let eaddr = 0x03FF_E6E4_u32;
            for (i, word) in (0..).zip(emmc_cid.as_chunks::<4>().0) {
                self.arm7_write(eaddr.wrapping_add(i << 2), u32::from_le_bytes(*word));
            }
            self.arm7_write(eaddr + 0x2C, 0x0001_u16);
            self.arm7_write(eaddr + 0x2E, 0x0001_u16);
            self.arm7_write(eaddr + 0x3C, 0x0100_u16);
            self.arm7_write(eaddr + 0x3E, 0x40E0_u16);
            self.arm7_write(eaddr + 0x42, 0x0001_u16);

            let bios9 = self.dsi.arm9i_bios.bytes();
            let itcm = &mut self.arm9.itcm;
            itcm[0x4400..][..0x400].copy_from_slice(&bios9[0x87F4..][..0x400]);
            itcm[0x4800..][..0x80].copy_from_slice(&bios9[0x9920..][..0x80]);
            itcm[0x4894..][..0x1048].copy_from_slice(&bios9[0x99A0..][..0x1048]);
            itcm[0x58DC..][..0x1048].copy_from_slice(&bios9[0xA9E8..][..0x1048]);

            let mut arm7_init = vec![0_u8; 0x3C00];
            let bios7 = self.dsi.arm7i_bios.bytes();
            arm7_init[0x0000..][..0x200].copy_from_slice(&bios7[0x8188..][..0x200]);
            arm7_init[0x0200..][..0x40].copy_from_slice(&bios7[0xB5D8..][..0x40]);
            arm7_init[0x0254..][..0x1048].copy_from_slice(&bios7[0xC6D0..][..0x1048]);
            arm7_init[0x129C..][..0x1048].copy_from_slice(&bios7[0xD718..][..0x1048]);

            for (i, word) in (0..).zip(arm7_init.as_chunks::<4>().0) {
                self.arm7_write(0x03FF_C400_u32.wrapping_add(i << 2), u32::from_le_bytes(*word));
            }

            // repoint the CPUs to the boot2 binaries
            self.arm9.jump_to(bootparams[2], false);
            self.arm7.jump_to(bootparams[6], false);
        }

        // user data is now expected to be patched by the frontend

        true
    }

    // ---- New shared WRAM ---------------------

    // new WRAM mapping
    // TODO: find out what happens upon overlapping slots!!

    /// `MapNWRAM_A`, `_B` and `_C`.
    fn map_nwram(&mut self, bank: usize, num: u32, val: u8) {
        let name = b"ABC"[bank] as char;

        // NWRAM Bank A does not allow all bits to be set; B and C neither
        // possible non working combinations are caught by later code, but these are not set-able at all
        let val = u32::from(val & if bank == 0 { !0x72 } else { !0x60 });

        let protect_bit = 8_u32.wrapping_mul(bank as u32).wrapping_add(num);
        if self.dsi.mbk[0][8] & 1_u32.wrapping_shl(protect_bit) != 0 {
            warn!(
                "trying to map NWRAM_{name} {num} to {val:02X}, but it is write-protected ({:08X})",
                self.dsi.mbk[0][8]
            );
            return;
        }

        let (shift, parts, first) = nwram_bank_layout(bank);
        let mbkn = first.wrapping_add((num >> 2) as usize);
        let mbks = (num & 3) << 3;

        let oldval = (self.dsi.mbk[0][mbkn] >> mbks) & 0xFF;
        if oldval == val {
            return;
        }

        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        self.jit_memory.remap_nwram(bank);

        self.dsi.mbk[0][mbkn] &= !(0xFF << mbks);
        self.dsi.mbk[0][mbkn] |= val << mbks;
        self.dsi.mbk[1][mbkn] = self.dsi.mbk[0][mbkn];

        // When we only update the mapping on the written MBK, we will
        // have priority of the last written MBK over the others
        // However the hardware has a fixed order. Therefore
        // we need to iterate through them all in a fixed order and update
        // the mapping, so the result is independent on the MBK write order
        let map = &mut self.dsi.nwram_map[bank];
        *map = [[None; 8]; 3];
        for part in (0..parts).rev() {
            let word = self.dsi.mbk[0][first.wrapping_add(part >> 2)];
            let mut mval = (word >> ((part & 3) << 3)) & if bank == 0 { 0xFD } else { 0xFF };
            if mval & 0x80 != 0 {
                if bank != 0 && mval & 0x02 != 0 {
                    mval &= 0xFE;
                }
                let slot_mask = if bank == 0 { 0x3 } else { 0x7 };
                map[(mval & 0x03) as usize][((mval >> 2) & slot_mask) as usize] = Some(part as u8);
            }
        }
        let _ = shift;
    }

    pub fn map_nwram_a(&mut self, num: u32, val: u8) {
        self.map_nwram(0, num, val);
    }

    pub fn map_nwram_b(&mut self, num: u32, val: u8) {
        self.map_nwram(1, num, val);
    }

    pub fn map_nwram_c(&mut self, num: u32, val: u8) {
        self.map_nwram(2, num, val);
    }

    /// `MapNWRAMRange`: the window of bank `num` the CPU `cpu` sees.
    pub fn map_nwram_range(&mut self, cpu: usize, num: usize, val: u32) {
        // The windowing registers are not writeable in all bits
        // We need to do this before the change test, so we do not
        // get false "was changed" fall throughs
        let val = if num == 0 { val & !0xE00F_C00F } else { val & !0xE007_C007 };

        let oldval = self.dsi.mbk[cpu][5_usize.wrapping_add(num)];
        if oldval == val {
            return;
        }

        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        self.jit_memory.remap_nwram(num);

        self.dsi.mbk[cpu][5_usize.wrapping_add(num)] = val;

        // Was TODO: What happens when the ranges are 'out of range'????
        // Answer: The actual range is limited to 0x03000000 to 0x03ffffff
        // The NWRAM can not map into the HW Register ranges and is never
        // mapped there. However the end indizes are allowed to have a value
        // exceeding that range, in which the accessed area is just cut
        // at the end of the region
        // since melonDS does this cut by the case switch in the read/write
        // functions, we do not need to care here.
        let size = (val >> 12) & 0x3;
        let (start, end, mask) = if num == 0 {
            let start = 0x0300_0000_u32.wrapping_add(((val >> 4) & 0xFF) << 16);
            let end = 0x0300_0000_u32.wrapping_add(((val >> 20) & 0x1FF) << 16);
            let mask = match size {
                0 | 1 => 0x0,
                2 => 0x1, // CHECKME
                _ => 0x3,
            };
            (start, end, mask)
        } else {
            let start = 0x0300_0000_u32.wrapping_add(((val >> 3) & 0x1FF) << 15);
            let end = 0x0300_0000_u32.wrapping_add(((val >> 19) & 0x3FF) << 15);
            let mask = match size {
                0 => 0x0,
                1 => 0x1,
                2 => 0x3,
                _ => 0x7,
            };
            (start, end, mask)
        };

        debug!(
            "NWRAM-{}: ARM{} range {start:08X}-{end:08X}, size {size}",
            b"ABC"[num] as char,
            if cpu != 0 { 7 } else { 9 }
        );

        self.dsi.nwram_start[cpu][num] = start;
        self.dsi.nwram_end[cpu][num] = end;
        self.dsi.nwram_mask[cpu][num] = mask;
    }

    /// `NWRAMMap_B[2]`, `NWRAMMap_C[2]`: the part of bank `bank` (1 or 2)
    /// the DSP sees in its slot `slot`, if one is mapped there.
    #[must_use]
    pub fn nwram_dsp_slot(&self, bank: usize, slot: usize) -> Option<&[u8]> {
        let part = self.dsi.nwram_map[bank][2][slot]?;
        Some(&self.dsi.nwram[bank].bytes()[usize::from(part) << 15..][..0x8000])
    }

    /// Which part of bank `bank` the DSP sees in its slot `slot`.
    #[must_use]
    pub const fn nwram_dsp_part(&self, bank: usize, slot: usize) -> Option<u8> {
        self.dsi.nwram_map[bank][2][slot]
    }

    /// [`Self::nwram_dsp_slot`], to write to.
    pub fn nwram_dsp_slot_mut(&mut self, bank: usize, slot: usize) -> Option<&mut [u8]> {
        let part = self.dsi.nwram_map[bank][2][slot]?;
        Some(&mut self.dsi.nwram[bank].bytes_mut()[usize::from(part) << 15..][..0x8000])
    }

    /// The window of bank `bank` the CPU `cpu` sees: `NWRAMStart`, `NWRAMEnd`.
    #[must_use]
    pub const fn nwram_window(&self, cpu: usize, bank: usize) -> (u32, u32) {
        (self.dsi.nwram_start[cpu][bank], self.dsi.nwram_end[cpu][bank])
    }

    /// Where in bank `bank` the slot `cpu` sees at `addr` starts, and the
    /// slot's size; `None` where no part is mapped to it.
    #[must_use]
    pub fn nwram_part_at(&self, bank: usize, cpu: u32, addr: u32) -> Option<(u32, u32)> {
        let (shift, ..) = nwram_bank_layout(bank);
        let slot = (addr >> shift) & self.dsi.nwram_mask[cpu as usize][bank];
        let part = self.dsi.nwram_map[bank][cpu as usize][slot as usize]?;
        Some((u32::from(part) << shift, 1 << shift))
    }

    /// The bank whose window for `cpu` has `addr`.
    #[must_use]
    pub fn nwram_bank_at(&self, cpu: usize, addr: u32) -> Option<usize> {
        (0..3).find(|&bank| {
            addr >= self.dsi.nwram_start[cpu][bank] && addr < self.dsi.nwram_end[cpu][bank]
        })
    }

    /// What `cpu` reads from the new WRAM at `addr`, if a window has it.
    fn nwram_read<T: BusWord>(&self, cpu: usize, addr: u32) -> Option<T> {
        let bank = self.nwram_bank_at(cpu, addr)?;
        let (shift, ..) = nwram_bank_layout(bank);
        let slot = (addr >> shift) & self.dsi.nwram_mask[cpu][bank];
        let val = match self.dsi.nwram_map[bank][cpu][slot as usize] {
            Some(part) => {
                let mem = &self.dsi.nwram[bank].bytes()[usize::from(part) << shift..];
                T::read(mem, (addr & (1_u32 << shift).wrapping_sub(1)) as usize)
            }
            None => T::from_u32(0),
        };
        Some(val)
    }

    /// Writes for `cpu` to the new WRAM at `addr`, if a window has it.
    fn nwram_write<T: BusWord>(&mut self, cpu: usize, addr: u32, val: T) -> bool {
        let Some(bank) = self.nwram_bank_at(cpu, addr) else { return false };
        let (shift, parts, first) = nwram_bank_layout(bank);

        // Write to a bank is special, as it writes to all
        // parts that are mapped and not just the highest priority
        // See http://melonds.kuribo64.net/board/thread.php?pid=3974#3974
        // so we need to iterate through all parts and write to all mapped here
        let dest_part_setting = ((addr >> shift.wrapping_sub(2))
            & (self.dsi.nwram_mask[cpu][bank] << 2))
            | 0x80
            | cpu as u32;
        for page in 0..parts {
            let word = self.dsi.mbk[cpu][first.wrapping_add(page >> 2)];
            let bank_info = (word >> ((page & 3) << 3)) & 0xFF;
            if bank_info != dest_part_setting {
                continue;
            }
            let mem = &mut self.dsi.nwram[bank].bytes_mut()[page << shift..];
            val.write(mem, (addr & (1_u32 << shift).wrapping_sub(1)) as usize);
            self.jit_check_and_invalidate(cpu as u32, JIT_NWRAM[bank], addr);
        }
        true
    }

    // ---- SCFG --------------------------------

    pub fn update_vram_timings(&mut self) {
        let bus_width = if self.dsi.scfg_ext[0] & (1 << 13) != 0 { 32 } else { 16 };
        self.set_arm9_region_timings(0x06000, 0x07000, MEM9_VRAM, bus_width, 1, 1);
        self.set_arm7_region_timings(0x06000, 0x07000, MEM7_VRAM, bus_width, 1, 1);
    }

    fn apply_new_ram_size(&mut self, size: u32) {
        match size {
            0 | 1 => {
                self.main_ram_mask = 0x3F_FFFF;
                debug!("RAM: 4MB");
            }
            _ => {
                // TODO: debug console w/ 32MB?
                self.main_ram_mask = 0xFF_FFFF;
                debug!("RAM: 16MB");
            }
        }

        // mirror the RAM size setting to the ARM7 register
        self.dsi.scfg_ext[1] &= !0xC000;
        self.dsi.scfg_ext[1] |= size << 14;
    }

    fn check_dsi_loader_hack(&mut self) {
        if self.dsi.scfg_ext[0] & SCFG_DSI_LOADER_HACK == 0 {
            return;
        }

        self.dsi.scfg_ext[0] &= !SCFG_DSI_LOADER_HACK;
        self.apply_new_ram_size((self.dsi.scfg_ext[0] >> 14) & 0x3);
    }

    pub fn set_scfg_clock9(&mut self, val: u16) {
        self.arm9_timestamp >>= self.arm9_clock_shift;
        self.arm9_target >>= self.arm9_clock_shift;

        debug!("CLOCK9={val:04X}");
        self.dsi.scfg_clock9 = val & 0x0187;

        self.arm9_clock_shift = if self.dsi.scfg_clock9 & (1 << 0) != 0 { 2 } else { 1 };

        self.arm9_timestamp <<= self.arm9_clock_shift;
        self.arm9_target <<= self.arm9_clock_shift;
        self.arm9.update_region_timings(0x00000, 0x10_0000);
    }

    pub fn set_scfg_mc(&mut self, val: u16, mask: u16) {
        let oldval = self.dsi.scfg_mc;
        self.dsi.scfg_mc = (self.dsi.scfg_mc & (!mask | 0x0011)) | (val & mask & 0x80CC);

        for i in 0..2_u32 {
            let shift = 2_u32.wrapping_add(i << 2);
            let mut oldpower = (oldval >> shift) & 0x3;
            let mut newpower = (self.dsi.scfg_mc >> shift) & 0x3;
            if newpower == oldpower {
                continue;
            }

            let event = if i == 0 { EVENT_DSI_CART1_POWER } else { EVENT_DSI_CART2_POWER };
            self.cancel_event(event);

            // SCFG_MC power states:
            // 0 = off
            // 1 = on, reset active
            // 2 = on, reset released
            // 3 = turn off after timer
            // switching from state 0 to 1 also clears bit 29 in ROMCTRL

            let slot = if i == 0 { &mut self.nds_cart_slot } else { &mut self.nds_cart_slot2 };

            // if there's no cart inserted, any power-on state will switch to state 3
            if (newpower == 1 || newpower == 2) && slot.cart().is_none() {
                oldpower = newpower;
                newpower = 3;
            }

            slot.set_power_state(newpower as u8);

            // on the first slot, any change from state 1 or 2 to 3 or 0 will raise a card IRQ
            // for some reason, the second slot doesn't raise them
            // maybe the card IRQ line has an external pull-up/pull-down resistor
            let raise =
                i == 0 && (oldpower == 1 || oldpower == 2) && (newpower == 3 || newpower == 0);
            if raise {
                slot.raise_card_irq();
            }
            if newpower == 3 {
                let delay = i32::from(self.dsi.scfg_cart_power_off_delay) << 9;
                self.schedule_event(event, false, delay, 0, i);
            }

            self.dsi.scfg_mc = (self.dsi.scfg_mc & !(0x3 << shift)) | (newpower << shift);
        }

        if (self.dsi.scfg_mc ^ oldval) & (1 << 15) != 0 {
            // slot swap setting
            // this swaps the I/O addresses, IRQ lines, DMA trigger lines and EXMEMCNT settings for the cart slots

            let slot1state = (self.dsi.scfg_mc >> 2) & 0x3;
            if slot1state == 1 || slot1state == 2 {
                self.nds_cart_slot.raise_card_irq();
            }

            self.nds_cart_slots_swapped = self.dsi.scfg_mc & (1 << 15) != 0;

            let ex_mem_cnt = self.ex_mem_cnt[0];
            let slot = self.cart_slot(0);
            slot.set_logical_num(0);
            slot.set_cpu_select(((ex_mem_cnt >> 11) & 0x1) as u8);

            let slot = self.cart_slot(1);
            slot.set_logical_num(1);
            slot.set_cpu_select(((ex_mem_cnt >> 10) & 0x1) as u8);
        }
    }

    fn cart_power_off_event(&mut self, id: u32) {
        let slot = if id == 0 { &mut self.nds_cart_slot } else { &mut self.nds_cart_slot2 };
        slot.set_power_state(0);

        // set power state to 0
        let shift = 2_u32.wrapping_add(id.wrapping_mul(4));
        self.dsi.scfg_mc &= !(0x3 << shift);
    }

    // ---- ARM9 memory map ---------------------

    /// `DSi::ARM9Read`, or `None` where `NDS::ARM9Read` has it.
    pub(crate) fn dsi_arm9_read<T: BusWord>(&mut self, addr: u32) -> Option<T> {
        let addr = T::align(addr);

        if addr >= 0xFFFF_0000 && self.dsi.scfg_bios & (1 << 1) == 0 {
            if addr >= 0xFFFF_8000 && self.dsi.scfg_bios & (1 << 0) != 0 {
                return Some(T::from_u32(0xFFFF_FFFF));
            }
            return Some(T::read(self.dsi.arm9i_bios.bytes(), (addr & 0xFFFF) as usize));
        }

        match addr & 0xFF00_0000 {
            0x0200_0000 => {
                // HACK to bypass region locking
                // TODO: make optional
                if size_of::<T>() == 4 && addr == 0x02FE_71B0 {
                    return Some(T::from_u32(0xFFFF_FFFF));
                }
                None
            }
            0x0300_0000 if self.dsi.scfg_ext[0] & (1 << 25) != 0 => self.nwram_read(0, addr),
            0x0400_0000 => Some(self.arm9_io_read(addr)),
            0x0800_0000 | 0x0900_0000 | 0x0A00_0000 => {
                Some(T::from_u32(if self.ex_mem_cnt[0] & (1 << 7) != 0 { 0 } else { 0xFFFF_FFFF }))
            }
            0x0C00_0000 => Some(unsafe { self.main_ram_region().read(addr) }),
            _ => None,
        }
    }

    /// `DSi::ARM9Write`, or `false` where `NDS::ARM9Write` has it.
    pub(crate) fn dsi_arm9_write<T: BusWord>(&mut self, addr: u32, val: T) -> bool {
        let addr = T::align(addr);

        match addr & 0xFF00_0000 {
            0x0300_0000 if self.dsi.scfg_ext[0] & (1 << 25) != 0 => self.nwram_write(0, addr, val),
            0x0400_0000 => {
                self.arm9_io_write(addr, val);
                true
            }
            0x0600_0000 if size_of::<T>() == 1 => {
                if self.dsi.scfg_ext[0] & (1 << 13) != 0 {
                    self.jit_check_and_invalidate(0, JIT_VRAM, addr);
                    self.gpu.arm9_write_vram(addr, val);
                }
                true
            }
            0x0800_0000 | 0x0900_0000 | 0x0A00_0000 => true,
            0x0C00_0000 => {
                self.jit_check_and_invalidate(0, JIT_MAIN_RAM, addr);
                unsafe { self.main_ram_region().write(addr, val) };
                true
            }
            _ => false,
        }
    }

    /// `DSi::ARM9GetMemRegion`, which has the last word.
    pub(crate) const fn dsi_arm9_get_mem_region(
        &self,
        addr: u32,
        write: bool,
    ) -> Option<MemRegion> {
        match addr & 0xFF00_0000 {
            0x0200_0000 | 0x0C00_0000 => return Some(self.main_ram_region()),
            _ => {}
        }

        if addr & 0xFFFF_0000 == 0xFFFF_0000 && !write {
            if self.dsi.scfg_bios & (1 << 1) != 0 {
                if addr >= 0xFFFF_1000 {
                    return None;
                }
                return Some(MemRegion { mem: self.arm9_bios.region().mem, mask: 0xFFF });
            }
            return Some(MemRegion { mem: self.dsi.arm9i_bios.region().mem, mask: 0xFFFF });
        }

        None
    }

    // ---- ARM7 memory map ---------------------

    /// `DSi::ARM7Read`, or `None` where `NDS::ARM7Read` has it.
    pub(crate) fn dsi_arm7_read<T: BusWord>(&mut self, addr: u32) -> Option<T> {
        let addr = T::align(addr);

        if addr < 0x0001_0000 && self.dsi.scfg_bios & (1 << 9) == 0 {
            let pc = self.arm7.r[15];
            let prot = u32::from(self.arm7_bios_prot);
            if (addr >= 0x0000_8000 && self.dsi.scfg_bios & (1 << 8) != 0)
                || pc >= 0x0001_0000
                || (addr < prot && pc >= prot)
            {
                return Some(T::from_u32(0xFFFF_FFFF));
            }

            return Some(T::read(self.dsi.arm7i_bios.bytes(), (addr & 0xFFFF) as usize));
        }

        match addr & 0xFF80_0000 {
            0x0300_0000 | 0x0380_0000 if self.dsi.scfg_ext[1] & (1 << 25) != 0 => {
                self.nwram_read(1, addr)
            }
            0x0400_0000 => Some(self.arm7_io_read(addr)),
            0x0800_0000 | 0x0880_0000 | 0x0900_0000 | 0x0980_0000 | 0x0A00_0000 | 0x0A80_0000 => {
                Some(T::from_u32(if self.ex_mem_cnt[0] & (1 << 7) != 0 { 0xFFFF_FFFF } else { 0 }))
            }
            0x0C00_0000 | 0x0C80_0000 => Some(unsafe { self.main_ram_region().read(addr) }),
            _ => None,
        }
    }

    /// `DSi::ARM7Write`, or `false` where `NDS::ARM7Write` has it.
    pub(crate) fn dsi_arm7_write<T: BusWord>(&mut self, addr: u32, val: T) -> bool {
        let addr = T::align(addr);

        match addr & 0xFF80_0000 {
            0x0300_0000 | 0x0380_0000 if self.dsi.scfg_ext[1] & (1 << 25) != 0 => {
                self.nwram_write(1, addr, val)
            }
            0x0400_0000 => {
                self.arm7_io_write(addr, val);
                true
            }
            0x0800_0000 | 0x0880_0000 | 0x0900_0000 | 0x0980_0000 | 0x0A00_0000 | 0x0A80_0000 => {
                true
            }
            0x0C00_0000 | 0x0C80_0000 => {
                self.jit_check_and_invalidate(1, JIT_MAIN_RAM, addr);
                unsafe { self.main_ram_region().write(addr, val) };
                true
            }
            _ => false,
        }
    }

    /// `DSi::ARM7GetMemRegion`, which has the last word.
    pub(crate) const fn dsi_arm7_get_mem_region(&self, addr: u32) -> Option<MemRegion> {
        match addr & 0xFF80_0000 {
            0x0200_0000 | 0x0280_0000 | 0x0C00_0000 | 0x0C80_0000 => Some(self.main_ram_region()),
            // TODO: DSi BIOS? melonDS leaves it out
            _ => None,
        }
    }

    // ---- I/O ---------------------------------

    const fn check_io9_access(&self, addr: u32) -> bool {
        let ext = self.dsi.scfg_ext[0];
        if addr & 0xFFFF_F000 == 0x0400_4000 {
            // SCFG and NWRAM, NDMA, cameras, DSP
            return match addr & 0xF00 {
                0x000 => ext & (1 << 31) != 0,
                0x100 => ext & (1 << 16) != 0,
                0x200 => ext & (1 << 17) != 0,
                0x300 => ext & (1 << 18) != 0,
                _ => true,
            };
        }

        if addr & 0xFFEF_F000 == 0x0400_2000 {
            // the second cart slot
            return ext & (1 << 24) != 0;
        }

        true
    }

    const fn check_io7_access(&self, addr: u32) -> bool {
        let ext = self.dsi.scfg_ext[1];
        if addr & 0xFFFF_F000 == 0x0400_4000 {
            return match addr & 0xF00 {
                0x000 => ext & (1 << 31) != 0,
                0x100 => ext & (1 << 16) != 0,
                0x400 => ext & (1 << 17) != 0,
                0x500 => ext & (1 << 22) != 0,
                0x600 => ext & (1 << 20) != 0,
                0x700 => ext & (1 << 21) != 0,
                0x800 | 0x900 => ext & (1 << 18) != 0,
                0xA00 | 0xB00 => ext & (1 << 19) != 0,
                0xC00 => ext & (1 << 23) != 0,
                0xD00 => self.dsi.scfg_bios & (1 << 10) == 0,
                _ => true,
            };
        }

        if addr & 0xFFEF_F000 == 0x0400_2000 {
            return ext & (1 << 24) != 0;
        }

        true
    }

    /// The DSi's ports, before the DS ones: `None` where it has none at `addr`.
    pub(crate) fn dsi_io_read<const CPU: usize, T: BusWord>(&mut self, addr: u32) -> Option<T> {
        let val: u32 = match (CPU, size_of::<T>()) {
            (0, 1) => self.dsi_arm9_io_read8(addr)?.into(),
            (0, 2) => self.dsi_arm9_io_read16(addr)?.into(),
            (0, _) => self.dsi_arm9_io_read32(addr)?,
            (_, 1) => self.dsi_arm7_io_read8(addr)?.into(),
            (_, 2) => self.dsi_arm7_io_read16(addr)?.into(),
            _ => self.dsi_arm7_io_read32(addr)?,
        };
        Some(T::from_u32(val))
    }

    /// The same for writes: `false` leaves `addr` to the DS ports.
    pub(crate) fn dsi_io_write<const CPU: usize, T: BusWord>(&mut self, addr: u32, val: T) -> bool {
        let val = val.into();
        match (CPU, size_of::<T>()) {
            (0, 1) => self.dsi_arm9_io_write8(addr, val as u8),
            (0, 2) => self.dsi_arm9_io_write16(addr, val as u16),
            (0, _) => self.dsi_arm9_io_write32(addr, val),
            (_, 1) => self.dsi_arm7_io_write8(addr, val as u8),
            (_, 2) => self.dsi_arm7_io_write16(addr, val as u16),
            _ => self.dsi_arm7_io_write32(addr, val),
        }
    }

    /// MBK word `addr` of the CPU `cpu`, from 04004040 to 04004063.
    const fn mbk_at(&self, cpu: usize, addr: u32) -> u32 {
        self.dsi.mbk[cpu][(addr.wrapping_sub(0x0400_4040) >> 2) as usize]
    }

    /// A register of the NDMA channels of `first..first + 4`, at `addr` from
    /// 04004104 to 04004173.
    fn read_ndma_reg(&self, first: usize, addr: u32) -> u32 {
        let off = addr.wrapping_sub(0x0400_4104);
        let ndma = &self.ndmas[first.wrapping_add(off.wrapping_div(0x1C) as usize)];
        match off.wrapping_rem(0x1C) {
            0x00 => ndma.src_addr,
            0x04 => ndma.dst_addr,
            0x08 => ndma.total_length,
            0x0C => ndma.block_length,
            0x10 => ndma.subblock_timer,
            0x14 => ndma.fill_data,
            _ => ndma.cnt,
        }
    }

    fn write_ndma_reg(&mut self, first: usize, addr: u32, val: u32) {
        let off = addr.wrapping_sub(0x0400_4104);
        let ndma = &mut self.ndmas[first.wrapping_add(off.wrapping_div(0x1C) as usize)];
        match off.wrapping_rem(0x1C) {
            0x00 => ndma.src_addr = val & 0xFFFF_FFFC,
            0x04 => ndma.dst_addr = val & 0xFFFF_FFFC,
            0x08 => ndma.total_length = val & 0x0FFF_FFFF,
            0x0C => ndma.block_length = val & 0x00FF_FFFF,
            0x10 => ndma.subblock_timer = val & 0x0003_FFFF,
            0x14 => ndma.fill_data = val,
            _ => ndma.write_cnt(val),
        }
    }

    /// Sets bytes of the second slot's cartridge command, from 040021A8.
    fn write_cart2_rom_command(&mut self, cpu: usize, addr: u32, bytes: &[u8]) {
        for (index, byte) in ((addr & 0x7) as usize..).zip(bytes) {
            self.cart_slot(1).write_rom_command(cpu, index, *byte);
        }
    }

    // ---- ARM9 I/O ----------------------------

    fn dsi_arm9_io_read8(&mut self, addr: u32) -> Option<u8> {
        if !self.check_io9_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_4000 => self.dsi.scfg_bios as u8,
            0x0400_4006 => self.dsi.scfg_rst as u8,

            0x0400_4040..=0x0400_4063 => byte_at(self.mbk_at(0, addr), addr),

            0x0400_21A0 | 0x0400_21A1 => byte_at(self.cart_slot(1).read_spi_cnt(0).into(), addr),
            0x0400_21A2 => self.cart_slot(1).read_spi_data(0),
            0x0400_21A4..=0x0400_21A7 => byte_at(self.cart_slot(1).read_rom_cnt(0), addr),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.read8(addr),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.read8(addr),

            _ => return None,
        })
    }

    fn dsi_arm9_io_read16(&mut self, addr: u32) -> Option<u16> {
        if !self.check_io9_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_4000 => self.dsi.scfg_bios & 0xFF,
            0x0400_4004 => self.dsi.scfg_clock9,
            0x0400_4006 => self.dsi.scfg_rst,
            0x0400_4010 => self.dsi.scfg_mc,

            0x0400_4040..=0x0400_4062 => {
                let word = self.mbk_at(0, addr);
                if addr & 2 != 0 { high(word) } else { low(word) }
            }

            0x0400_21A0 => self.cart_slot(1).read_spi_cnt(0),
            0x0400_21A2 => self.cart_slot(1).read_spi_data(0).into(),
            0x0400_21A4 => low(self.cart_slot(1).read_rom_cnt(0)),
            0x0400_21A6 => high(self.cart_slot(1).read_rom_cnt(0)),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.read16(addr),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.read16(addr),

            _ => return None,
        })
    }

    fn dsi_arm9_io_read32(&mut self, addr: u32) -> Option<u32> {
        if !self.check_io9_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_4000 => (self.dsi.scfg_bios & 0xFF).into(),
            0x0400_4004 => u32::from(self.dsi.scfg_clock9) | (u32::from(self.dsi.scfg_rst) << 16),
            0x0400_4008 => self.dsi.scfg_ext[0],
            0x0400_4010 => self.dsi.scfg_mc.into(),

            0x0400_4040..=0x0400_4060 => self.mbk_at(0, addr),

            0x0400_4100 => self.dsi.ndma_cnt[0],
            0x0400_4104..=0x0400_4170 => self.read_ndma_reg(0, addr),

            0x0400_21A0 => {
                let slot = self.cart_slot(1);
                u32::from(slot.read_spi_cnt(0)) | (u32::from(slot.read_spi_data(0)) << 16)
            }
            0x0400_21A4 => self.cart_slot(1).read_rom_cnt(0),

            0x0410_2010 => self.cart_slot(1).read_rom_data(0),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.read32(addr),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.read32(addr),

            _ => return None,
        })
    }

    fn dsi_arm9_io_write8(&mut self, addr: u32, val: u8) -> bool {
        if !self.check_io9_access(addr) {
            return true;
        }

        let wide = u16::from(val);
        match addr {
            0x0400_0301 => {
                // TODO: OPTIONAL PERFORMANCE HACK
                // the DSi ARM9 BIOS has a bug where the IRQ wait function attempts to use (ARM7-only) HALTCNT
                // effectively causing it to wait in a busy loop.
                // for better DSi performance, we can implement an actual IRQ wait here.
                // in practice this would only matter when running DS software in DSi mode (ie already a hack).
                // DSi software does not use the BIOS IRQ wait function.
                //if (val == 0x80 && NDS::ARM9->R[15] == 0xFFFF0268) NDS::ARM9->Halt(1);
            }

            0x0400_4006 => {
                self.dsi.scfg_rst = (self.dsi.scfg_rst & 0xFF00) | wide;
                self.dsp.set_rst_line(val & 1 != 0);
            }

            0x0400_4040..=0x0400_4043 => self.map_nwram_a(addr & 3, val),
            0x0400_4044..=0x0400_404B => self.map_nwram_b(addr.wrapping_sub(0x04) & 7, val),
            0x0400_404C..=0x0400_4053 => self.map_nwram_c(addr.wrapping_sub(0x0C) & 7, val),

            0x0400_21A0 => self.cart_slot(1).write_spi_cnt(0, wide, 0x00FF),
            0x0400_21A1 => self.cart_slot(1).write_spi_cnt(0, wide << 8, 0xFF00),
            0x0400_21A2 => self.cart_slot(1).write_spi_data(0, val),

            0x0400_21A4..=0x0400_21A7 => {
                let shift = (addr & 0x3) << 3;
                let mask = 0xFF_u32.wrapping_shl(shift);
                self.cart_slot(1).write_rom_cnt(0, u32::from(val).wrapping_shl(shift), mask);
            }

            0x0400_21A8..=0x0400_21AF => self.write_cart2_rom_command(0, addr, &[val]),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.write8(addr, val),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.write8(addr, val),

            _ => return false,
        }
        true
    }

    fn dsi_arm9_io_write16(&mut self, addr: u32, val: u16) -> bool {
        if !self.check_io9_access(addr) {
            return true;
        }

        let [lo, hi] = val.to_le_bytes();
        match addr {
            0x0400_4004 => self.set_scfg_clock9(val),

            0x0400_4006 => {
                self.dsi.scfg_rst = val;
                self.dsp.set_rst_line(val & 1 != 0);
            }

            0x0400_4040 | 0x0400_4042 => {
                self.map_nwram_a(addr & 2, lo);
                self.map_nwram_a((addr & 2) | 1, hi);
            }
            0x0400_4044..=0x0400_404A => {
                let num = addr.wrapping_sub(0x04) & 6;
                self.map_nwram_b(num, lo);
                self.map_nwram_b(num | 1, hi);
            }
            0x0400_404C..=0x0400_4052 => {
                let num = addr.wrapping_sub(0x0C) & 6;
                self.map_nwram_c(num, lo);
                self.map_nwram_c(num | 1, hi);
            }

            0x0400_21A0 => self.cart_slot(1).write_spi_cnt(0, val, 0xFFFF),
            0x0400_21A2 => self.cart_slot(1).write_spi_data(0, lo),

            0x0400_21A4 => self.cart_slot(1).write_rom_cnt(0, val.into(), 0x0000_FFFF),
            0x0400_21A6 => self.cart_slot(1).write_rom_cnt(0, u32::from(val) << 16, 0xFFFF_0000),

            0x0400_21A8..=0x0400_21AE => self.write_cart2_rom_command(0, addr, &[lo, hi]),

            0x0400_21B8 => self.cart_slot(1).write_key2_seed0(0, u64::from(val) << 32, 0x7F << 32),
            0x0400_21BA => self.cart_slot(1).write_key2_seed1(0, u64::from(val) << 32, 0x7F << 32),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.write16(addr, val),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.write16(addr, val),

            _ => return false,
        }
        true
    }

    fn dsi_arm9_io_write32(&mut self, addr: u32, val: u32) -> bool {
        if !self.check_io9_access(addr) {
            return true;
        }

        match addr {
            0x0400_4004 => {
                self.set_scfg_clock9(low(val));
                self.dsi.scfg_rst = high(val);
                self.dsp.set_rst_line((val >> 16) & 1 != 0);
                // melonDS goes on to the DS ports from here
                return false;
            }

            0x0400_4008 => {
                let oldram = (self.dsi.scfg_ext[0] >> 14) & 0x3;
                let newram = (val >> 14) & 0x3;

                self.dsi.scfg_ext[0] &= !0x8007_F19F;
                self.dsi.scfg_ext[0] |= val & 0x8007_F19F;
                self.dsi.scfg_ext[1] &= !0x0000_3080;
                self.dsi.scfg_ext[1] |= val & 0x0000_3080;
                debug!(
                    "SCFG_EXT = {:08X} / {:08X} (val9 {val:08X})",
                    self.dsi.scfg_ext[0], self.dsi.scfg_ext[1]
                );

                if newram != oldram {
                    let is_dsi_loader =
                        self.arm9.r[15] == 0x023F_EED0 && self.ipc_sync[0] == 0x0505;
                    if is_dsi_loader {
                        /*
                        -- DSI LOADER HACK --

                        When loading a title, the DSi loader does the following: (after other steps)
                        * ARM7 sends IPCSYNC=5 and waits for ARM9
                        * ARM9 sends IPCSYNC=5
                        * ARM7 clears/moves a bunch of memory regions, then sends IPCSYNC=0
                        * ARM9 clears DTCM (clear/move lists are empty, so that's it)
                        * ARM9 changes RAM size if required (when loading a DS title)
                        * ARM9 waits for ARM7, then sends IPCSYNC=0
                        * the title is booted

                        When loading a DS game, the loader crashes, because the ARM9 tries to change the RAM size
                        while the ARM7 is still clearing/moving RAM, causing it to overwrite the ARM9 code.

                        The ARM9 has caches off. The ARM7 has priority over main RAM.
                        On hardware, the loader works due to main RAM contention: the ARM7-side memory clearing/moving
                        slows down the ARM9 a lot, because the two are actively competing for main RAM access.
                        Thus, the ARM9 is only able to change the RAM size after the ARM7 has finished its work.
                        If EXMEMCNT is changed to give priority to the ARM9, the loader will crash.

                        Main RAM contention would be incredibly difficult to emulate without a cycle-accurate emulator
                        (which melonDS is not).
                        A possible workaround might be to count main RAM accesses over a time slice and calculate a
                        penalty to apply to either ARM9 or ARM7. This would be gross and have potential to cause new
                        timing issues unless it is calibrated precisely.

                        In the meantime, this hack will take care of the DSi loader's shoddy programming, hopefully
                        with no side effects.
                        */

                        self.dsi.scfg_ext[0] |= SCFG_DSI_LOADER_HACK;
                    } else {
                        self.apply_new_ram_size(newram);
                    }
                }

                self.update_vram_timings();
            }

            0x0400_4040 => {
                for (num, byte) in (0..).zip(val.to_le_bytes()) {
                    self.map_nwram_a(num, byte);
                }
            }
            0x0400_4044 | 0x0400_4048 => {
                let first = if addr == 0x0400_4044 { 0 } else { 4 };
                for (num, byte) in (first..).zip(val.to_le_bytes()) {
                    self.map_nwram_b(num, byte);
                }
            }
            0x0400_404C | 0x0400_4050 => {
                let first = if addr == 0x0400_404C { 0 } else { 4 };
                for (num, byte) in (first..).zip(val.to_le_bytes()) {
                    self.map_nwram_c(num, byte);
                }
            }
            0x0400_4054 => self.map_nwram_range(0, 0, val),
            0x0400_4058 => self.map_nwram_range(0, 1, val),
            0x0400_405C => self.map_nwram_range(0, 2, val),

            0x0400_4100 => self.dsi.ndma_cnt[0] = val & 0x800F_0000,
            0x0400_4104..=0x0400_4170 => self.write_ndma_reg(0, addr, val),

            0x0400_21A0 => {
                self.cart_slot(1).write_spi_cnt(0, low(val), 0xFFFF);
                self.cart_slot(1).write_spi_data(0, high(val) as u8);
            }
            0x0400_21A4 => self.cart_slot(1).write_rom_cnt(0, val, 0xFFFF_FFFF),

            0x0400_21A8 | 0x0400_21AC => self.write_cart2_rom_command(0, addr, &val.to_le_bytes()),

            0x0400_21B0 => self.cart_slot(1).write_key2_seed0(0, val.into(), 0xFFFF_FFFF),
            0x0400_21B4 => self.cart_slot(1).write_key2_seed1(0, val.into(), 0xFFFF_FFFF),

            0x0410_2010 => self.cart_slot(1).write_rom_data(0, val, 0xFFFF_FFFF),

            _ if addr & 0xFFFF_FF00 == 0x0400_4200 => self.cam_module.write32(addr, val),
            _ if addr & 0xFFFF_FF00 == 0x0400_4300 => self.dsp.write32(addr, val),

            _ => return false,
        }
        true
    }

    // ---- ARM7 I/O ----------------------------

    fn dsi_arm7_io_read8(&mut self, addr: u32) -> Option<u8> {
        if !self.check_io7_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_4000 => self.dsi.scfg_bios as u8,
            0x0400_4001 => (self.dsi.scfg_bios >> 8) as u8,
            0x0400_4002 => 0, // SCFG_ROMWE, always 0

            0x0400_4040..=0x0400_4063 => byte_at(self.mbk_at(1, addr), addr),

            0x0400_4500 => self.i2c.read_data(),
            0x0400_4501 => self.i2c.read_cnt(),

            0x0400_4D00..=0x0400_4D07 => self.console_id().to_le_bytes()[(addr & 0x7) as usize],
            0x0400_4D08 => 0,

            0x0400_4600 | 0x0400_4601 => byte_at(self.i2s.read_mic_cnt().into(), addr),
            0x0400_4602 | 0x0400_4603 => 0,
            0x0400_4604..=0x0400_4607 => byte_at(self.i2s.read_mic_data(), addr),
            0x0400_4700 | 0x0400_4701 => byte_at(self.i2s.read_snd_ex_cnt().into(), addr),

            0x0400_4C00 => self.dsi.gpio_data,
            0x0400_4C01 => self.dsi.gpio_dir,
            0x0400_4C02 => self.dsi.gpio_iedge_sel,
            0x0400_4C03 => self.dsi.gpio_ie,
            0x0400_4C04 | 0x0400_4C05 => byte_at(self.dsi.gpio_wifi.into(), addr),

            0x0400_21A0 | 0x0400_21A1 => byte_at(self.cart_slot(1).read_spi_cnt(1).into(), addr),
            0x0400_21A2 => self.cart_slot(1).read_spi_data(1),
            0x0400_21A4..=0x0400_21A7 => byte_at(self.cart_slot(1).read_rom_cnt(1), addr),

            _ => return None,
        })
    }

    fn dsi_arm7_io_read16(&mut self, addr: u32) -> Option<u16> {
        if !self.check_io7_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_0218 => self.ie2 as u16,
            0x0400_021C => self.if2 as u16,

            0x0400_4000 => self.dsi.scfg_bios,
            0x0400_4002 => 0, // SCFG_ROMWE, always 0
            0x0400_4004 => self.dsi.scfg_clock7,
            0x0400_4006 => 0, // JTAG register
            0x0400_4010 => self.dsi.scfg_mc,

            0x0400_4040..=0x0400_4062 => {
                let word = self.mbk_at(1, addr);
                if addr & 2 != 0 { high(word) } else { low(word) }
            }

            0x0400_4D00..=0x0400_4D06 => {
                let id = self.console_id().to_le_bytes();
                u16::from_le_bytes([id[(addr & 0x6) as usize], id[(addr & 0x6 | 1) as usize]])
            }
            0x0400_4D08 => 0,

            0x0400_4600 => self.i2s.read_mic_cnt(),
            0x0400_4602 => 0,
            0x0400_4604 => low(self.i2s.read_mic_data()),
            0x0400_4606 => high(self.i2s.read_mic_data()),
            0x0400_4700 => self.i2s.read_snd_ex_cnt(),

            0x0400_4C00 => u16::from_le_bytes([self.dsi.gpio_data, self.dsi.gpio_dir]),
            0x0400_4C02 => u16::from_le_bytes([self.dsi.gpio_iedge_sel, self.dsi.gpio_ie]),
            0x0400_4C04 => self.dsi.gpio_wifi,

            0x0400_21A0 => self.cart_slot(1).read_spi_cnt(1),
            0x0400_21A2 => self.cart_slot(1).read_spi_data(1).into(),
            0x0400_21A4 => low(self.cart_slot(1).read_rom_cnt(1)),
            0x0400_21A6 => high(self.cart_slot(1).read_rom_cnt(1)),

            0x0400_4800..0x0400_4A00 => self.sdmmc.read(addr),
            0x0400_4A00..0x0400_4C00 => self.sdio.read(addr),

            _ => return None,
        })
    }

    fn dsi_arm7_io_read32(&mut self, addr: u32) -> Option<u32> {
        if !self.check_io7_access(addr) {
            return Some(0);
        }

        Some(match addr {
            0x0400_0218 => self.ie2,
            0x0400_021C => self.if2,

            0x0400_4000 => self.dsi.scfg_bios.into(),
            0x0400_4008 => self.dsi.scfg_ext[1],
            0x0400_4010 => self.dsi.scfg_mc.into(),

            0x0400_4040..=0x0400_4060 => self.mbk_at(1, addr),

            0x0400_4100 => self.dsi.ndma_cnt[1],
            0x0400_4104..=0x0400_4170 => self.read_ndma_reg(4, addr),

            0x0400_4400 => self.aes.read_cnt(),
            0x0400_440C => self.aes.read_output_fifo(),

            0x0400_4D00 => self.console_id() as u32,
            0x0400_4D04 => (self.console_id() >> 32) as u32,
            0x0400_4D08 => 0,

            0x0400_4600 => self.i2s.read_mic_cnt().into(),
            0x0400_4604 => self.i2s.read_mic_data(),
            0x0400_4700 => self.i2s.read_snd_ex_cnt().into(),

            0x0400_21A0 => {
                let slot = self.cart_slot(1);
                u32::from(slot.read_spi_cnt(1)) | (u32::from(slot.read_spi_data(1)) << 16)
            }
            0x0400_21A4 => self.cart_slot(1).read_rom_cnt(1),

            0x0410_2010 => self.cart_slot(1).read_rom_data(1),

            0x0400_490C => self.sdmmc.read_fifo32(),
            0x0400_4800..0x0400_4A00 => {
                u32::from(self.sdmmc.read(addr))
                    | (u32::from(self.sdmmc.read(addr.wrapping_add(2))) << 16)
            }
            0x0400_4B0C => self.sdio.read_fifo32(),
            0x0400_4A00..0x0400_4C00 => {
                u32::from(self.sdio.read(addr))
                    | (u32::from(self.sdio.read(addr.wrapping_add(2))) << 16)
            }

            _ => return None,
        })
    }

    /// The AES registers from 04004420 to 040044FF: the IV, the MAC and the
    /// keys, with `val` and `mask` already where `addr` puts them in the word.
    fn write_aes_reg(&mut self, addr: u32, val: u32, mask: u32) -> bool {
        match addr {
            0x0400_4420..0x0400_4430 => {
                self.aes.write_iv(addr.wrapping_sub(0x0400_4420), val, mask)
            }
            0x0400_4430..0x0400_4440 => {
                self.aes.write_mac(addr.wrapping_sub(0x0400_4430), val, mask)
            }
            0x0400_4440..0x0400_4500 => {
                let mut off = addr.wrapping_sub(0x0400_4440);
                let mut n = 0_u32;
                while off >= 0x30 {
                    off = off.wrapping_sub(0x30);
                    n = n.wrapping_add(1);
                }

                match off >> 4 {
                    0 => self.aes.write_key_normal(n, off & 0xF, val, mask),
                    1 => self.aes.write_key_x(n, off & 0xF, val, mask),
                    _ => self.aes.write_key_y(n, off & 0xF, val, mask),
                }
            }
            _ => return false,
        }
        true
    }

    fn dsi_arm7_io_write8(&mut self, addr: u32, val: u8) -> bool {
        if !self.check_io7_access(addr) {
            return true;
        }

        let wide = u16::from(val);
        match addr {
            0x0400_4000 => self.dsi.scfg_bios |= wide & 0x03,
            0x0400_4001 => self.dsi.scfg_bios |= (wide & 0x07) << 8,
            0x0400_4002 => {} // SCFG_ROMWE. ignored, as it always reads as 0
            0x0400_4060..=0x0400_4063 => {
                let shift = (addr & 3) << 3;
                let mut tmp = self.dsi.mbk[0][8];
                tmp &= !(0xFF << shift);
                tmp |= u32::from(val) << shift;
                self.dsi.mbk[0][8] = tmp & 0x00FF_FF0F;
                self.dsi.mbk[1][8] = self.dsi.mbk[0][8];
            }

            0x0400_4500 => self.i2c.write_data(val),
            0x0400_4501 => self.i2c.write_cnt(val),

            0x0400_4600 => self.i2s.write_mic_cnt(wide, 0xFF),
            0x0400_4601 => self.i2s.write_mic_cnt(wide << 8, 0xFF00),
            0x0400_4700 => self.i2s.write_snd_ex_cnt(wide, 0xFF),
            0x0400_4701 => self.i2s.write_snd_ex_cnt(wide << 8, 0xFF00),

            0x0400_4C00 => self.dsi.gpio_data = val,
            0x0400_4C01 => self.dsi.gpio_dir = val,
            0x0400_4C02 => self.dsi.gpio_iedge_sel = val,
            0x0400_4C03 => self.dsi.gpio_ie = val,
            0x0400_4C04 => self.dsi.gpio_wifi = wide | (self.dsi.gpio_wifi & 0xFF00),

            0x0400_21A0 => self.cart_slot(1).write_spi_cnt(1, wide, 0x00FF),
            0x0400_21A1 => self.cart_slot(1).write_spi_cnt(1, wide << 8, 0xFF00),
            0x0400_21A2 => self.cart_slot(1).write_spi_data(1, val),

            0x0400_21A4..=0x0400_21A7 => {
                let shift = (addr & 0x3) << 3;
                let mask = 0xFF_u32.wrapping_shl(shift);
                self.cart_slot(1).write_rom_cnt(1, u32::from(val).wrapping_shl(shift), mask);
            }

            0x0400_21A8..=0x0400_21AF => self.write_cart2_rom_command(1, addr, &[val]),

            _ => {
                let shift = (addr & 3) << 3;
                return self.write_aes_reg(addr & !3, u32::from(val) << shift, 0xFF << shift);
            }
        }
        true
    }

    fn dsi_arm7_io_write16(&mut self, addr: u32, val: u16) -> bool {
        if !self.check_io7_access(addr) {
            return true;
        }

        let [lo, hi] = val.to_le_bytes();
        match addr {
            0x0400_0180 => {
                // DSi loader hack hook
                if val & 0x0F00 == 0x0000 {
                    self.check_dsi_loader_hack();
                }
                return false;
            }

            0x0400_0218 => {
                self.ie2 = u32::from(val & 0x7FF7);
                self.update_irq(1);
            }
            0x0400_021C => {
                self.if2 &= !u32::from(val & 0x7FF7);
                self.update_irq(1);
            }

            0x0400_4000 => self.dsi.scfg_bios |= val & 0x0703,
            0x0400_4002 => {} // SCFG_ROMWE. ignored, as it always reads as 0
            0x0400_4004 => self.dsi.scfg_clock7 = val & 0x0187,
            0x0400_4010 => self.set_scfg_mc(val, 0xFFFF),
            0x0400_4012 => self.dsi.scfg_cart_insert_delay = val,
            // TODO: reschedule if this changes during the power-off phase?
            0x0400_4014 => self.dsi.scfg_cart_power_off_delay = val,

            0x0400_4060 | 0x0400_4062 => {
                let shift = (addr & 3) << 3;
                let mut tmp = self.dsi.mbk[0][8];
                tmp &= !(0xFFFF << shift);
                tmp |= u32::from(val) << shift;
                self.dsi.mbk[0][8] = tmp & 0x00FF_FF0F;
                self.dsi.mbk[1][8] = self.dsi.mbk[0][8];
            }

            0x0400_4406 => self.aes.write_blk_cnt(u32::from(val) << 16),

            0x0400_4600 => self.i2s.write_mic_cnt(val, 0xFFFF),
            0x0400_4700 => self.i2s.write_snd_ex_cnt(val, 0xFFFF),

            0x0400_4C00 => {
                self.dsi.gpio_data = lo;
                self.dsi.gpio_dir = hi;
            }
            0x0400_4C02 => {
                self.dsi.gpio_iedge_sel = lo;
                self.dsi.gpio_ie = hi;
            }
            0x0400_4C04 => self.dsi.gpio_wifi = val,

            0x0400_21A0 => self.cart_slot(1).write_spi_cnt(1, val, 0xFFFF),
            0x0400_21A2 => self.cart_slot(1).write_spi_data(1, lo),

            0x0400_21A4 => self.cart_slot(1).write_rom_cnt(1, val.into(), 0x0000_FFFF),
            0x0400_21A6 => self.cart_slot(1).write_rom_cnt(1, u32::from(val) << 16, 0xFFFF_0000),

            0x0400_21A8..=0x0400_21AE => self.write_cart2_rom_command(1, addr, &[lo, hi]),

            0x0400_21B8 => self.cart_slot(1).write_key2_seed0(1, u64::from(val) << 32, 0x7F << 32),
            0x0400_21BA => self.cart_slot(1).write_key2_seed1(1, u64::from(val) << 32, 0x7F << 32),

            0x0400_4420..0x0400_4500 => {
                // addresses are halfword-aligned here, so the shift is always 0
                let shift = (addr & 1) << 4;
                self.write_aes_reg(addr & !1, u32::from(val) << shift, 0xFFFF << shift);
            }

            0x0400_4800..0x0400_4A00 => self.sdmmc.write(addr, val),
            0x0400_4A00..0x0400_4C00 => self.sdio.write(addr, val),

            _ => return false,
        }
        true
    }

    fn dsi_arm7_io_write32(&mut self, addr: u32, val: u32) -> bool {
        if !self.check_io7_access(addr) {
            return true;
        }

        match addr {
            0x0400_0180 => {
                // DSi loader hack hook
                if val & 0x0F00 == 0x0000 {
                    self.check_dsi_loader_hack();
                }
                return false;
            }

            0x0400_0218 => {
                self.ie2 = val & 0x7FF7;
                self.update_irq(1);
            }
            0x0400_021C => {
                self.if2 &= !(val & 0x7FF7);
                self.update_irq(1);
            }

            0x0400_4000 => self.dsi.scfg_bios |= low(val) & 0x0703,
            0x0400_4008 => {
                self.dsi.scfg_ext[0] &= !0x0300_0000;
                self.dsi.scfg_ext[0] |= val & 0x0300_0000;
                self.dsi.scfg_ext[1] &= !0x93FF_0F07;
                self.dsi.scfg_ext[1] |= val & 0x93FF_0F07;
                debug!(
                    "SCFG_EXT = {:08X} / {:08X} (val7 {val:08X})",
                    self.dsi.scfg_ext[0], self.dsi.scfg_ext[1]
                );
            }
            0x0400_4010 => {
                self.dsi.scfg_cart_insert_delay = high(val);
                self.set_scfg_mc(low(val), 0xFFFF);
            }
            // TODO: reschedule if this changes during the power-off phase?
            0x0400_4014 => self.dsi.scfg_cart_power_off_delay = low(val),

            0x0400_4054 => self.map_nwram_range(1, 0, val),
            0x0400_4058 => self.map_nwram_range(1, 1, val),
            0x0400_405C => self.map_nwram_range(1, 2, val),
            0x0400_4060 => {
                let val = val & 0x00FF_FF0F;
                self.dsi.mbk[0][8] = val;
                self.dsi.mbk[1][8] = val;
            }

            0x0400_4100 => self.dsi.ndma_cnt[1] = val & 0x800F_0000,
            0x0400_4104..=0x0400_4170 => self.write_ndma_reg(4, addr, val),

            0x0400_4400 => self.aes.write_cnt(val),
            0x0400_4404 => self.aes.write_blk_cnt(val),
            0x0400_4408 => self.aes.write_input_fifo(val),

            0x0400_4600 => self.i2s.write_mic_cnt(low(val), 0xFFFF),
            0x0400_4700 => self.i2s.write_snd_ex_cnt(low(val), 0xFFFF),

            0x0400_21A0 => {
                self.cart_slot(1).write_spi_cnt(1, low(val), 0xFFFF);
                self.cart_slot(1).write_spi_data(1, high(val) as u8);
            }
            0x0400_21A4 => self.cart_slot(1).write_rom_cnt(1, val, 0xFFFF_FFFF),

            0x0400_21A8 | 0x0400_21AC => self.write_cart2_rom_command(1, addr, &val.to_le_bytes()),

            0x0400_21B0 => self.cart_slot(1).write_key2_seed0(1, val.into(), 0xFFFF_FFFF),
            0x0400_21B4 => self.cart_slot(1).write_key2_seed1(1, val.into(), 0xFFFF_FFFF),

            0x0410_2010 => self.cart_slot(1).write_rom_data(1, val, 0xFFFF_FFFF),

            0x0400_4420..0x0400_4500 => {
                self.write_aes_reg(addr, val, 0xFFFF_FFFF);
            }

            0x0400_490C => self.sdmmc.write_fifo32(val),
            0x0400_4800..0x0400_4A00 => {
                self.sdmmc.write(addr, low(val));
                self.sdmmc.write(addr.wrapping_add(2), high(val));
            }
            0x0400_4B0C => self.sdio.write_fifo32(val),
            0x0400_4A00..0x0400_4C00 => {
                self.sdio.write(addr, low(val));
                self.sdio.write(addr.wrapping_add(2), high(val));
            }

            0x0400_4300..=0x0400_4400 => self.dsp.write32(addr, val),

            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mem::{ARM7_BIOS_SIZE, ARM9_BIOS_SIZE},
        platform::NullPlatform,
    };

    /// A DSi after a reset, with blank BIOS images and no NAND.
    fn dsi() -> Box<Nds> {
        let mut nds = Nds::new(1, Box::new(NullPlatform));
        nds.set_arm9_bios(&[0; ARM9_BIOS_SIZE]);
        nds.set_arm7_bios(&[0; ARM7_BIOS_SIZE]);
        nds.reset();
        nds
    }

    /// Shows all of bank A, 256 KiB, to the ARM9 from 03000000.
    fn window_a_for_arm9(nds: &mut Nds) {
        nds.map_nwram_range(0, 0, (0x4 << 20) | (3 << 12));
    }

    #[test]
    fn reset_sets_the_scfg_defaults() {
        let mut nds = dsi();
        assert_eq!(nds.dsi.scfg_ext, [0x8307_F100, 0x93FF_FB06]);
        assert_eq!(nds.dsi.scfg_mc & 1, 1, "no cartridge");
        assert_eq!(nds.main_ram_mask, 0xFF_FFFF);
        assert_eq!(nds.arm9_read::<u32>(0x0400_4008), 0x8307_F100);
        assert_eq!(nds.arm7_read::<u32>(0x0400_4008), 0x93FF_FB06);
        assert_ne!(nds.gpu.disp_stat[0] & (1 << 6), 0);
    }

    #[test]
    fn a_mapped_bank_part_is_seen_through_its_window() {
        let mut nds = dsi();
        window_a_for_arm9(&mut nds);
        // part 0 of bank A to the ARM9, slot 1
        nds.arm9_write(0x0400_4040, 0x84_u8);
        assert_eq!(nds.dsi.mbk[0][0], 0x84);
        assert_eq!(nds.dsi.mbk[1][0], 0x84, "MBK1 is the same for both CPUs");

        nds.arm9_write(0x0301_0010, 0x1234_5678_u32);
        assert_eq!(nds.dsi.nwram[0].bytes()[0x10..0x14], 0x1234_5678_u32.to_le_bytes());
        assert_eq!(nds.arm9_read::<u32>(0x0301_0010), 0x1234_5678);
        // slot 0 shows nothing
        assert_eq!(nds.arm9_read::<u32>(0x0300_0010), 0);
    }

    #[test]
    fn a_write_reaches_every_part_mapped_to_the_slot() {
        let mut nds = dsi();
        window_a_for_arm9(&mut nds);
        nds.map_nwram_a(0, 0x80);
        nds.map_nwram_a(2, 0x80);

        nds.arm9_write(0x0300_0100, 0xAB_u8);
        assert_eq!(nds.dsi.nwram[0].bytes()[0x100], 0xAB);
        assert_eq!(nds.dsi.nwram[0].bytes()[0x2_0100], 0xAB);
    }

    #[test]
    fn write_protected_parts_keep_their_mapping() {
        let mut nds = dsi();
        nds.arm7_write(0x0400_4060, 0x0000_0001_u32);
        nds.map_nwram_a(0, 0x80);
        assert_eq!(nds.dsi.mbk[0][0], 0);
        nds.map_nwram_a(1, 0x80);
        assert_eq!(nds.dsi.mbk[0][0], 0x8000);
    }

    #[test]
    fn bank_b_window_masks_slots() {
        let mut nds = dsi();
        // 03000000 to 03040000, 8 slots of 32 KiB
        nds.map_nwram_range(1, 1, (0x8 << 19) | (3 << 12));
        // part 3 of bank B to the ARM7, slot 5
        nds.map_nwram_b(3, 0x80 | (5 << 2) | 1);
        nds.arm7_write(0x0302_8004, 0x5555_u16);
        assert_eq!(nds.dsi.nwram[1].bytes()[0x1_8004..0x1_8006], [0x55, 0x55]);
        assert_eq!(nds.arm7_read::<u16>(0x0302_8004), 0x5555);
    }

    #[test]
    fn scfg_ext_closes_the_dsi_ports() {
        let mut nds = dsi();
        nds.arm9_write(0x0400_4100, 0x8000_0000_u32);
        assert_eq!(nds.arm9_read::<u32>(0x0400_4100), 0x8000_0000);

        // ARM9 NDMA access off
        nds.arm9_write(0x0400_4008, 0x8307_F100_u32 & !(1 << 16));
        assert_eq!(nds.arm9_read::<u32>(0x0400_4100), 0);
    }

    #[test]
    fn ndma_registers_of_both_cpus() {
        let mut nds = dsi();
        nds.arm9_write(0x0400_4120, 0x0200_0003_u32);
        nds.arm7_write(0x0400_4144, 0xFFFF_FFFF_u32);
        assert_eq!(nds.ndmas[1].src_addr, 0x0200_0000);
        assert_eq!(nds.ndmas[6].total_length, 0x0FFF_FFFF);
        assert_eq!(nds.arm7_read::<u32>(0x0400_4144), 0x0FFF_FFFF);
    }

    #[test]
    fn main_ram_shows_again_at_0c000000() {
        let mut nds = dsi();
        nds.arm9_write(0x0200_0040, 0xCAFE_F00D_u32);
        assert_eq!(nds.arm9_read::<u32>(0x0C00_0040), 0xCAFE_F00D);
        nds.arm7_write(0x0C80_0044, 0x1111_2222_u32);
        assert_eq!(nds.arm7_read::<u32>(0x0280_0044), 0x1111_2222);
    }

    #[test]
    fn scfg_mc_bit_15_swaps_the_cart_interfaces() {
        let mut nds = dsi();
        let first = std::ptr::from_mut(nds.cart_slot(0));
        assert!(std::ptr::eq(first, &raw const nds.nds_cart_slot));

        nds.arm7_write(0x0400_4010, 0x8000_u16);
        let first = std::ptr::from_mut(nds.cart_slot(0));
        assert!(std::ptr::eq(first, &raw const nds.nds_cart_slot2));
        let second = std::ptr::from_mut(nds.cart_slot(1));
        assert!(std::ptr::eq(second, &raw const nds.nds_cart_slot));
    }

    #[test]
    fn power_on_without_a_cart_turns_off_after_the_delay() {
        let mut nds = dsi();
        nds.arm7_write(0x0400_4014, 0x0001_u16);
        nds.arm7_write(0x0400_4010, 1_u16 << 2);
        assert_eq!((nds.dsi.scfg_mc >> 2) & 3, 3, "no cart: straight to power-off");

        nds.cart_power_off_event(0);
        assert_eq!((nds.dsi.scfg_mc >> 2) & 3, 0);
    }

    #[test]
    fn the_ram_size_follows_scfg_ext() {
        let mut nds = dsi();
        nds.arm9_write(0x0400_4008, 0x8307_F100_u32 & !0xC000);
        assert_eq!(nds.main_ram_mask, 0x3F_FFFF);
        assert_eq!(nds.dsi.scfg_ext[1] & 0xC000, 0);
    }

    #[test]
    fn the_arm9i_bios_hides_its_upper_half() {
        let mut nds = dsi();
        let mut bios = vec![0_u8; DSI_BIOS_SIZE];
        bios[0x10..0x14].copy_from_slice(&0x1357_9BDF_u32.to_le_bytes());
        bios[0x8010..0x8014].copy_from_slice(&0x2468_ACE0_u32.to_le_bytes());
        nds.set_arm9i_bios(bios.as_slice().try_into().unwrap());

        assert_eq!(nds.arm9_read::<u32>(0xFFFF_0010), 0x1357_9BDF);
        // SCFG_BIOS bit 0, set by the reset without a whole BIOS dump
        nds.dsi.scfg_bios |= 1;
        assert_eq!(nds.arm9_read::<u32>(0xFFFF_8010), 0xFFFF_FFFF);
        nds.dsi.scfg_bios &= !1;
        assert_eq!(nds.arm9_read::<u32>(0xFFFF_8010), 0x2468_ACE0);
    }

    #[test]
    fn savestate_keeps_the_nwram_mapping() {
        let mut nds = dsi();
        window_a_for_arm9(&mut nds);
        nds.map_nwram_a(0, 0x80);
        nds.arm9_write(0x0300_0000, 0xDEAD_BEEF_u32);

        let mut file = Savestate::new_saving();
        assert!(nds.do_savestate(&mut file));
        let state = file.finish().expect("saved");

        let mut other = dsi();
        assert!(other.do_savestate(&mut Savestate::new_loading(state)));
        assert_eq!(other.dsi.mbk[0][0], 0x80);
        assert_eq!(other.arm9_read::<u32>(0x0300_0000), 0xDEAD_BEEF);
    }
}
