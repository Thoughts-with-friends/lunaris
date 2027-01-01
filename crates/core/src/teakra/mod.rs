//! Teakra, the emulator of the DSi's Teak DSP that melonDS carries in
//! `src/teakra`: `teakra.h`, `teakra.cpp` here, one module per file of the
//! original under this one.
//!
//! The original wires its components together with `std::function`
//! callbacks bound to each other; here every component keeps a
//! [`TeakraPtr`] back to the [`Teakra`] that owns it and calls what the
//! callback would have (as the console's components keep an `NdsPtr`).

pub mod ahbm;
pub mod apbp;
pub mod btdmp;
pub mod common_types;
pub mod core_timing;
pub mod decoder;
pub mod dma;
pub mod icu;
pub mod interpreter;
pub mod matcher;
pub mod memory_interface;
pub mod mmio;
pub mod operand;
pub mod processor;
pub mod register;
pub mod timer;

use std::{
    ops::{Deref, DerefMut},
    ptr::NonNull,
};

use self::{
    ahbm::Ahbm,
    apbp::Apbp,
    btdmp::Btdmp,
    dma::Dma,
    icu::Icu,
    memory_interface::{MemoryInterface, MemoryInterfaceUnit},
    mmio::MmioRegion,
    processor::Processor,
    timer::Timer,
};
use crate::{dsi_dsp::DspInterface, nds::NdsPtr, savestate::Savestate};

/// `Teakra::ID`: what [`DspInterface::get_id`] says for the emulated DSP.
pub const ID: u32 = 0x7EAC_0000;

/// A component's way back to the [`Teakra`] that owns it.
///
/// `Teakra` is boxed and never moves, and drops its components with itself,
/// so the pointer is valid while any component is.
///
/// `None` until [`Teakra::new`] has placed the component; following it then
/// panics rather than reading through a bad pointer. No lifetime, for the
/// reason [`NdsPtr`] has none.
#[derive(Clone, Copy)]
pub struct TeakraPtr(Option<NonNull<Teakra>>);

impl TeakraPtr {
    /// A pointer for a component not yet placed in its `Teakra`.
    pub(crate) const fn unset() -> Self {
        Self(None)
    }

    #[inline(always)]
    fn get(self) -> NonNull<Teakra> {
        match self.0 {
            Some(tk) => tk,
            None => unplaced(),
        }
    }
}

#[cold]
#[inline(never)]
fn unplaced() -> ! {
    panic!("a Teakra part was used before it was placed in its Teakra");
}

impl Deref for TeakraPtr {
    type Target = Teakra;
    #[inline(always)]
    fn deref(&self) -> &Teakra {
        // SAFETY: see the type.
        unsafe { self.get().as_ref() }
    }
}

impl DerefMut for TeakraPtr {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Teakra {
        // SAFETY: see the type.
        unsafe { self.get().as_mut() }
    }
}

/// `Teakra` and its `Impl`.
pub struct Teakra {
    /// The console, for the shared memory, the AHBM bus, the microphone and
    /// the reply and semaphore interrupts.
    pub(crate) nds: NdsPtr,

    pub miu: MemoryInterfaceUnit,
    pub icu: Icu,
    pub apbp_from_cpu: Apbp,
    pub apbp_from_dsp: Apbp,
    pub timer: [Timer; 2],
    pub ahbm: Ahbm,
    pub dma: Dma,
    pub btdmp: [Btdmp; 2],
    pub mmio: MmioRegion,
    pub memory_interface: MemoryInterface,
    pub processor: Processor,
}

impl Teakra {
    #[must_use]
    pub fn new(nds: NdsPtr) -> Box<Self> {
        let mut tk = Box::new(Self {
            nds,
            miu: MemoryInterfaceUnit::default(),
            icu: Icu::new(),
            apbp_from_cpu: Apbp::new(0),
            apbp_from_dsp: Apbp::new(1),
            timer: [Timer::new(0), Timer::new(1)],
            ahbm: Ahbm::new(),
            dma: Dma::new(),
            btdmp: [Btdmp::new(0), Btdmp::new(1)],
            mmio: MmioRegion::new(),
            memory_interface: MemoryInterface::new(),
            processor: Processor::new(),
        });
        let ptr = TeakraPtr(Some(NonNull::from(&mut *tk)));
        tk.icu.tk = ptr;
        tk.apbp_from_cpu.tk = ptr;
        tk.apbp_from_dsp.tk = ptr;
        tk.timer[0].tk = ptr;
        tk.timer[1].tk = ptr;
        tk.ahbm.tk = ptr;
        tk.dma.tk = ptr;
        tk.btdmp[0].tk = ptr;
        tk.btdmp[1].tk = ptr;
        tk.memory_interface.tk = ptr;
        tk.processor.interpreter.tk = ptr;
        tk
    }

    /// The `apbp_*.SetDataHandler` callbacks: from the CPU, the data
    /// interrupt; from the DSP, `DSi_DSP::IrqRep<channel>`.
    pub(crate) fn apbp_data_handler(&mut self, num: u32, channel: usize) {
        if num == 0 {
            self.icu.trigger_single(0xE);
        } else {
            self.nds.dsp.irq_rep(channel);
        }
    }

    /// The `apbp_*.SetSemaphoreHandler` callbacks: from the CPU, the data
    /// interrupt; from the DSP, `DSi_DSP::IrqSem`.
    pub(crate) fn apbp_semaphore_handler(&mut self, num: u32) {
        if num == 0 {
            self.icu.trigger_single(0xE);
        } else {
            self.nds.dsp.irq_sem();
        }
    }

    /// `SharedMemory::ReadWord`: `DSi_DSP::DSPRead16` on the word's byte
    /// address.
    pub(crate) fn shared_memory_read_word(&self, word_address: u32) -> u16 {
        self.nds.dsp.dsp_read16(word_address.wrapping_mul(2))
    }

    /// `SharedMemory::WriteWord`: `DSi_DSP::DSPWrite16`.
    pub(crate) fn shared_memory_write_word(&mut self, word_address: u32, value: u16) {
        self.nds.dsp.dsp_write16(word_address.wrapping_mul(2), value);
    }

    pub fn peek_recv_data(&self, index: u8) -> u16 {
        self.apbp_from_dsp.peek_data(usize::from(index))
    }

    pub fn data_read(&mut self, address: u16, bypass_mmio: bool) -> u16 {
        self.memory_interface.data_read(address, bypass_mmio)
    }

    pub fn data_write(&mut self, address: u16, value: u16, bypass_mmio: bool) {
        self.memory_interface.data_write(address, value, bypass_mmio);
    }
}

impl DspInterface for Teakra {
    fn reset(&mut self) {
        self.icu.reset();
        self.miu.reset();
        self.apbp_from_cpu.reset();
        self.apbp_from_dsp.reset();
        self.timer[0].reset();
        self.timer[1].reset();
        self.ahbm.reset();
        self.dma.reset();
        self.btdmp[0].reset();
        self.btdmp[1].reset();
        self.processor.reset();
    }

    fn do_savestate(&mut self, file: &mut Savestate) {
        self.icu.do_savestate(file);
        self.miu.do_savestate(file);
        self.apbp_from_cpu.do_savestate(file);
        self.apbp_from_dsp.do_savestate(file);
        self.timer[0].do_savestate(file);
        self.timer[1].do_savestate(file);
        self.ahbm.do_savestate(file);
        self.dma.do_savestate(file);
        self.btdmp[0].do_savestate(file);
        self.btdmp[1].do_savestate(file);
        self.processor.do_savestate(file);
    }

    fn get_id(&self) -> u32 {
        ID
    }

    fn send_data_is_empty(&self, index: u8) -> bool {
        !self.apbp_from_cpu.is_data_ready(usize::from(index))
    }

    fn send_data(&mut self, index: u8, value: u16) {
        self.apbp_from_cpu.send_data(usize::from(index), value);
    }

    fn recv_data_is_ready(&self, index: u8) -> bool {
        self.apbp_from_dsp.is_data_ready(usize::from(index))
    }

    fn recv_data(&mut self, index: u8) -> u16 {
        self.apbp_from_dsp.recv_data(usize::from(index))
    }

    fn set_semaphore(&mut self, value: u16) {
        self.apbp_from_cpu.set_semaphore(value);
    }

    fn clear_semaphore(&mut self, value: u16) {
        self.apbp_from_dsp.clear_semaphore(value);
    }

    fn mask_semaphore(&mut self, value: u16) {
        self.apbp_from_dsp.mask_semaphore(value);
    }

    fn get_semaphore(&self) -> u16 {
        self.apbp_from_dsp.get_semaphore()
    }

    fn program_read(&self, address: u32) -> u16 {
        self.memory_interface.program_read(address)
    }

    fn program_write(&mut self, address: u32, value: u16) {
        self.memory_interface.program_write(address, value);
    }

    fn data_read_a32(&self, address: u32) -> u16 {
        self.memory_interface.data_read_a32(address)
    }

    fn data_write_a32(&mut self, address: u32, value: u16) {
        self.memory_interface.data_write_a32(address, value);
    }

    fn mmio_read(&mut self, address: u16) -> u16 {
        self.memory_interface.mmio_read(address)
    }

    fn mmio_write(&mut self, address: u16, value: u16) {
        self.memory_interface.mmio_write(address, value);
    }

    fn dma_chan0_get_src_high(&mut self) -> u16 {
        let active_bak = self.dma.get_active_channel();
        self.dma.activate_channel(0);
        let ret = self.dma.get_addr_src_high();
        self.dma.activate_channel(active_bak);
        ret
    }

    fn dma_chan0_get_dst_high(&mut self) -> u16 {
        let active_bak = self.dma.get_active_channel();
        self.dma.activate_channel(0);
        let ret = self.dma.get_addr_dst_high();
        self.dma.activate_channel(active_bak);
        ret
    }

    fn ahbm_get_unit_size(&self, i: u16) -> u16 {
        self.ahbm.get_unit_size(usize::from(i))
    }

    fn ahbm_get_direction(&self, i: u16) -> u16 {
        self.ahbm.get_direction(usize::from(i))
    }

    fn ahbm_get_dma_channel(&self, i: u16) -> u16 {
        self.ahbm.get_dma_channel(usize::from(i))
    }

    fn ahbm_read16(&mut self, addr: u32) -> u16 {
        self.ahbm.read16(0, addr)
    }

    fn ahbm_write16(&mut self, addr: u32, value: u16) {
        self.ahbm.write16(0, addr, value);
    }

    fn ahbm_read32(&mut self, addr: u32) -> u16 {
        self.ahbm.read32(0, addr) as u16
    }

    fn ahbm_write32(&mut self, addr: u32, value: u32) {
        self.ahbm.write32(0, addr, value);
    }

    fn run(&mut self, cycle: u32) {
        self.processor.run(u64::from(cycle));
    }

    fn sample_clock(&mut self, output: &mut [i16; 2], input: i16) {
        self.btdmp[0].sample_clock(output, input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_side_of_the_mailboxes() {
        let mut tk = Teakra::new(NdsPtr::dangling());
        tk.reset();
        assert!(tk.send_data_is_empty(1));
        tk.send_data(1, 0xBEEF);
        assert!(!tk.send_data_is_empty(1), "the DSP has not read it");
        assert_eq!(tk.apbp_from_cpu.recv_data(1), 0xBEEF);
        assert!(tk.send_data_is_empty(1));

        tk.set_semaphore(0x0003);
        assert_eq!(tk.apbp_from_cpu.get_semaphore(), 0x0003);
        assert_eq!(tk.get_id(), ID);
    }
}
