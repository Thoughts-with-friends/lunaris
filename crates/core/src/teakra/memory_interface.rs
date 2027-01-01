//! `memory_interface.h`, `memory_interface.cpp`: how the core's data
//! addresses reach the shared memory or the MMIO (the MIU's paging).

use super::TeakraPtr;
use crate::{logging::error, savestate::Savestate};

/// `MemoryInterfaceUnit`
pub struct MemoryInterfaceUnit {
    pub x_page: u16,
    pub y_page: u16,
    pub z_page: u16,
    pub x_size: [u16; 2],
    pub y_size: [u16; 2],
    pub page_mode: u16,
    pub mmio_base: u16,
}

impl Default for MemoryInterfaceUnit {
    fn default() -> Self {
        Self {
            x_page: 0,
            y_page: 0,
            z_page: 0,
            x_size: [0x20, 0x20],
            y_size: [0x1E, 0x1E],
            page_mode: 0,
            mmio_base: 0x8000,
        }
    }
}

impl MemoryInterfaceUnit {
    pub const XY_SIZE_RESOLUTION: u16 = 0x400;
    pub const MMIO_SIZE: u16 = 0x0800;
    pub const DATA_MEMORY_OFFSET: u32 = 0x20000;
    pub const DATA_MEMORY_BANK_SIZE: u32 = 0x10000;

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"TKmi");

        file.var(&mut self.x_page);
        file.var(&mut self.y_page);
        file.var(&mut self.z_page);
        file.var(&mut self.x_size[0]);
        file.var(&mut self.x_size[1]);
        file.var(&mut self.y_size[0]);
        file.var(&mut self.y_size[1]);
        file.var(&mut self.page_mode);
        file.var(&mut self.mmio_base);
    }

    #[must_use]
    pub const fn in_mmio(&self, addr: u16) -> bool {
        addr >= self.mmio_base
            && (addr as u32) < (self.mmio_base as u32).wrapping_add(Self::MMIO_SIZE as u32)
    }

    #[must_use]
    pub fn to_mmio(&self, addr: u16) -> u16 {
        if self.z_page != 0 {
            error!("Teakra: MMIO access with z page {}", self.z_page);
        }
        // according to GBATek ("DSi Teak I/O Ports (on ARM9 Side)"), these are mirrored
        addr.wrapping_sub(self.mmio_base) & (Self::MMIO_SIZE - 1)
    }

    /// A page number the original asserts below 2; larger ones stay in the
    /// 18-bit word space here.
    fn page(page: u16) -> u32 {
        if page >= 2 {
            error!("Teakra: data page {page} is out of range");
        }
        u32::from(page)
    }

    #[must_use]
    pub fn convert_data_address(&self, addr: u16) -> u32 {
        let page = if self.page_mode == 0 {
            self.z_page
        } else if u32::from(addr)
            <= u32::from(self.x_size[0]).wrapping_mul(u32::from(Self::XY_SIZE_RESOLUTION))
        {
            self.x_page
        } else {
            self.y_page
        };
        Self::DATA_MEMORY_OFFSET
            .wrapping_add(u32::from(addr))
            .wrapping_add(Self::page(page).wrapping_mul(Self::DATA_MEMORY_BANK_SIZE))
    }
}

/// `MemoryInterface`
pub struct MemoryInterface {
    pub(crate) tk: TeakraPtr,
}

impl MemoryInterface {
    pub(crate) const fn new() -> Self {
        Self { tk: TeakraPtr::unset() }
    }

    #[must_use]
    pub fn program_read(&self, address: u32) -> u16 {
        self.tk.shared_memory_read_word(address)
    }

    pub fn program_write(&mut self, address: u32, value: u16) {
        self.tk.shared_memory_write_word(address, value);
    }

    /// Not `&self`: it can be a FIFO register.
    pub fn data_read(&mut self, address: u16, bypass_mmio: bool) -> u16 {
        if self.tk.miu.in_mmio(address) && !bypass_mmio {
            let addr = self.tk.miu.to_mmio(address);
            return self.tk.mmio_read(addr);
        }
        let converted = self.tk.miu.convert_data_address(address);
        self.tk.shared_memory_read_word(converted)
    }

    pub fn data_write(&mut self, address: u16, value: u16, bypass_mmio: bool) {
        if self.tk.miu.in_mmio(address) && !bypass_mmio {
            let addr = self.tk.miu.to_mmio(address);
            self.tk.mmio_write(addr, value);
            return;
        }
        let converted = self.tk.miu.convert_data_address(address);
        self.tk.shared_memory_write_word(converted, value);
    }

    const fn a32(address: u32) -> u32 {
        (address & (MemoryInterfaceUnit::DATA_MEMORY_BANK_SIZE.wrapping_mul(2).wrapping_sub(1)))
            .wrapping_add(MemoryInterfaceUnit::DATA_MEMORY_OFFSET)
    }

    #[must_use]
    pub fn data_read_a32(&self, address: u32) -> u16 {
        self.tk.shared_memory_read_word(Self::a32(address))
    }

    pub fn data_write_a32(&mut self, address: u32, value: u16) {
        self.tk.shared_memory_write_word(Self::a32(address), value);
    }

    pub fn mmio_read(&mut self, address: u16) -> u16 {
        // according to GBATek ("DSi Teak I/O Ports (on ARM9 Side)"), these are mirrored
        self.tk.mmio_read(address & (MemoryInterfaceUnit::MMIO_SIZE - 1))
    }

    pub fn mmio_write(&mut self, address: u16, value: u16) {
        self.tk.mmio_write(address & (MemoryInterfaceUnit::MMIO_SIZE - 1), value);
    }
}
