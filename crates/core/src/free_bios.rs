//! `FreeBIOS.cpp`: replacement BIOS images, under the licence in
//! `freebios/LICENSE`.

use crate::mem::{ARM7_BIOS_SIZE, ARM9_BIOS_SIZE};

pub const DSI_BIOS_SIZE: usize = 0x1_0000;

const fn padded<const N: usize>(image: &[u8]) -> [u8; N] {
    let mut bios = [0; N];
    bios.split_at_mut(image.len()).0.copy_from_slice(image);
    bios
}

pub static NTR_ARM9: [u8; ARM9_BIOS_SIZE] = padded(include_bytes!("freebios/bios_ntr_arm9.dat"));
pub static NTR_ARM7: [u8; ARM7_BIOS_SIZE] = padded(include_bytes!("freebios/bios_ntr_arm7.dat"));
pub static TWL_ARM9: [u8; DSI_BIOS_SIZE] = padded(include_bytes!("freebios/bios_twl_arm9.dat"));
pub static TWL_ARM7: [u8; DSI_BIOS_SIZE] = padded(include_bytes!("freebios/bios_twl_arm7.dat"));
