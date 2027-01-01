//! `mmio.h`, `mmio.cpp`: the DSP's I/O registers, 0x800 words mirrored over
//! the MMIO window.
//!
//! The original builds a table of cells with a getter and a setter each; the
//! same cells are the arms of [`Teakra::mmio_read`] and [`Teakra::mmio_write`]
//! here. A cell nobody defined keeps what is written to it, and says so; a
//! bit field cell keeps what is written too, with its fields' values laid
//! over it on a read. Neither is reset nor saved, as in the original.

use super::Teakra;
use crate::logging::{debug, warn};

pub const MMIO_SIZE: usize = 0x800;

/// `MMIORegion::Impl`: what the cells keep for themselves.
pub struct MmioRegion {
    storage: Box<[u16; MMIO_SIZE]>,
}

impl MmioRegion {
    pub(crate) fn new() -> Self {
        Self { storage: Box::new([0; MMIO_SIZE]) }
    }
}

/// A bit field read: `value` with `field` laid over bits `pos..pos+len`, as
/// `BitFieldCell` lays a slot's getter over its storage (the getter's value
/// is not cut to the field's length).
const fn lay(value: u16, pos: u32, len: u32, field: u16) -> u16 {
    let mask = (1_u16.wrapping_shl(len).wrapping_sub(1)).wrapping_shl(pos);
    (value & !mask) | field.wrapping_shl(pos)
}

/// A bit field write: bits `pos..pos+len` of `value`.
const fn field(value: u16, pos: u32, len: u32) -> u16 {
    value.wrapping_shr(pos) & 1_u16.wrapping_shl(len).wrapping_sub(1)
}

impl Teakra {
    fn cell_default_get(&self, addr: usize) -> u16 {
        debug!("MMIO: cell {addr:04X} get");
        self.mmio.storage[addr]
    }

    fn cell_default_set(&mut self, addr: usize, value: u16) {
        self.mmio.storage[addr] = value;
        debug!("MMIO: cell {addr:04X} set = {value:04X}");
    }

    /// `MMIORegion::Read`. Not `&self`: it can be a FIFO register.
    pub(crate) fn mmio_read(&mut self, addr: u16) -> u16 {
        let addr = usize::from(addr) & (MMIO_SIZE - 1);
        let storage = self.mmio.storage[addr];
        match addr {
            0x01A => 0xC902, // chip detect

            // Timer
            0x20 | 0x30 => {
                let t = &self.timer[addr.wrapping_sub(0x20) >> 4];
                let mut v = storage;
                v = lay(v, 0, 2, t.scale); // TS
                v = lay(v, 2, 3, t.count_mode); // CM
                v = lay(v, 8, 1, t.pause); // PC
                v = lay(v, 9, 1, t.update_mmio); // MU
                lay(v, 10, 1, 0) // RES
            }
            0x22 | 0x32 => 0, // TIMERx_EW
            0x24 | 0x34 => self.timer[addr.wrapping_sub(0x24) >> 4].start_low, // TIMERx_SCL
            0x26 | 0x36 => self.timer[addr.wrapping_sub(0x26) >> 4].start_high, // TIMERx_SCH
            0x28 | 0x38 => self.timer[addr.wrapping_sub(0x28) >> 4].counter_low, // TIMERx_CCL
            0x2A | 0x3A => self.timer[addr.wrapping_sub(0x2A) >> 4].counter_high, // TIMERx_CCH

            // APBP
            0x0C0 | 0x0C4 | 0x0C8 => self.apbp_from_dsp.peek_data(addr.wrapping_sub(0x0C0) >> 2),
            0x0C2 | 0x0C6 | 0x0CA => self.apbp_from_cpu.recv_data(addr.wrapping_sub(0x0C2) >> 2),
            0x0CC => self.apbp_from_dsp.get_semaphore(),
            0x0CE => self.apbp_from_cpu.get_semaphore_mask(),
            0x0D0 => 0,
            0x0D2 => self.apbp_from_cpu.get_semaphore(),
            0x0D4 => {
                let cpu = &self.apbp_from_cpu;
                let mut v = storage;
                v = lay(v, 8, 1, cpu.get_disable_interrupt(0));
                v = lay(v, 12, 1, cpu.get_disable_interrupt(1));
                lay(v, 13, 1, cpu.get_disable_interrupt(2))
            }
            0x0D6 => {
                let (cpu, dsp) = (&self.apbp_from_cpu, &self.apbp_from_dsp);
                let mut v = storage;
                v = lay(v, 5, 1, u16::from(dsp.is_data_ready(0)));
                v = lay(v, 6, 1, u16::from(dsp.is_data_ready(1)));
                v = lay(v, 7, 1, u16::from(dsp.is_data_ready(2)));
                v = lay(v, 8, 1, u16::from(cpu.is_data_ready(0)));
                v = lay(v, 9, 1, u16::from(cpu.is_semaphore_signaled()));
                v = lay(v, 12, 1, u16::from(cpu.is_data_ready(1)));
                lay(v, 13, 1, u16::from(cpu.is_data_ready(2)))
            }
            // This register is a mirror of CPU side register DSP_PSTS
            0x0D8 => {
                let (cpu, dsp) = (&self.apbp_from_cpu, &self.apbp_from_dsp);
                let mut v = storage;
                v = lay(v, 9, 1, u16::from(cpu.is_semaphore_signaled()));
                v = lay(v, 10, 1, u16::from(dsp.is_data_ready(0)));
                v = lay(v, 11, 1, u16::from(dsp.is_data_ready(1)));
                v = lay(v, 12, 1, u16::from(dsp.is_data_ready(2)));
                v = lay(v, 13, 1, u16::from(cpu.is_data_ready(0)));
                v = lay(v, 14, 1, u16::from(cpu.is_data_ready(1)));
                lay(v, 15, 1, u16::from(cpu.is_data_ready(2)))
            }

            // AHBM
            0x0E0 => self.ahbm.get_busy_flag(),
            0x0E2 | 0x0E8 | 0x0EE => {
                let i = addr.wrapping_sub(0x0E2).wrapping_div(6);
                let v = lay(storage, 1, 2, self.ahbm.get_burst_size(i));
                lay(v, 4, 2, self.ahbm.get_unit_size(i))
            }
            0x0E4 | 0x0EA | 0x0F0 => lay(
                storage,
                8,
                1,
                self.ahbm.get_direction(addr.wrapping_sub(0x0E4).wrapping_div(6)),
            ),
            0x0E6 | 0x0EC | 0x0F2 => {
                self.ahbm.get_dma_channel(addr.wrapping_sub(0x0E6).wrapping_div(6))
            }

            // MIU
            0x10E => self.miu.x_page, // MIU_XPAGE
            0x110 => self.miu.y_page, // MIU_YPAGE
            0x112 => self.miu.z_page, // MIU_ZPAGE
            0x114 | 0x116 => {
                // MIU_PAGE0CFG, MIU_PAGE1CFG
                let i = addr.wrapping_sub(0x114) >> 1;
                let v = lay(storage, 0, 6, self.miu.x_size[i]);
                lay(v, 8, 6, self.miu.y_size[i])
            }
            0x11A => lay(storage, 6, 1, self.miu.page_mode), // PAGEMODE
            0x11E => self.miu.mmio_base,                     // MIU_MMIOBASE

            // DMA
            0x184 => self.dma.get_channel_enabled(),
            0x18C => 0xFFFF, // SEOX ?
            0x1BE => self.dma.get_active_channel(),
            0x1C0 => self.dma.get_addr_src_low(),
            0x1C2 => self.dma.get_addr_src_high(),
            0x1C4 => self.dma.get_addr_dst_low(),
            0x1C6 => self.dma.get_addr_dst_high(),
            0x1C8 => self.dma.get_size0(),
            0x1CA => self.dma.get_size1(),
            0x1CC => self.dma.get_size2(),
            0x1CE => self.dma.get_src_step0(),
            0x1D0 => self.dma.get_dst_step0(),
            0x1D2 => self.dma.get_src_step1(),
            0x1D4 => self.dma.get_dst_step1(),
            0x1D6 => self.dma.get_src_step2(),
            0x1D8 => self.dma.get_dst_step2(),
            0x1DA => {
                let mut v = lay(storage, 0, 4, self.dma.get_src_space());
                v = lay(v, 4, 4, self.dma.get_dst_space());
                lay(v, 10, 1, self.dma.get_dword_mode())
            }
            0x1DC => self.dma.get_y(),
            0x1DE => self.dma.get_z(),

            // ICU
            0x200 => self.icu.get_request(),
            0x202 => self.icu.get_acknowledge(),
            0x204 => self.icu.get_trigger(),
            0x206 => self.icu.get_enable(0),
            0x208 => self.icu.get_enable(1),
            0x20A => self.icu.get_enable(2),
            0x20C => self.icu.get_enable_vectored(),
            0x212..=0x24E if addr.wrapping_sub(0x212) & 3 == 0 => {
                let i = addr.wrapping_sub(0x212) >> 2;
                let v = lay(storage, 0, 2, self.icu.vector_high[i]);
                lay(v, 15, 1, self.icu.vector_context_switch[i])
            }
            0x214..=0x250 if addr.wrapping_sub(0x214) & 3 == 0 => {
                self.icu.vector_low[addr.wrapping_sub(0x214) >> 2]
            }

            // BTDMP
            0x2A2 | 0x322 => self.btdmp[addr.wrapping_sub(0x2A2) >> 7].get_transmit_clock_config(),
            0x2BE | 0x33E => self.btdmp[addr.wrapping_sub(0x2BE) >> 7].get_transmit_enable(),
            0x2C2 | 0x342 => {
                let b = &self.btdmp[addr.wrapping_sub(0x2C2) >> 7];
                let v = lay(storage, 3, 1, b.get_transmit_full());
                lay(v, 4, 1, b.get_transmit_empty())
            }
            0x2CA | 0x34A => self.btdmp[addr.wrapping_sub(0x2CA) >> 7].get_transmit_flush(),
            0x282 | 0x302 => self.btdmp[addr.wrapping_sub(0x282) >> 7].get_receive_clock_config(),
            0x29E | 0x31E => self.btdmp[addr.wrapping_sub(0x29E) >> 7].get_receive_enable(),
            0x2C0 | 0x340 => {
                let b = &self.btdmp[addr.wrapping_sub(0x2C0) >> 7];
                let v = lay(storage, 3, 1, b.get_receive_full());
                lay(v, 4, 1, b.get_receive_empty())
            }
            0x2C4 | 0x344 => self.btdmp[addr.wrapping_sub(0x2C4) >> 7].receive(),
            0x2C8 | 0x348 => self.btdmp[addr.wrapping_sub(0x2C8) >> 7].get_receive_flush(),

            _ => self.cell_default_get(addr),
        }
    }

    /// `MMIORegion::Write`
    pub(crate) fn mmio_write(&mut self, addr: u16, value: u16) {
        let addr = usize::from(addr) & (MMIO_SIZE - 1);
        let bit_field = matches!(
            addr,
            0x20 | 0x30
                | 0x0D4
                | 0x0D6
                | 0x0D8
                | 0x0E2
                | 0x0E8
                | 0x0EE
                | 0x0E4
                | 0x0EA
                | 0x0F0
                | 0x114
                | 0x116
                | 0x11A
                | 0x1DA
                | 0x2C2
                | 0x342
                | 0x2C0
                | 0x340
        ) || ((0x212..=0x24E).contains(&addr) && addr.wrapping_sub(0x212) & 3 == 0);
        if bit_field {
            self.mmio.storage[addr] = value;
        }
        match addr {
            0x01A => warn!("Warning: NoSet on "),

            // Timer
            0x20 | 0x30 => {
                let t = &mut self.timer[addr.wrapping_sub(0x20) >> 4];
                t.scale = field(value, 0, 2);
                t.count_mode = field(value, 2, 3);
                t.pause = field(value, 8, 1);
                t.update_mmio = field(value, 9, 1);
                if field(value, 10, 1) != 0 {
                    t.restart();
                }
            }
            0x22 | 0x32 => {
                if value != 0 {
                    self.timer[addr.wrapping_sub(0x22) >> 4].tick_event();
                }
            }
            0x24 | 0x34 => self.timer[addr.wrapping_sub(0x24) >> 4].start_low = value,
            0x26 | 0x36 => self.timer[addr.wrapping_sub(0x26) >> 4].start_high = value,
            0x28 | 0x38 => self.timer[addr.wrapping_sub(0x28) >> 4].counter_low = value,
            0x2A | 0x3A => self.timer[addr.wrapping_sub(0x2A) >> 4].counter_high = value,

            // APBP
            0x0C0 | 0x0C4 | 0x0C8 => {
                self.apbp_from_dsp.send_data(addr.wrapping_sub(0x0C0) >> 2, value)
            }
            0x0C2 | 0x0C6 | 0x0CA => {}
            0x0CC => self.apbp_from_dsp.set_semaphore(value),
            0x0CE => self.apbp_from_cpu.mask_semaphore(value),
            0x0D0 => self.apbp_from_cpu.clear_semaphore(value),
            0x0D2 => {}
            0x0D4 => {
                self.apbp_from_cpu.set_disable_interrupt(0, field(value, 8, 1));
                self.apbp_from_cpu.set_disable_interrupt(1, field(value, 12, 1));
                self.apbp_from_cpu.set_disable_interrupt(2, field(value, 13, 1));
            }
            0x0D6 | 0x0D8 => {}

            // AHBM
            0x0E0 => warn!("Warning: NoSet on AHBM::BusyFlag"),
            0x0E2 | 0x0E8 | 0x0EE => {
                let i = addr.wrapping_sub(0x0E2).wrapping_div(6);
                self.ahbm.set_burst_size(i, field(value, 1, 2));
                self.ahbm.set_unit_size(i, field(value, 4, 2));
            }
            0x0E4 | 0x0EA | 0x0F0 => self
                .ahbm
                .set_direction(addr.wrapping_sub(0x0E4).wrapping_div(6), field(value, 8, 1)),
            0x0E6 | 0x0EC | 0x0F2 => {
                self.ahbm.set_dma_channel(addr.wrapping_sub(0x0E6).wrapping_div(6), value)
            }

            // MIU
            0x10E => self.miu.x_page = value,
            0x110 => self.miu.y_page = value,
            0x112 => self.miu.z_page = value,
            0x114 | 0x116 => {
                let i = addr.wrapping_sub(0x114) >> 1;
                self.miu.x_size[i] = field(value, 0, 6);
                self.miu.y_size[i] = field(value, 8, 6);
            }
            0x11A => self.miu.page_mode = field(value, 6, 1),
            0x11E => self.miu.mmio_base = value,

            // DMA
            0x184 => self.dma.enable_channel(value),
            0x1BE => self.dma.activate_channel(value),
            0x1C0 => self.dma.set_addr_src_low(value),
            0x1C2 => self.dma.set_addr_src_high(value),
            0x1C4 => self.dma.set_addr_dst_low(value),
            0x1C6 => self.dma.set_addr_dst_high(value),
            0x1C8 => self.dma.set_size0(value),
            0x1CA => self.dma.set_size1(value),
            0x1CC => self.dma.set_size2(value),
            0x1CE => self.dma.set_src_step0(value),
            0x1D0 => self.dma.set_dst_step0(value),
            0x1D2 => self.dma.set_src_step1(value),
            0x1D4 => self.dma.set_dst_step1(value),
            0x1D6 => self.dma.set_src_step2(value),
            0x1D8 => self.dma.set_dst_step2(value),
            0x1DA => {
                self.dma.set_src_space(field(value, 0, 4));
                self.dma.set_dst_space(field(value, 4, 4));
                self.dma.set_dword_mode(field(value, 10, 1));
            }
            0x1DC => self.dma.set_y(value),
            0x1DE => self.dma.set_z(value),

            // ICU
            0x200 => warn!("Warning: NoSet on ICU::GetRequest"),
            0x202 => self.icu.acknowledge(value),
            0x204 => self.icu.trigger(value),
            0x206 => self.icu.set_enable(0, value),
            0x208 => self.icu.set_enable(1, value),
            0x20A => self.icu.set_enable(2, value),
            0x20C => self.icu.set_enable_vectored(value),
            0x212..=0x24E if addr.wrapping_sub(0x212) & 3 == 0 => {
                let i = addr.wrapping_sub(0x212) >> 2;
                self.icu.vector_high[i] = field(value, 0, 2);
                self.icu.vector_context_switch[i] = field(value, 15, 1);
            }
            0x214..=0x250 if addr.wrapping_sub(0x214) & 3 == 0 => {
                self.icu.vector_low[addr.wrapping_sub(0x214) >> 2] = value
            }

            // BTDMP
            0x2A2 | 0x322 => {
                self.btdmp[addr.wrapping_sub(0x2A2) >> 7].set_transmit_clock_config(value)
            }
            0x2BE | 0x33E => self.btdmp[addr.wrapping_sub(0x2BE) >> 7].set_transmit_enable(value),
            0x2C2 | 0x342 | 0x2C0 | 0x340 => {}
            0x2C6 | 0x346 => self.btdmp[addr.wrapping_sub(0x2C6) >> 7].send(value),
            0x2CA | 0x34A => self.btdmp[addr.wrapping_sub(0x2CA) >> 7].set_transmit_flush(value),
            0x282 | 0x302 => {
                self.btdmp[addr.wrapping_sub(0x282) >> 7].set_receive_clock_config(value)
            }
            0x29E | 0x31E => self.btdmp[addr.wrapping_sub(0x29E) >> 7].set_receive_enable(value),
            0x2C8 | 0x348 => self.btdmp[addr.wrapping_sub(0x2C8) >> 7].set_receive_flush(value),

            _ => self.cell_default_set(addr, value),
        }
    }
}
