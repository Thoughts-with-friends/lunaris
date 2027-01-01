//! `CP15.cpp`: the ARM9's system control coprocessor, its TCMs and protection
//! unit, and the memory accesses that go through them.

use crate::{
    arm::Armv5,
    logging::{debug, warn},
    mem::{BusWord, DTCM_PHYSICAL_SIZE, ITCM_PHYSICAL_SIZE},
    savestate::Savestate,
};

// access timing for cached regions
// this would be an average between cache hits and cache misses
// this was measured to be close to hardware average
// a value of 1 would represent a perfect cache, but that causes
// games to run too fast, causing a number of issues
const DATA_CACHE_TIMING: u8 = 3; // 2
const CODE_CACHE_TIMING: i32 = 3; // 5

/// `mem_timings` code entry of a cached page.
const CACHED: i32 = 0xFF;

const ITCM_MASK: usize = ITCM_PHYSICAL_SIZE.wrapping_sub(1);
const DTCM_MASK: usize = DTCM_PHYSICAL_SIZE.wrapping_sub(1);

const CONTROL_PU: u32 = 1 << 0;
const CONTROL_DCACHE: u32 = 1 << 2;
const CONTROL_ICACHE: u32 = 1 << 12;
const CONTROL_DTCM: u32 = 1 << 16;
const CONTROL_ITCM: u32 = 1 << 18;

/// Spreads the legacy 2-bit permissions over the extended 4-bit fields.
fn expand_permissions(val: u32) -> u32 {
    (0..8_u32).fold(0, |acc, i| {
        let field = val.wrapping_shr(i.wrapping_mul(2)) & 0x3;
        acc | field.wrapping_shl(i.wrapping_mul(4))
    })
}

fn compress_permissions(val: u32) -> u32 {
    (0..8_u32).fold(0, |acc, i| {
        let field = val.wrapping_shr(i.wrapping_mul(4)) & 0x3;
        acc | field.wrapping_shl(i.wrapping_mul(2))
    })
}

impl Armv5 {
    pub fn cp15_reset(&mut self) {
        self.cp15_control = 0x2078; // dunno

        self.rng_seed = 44203;
        self.trace_process_id = 0;

        self.dtcm_setting = 0;
        self.itcm_setting = 0;

        self.itcm.fill(0);
        self.dtcm.bytes_mut().fill(0);

        self.itcm_size = 0;
        self.dtcm_base = 0xFFFF_FFFF;
        self.dtcm_mask = 0;

        self.icache.fill(0);
        self.icache_invalidate_all();
        self.icache_count.fill(0);

        self.pu_code_cacheable = 0;
        self.pu_data_cacheable = 0;
        self.pu_data_cache_write = 0;

        self.pu_code_rw = 0;
        self.pu_data_rw = 0;

        self.pu_region = [0; 8];
        self.update_pu_regions(true);
    }

    pub(crate) fn cp15_do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"CP15");

        file.var(&mut self.cp15_control);
        file.var(&mut self.dtcm_setting);
        file.var(&mut self.itcm_setting);

        file.var_array(self.itcm.as_mut_slice());
        file.var_array(self.dtcm.bytes_mut());

        file.var(&mut self.pu_code_cacheable);
        file.var(&mut self.pu_data_cacheable);
        file.var(&mut self.pu_data_cache_write);

        file.var(&mut self.pu_code_rw);
        file.var(&mut self.pu_data_rw);

        file.var(&mut self.pu_region);

        if !file.saving() {
            self.update_dtcm_setting();
            self.update_itcm_setting();
            self.update_pu_regions(true);
        }
    }

    fn update_dtcm_setting(&mut self) {
        let (new_dtcm_base, new_dtcm_mask, new_dtcm_size);
        if self.cp15_control & CONTROL_DTCM != 0 {
            new_dtcm_size = 0x200_u32.wrapping_shl((self.dtcm_setting >> 1) & 0x1F).max(0x1000);
            new_dtcm_mask = 0xFFFF_F000 & !new_dtcm_size.wrapping_sub(1);
            new_dtcm_base = self.dtcm_setting & new_dtcm_mask;
        } else {
            new_dtcm_size = 0;
            new_dtcm_base = 0xFFFF_FFFF;
            new_dtcm_mask = 0;
        }

        if new_dtcm_base != self.dtcm_base || new_dtcm_mask != self.dtcm_mask {
            #[cfg(all(feature = "jit", target_arch = "x86_64"))]
            {
                let mut nds = self.arm.nds;
                nds.jit_memory.remap_dtcm(new_dtcm_base, new_dtcm_size);
            }
            #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
            let _ = new_dtcm_size;
            self.dtcm_base = new_dtcm_base;
            self.dtcm_mask = new_dtcm_mask;
        }
    }

    const fn update_itcm_setting(&mut self) {
        self.itcm_size = if self.cp15_control & CONTROL_ITCM != 0 {
            0x200_u32.wrapping_shl((self.itcm_setting >> 1) & 0x1F)
        } else {
            0
        };
    }

    /// covers updates to a specific PU region's cache/etc settings
    /// (not to the region range/enabled status)
    fn update_pu_region(&mut self, n: u32) {
        let control = self.cp15_control;
        if control & CONTROL_PU == 0 {
            return;
        }

        let code_rw = self.pu_code_rw.wrapping_shr(n.wrapping_mul(4)) & 0xF;
        let data_rw = self.pu_data_rw.wrapping_shr(n.wrapping_mul(4)) & 0xF;

        // datacache/datawrite
        // 0/0: goes to memory
        // 0/1: goes to memory
        // 1/0: goes to memory and cache
        // 1/1: goes to cache
        let bit = |val: u32| val.wrapping_shr(n) & 1 != 0;
        let code_cache = control & CONTROL_ICACHE != 0 && bit(self.pu_code_cacheable);
        let data_cache = control & CONTROL_DCACHE != 0 && bit(self.pu_data_cacheable);
        let data_write = control & CONTROL_DCACHE != 0 && bit(self.pu_data_cache_write);

        let rgn = self.pu_region[n as usize];
        if rgn & 1 == 0 {
            return;
        }

        // notes:
        // * min size of a pu region is 4KiB (12 bits)
        // * size is calculated as size + 1, but the 12 lsb of address space are ignored, therefore we need it as size + 1 - 12, or size - 11
        // * pu regions are aligned based on their size
        let size = ((rgn >> 1) & 0x1F).saturating_sub(11);
        let start = (rgn >> 12).wrapping_shr(size).wrapping_shl(size);
        let end = start.wrapping_add(1_u32.wrapping_shl(size));
        // dont need to bounds check the end point because the force alignment inherently prevents it from breaking

        let (data_priv, data_user) = match data_rw {
            0 => (0, 0),
            1 => (0x03, 0),
            2 => (0x03, 0x01),
            3 => (0x03, 0x03),
            5 => (0x01, 0),
            6 => (0x01, 0x01),
            _ => {
                warn!("!! BAD DATARW VALUE {data_rw}");
                (0, 0)
            }
        };
        let (code_priv, code_user) = match code_rw {
            0 => (0, 0),
            1 | 5 => (0x04, 0),
            2 | 3 | 6 => (0x04, 0x04),
            _ => {
                warn!("!! BAD CODERW VALUE {code_rw}");
                (0, 0)
            }
        };
        let cache = match (data_cache, data_write) {
            (false, _) => 0,
            (true, false) => 0x10,
            (true, true) => 0x30,
        } | if code_cache { 0x40 } else { 0 };
        let priv_mask: u8 = data_priv | code_priv | cache;
        let user_mask: u8 = data_user | code_user | cache;

        debug!(
            "PU region {n}: {:08X}-{:08X}, user={user_mask:02X} priv={priv_mask:02X}, {:08X}/{:08X}",
            start << 12,
            (end << 12).wrapping_sub(1),
            self.pu_data_rw,
            self.pu_code_rw
        );

        self.pu_user_map[start as usize..end as usize].fill(user_mask);
        self.pu_priv_map[start as usize..end as usize].fill(priv_mask);

        self.update_region_timings(start, end);
    }

    /// [`Self::update_pu_region`] for the regions whose `bits`-wide field in
    /// `diff` is not zero.
    fn update_changed_pu_regions(&mut self, diff: u32, bits: u32) {
        let field = 1_u32.wrapping_shl(bits).wrapping_sub(1);
        for i in 0..8_u32 {
            if diff.wrapping_shr(i.wrapping_mul(bits)) & field != 0 {
                self.update_pu_region(i);
            }
        }
    }

    fn update_pu_regions(&mut self, update_all: bool) {
        if self.cp15_control & CONTROL_PU == 0 {
            // PU disabled
            let mut mask = 0x07;
            if self.cp15_control & CONTROL_DCACHE != 0 {
                mask |= 0x30;
            }
            if self.cp15_control & CONTROL_ICACHE != 0 {
                mask |= 0x40;
            }
            self.pu_user_map.fill(mask);
            self.pu_priv_map.fill(mask);
            self.update_region_timings(0, 0x10_0000);
            return;
        }

        if update_all {
            self.pu_user_map.fill(0);
            self.pu_priv_map.fill(0);
        }
        for n in 0..8 {
            self.update_pu_region(n);
        }

        // TODO: this is way unoptimized
        // should be okay unless the game keeps changing shit, tho
        if update_all {
            self.update_region_timings(0, 0x10_0000);
        }

        // TODO: throw exception if the region we're running in has become non-executable, I guess
    }

    /// Recomputes the timings of the 4 KiB pages `start..end`.
    pub fn update_region_timings(&mut self, start: u32, end: u32) {
        let nds = self.arm.nds;
        let shift = nds.arm9_clock_shift;
        let pu = if self.pu_user { &self.pu_user_map } else { &self.pu_priv_map };
        for i in start as usize..end as usize {
            let bus = nds.arm9_mem_timings[i >> 2].map(|cycles| cycles.wrapping_shl(shift));
            let code = if pu[i] & 0x40 != 0 { CACHED as u8 } else { bus[2] };
            self.mem_timings[i] = if pu[i] & 0x10 != 0 {
                [code, DATA_CACHE_TIMING, DATA_CACHE_TIMING, 1]
            } else {
                [code, bus[0], bus[2], bus[3]]
            };
        }
    }

    // melonDS also models the instruction cache's lines (ICacheLookup), but
    // nothing calls that; CodeRead32 uses the average timing instead.

    fn icache_invalidate_by_addr(&mut self, addr: u32) {
        let tag = addr & 0xFFFF_F800;
        let set = ((addr >> 3) & 0xFC) as usize;
        if let Some(line) = self.icache_tags[set..][..4].iter_mut().find(|line| **line == tag) {
            *line = 1;
        }
    }

    const fn icache_invalidate_all(&mut self) {
        self.icache_tags = [1; 256];
    }

    /// `id` is CRn, CRm and opcode 2, one hex digit each.
    pub fn cp15_write(&mut self, id: u32, val: u32) {
        const CONTROL_WRITABLE: u32 = 0x000F_F085;
        match id {
            0x100 => {
                let old = self.cp15_control;
                let val = val & CONTROL_WRITABLE;
                self.cp15_control = (old & !CONTROL_WRITABLE) | val;
                self.update_dtcm_setting();
                self.update_itcm_setting();
                if (old ^ val) & (CONTROL_PU | CONTROL_DCACHE | CONTROL_ICACHE) != 0 {
                    self.update_pu_regions((old ^ val) & CONTROL_PU != 0);
                }
                if val & (1 << 7) != 0 {
                    warn!("!!!! ARM9 BIG ENDIAN MODE. VERY BAD. SHIT GONNA ASPLODE NOW");
                }
                self.exception_base = if val & (1 << 13) != 0 { 0xFFFF_0000 } else { 0 };
            }

            // data cacheable
            0x200 => {
                let diff = self.pu_data_cacheable ^ val;
                self.pu_data_cacheable = val;
                self.update_changed_pu_regions(diff, 1);
            }
            // code cacheable
            0x201 => {
                let diff = self.pu_code_cacheable ^ val;
                self.pu_code_cacheable = val;
                self.update_changed_pu_regions(diff, 1);
            }
            // data cache write-buffer
            0x300 => {
                let diff = self.pu_data_cache_write ^ val;
                self.pu_data_cache_write = val;
                self.update_changed_pu_regions(diff, 1);
            }

            // data permissions, legacy and not
            0x500 | 0x502 => {
                let val = if id == 0x500 { expand_permissions(val) } else { val };
                let diff = self.pu_data_rw ^ val;
                self.pu_data_rw = val;
                self.update_changed_pu_regions(diff, 4);
            }
            // code permissions, legacy and not
            0x501 | 0x503 => {
                let val = if id == 0x501 { expand_permissions(val) } else { val };
                let diff = self.pu_code_rw ^ val;
                self.pu_code_rw = val;
                self.update_changed_pu_regions(diff, 4);
            }

            0x600..=0x671 if id & 0xF <= 1 && id & 0xF0 <= 0x70 => {
                let n = (id >> 4) & 0x7;
                self.pu_region[n as usize] = val;
                debug!(
                    "PU: region {n} = {val:08X} : {}, start: {:08X} size: {:02X}",
                    if val & 1 != 0 { "enabled" } else { "disabled" },
                    val & 0xFFFF_F000,
                    (val & 0x3E) >> 1
                );
                // TODO: smarter region update for this?
                self.update_pu_regions(true);
            }

            0x704 | 0x782 => self.halt(1),

            0x750 => self.icache_invalidate_all(),
            0x751 => self.icache_invalidate_by_addr(val),
            0x752 => warn!("CP15: ICACHE INVALIDATE WEIRD. {val:08X}"),

            0x910 => {
                self.dtcm_setting = val & 0xFFFF_F03E;
                self.update_dtcm_setting();
            }
            0x911 => {
                self.itcm_setting = val & 0x0000_003E;
                self.update_itcm_setting();
            }

            0xD01 => self.trace_process_id = val,

            // Data cache maintenance and test/debug registers.
            0x700..=0x7FF | 0xF00..=0xFFF => {}

            _ => debug!("unknown CP15 write op {id:03X} {val:08X}"),
        }
    }

    #[must_use]
    pub fn cp15_read(&self, id: u32) -> u32 {
        match id {
            0x000 | 0x003..=0x007 => 0x4105_9461, // CPU ID
            0x001 => 0x0F0D_2112,                 // cache type
            0x002 => (6 << 6) | (5 << 18),        // TCM size

            0x100 => self.cp15_control,

            0x200 => self.pu_data_cacheable,
            0x201 => self.pu_code_cacheable,
            0x300 => self.pu_data_cache_write,

            0x500 => compress_permissions(self.pu_data_rw),
            0x501 => compress_permissions(self.pu_code_rw),
            0x502 => self.pu_data_rw,
            0x503 => self.pu_code_rw,

            0x600..=0x671 if id & 0xF <= 1 && id & 0xF0 <= 0x70 => {
                self.pu_region[((id >> 4) & 0x7) as usize]
            }

            0x910 => self.dtcm_setting,
            0x911 => self.itcm_setting,

            0xD01 => self.trace_process_id,

            0xF00..=0xFFF => 0, // test/debug shit?

            _ => {
                debug!("unknown CP15 read op {id:03X}");
                0
            }
        }
    }

    // TCM are handled here.
    // TODO: later on, handle PU, and maybe caches

    /// all code accesses are forced nonseq 32bit
    #[inline]
    pub(crate) fn code_read32(&mut self, addr: u32, branch: bool) -> u32 {
        if addr < self.itcm_size {
            self.code_cycles = 1;
            return u32::read(&*self.itcm, addr as usize & ITCM_MASK);
        }

        self.code_cycles = self.region_code_cycles;
        if self.code_cycles == CACHED {
            // cached memory. hax
            self.code_cycles = if branch || addr & 0x1F == 0 { CODE_CACHE_TIMING } else { 1 };
        }

        if !self.code_mem.mem.is_null() {
            // SAFETY: mapped, and code addresses are word-aligned.
            return unsafe { self.code_mem.read(addr) };
        }
        self.nds.arm9_read(addr)
    }

    /// The TCM `addr` is in, with the offset into it.
    #[inline(always)]
    pub(crate) fn tcm(&mut self, addr: u32) -> Option<(&mut [u8], usize)> {
        if addr < self.itcm_size {
            return Some((self.itcm.as_mut_slice(), addr as usize & ITCM_MASK));
        }
        if addr & self.dtcm_mask == self.dtcm_base {
            return Some((self.dtcm.bytes_mut(), addr as usize & DTCM_MASK));
        }
        None
    }

    /// Nonsequential data timing of a bus access.
    #[inline(always)]
    fn bus_data_cycles<T: BusWord>(&self, addr: u32) -> i32 {
        i32::from(self.mem_timings[(addr >> 12) as usize][if size_of::<T>() == 4 { 2 } else { 1 }])
    }

    #[inline]
    pub(crate) fn data_read<T: BusWord>(&mut self, addr: u32) -> Option<u32> {
        if self.pu_rights(addr) & 0x01 == 0 {
            self.data_abort();
            return None;
        }
        self.data_region = addr;

        let addr = T::align(addr);
        if let Some((tcm, offset)) = self.tcm(addr) {
            let val = T::read(tcm, offset);
            self.data_cycles = 1;
            return Some(val.into());
        }
        let val = self.nds.arm9_read::<T>(addr);
        self.data_cycles = self.bus_data_cycles::<T>(addr);
        Some(val.into())
    }

    #[inline]
    pub(crate) fn data_read_seq(&mut self, addr: u32) -> u32 {
        let addr = u32::align(addr);
        if let Some((tcm, offset)) = self.tcm(addr) {
            let val = u32::read(tcm, offset);
            self.data_cycles = self.data_cycles.wrapping_add(1);
            return val;
        }
        let val = self.nds.arm9_read(addr);
        let cycles = self.mem_timings[(addr >> 12) as usize][3].into();
        self.data_cycles = self.data_cycles.wrapping_add(cycles);
        val
    }

    #[inline]
    pub(crate) fn data_write<T: BusWord>(&mut self, addr: u32, val: T) {
        if self.pu_rights(addr) & 0x02 == 0 {
            self.data_abort();
            return;
        }
        self.data_region = addr;

        let addr = T::align(addr);
        if let Some((tcm, offset)) = self.tcm(addr) {
            val.write(tcm, offset);
            self.data_cycles = 1;
            self.jit_check_itcm(addr);
            return;
        }
        self.nds.arm9_write(addr, val);
        self.data_cycles = self.bus_data_cycles::<T>(addr);
    }

    /// `JIT.CheckAndInvalidate<0, memregion_ITCM>`, after a TCM write that
    /// was to the ITCM.
    #[inline(always)]
    fn jit_check_itcm(&mut self, addr: u32) {
        #[cfg(all(feature = "jit", target_arch = "x86_64"))]
        if addr < self.itcm_size {
            let mut nds = self.nds;
            if let Some(jit) = nds.jit.as_mut() {
                jit.check_and_invalidate(0, crate::armjit_memory::MEMREGION_ITCM, addr);
            }
        }
        #[cfg(not(all(feature = "jit", target_arch = "x86_64")))]
        let _ = addr;
    }

    #[inline]
    pub(crate) fn data_write_seq(&mut self, addr: u32, val: u32) {
        let addr = u32::align(addr);
        if let Some((tcm, offset)) = self.tcm(addr) {
            val.write(tcm, offset);
            self.data_cycles = self.data_cycles.wrapping_add(1);
            self.jit_check_itcm(addr);
            return;
        }
        self.nds.arm9_write(addr, val);
        let cycles = self.mem_timings[(addr >> 12) as usize][3].into();
        self.data_cycles = self.data_cycles.wrapping_add(cycles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    #[test]
    fn legacy_permissions_round_trip() {
        assert_eq!(expand_permissions(0xFFFF), 0x3333_3333);
        assert_eq!(expand_permissions(0b01_10_11), 0x0123);
        for val in [0, 0x1234, 0xFEDC] {
            assert_eq!(compress_permissions(expand_permissions(val)), val);
        }
    }

    #[test]
    fn tcm_shadows_the_bus() {
        let mut nds = Nds::new_for_test();
        let cpu = &mut nds.arm9;
        cpu.cp15_write(0x910, 0x0200_000A); // DTCM: 16K at 02000000
        cpu.cp15_write(0x911, 0x0000_0020); // ITCM: 32M
        cpu.cp15_write(0x100, 0x0005_2078);

        cpu.data_write(0x0200_0010, 0x1122_3344_u32); // DTCM
        cpu.data_write(0x0000_8010, 0x5566_7788_u32); // ITCM, mirrored
        assert_eq!(cpu.data_cycles, 1);
        assert_eq!(cpu.data_read::<u16>(0x0200_0013), Some(0x1122));
        assert_eq!(cpu.data_read::<u8>(0x0000_0011), Some(0x77));
        assert_eq!(nds.arm9_read::<u32>(0x0200_0010), 0, "not on the bus");
    }

    #[test]
    fn protection_unit_aborts() {
        let mut nds = Nds::new_for_test();
        let cpu = &mut nds.arm9;
        cpu.cp15_write(0x600, 0x0400_0033 & !1);
        cpu.cp15_write(0x610, 0x0200_002B); // main RAM, 4M
        cpu.cp15_write(0x660, 0xFFFF_001D); // BIOS
        cpu.cp15_write(0x502, 0x0500_0050); // both read-only
        cpu.cp15_write(0x503, 0x0500_0000);
        cpu.cp15_write(0x100, 0x0000_2079);

        assert_eq!(cpu.data_read::<u32>(0x0200_0000), Some(0));
        assert_eq!(cpu.cpsr & 0x1F, 0x13);
        let (pc, cpsr) = (cpu.r[15], cpu.cpsr);
        cpu.data_write(0x0200_0000, 1_u32);
        assert_eq!(cpu.cpsr & 0xFF, 0xD7, "abort mode");
        assert_eq!((cpu.r[14], cpu.r_abt[2]), (pc, cpsr));
        assert_eq!(cpu.r[15], 0xFFFF_0014);
        assert_eq!(cpu.data_read::<u32>(0x0300_0000), None, "unmapped region");
    }
}
