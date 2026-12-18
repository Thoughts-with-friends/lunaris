//! `ARMJIT_x64/ARMJIT_LoadStore.cpp`, and `ARMJIT_Memory::GetFuncForAddr`
//! with the functions it hands out.
//!
//! With fast memory an access goes straight to the address space
//! `armjit_memory` maps, and is patched into a call to the slow path the
//! first time that faults for good.

use super::{
    Compiler, PatchFunc, PendingPatch, RCPSR, RCPU, RSCRATCH, RSCRATCH2, RSCRATCH3, RSCRATCH4,
    emitter::{
        ABI_PARAM1, ABI_PARAM2, ABI_PARAM3, ABI_PARAM4, CC_NC, Imm8, Imm32, Imm64, MComplex, MDisp,
        MRegSum, OpArg, R, RSP,
    },
    func, load_reg, save_reg,
};
use crate::{
    arm::ArmCpu,
    armjit::{
        current_nds, localise_code_address, slow_block_transfer7, slow_block_transfer9, slow_read7,
        slow_read9, slow_write7, slow_write9,
    },
    armjit_memory::{classify_address7, classify_address9},
    armjit_register_cache::bits,
    logging::debug,
    mem::BusWord,
};

const MEMOP_WRITEBACK: u32 = 1 << 0;
const MEMOP_POST: u32 = 1 << 1;
const MEMOP_SIGN_EXTEND: u32 = 1 << 2;
const MEMOP_STORE: u32 = 1 << 3;
const MEMOP_SUBTRACT_OFFSET: u32 = 1 << 4;

/// `Op2`: an offset, immediate or a shifted register.
#[derive(Debug, Clone, Copy)]
pub(super) enum Op2 {
    Imm(u32),
    Reg { reg: u32, op: u32, amount: u32 },
}

// ---- what GetFuncForAddr hands out

extern "C" fn nds_cart_slot_read_rom_data9() -> u32 {
    current_nds().nds_cart_slot.read_rom_data(0)
}

extern "C" fn gpu3d_read8(addr: u32) -> u32 {
    current_nds().gpu.gpu3d.read8(addr).into()
}

extern "C" fn gpu3d_read16(addr: u32) -> u32 {
    current_nds().gpu.gpu3d.read16(addr).into()
}

extern "C" fn gpu3d_read32(addr: u32) -> u32 {
    current_nds().gpu.gpu3d.read32(addr)
}

extern "C" fn gpu3d_write8(addr: u32, val: u32) {
    current_nds().gpu.gpu3d.write8(addr, val as u8);
}

extern "C" fn gpu3d_write16(addr: u32, val: u32) {
    current_nds().gpu.gpu3d.write16(addr, val as u16);
}

extern "C" fn gpu3d_write32(addr: u32, val: u32) {
    current_nds().gpu.gpu3d.write32(addr, val);
}

extern "C" fn nds_arm9_io_read<T: BusWord>(addr: u32) -> u32 {
    current_nds().arm9_io_read::<T>(addr).into()
}

extern "C" fn nds_arm9_io_write<T: BusWord>(addr: u32, val: u32) {
    current_nds().arm9_io_write::<T>(addr, T::from_u32(val));
}

extern "C" fn nds_arm7_io_read<T: BusWord>(addr: u32) -> u32 {
    current_nds().arm7_io_read::<T>(addr).into()
}

extern "C" fn nds_arm7_io_write<T: BusWord>(addr: u32, val: u32) {
    current_nds().arm7_io_write::<T>(addr, T::from_u32(val));
}

/// `VRAMRead`. Like `VRAMWrite`, it skips the JIT's invalidation, as melonDS
/// does.
extern "C" fn vram_read<T: BusWord>(addr: u32) -> u32 {
    current_nds().gpu.arm9_read_vram::<T>(addr).into()
}

extern "C" fn vram_write<T: BusWord>(addr: u32, val: u32) {
    current_nds().gpu.arm9_write_vram::<T>(addr, T::from_u32(val));
}

extern "C" fn gpu_read_vram_arm7<T: BusWord>(addr: u32) -> u32 {
    current_nds().gpu.read_vram_arm7::<T>(addr).into()
}

extern "C" fn gpu_write_vram_arm7<T: BusWord>(addr: u32, val: u32) {
    current_nds().gpu.write_vram_arm7::<T>(addr, T::from_u32(val));
}

/// `ARMJIT_Memory::GetFuncForAddr`.
fn get_func_for_addr(num: u32, addr: u32, store: bool, size: u32) -> Option<u64> {
    let key = size | u32::from(store);
    if num == 0 {
        match addr & 0xFF00_0000 {
            0x0400_0000 => {
                if !store && size == 32 && addr == 0x0410_0010 {
                    return Some(func!(nds_cart_slot_read_rom_data9));
                }

                /*
                    unfortunately we can't map GPU2D this way
                    since it's hidden inside an object

                    though GPU3D registers are accessed much more intensive
                */
                if (0x0400_0320..0x0400_06A4).contains(&addr) {
                    return Some(match key {
                        8 => func!(gpu3d_read8),
                        9 => func!(gpu3d_write8),
                        16 => func!(gpu3d_read16),
                        17 => func!(gpu3d_write16),
                        32 => func!(gpu3d_read32),
                        _ => func!(gpu3d_write32),
                    });
                }

                Some(match key {
                    8 => func!(nds_arm9_io_read::<u8>),
                    9 => func!(nds_arm9_io_write::<u8>),
                    16 => func!(nds_arm9_io_read::<u16>),
                    17 => func!(nds_arm9_io_write::<u16>),
                    32 => func!(nds_arm9_io_read::<u32>),
                    _ => func!(nds_arm9_io_write::<u32>),
                })
            }
            0x0600_0000 => match key {
                8 => Some(func!(vram_read::<u8>)),
                9 => None,
                16 => Some(func!(vram_read::<u16>)),
                17 => Some(func!(vram_write::<u16>)),
                32 => Some(func!(vram_read::<u32>)),
                _ => Some(func!(vram_write::<u32>)),
            },
            _ => None,
        }
    } else {
        match addr & 0xFF80_0000 {
            0x0400_0000 => Some(match key {
                8 => func!(nds_arm7_io_read::<u8>),
                9 => func!(nds_arm7_io_write::<u8>),
                16 => func!(nds_arm7_io_read::<u16>),
                17 => func!(nds_arm7_io_write::<u16>),
                32 => func!(nds_arm7_io_read::<u32>),
                _ => func!(nds_arm7_io_write::<u32>),
            }),
            // TODO: the wifi funcs also ought to check POWCNT
            0x0600_0000 | 0x0680_0000 => Some(match key {
                8 => func!(gpu_read_vram_arm7::<u8>),
                9 => func!(gpu_write_vram_arm7::<u8>),
                16 => func!(gpu_read_vram_arm7::<u16>),
                17 => func!(gpu_write_vram_arm7::<u16>),
                32 => func!(gpu_read_vram_arm7::<u32>),
                _ => func!(gpu_write_vram_arm7::<u32>),
            }),
            _ => None,
        }
    }
}

const fn signed_offset(imm: u32, flags: u32) -> u32 {
    if flags & MEMOP_SUBTRACT_OFFSET != 0 { imm.wrapping_neg() } else { imm }
}

/*
    According to DeSmuME and my own research, approx. 99% (seriously, that's an empirical number)
    of all memory load and store instructions always access addresses in the same region as
    during the their first execution.

    I tried multiple optimisations, which would benefit from this behaviour
    (having fast paths for the first region, …), though none of them yielded a measureable
    improvement.
*/

impl Compiler {
    fn comp_mem_load_literal(&mut self, size: u32, sign_extend: bool, rd: u32, addr: u32) -> bool {
        let local_addr = localise_code_address(&self.nds, self.num, addr);

        if self.invalid_literals.contains(&local_addr) {
            return false;
        }

        self.comp_add_cycles_cdi();

        // make sure arm7 bios is accessible
        let cpu = self.cur_cpu();
        let tmp_r15 = cpu.r[15];
        cpu.r[15] = self.r15;
        let val = if size == 32 {
            let val = self.data_read(32, addr & !0x3);
            val.rotate_right((addr & 0x3) << 3)
        } else if size == 16 {
            let val = self.data_read(16, addr & !0x1);
            if sign_extend { u32::from(val as u16).cast_signed() as i16 as i32 as u32 } else { val }
        } else {
            let val = self.data_read(8, addr);
            if sign_extend { val as u8 as i8 as i32 as u32 } else { val }
        };
        let cpu = self.cur_cpu();
        cpu.r[15] = tmp_r15;

        let rd_mapped = self.map_reg(rd);
        self.emit.mov(32, rd_mapped, Imm32(val));

        if self.thumb || self.cur_instr.cond() == 0xE {
            self.reg_cache.put_literal(rd, val);
        }

        true
    }

    /// `CurCPU->DataRead*` at compile time.
    fn data_read(&self, size: u32, addr: u32) -> u32 {
        fn read<C: ArmCpu>(cpu: &mut C, size: u32, addr: u32) -> u32 {
            match size {
                32 => cpu.data_read32(addr),
                16 => cpu.data_read16(addr),
                _ => cpu.data_read8(addr),
            }
            .unwrap_or(0)
        }
        if self.num == 0 { read(self.cpu9(), size, addr) } else { read(self.cpu7(), size, addr) }
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn comp_mem_access(&mut self, rd: u32, rn: u32, op2: Op2, size: u32, flags: u32) {
        let address_mask: u32 = match size {
            32 => !3,
            16 => !1,
            _ => !0,
        };

        if self.literal_optimizations
            && rn == 15
            && rd != 15
            && let Op2::Imm(imm) = op2
            && flags & (MEMOP_POST | MEMOP_STORE | MEMOP_WRITEBACK) == 0
        {
            let addr = self.r15.wrapping_add(signed_offset(imm, flags));

            if self.comp_mem_load_literal(size, flags & MEMOP_SIGN_EXTEND != 0, rd, addr) {
                return;
            }
        }

        if flags & MEMOP_STORE != 0 {
            self.comp_add_cycles_cd();
        } else {
            self.comp_add_cycles_cdi();
        }

        let static_address = match op2 {
            Op2::Imm(imm)
                if self.literal_optimizations
                    && self.reg_cache.is_literal(rn)
                    && flags & (MEMOP_WRITEBACK | MEMOP_POST) == 0 =>
            {
                Some(
                    self.reg_cache.literal_values[rn as usize]
                        .wrapping_add(signed_offset(imm, flags)),
                )
            }
            _ => None,
        };
        let mut rd_mapped = self.map_reg(rd);

        let mut rn_mapped = self.map_reg(rn);
        if self.thumb && rn == 15 {
            rn_mapped = Imm32(self.r15 & !0x2);
        }

        if flags & MEMOP_STORE != 0 && flags & (MEMOP_POST | MEMOP_WRITEBACK) != 0 && rd == rn {
            self.emit.mov(32, R(RSCRATCH4), rd_mapped);
            rd_mapped = R(RSCRATCH4);
        }

        let mut final_addr = RSCRATCH3;
        if flags & MEMOP_POST != 0 {
            self.emit.mov(32, R(RSCRATCH3), rn_mapped);

            final_addr = rn_mapped.get_simple_reg();
        }

        match op2 {
            Op2::Imm(imm) => {
                self.emit.mov_sum(32, final_addr, rn_mapped, Imm32(signed_offset(imm, flags)));
            }
            Op2::Reg { reg, op, amount } => {
                let rm = self.map_reg(reg);

                if flags & MEMOP_SUBTRACT_OFFSET == 0
                    && rm.is_simple_reg()
                    && rn_mapped.is_simple_reg()
                    && op == 0
                    && amount > 0
                    && amount <= 3
                {
                    self.emit.lea(
                        32,
                        final_addr,
                        MComplex(rn_mapped.get_simple_reg(), rm.get_simple_reg(), 1 << amount, 0),
                    );
                } else {
                    let mut throw_away = false;
                    let offset = self.comp_reg_shift_imm(op, amount, rm, false, &mut throw_away);

                    if flags & MEMOP_SUBTRACT_OFFSET != 0 {
                        if R(final_addr) != rn_mapped {
                            self.emit.mov(32, R(final_addr), rn_mapped);
                        }
                        if !offset.is_zero() {
                            self.emit.sub(32, R(final_addr), offset);
                        }
                    } else {
                        self.emit.mov_sum(32, final_addr, rn_mapped, offset);
                    }
                }
            }
        }

        if flags & MEMOP_WRITEBACK != 0 && flags & MEMOP_POST == 0 {
            self.emit.mov(32, rn_mapped, R(final_addr));
        }

        let expected_target = self.expected_target();

        if self.fast_memory
            && ((!self.thumb && self.cur_instr.cond() != 0xE)
                || self.nds.jit_memory.is_fastmem_compatible(expected_target))
        {
            self.comp_mem_access_fast(rd_mapped, size, flags, address_mask, static_address);
        } else {
            self.comp_mem_access_slow(rd_mapped, size, flags, address_mask, static_address);
        }

        if flags & MEMOP_STORE == 0 && rd == 15 {
            if size < 32 {
                debug!("!!! LDR <32 bit PC {:08X} {:x}", self.r15, self.cur_instr.instr);
            }
            if self.num == 1 {
                if self.thumb {
                    self.emit.or(32, rd_mapped, Imm8(0x1));
                } else {
                    self.emit.and(32, rd_mapped, Imm8(0xFE));
                }
            }
            self.comp_jump_to_reg(rd_mapped.get_simple_reg(), false);
        }
    }

    /// The region the analysis saw the instruction access.
    fn expected_target(&self) -> u32 {
        let data_region = self.cur_instr.data_region;
        if self.num == 0 {
            classify_address9(&self.nds, data_region)
        } else {
            classify_address7(&self.nds, data_region)
        }
    }

    /// `Comp_MemAccess`'s fast memory path, which leaves the address in
    /// `RSCRATCH3` for the patch function, should it be patched in.
    fn comp_mem_access_fast(
        &mut self,
        mut rd_mapped: OpArg,
        size: u32,
        flags: u32,
        address_mask: u32,
        static_address: Option<u32>,
    ) {
        if rd_mapped.is_imm() {
            self.emit.mov(32, R(RSCRATCH4), rd_mapped);
            rd_mapped = R(RSCRATCH4);
        }

        let memop_start = self.emit.mark();

        let reg = rd_mapped.get_simple_reg();
        debug_assert!(reg < 16);
        let num = self.num as usize;
        let size_index = size.trailing_zeros().wrapping_sub(3) as usize;
        let patch_func = if flags & MEMOP_STORE != 0 {
            self.patched_store_funcs[num][size_index][usize::from(reg)]
        } else {
            let sign_extend = usize::from(flags & MEMOP_SIGN_EXTEND != 0);
            self.patched_load_funcs[num][size_index][sign_extend][usize::from(reg)]
        };

        debug_assert!(patch_func != 0);

        let fast_mem_start = self.nds.jit_memory.fast_mem_start(self.num) as u64;
        let e = &mut self.emit;
        e.mov(64, R(RSCRATCH), Imm64(fast_mem_start));

        let mut masked_addr = RSCRATCH3;
        if size > 8 {
            masked_addr = RSCRATCH2;
            e.mov(32, R(RSCRATCH2), R(RSCRATCH3));
            e.and(32, R(RSCRATCH2), Imm8(address_mask as u8));
        }

        let memop_load_store_location = e.mark();
        if flags & MEMOP_STORE != 0 {
            e.mov(size, MRegSum(RSCRATCH, masked_addr), rd_mapped);
        } else {
            if flags & MEMOP_SIGN_EXTEND != 0 {
                e.movsx(32, size, reg, MRegSum(RSCRATCH, masked_addr));
            } else {
                e.movzx(32, size, reg, MRegSum(RSCRATCH, masked_addr));
            }

            if size == 32 {
                if let Some(static_address) = static_address {
                    if static_address & 0x3 != 0 {
                        e.ror(32, rd_mapped, Imm8(((static_address & 0x3).wrapping_mul(8)) as u8));
                    }
                } else {
                    e.and(32, R(RSCRATCH3), Imm8(0x3));
                    e.shl(32, R(RSCRATCH3), Imm8(3));
                    e.ror(32, rd_mapped, R(RSCRATCH3));
                }
            }
        }

        let end = e.mark();
        self.pending_patches.push(PendingPatch {
            access: memop_load_store_location,
            start: memop_start,
            end,
            func: PatchFunc::At(patch_func),
        });
    }

    /// `Comp_MemAccess`'s slow path.
    fn comp_mem_access_slow(
        &mut self,
        rd_mapped: OpArg,
        size: u32,
        flags: u32,
        address_mask: u32,
        static_address: Option<u32>,
    ) {
        self.push_regs(false, false, true);

        let func = static_address
            .and_then(|addr| get_func_for_addr(self.num, addr, flags & MEMOP_STORE != 0, size));

        if let Some(func) = func {
            let static_address = static_address.unwrap_or(0);
            let e = &mut self.emit;
            e.and(32, R(RSCRATCH3), Imm8(address_mask as u8));

            if ABI_PARAM1 != RSCRATCH3 {
                e.mov(32, R(ABI_PARAM1), R(RSCRATCH3));
            }
            if flags & MEMOP_STORE != 0 {
                e.mov(32, R(ABI_PARAM2), rd_mapped);
            }

            e.call_abs(func);

            self.pop_regs(false, false);

            if flags & MEMOP_STORE == 0 {
                let e = &mut self.emit;
                if size == 32 {
                    e.mov(32, rd_mapped, R(RSCRATCH));
                    if static_address & 0x3 != 0 {
                        e.ror(32, rd_mapped, Imm8(((static_address & 0x3).wrapping_mul(8)) as u8));
                    }
                } else if flags & MEMOP_SIGN_EXTEND != 0 {
                    e.movsx(32, size, rd_mapped.get_simple_reg(), R(RSCRATCH));
                } else {
                    e.movzx(32, size, rd_mapped.get_simple_reg(), R(RSCRATCH));
                }
            }
        } else {
            let store = flags & MEMOP_STORE != 0;
            let e = &mut self.emit;
            if self.num == 0 {
                // on Windows param 3 is R8 which is also scratch 4 which can be used for rd
                if store {
                    e.mov(32, R(ABI_PARAM3), rd_mapped);
                }

                e.mov(64, R(ABI_PARAM2), R(RCPU));
                if ABI_PARAM1 != RSCRATCH3 {
                    e.mov(32, R(ABI_PARAM1), R(RSCRATCH3));
                }
                e.call_abs(match (store, size) {
                    (true, 32) => func!(slow_write9::<u32>),
                    (true, 16) => func!(slow_write9::<u16>),
                    (true, _) => func!(slow_write9::<u8>),
                    (false, 32) => func!(slow_read9::<u32>),
                    (false, 16) => func!(slow_read9::<u16>),
                    (false, _) => func!(slow_read9::<u8>),
                });
            } else {
                if ABI_PARAM1 != RSCRATCH3 {
                    e.mov(32, R(ABI_PARAM1), R(RSCRATCH3));
                }
                if store {
                    e.mov(32, R(ABI_PARAM2), rd_mapped);
                }
                e.call_abs(match (store, size) {
                    (true, 32) => func!(slow_write7::<u32>),
                    (true, 16) => func!(slow_write7::<u16>),
                    (true, _) => func!(slow_write7::<u8>),
                    (false, 32) => func!(slow_read7::<u32>),
                    (false, 16) => func!(slow_read7::<u16>),
                    (false, _) => func!(slow_read7::<u8>),
                });
            }

            self.pop_regs(false, false);

            if !store {
                let e = &mut self.emit;
                if flags & MEMOP_SIGN_EXTEND != 0 {
                    e.movsx(32, size, rd_mapped.get_simple_reg(), R(RSCRATCH));
                } else {
                    e.movzx(32, size, rd_mapped.get_simple_reg(), R(RSCRATCH));
                }
            }
        }
    }

    #[allow(clippy::too_many_lines, clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
    fn comp_mem_access_block(
        &mut self,
        rn: u32,
        regs: u32,
        store: bool,
        preinc: bool,
        decrement: bool,
        usermode: bool,
        skip_loading_rn: bool,
    ) -> i32 {
        let regs_count = regs.count_ones();

        if regs_count == 0 {
            return 0; // actually not the right behaviour TODO: fix me
        }

        let first_reg = regs.trailing_zeros();
        if regs_count == 1
            && !usermode
            && self.reg_cache.loaded_regs & (1 << first_reg) != 0
            && !(first_reg == rn && skip_loading_rn)
        {
            let mut flags = 0;
            if store {
                flags |= MEMOP_STORE;
            }
            if decrement && preinc {
                flags |= MEMOP_SUBTRACT_OFFSET;
            }
            let offset = Op2::Imm(if preinc { 4 } else { 0 });

            self.comp_mem_access(first_reg, rn, offset, 32, flags);

            return if decrement { -4 } else { 4 };
        }

        let offset =
            (regs_count.wrapping_mul(4) as i32).wrapping_mul(if decrement { -1 } else { 1 });

        let expected_target = self.expected_target();

        if store {
            self.comp_add_cycles_cd();
        } else {
            self.comp_add_cycles_cdi();
        }

        let compile_fast_path = self.fast_memory
            && !usermode
            && (self.cur_instr.cond() < 0xE
                || self.nds.jit_memory.is_fastmem_compatible(expected_target));

        // we need to make sure that the stack stays aligned to 16 bytes
        #[cfg(windows)]
        // include shadow
        let stack_alloc: u32 = ((regs_count.wrapping_add(4).wrapping_add(1) & !1)
            .wrapping_add(u32::from(compile_fast_path)))
        .wrapping_mul(8);
        #[cfg(not(windows))]
        let stack_alloc: u32 = ((regs_count.wrapping_add(1) & !1)
            .wrapping_add(u32::from(compile_fast_path)))
        .wrapping_mul(8);
        let alloc_offset = stack_alloc.wrapping_sub(regs_count.wrapping_mul(8));
        let stack_alloc_arg = if stack_alloc <= i8::MAX as u32 {
            Imm8(stack_alloc as u8)
        } else {
            Imm32(stack_alloc)
        };

        let rn_mapped = self.map_reg(rn);
        if decrement {
            let start =
                regs_count.wrapping_mul(4).wrapping_neg().wrapping_add(if preinc { 0 } else { 4 });
            self.emit.mov_sum(32, RSCRATCH4, rn_mapped, Imm32(start));
        } else {
            self.emit.mov_sum(32, RSCRATCH4, rn_mapped, Imm32(if preinc { 4 } else { 0 }));
        }

        if compile_fast_path {
            self.emit.and(32, R(RSCRATCH4), Imm8(!3u8));

            let fast_path_start = self.emit.mark();
            let mut load_store_addr = Vec::with_capacity(regs_count as usize);

            let fast_mem_start = self.nds.jit_memory.fast_mem_start(self.num) as u64;
            self.emit.mov(64, R(RSCRATCH2), Imm64(fast_mem_start));
            self.emit.add(64, R(RSCRATCH2), R(RSCRATCH4));

            let mut offset = 0i32;
            for reg in bits(regs) {
                let mut at = self.emit.mark();

                let mem = MDisp(RSCRATCH2, offset);
                let loaded = self.reg_cache.loaded_regs & (1 << reg) != 0;
                if store {
                    if loaded {
                        let mapped = self.map_reg(reg);
                        self.emit.mov(32, mem, mapped);
                    } else {
                        load_reg(&mut self.emit, self.r15, reg, RSCRATCH);
                        at = self.emit.mark();
                        self.emit.mov(32, mem, R(RSCRATCH));
                    }
                } else if loaded {
                    if reg == rn && skip_loading_rn {
                        self.emit.mov(32, R(RSCRATCH), mem); // just touch the memory
                    } else {
                        let mapped = self.map_reg(reg);
                        self.emit.mov(32, mapped, mem);
                    }
                } else {
                    self.emit.mov(32, R(RSCRATCH), mem);
                    save_reg(&mut self.emit, reg, RSCRATCH);
                }
                offset = offset.wrapping_add(4);
                load_store_addr.push(at);
            }

            let end = self.emit.mark();
            self.emit.switch_to_far_code();
            let patch_func = self.emit.mark();

            for access in load_store_addr {
                self.pending_patches.push(PendingPatch {
                    access,
                    start: fast_path_start,
                    end,
                    func: PatchFunc::Here(patch_func),
                });
            }
        }

        if store {
            let mut first_user_mode = true;
            for reg in (0..16u32).rev() {
                if regs & (1 << reg) == 0 {
                    continue;
                }
                if usermode && (8..15).contains(&reg) {
                    if first_user_mode {
                        self.emit.mov(32, R(RSCRATCH), R(RCPSR));
                        self.emit.and(32, R(RSCRATCH), Imm8(0x1F));
                        first_user_mode = false;
                    }
                    match self.reg_cache.mapping[reg as usize] {
                        None => load_reg(&mut self.emit, self.r15, reg, RSCRATCH3),
                        Some(native) => self.emit.mov(32, R(RSCRATCH3), R(native)),
                    }
                    self.emit.mov(32, R(RSCRATCH2), Imm32(reg.wrapping_sub(8)));
                    self.emit.call_abs(self.read_banked);
                    self.emit.push_reg(RSCRATCH3);
                } else if self.reg_cache.loaded_regs & (1 << reg) == 0 {
                    load_reg(&mut self.emit, self.r15, reg, RSCRATCH);
                    self.emit.push_reg(RSCRATCH);
                } else {
                    let native = self.map_reg(reg).get_simple_reg();
                    self.emit.push_reg(native);
                }
            }

            if alloc_offset != 0 {
                self.emit.sub(64, R(RSP), Imm8(alloc_offset as u8));
            }

            self.push_regs(false, false, !compile_fast_path);

            let e = &mut self.emit;
            e.mov(32, R(ABI_PARAM1), R(RSCRATCH4));
            if alloc_offset != 0 {
                e.lea(64, ABI_PARAM2, MDisp(RSP, alloc_offset as i32));
            } else {
                e.mov(64, R(ABI_PARAM2), R(RSP));
            }

            e.mov(32, R(ABI_PARAM3), Imm32(regs_count));
            if self.num == 0 {
                e.mov(64, R(ABI_PARAM4), R(RCPU));
                e.call_abs(func!(slow_block_transfer9::<true>));
            } else {
                e.call_abs(func!(slow_block_transfer7::<true>));
            }

            e.add(64, R(RSP), stack_alloc_arg);

            self.pop_regs(false, false);
        } else {
            self.push_regs(false, false, !compile_fast_path);

            let e = &mut self.emit;
            e.mov(32, R(ABI_PARAM1), R(RSCRATCH4));
            e.mov(32, R(ABI_PARAM3), Imm32(regs_count));
            e.sub(64, R(RSP), stack_alloc_arg);
            if alloc_offset == 0 {
                e.mov(64, R(ABI_PARAM2), R(RSP));
            } else {
                e.lea(64, ABI_PARAM2, MDisp(RSP, alloc_offset as i32));
            }

            if self.num == 0 {
                e.mov(64, R(ABI_PARAM4), R(RCPU));
                e.call_abs(func!(slow_block_transfer9::<false>));
            } else {
                e.call_abs(func!(slow_block_transfer7::<false>));
            }

            self.pop_regs(false, false);

            if alloc_offset != 0 {
                self.emit.add(64, R(RSP), Imm8(alloc_offset as u8));
            }

            let mut first_user_mode = true;
            for reg in bits(regs) {
                if usermode && regs & (1 << 15) == 0 && (8..15).contains(&reg) {
                    if first_user_mode {
                        self.emit.mov(32, R(RSCRATCH), R(RCPSR));
                        self.emit.and(32, R(RSCRATCH), Imm8(0x1F));
                        first_user_mode = false;
                    }
                    self.emit.mov(32, R(RSCRATCH2), Imm32(reg.wrapping_sub(8)));
                    self.emit.pop_reg(RSCRATCH3);
                    self.emit.call_abs(self.write_banked);
                    if !(reg == rn && skip_loading_rn) {
                        let sucessful_written = self.emit.j_cc(CC_NC);
                        if self.reg_cache.loaded_regs & (1 << reg) != 0 {
                            let native = self.mapped(reg);
                            self.emit.mov(32, R(native), R(RSCRATCH3));
                        } else {
                            save_reg(&mut self.emit, reg, RSCRATCH3);
                        }
                        self.emit.set_jump_target(sucessful_written);
                    }
                } else if self.reg_cache.loaded_regs & (1 << reg) == 0 {
                    debug_assert!(reg != 15);

                    self.emit.pop_reg(RSCRATCH);
                    save_reg(&mut self.emit, reg, RSCRATCH);
                } else if reg == rn && skip_loading_rn {
                    self.emit.add(64, R(RSP), Imm8(8));
                } else {
                    let native = self.map_reg(reg).get_simple_reg();
                    self.emit.pop_reg(native);
                }
            }
        }

        if compile_fast_path {
            self.emit.ret();
            self.emit.switch_to_near_code();
        }

        if !store && regs & (1 << 15) != 0 {
            let pc = self.map_reg(15);
            if self.num == 1 {
                if self.thumb {
                    self.emit.or(32, pc, Imm8(1));
                } else {
                    self.emit.and(32, pc, Imm8(0xFE));
                }
            }
            self.comp_jump_to_reg(pc.get_simple_reg(), usermode);
        }

        offset
    }

    pub(super) fn a_comp_mem_wb(&mut self) {
        let instr = self.cur_instr.instr;
        let load = instr & (1 << 20) != 0;
        let byte = instr & (1 << 22) != 0;
        let size = if byte { 8 } else { 32 };

        let mut flags = 0;
        if !load {
            flags |= MEMOP_STORE;
        }
        if instr & (1 << 24) == 0 {
            flags |= MEMOP_POST;
        }
        if instr & (1 << 21) != 0 {
            flags |= MEMOP_WRITEBACK;
        }
        if instr & (1 << 23) == 0 {
            flags |= MEMOP_SUBTRACT_OFFSET;
        }

        let offset = if instr & (1 << 25) == 0 {
            Op2::Imm(instr & 0xFFF)
        } else {
            Op2::Reg {
                reg: self.cur_instr.a_reg(0),
                op: (instr >> 5) & 0x3,
                amount: (instr >> 7) & 0x1F,
            }
        };

        self.comp_mem_access(
            self.cur_instr.a_reg(12),
            self.cur_instr.a_reg(16),
            offset,
            size,
            flags,
        );
    }

    pub(super) fn a_comp_mem_half(&mut self) {
        let instr = self.cur_instr.instr;
        let offset = if instr & (1 << 22) != 0 {
            Op2::Imm((instr & 0xF) | ((instr >> 4) & 0xF0))
        } else {
            Op2::Reg { reg: self.cur_instr.a_reg(0), op: 0, amount: 0 }
        };

        let op = (instr >> 5) & 0x3;
        let mut load = instr & (1 << 20) != 0;

        let mut sign_extend = false;
        let size;
        if load {
            size = if op == 2 { 8 } else { 16 };
            sign_extend = op > 1;
        } else {
            size = if op == 1 { 16 } else { 32 };
            load = op == 2;
        }

        if size == 32 && self.num == 1 {
            return; // NOP
        }

        let mut flags = 0;
        if sign_extend {
            flags |= MEMOP_SIGN_EXTEND;
        }
        if !load {
            flags |= MEMOP_STORE;
        }
        if instr & (1 << 24) == 0 {
            flags |= MEMOP_POST;
        }
        if instr & (1 << 23) == 0 {
            flags |= MEMOP_SUBTRACT_OFFSET;
        }
        if instr & (1 << 21) != 0 {
            flags |= MEMOP_WRITEBACK;
        }

        self.comp_mem_access(
            self.cur_instr.a_reg(12),
            self.cur_instr.a_reg(16),
            offset,
            size,
            flags,
        );
    }

    pub(super) fn t_comp_mem_reg(&mut self) {
        let op = (self.cur_instr.instr >> 10) & 0x3;
        let load = op & 0x2 != 0;
        let byte = op & 0x1 != 0;

        self.comp_mem_access(
            self.cur_instr.t_reg(0),
            self.cur_instr.t_reg(3),
            Op2::Reg { reg: self.cur_instr.t_reg(6), op: 0, amount: 0 },
            if byte { 8 } else { 32 },
            if load { 0 } else { MEMOP_STORE },
        );
    }

    pub(super) fn a_comp_ldm_stm(&mut self) {
        let instr = self.cur_instr.instr;
        let regs = instr & 0xFFFF;

        let load = instr & (1 << 20) != 0;
        let pre = instr & (1 << 24) != 0;
        let add = instr & (1 << 23) != 0;
        let mut writeback = instr & (1 << 21) != 0;
        let usermode = instr & (1 << 22) != 0;

        let rn_reg = self.cur_instr.a_reg(16);
        let rn = self.map_reg(rn_reg);

        if load && writeback && regs & (1 << rn_reg) != 0 {
            // as C++ groups it: (Num == 0 && rn is the only one) || some register above rn
            writeback = (self.num == 0 && regs & !(1 << rn_reg) == 0)
                || regs & !((2u32 << rn_reg).wrapping_sub(1)) != 0;
        }

        let offset =
            self.comp_mem_access_block(rn_reg, regs, !load, pre, !add, usermode, load && writeback);

        if writeback && offset != 0 {
            self.emit.add(32, rn, Imm32(offset as u32));
        }
    }

    pub(super) fn t_comp_mem_imm(&mut self) {
        let op = (self.cur_instr.instr >> 11) & 0x3;
        let load = op & 0x1 != 0;
        let byte = op & 0x2 != 0;
        let offset = ((self.cur_instr.instr >> 6) & 0x1F).wrapping_mul(if byte { 1 } else { 4 });

        self.comp_mem_access(
            self.cur_instr.t_reg(0),
            self.cur_instr.t_reg(3),
            Op2::Imm(offset),
            if byte { 8 } else { 32 },
            if load { 0 } else { MEMOP_STORE },
        );
    }

    pub(super) fn t_comp_mem_reg_half(&mut self) {
        let op = (self.cur_instr.instr >> 10) & 0x3;
        let load = op != 0;
        let size = if op != 1 { 16 } else { 8 };
        let sign_extend = op & 1 != 0;

        let mut flags = 0;
        if sign_extend {
            flags |= MEMOP_SIGN_EXTEND;
        }
        if !load {
            flags |= MEMOP_STORE;
        }

        self.comp_mem_access(
            self.cur_instr.t_reg(0),
            self.cur_instr.t_reg(3),
            Op2::Reg { reg: self.cur_instr.t_reg(6), op: 0, amount: 0 },
            size,
            flags,
        );
    }

    pub(super) fn t_comp_mem_imm_half(&mut self) {
        let offset = (self.cur_instr.instr >> 5) & 0x3E;
        let load = self.cur_instr.instr & (1 << 11) != 0;

        self.comp_mem_access(
            self.cur_instr.t_reg(0),
            self.cur_instr.t_reg(3),
            Op2::Imm(offset),
            16,
            if load { 0 } else { MEMOP_STORE },
        );
    }

    pub(super) fn t_comp_load_pc_rel(&mut self) {
        let offset = (self.cur_instr.instr & 0xFF) << 2;
        let addr = (self.r15 & !0x2).wrapping_add(offset);
        let rd = self.cur_instr.t_reg(8);
        if !self.literal_optimizations || !self.comp_mem_load_literal(32, false, rd, addr) {
            self.comp_mem_access(rd, 15, Op2::Imm(offset), 32, 0);
        }
    }

    pub(super) fn t_comp_mem_sp_rel(&mut self) {
        let offset = (self.cur_instr.instr & 0xFF).wrapping_mul(4);
        let load = self.cur_instr.instr & (1 << 11) != 0;

        self.comp_mem_access(
            self.cur_instr.t_reg(8),
            13,
            Op2::Imm(offset),
            32,
            if load { 0 } else { MEMOP_STORE },
        );
    }

    pub(super) fn t_comp_push_pop(&mut self) {
        let load = self.cur_instr.instr & (1 << 11) != 0;
        let mut regs = self.cur_instr.instr & 0xFF;
        if self.cur_instr.instr & (1 << 8) != 0 {
            if load {
                regs |= 1 << 15;
            } else {
                regs |= 1 << 14;
            }
        }

        let sp = self.map_reg(13);
        let offset = self.comp_mem_access_block(13, regs, !load, !load, !load, false, false);

        if offset != 0 {
            // offset will be always be in range since PUSH accesses 9 regs max
            self.emit.add(32, sp, Imm8(offset as u8));
        }
    }

    pub(super) fn t_comp_ldmia_stmia(&mut self) {
        let regs = self.cur_instr.instr & 0xFF;
        let rb_reg = self.cur_instr.t_reg(8);
        let rb = self.map_reg(rb_reg);
        let load = self.cur_instr.instr & (1 << 11) != 0;

        let writeback = !load || regs & (1 << rb_reg) == 0;

        let offset =
            self.comp_mem_access_block(rb_reg, regs, !load, false, false, false, load && writeback);

        if writeback && offset != 0 {
            self.emit.add(32, rb, Imm8(offset as u8));
        }
    }
}
