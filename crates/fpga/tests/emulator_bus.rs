//! The FPGA as the CPUs see it: through the console's bus, EXMEMCNT-gated.
#![expect(clippy::expect_used, reason = "test setup")]
use ds_fpga::{BlockSpec, FpgaSlot, bus::Shared};
use melon_core::{
    nds::{IRQ_GBA_SLOT, Nds},
    platform::NullPlatform,
};

fn console_with(block: BlockSpec) -> Box<Nds> {
    let mut fpga = FpgaSlot::default();
    fpga.add_spec(block).expect("bundled spec");
    let mut nds = Nds::new(0, Box::new(NullPlatform));
    nds.reset();
    nds.set_gba_cart(Some(Shared::new(fpga).cart()));
    nds.set_ex_mem_cnt(0, 0, 1 << 7); // the ARM9's
    nds
}

#[test]
fn arm9_loads_and_stores_reach_the_block() {
    let mut nds = console_with(ds_fpga::example_timer());
    assert_eq!(nds.arm9_read::<u32>(0x0800_0000), 0x4650_4741);
    nds.arm9_write::<u32>(0x0800_0018, 0xCAFE_F00D); // SCRATCH
    assert_eq!(nds.arm9_read::<u32>(0x0800_0018), 0xCAFE_F00D);
    assert_eq!(nds.arm9_read::<u16>(0x0800_001A), 0xCAFE);
    assert_eq!(nds.arm9_read::<u8>(0x0800_0018), 0x0D);
}

#[test]
fn exmemcnt_hands_the_slot_to_the_arm7() {
    let mut nds = console_with(ds_fpga::example_timer());
    nds.set_ex_mem_cnt(0, 1 << 7, 1 << 7);
    assert_eq!(nds.arm7_read::<u32>(0x0800_0000), 0x4650_4741);
    assert_eq!(nds.arm9_read::<u32>(0x0800_0000), 0, "ARM9 lost the slot");
}

/// The ARM9 loads a program into the RISC-V sample, starts it and reads
/// the result back, all with ordinary loads and stores.
#[test]
fn arm9_drives_the_riscv_sample() {
    use ds_fpga::samples::{fibonacci, riscv_map as map, riscv_rv32i};
    let mut nds = console_with(riscv_rv32i());
    let base = 0x0800_0000;
    for (addr, word) in (base + map::IMEM..).step_by(4).zip(fibonacci(10)) {
        nds.arm9_write(addr, word);
    }
    nds.arm9_write::<u32>(base + map::IRQ_EN, 0b01);
    nds.arm9_write(base + map::CTRL, map::RESET_AND_RUN);
    nds.if_[0] = 0;
    for _ in 0..1_000 {
        nds.gba_cart_slot.run(1024 * 16);
    }
    assert_eq!(nds.arm9_read::<u32>(base + map::MAILBOX_OUT), 55);
    assert_eq!(nds.arm9_read::<u32>(base + map::STATUS) & map::HALTED, map::HALTED);
    assert_ne!(nds.if_[0] & (1 << IRQ_GBA_SLOT), 0, "halting raised the Slot-2 interrupt");
}
