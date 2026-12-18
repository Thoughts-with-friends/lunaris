//! `MemConstants.h`, `MemRegion.h`, and the raw memory blocks melonDS keeps in
//! `ARMJIT_Memory`.

use std::ptr;

use crate::gpu::VramWord;

pub const MAIN_RAM_MAX_SIZE: usize = 0x100_0000;
pub const SHARED_WRAM_SIZE: usize = 0x8000;
pub const ARM7_WRAM_SIZE: usize = 0x1_0000;
pub const ARM9_BIOS_SIZE: usize = 0x1000;
pub const ARM7_BIOS_SIZE: usize = 0x4000;
pub const ITCM_PHYSICAL_SIZE: usize = 0x8000;
pub const DTCM_PHYSICAL_SIZE: usize = 0x4000;

pub const ARM7_BIOS_CRC32: u32 = 0x1280_F0D5;
pub const ARM9_BIOS_CRC32: u32 = 0x2AB2_3573;

/// What the CPUs read and write at once; little-endian in memory.
pub trait BusWord: VramWord + Into<u32> {
    /// Keeps the low bits.
    fn from_u32(val: u32) -> Self;
    /// `addr` without the bits below this size.
    fn align(addr: u32) -> u32;
    fn read(mem: &[u8], offset: usize) -> Self;
    fn write(self, mem: &mut [u8], offset: usize);
}

macro_rules! bus_word {
    ($($t:ty),*) => { $(impl BusWord for $t {
        #[inline(always)]
        fn from_u32(val: u32) -> Self {
            val as Self
        }

        #[inline(always)]
        fn align(addr: u32) -> u32 {
            addr & !(size_of::<Self>() as u32).wrapping_sub(1)
        }

        #[inline(always)]
        fn read(mem: &[u8], offset: usize) -> Self {
            let bytes = mem[offset..].first_chunk().expect("aligned within the block");
            Self::from_le_bytes(*bytes)
        }

        #[inline(always)]
        fn write(self, mem: &mut [u8], offset: usize) {
            mem[offset..][..size_of::<Self>()].copy_from_slice(&self.to_le_bytes());
        }
    })* };
}
bus_word!(u8, u16, u32);

/// A block the bus is mapped onto; `mem` is null when nothing is mapped.
#[derive(Clone, Copy)]
pub struct MemRegion {
    pub mem: *mut u8,
    pub mask: u32,
}

impl MemRegion {
    pub const NONE: Self = Self { mem: ptr::null_mut(), mask: 0 };

    /// # Safety
    /// `mem` must be mapped, with `addr & mask` aligned to `T` inside it.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn read<T: Copy>(&self, addr: u32) -> T {
        unsafe { self.mem.add((addr & self.mask) as usize).cast::<T>().read_unaligned() }
    }

    /// # Safety
    /// As [`Self::read`].
    #[inline(always)]
    pub const unsafe fn write<T: Copy>(&self, addr: u32, val: T) {
        unsafe { self.mem.add((addr & self.mask) as usize).cast::<T>().write_unaligned(val) }
    }
}

/// A heap block handed out as raw pointers, which stay valid until it drops.
pub struct HeapMem {
    ptr: *mut [u8],
    /// Whether the block is this one's to free; one in the JIT's memory
    /// block (`ARMJIT_Memory::GetMainRAM` and so on) is not.
    owned: bool,
}

impl HeapMem {
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self { ptr: Box::into_raw(vec![0; len].into_boxed_slice()), owned: true }
    }

    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self { ptr: Box::into_raw(bytes.into()), owned: true }
    }

    /// `len` bytes at `ptr` that someone else owns.
    ///
    /// # Safety
    /// They stay valid and unaliased by references for as long as this lives.
    #[must_use]
    pub const unsafe fn borrowed(ptr: *mut u8, len: usize) -> Self {
        Self { ptr: std::ptr::slice_from_raw_parts_mut(ptr, len), owned: false }
    }

    /// The whole block, whose length must be a power of two, as a region.
    #[inline(always)]
    #[must_use]
    pub const fn region(&self) -> MemRegion {
        MemRegion { mem: self.ptr.cast(), mask: (self.ptr.len() as u32).wrapping_sub(1) }
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8] {
        unsafe { &*self.ptr }
    }

    pub const fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { &mut *self.ptr }
    }
}

impl Drop for HeapMem {
    fn drop(&mut self) {
        if self.owned {
            drop(unsafe { Box::from_raw(self.ptr) });
        }
    }
}

/// A boxed array built on the heap, never on the stack.
#[must_use]
pub fn boxed_array<T: Clone, const N: usize>(value: T) -> Box<[T; N]> {
    vec![value; N].into_boxed_slice().try_into().unwrap_or_else(|_| unreachable!("length is N"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_mirror_through_their_mask() {
        let mem = HeapMem::new(0x100);
        let region = mem.region();
        unsafe {
            region.write(0x1234_5610, 0xAABB_CCDD_u32);
            assert_eq!(region.read::<u32>(0x10), 0xAABB_CCDD);
            assert_eq!(region.read::<u8>(0x111), 0xCC);
        }
        assert_eq!(mem.bytes()[0x10..0x14], [0xDD, 0xCC, 0xBB, 0xAA]);
    }
}
