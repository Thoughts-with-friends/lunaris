//! `interpreter.h`: the Teak core's interpreter.
//!
//! The original overloads a handler name for each combination of operands
//! (`alm(Alm, MemImm8, Ax)`, `alm(Alm, Rn, StepZIDS, Ax)`, ...); here each
//! combination is a method of its own, named after the handler and its
//! operands, which [`super::decoder::insts`] picks for a decode line as the
//! C++ compiler picks an overload.
//!
//! What the original throws on (`UnimplementedException`) or calls
//! `UNREACHABLE` for is logged here, and the instruction does nothing more.

#![allow(clippy::too_many_arguments, reason = "the instructions' operands")]

use super::{
    TeakraPtr,
    common_types::{bit_reverse, log2p1, sign_extend16, sign_extend32, sign_extend64},
    decoder::Decoders,
    operand::*,
    register::RegisterState,
};
use crate::{logging::error, savestate::Savestate};

/// `SignExtend<bits>(value)` on a 64-bit value.
const fn se(value: u64, bits: u32) -> u64 {
    sign_extend64(value, bits)
}

/// `Interpreter::OffsetValue`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OffsetValue {
    Zero = 0,
    PlusOne = 1,
    MinusOne = 2,
    MinusOneDmod = 3,
}

impl OffsetValue {
    const fn from_u16(v: u16) -> Self {
        match v & 3 {
            0 => Self::Zero,
            1 => Self::PlusOne,
            2 => Self::MinusOne,
            _ => Self::MinusOneDmod,
        }
    }
}

/// `Interpreter`, with the `RegisterState` the original shares with it by
/// reference.
pub struct Interpreter {
    pub(crate) tk: TeakraPtr,
    pub regs: RegisterState,

    interrupt_pending: [bool; 3],
    vinterrupt_pending: bool,
    vinterrupt_context_switch: bool,
    vinterrupt_address: u32,

    idle: bool,

    decoders: &'static Decoders,
}

impl Interpreter {
    pub(crate) fn new() -> Self {
        Self {
            tk: TeakraPtr::unset(),
            regs: RegisterState::default(),
            interrupt_pending: [false; 3],
            vinterrupt_pending: false,
            vinterrupt_context_switch: false,
            vinterrupt_address: 0,
            idle: false,
            decoders: Decoders::get(),
        }
    }

    pub const fn reset(&mut self) {
        self.interrupt_pending = [false; 3];
        self.vinterrupt_pending = false;
        self.vinterrupt_context_switch = false;
        self.vinterrupt_address = 0;

        self.idle = false;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.bool32(&mut self.interrupt_pending[0]);
        file.bool32(&mut self.interrupt_pending[1]);
        file.bool32(&mut self.interrupt_pending[2]);
        file.bool32(&mut self.vinterrupt_pending);
        file.bool32(&mut self.vinterrupt_context_switch);
        file.var(&mut self.vinterrupt_address);

        file.bool32(&mut self.idle);
    }

    /// What the original throws `UnimplementedException` or stops on
    /// `UNREACHABLE` for.
    #[cold]
    fn unimplemented(&self, what: &str) {
        error!("Teakra: {what} (pc={:05X})", self.regs.pc);
    }

    // ---- The memory interface

    fn data_read(&mut self, address: u16) -> u16 {
        self.tk.memory_interface.data_read(address, false)
    }

    fn data_write(&mut self, address: u16, value: u16) {
        self.tk.memory_interface.data_write(address, value, false);
    }

    fn program_read(&self, address: u32) -> u16 {
        self.tk.memory_interface.program_read(address)
    }

    fn program_write(&mut self, address: u32, value: u16) {
        self.tk.memory_interface.program_write(address, value);
    }

    pub fn push_pc(&mut self) {
        let l = self.regs.pc as u16;
        let h = (self.regs.pc >> 16) as u16;
        if self.regs.cpc == 1 {
            self.regs.sp = self.regs.sp.wrapping_sub(1);
            self.data_write(self.regs.sp, h);
            self.regs.sp = self.regs.sp.wrapping_sub(1);
            self.data_write(self.regs.sp, l);
        } else {
            self.regs.sp = self.regs.sp.wrapping_sub(1);
            self.data_write(self.regs.sp, l);
            self.regs.sp = self.regs.sp.wrapping_sub(1);
            self.data_write(self.regs.sp, h);
        }
    }

    pub fn pop_pc(&mut self) {
        let (h, l);
        if self.regs.cpc == 1 {
            l = self.data_read(self.regs.sp);
            self.regs.sp = self.regs.sp.wrapping_add(1);
            h = self.data_read(self.regs.sp);
            self.regs.sp = self.regs.sp.wrapping_add(1);
        } else {
            h = self.data_read(self.regs.sp);
            self.regs.sp = self.regs.sp.wrapping_add(1);
            l = self.data_read(self.regs.sp);
            self.regs.sp = self.regs.sp.wrapping_add(1);
        }
        self.set_pc(u32::from(l) | (u32::from(h) << 16));
    }

    pub fn set_pc(&mut self, new_pc: u32) {
        if new_pc >= 0x40000 {
            self.unimplemented("pc out of range");
        }
        self.regs.pc = new_pc;
    }

    pub fn undefined(&mut self, opcode: u16) {
        error!("Teakra: undefined opcode {opcode:04X} (pc={:05X})", self.regs.pc);
    }

    fn fetch(&mut self) -> u16 {
        let address = self.regs.pc | (u32::from(self.regs.prpage) << 18);
        self.regs.pc = self.regs.pc.wrapping_add(1);
        self.program_read(address)
    }

    pub fn run(&mut self, cycles: u64) {
        self.idle = false;
        let mut i = 0_u64;
        while i < cycles {
            if self.idle {
                let skipped = self.tk.core_timing_skip(cycles.wrapping_sub(i).wrapping_sub(1));
                i = i.wrapping_add(skipped);

                // Skip additional tick so to let components fire interrupts
                if i < cycles.wrapping_sub(1) {
                    i = i.wrapping_add(1);
                    self.tk.core_timing_tick();
                }
            }

            for i in 0..3 {
                if std::mem::take(&mut self.interrupt_pending[i]) {
                    self.regs.ip[i] = 1;
                }
            }

            if std::mem::take(&mut self.vinterrupt_pending) {
                self.regs.ipv = 1;
            }

            let opcode = self.fetch();
            let decoder = self.decoders.decode(opcode);
            let mut expand_value = 0;
            if decoder.need_expansion() {
                expand_value = self.fetch();
            }

            if self.regs.rep {
                if self.regs.repc == 0 {
                    self.regs.rep = false;
                } else {
                    self.regs.repc = self.regs.repc.wrapping_sub(1);
                    self.regs.pc = self.regs.pc.wrapping_sub(1);
                }
            }

            if self.regs.lp != 0 {
                let top = usize::from(self.regs.bcn.wrapping_sub(1)) & 3;
                if self.regs.bkrep_stack[top].end.wrapping_add(1) == self.regs.pc {
                    if self.regs.bkrep_stack[top].lc == 0 {
                        self.regs.bcn = self.regs.bcn.wrapping_sub(1);
                        self.regs.lp = u16::from(self.regs.bcn != 0);
                    } else {
                        self.regs.bkrep_stack[top].lc =
                            self.regs.bkrep_stack[top].lc.wrapping_sub(1);
                        self.regs.pc = self.regs.bkrep_stack[top].start;
                    }
                }
            }

            decoder.call(self, opcode, expand_value);

            // I am not sure if a single-instruction loop is interruptable and how it is handled,
            // so just disable interrupt for it for now.
            if self.regs.ie != 0 && !self.regs.rep {
                let mut interrupt_handled = false;
                for i in 0..3_usize {
                    if self.regs.im[i] != 0 && self.regs.ip[i] != 0 {
                        self.regs.ip[i] = 0;
                        self.regs.ie = 0;
                        self.push_pc();
                        self.regs.pc = 0x0006_u32.wrapping_add((i as u32).wrapping_mul(8));
                        self.idle = false;
                        interrupt_handled = true;
                        if self.regs.ic[i] != 0 {
                            self.context_store();
                        }
                        break;
                    }
                }
                if !interrupt_handled && self.regs.imv != 0 && self.regs.ipv != 0 {
                    self.regs.ipv = 0;
                    self.regs.ie = 0;
                    self.push_pc();
                    self.regs.pc = self.vinterrupt_address;
                    self.idle = false;
                    if self.vinterrupt_context_switch {
                        self.context_store();
                    }
                }
            }

            self.tk.core_timing_tick();
            i = i.wrapping_add(1);
        }
    }

    pub const fn signal_interrupt(&mut self, i: u32) {
        self.interrupt_pending[i as usize] = true;
    }

    pub const fn signal_vectored_interrupt(&mut self, address: u32, context_switch: bool) {
        self.vinterrupt_address = address;
        self.vinterrupt_pending = true;
        self.vinterrupt_context_switch = context_switch;
    }

    // ---- Instructions

    pub const fn nop(&mut self) {
        // literally nothing
    }

    pub fn norm(&mut self, a: Ax, b: Rn, bs: StepZIDS) {
        if self.regs.fn_ == 0 {
            let mut value = self.get_acc(a.name());
            self.regs.fv = u16::from(value != se(value, 39));
            if self.regs.fv != 0 {
                self.regs.fvl = 1;
            }
            value <<= 1;
            self.regs.fc0 = u16::from((value & (1_u64 << 40)) != 0);
            value = se(value, 40);
            self.set_acc_and_flag(a.name(), value);
            let unit = usize::from(b.index());
            self.rn_and_modify(unit, bs.name(), false);
            self.regs.fr = u16::from(self.regs.r[unit] == 0);
        }
    }

    pub fn swap(&mut self, swap: SwapType) {
        use RegName as R;
        let (s0, d0, s1, d1);
        match swap.name() {
            SwapTypeValue::a0b0 => (s0, d1, s1, d0) = (R::a0, R::a0, R::b0, R::b0),
            SwapTypeValue::a0b1 => (s0, d1, s1, d0) = (R::a0, R::a0, R::b1, R::b1),
            SwapTypeValue::a1b0 => (s0, d1, s1, d0) = (R::a1, R::a1, R::b0, R::b0),
            SwapTypeValue::a1b1 => (s0, d1, s1, d0) = (R::a1, R::a1, R::b1, R::b1),
            SwapTypeValue::a0b0a1b1 => {
                let u = self.get_acc(R::a1);
                let v = self.get_acc(R::b1);
                self.sat_and_set_acc_and_flag(R::a1, v);
                self.sat_and_set_acc_and_flag(R::b1, u);
                (s0, d1, s1, d0) = (R::a0, R::a0, R::b0, R::b0);
            }
            SwapTypeValue::a0b1a1b0 => {
                let u = self.get_acc(R::a1);
                let v = self.get_acc(R::b0);
                self.sat_and_set_acc_and_flag(R::a1, v);
                self.sat_and_set_acc_and_flag(R::b0, u);
                (s0, d1, s1, d0) = (R::a0, R::a0, R::b1, R::b1);
            }
            SwapTypeValue::a0b0a1 => (s0, d0, s1, d1) = (R::a0, R::b0, R::b0, R::a1),
            SwapTypeValue::a0b1a1 => (s0, d0, s1, d1) = (R::a0, R::b1, R::b1, R::a1),
            SwapTypeValue::a1b0a0 => (s0, d0, s1, d1) = (R::a1, R::b0, R::b0, R::a0),
            SwapTypeValue::a1b1a0 => (s0, d0, s1, d1) = (R::a1, R::b1, R::b1, R::a0),
            SwapTypeValue::b0a0b1 => (s0, d1, d0, s1) = (R::a0, R::a0, R::b1, R::b0),
            SwapTypeValue::b0a1b1 => (s0, d1, d0, s1) = (R::a1, R::a1, R::b1, R::b0),
            SwapTypeValue::b1a0b0 => (s0, d1, d0, s1) = (R::a0, R::a0, R::b0, R::b1),
            SwapTypeValue::b1a1b0 => (s0, d1, d0, s1) = (R::a1, R::a1, R::b0, R::b1),
            SwapTypeValue::reserved0 | SwapTypeValue::reserved1 => {
                self.unimplemented("swap reserved");
                return;
            }
        }
        let u = self.get_acc(s0);
        let v = self.get_acc(s1);
        self.sat_and_set_acc_and_flag(d0, u);
        self.sat_and_set_acc_and_flag(d1, v); // only this one affects flags (except for fl)
    }

    pub fn trap(&mut self) {
        self.unimplemented("trap");
    }

    fn do_multiplication(&mut self, unit: usize, x_sign: bool, y_sign: bool) {
        let mut x = u32::from(self.regs.x[unit]);
        let mut y = u32::from(self.regs.y[unit]);
        if self.regs.hwm == 1 || (self.regs.hwm == 3 && unit == 0) {
            y >>= 8;
        } else if self.regs.hwm == 2 || (self.regs.hwm == 3 && unit == 1) {
            y &= 0xFF;
        }
        if x_sign {
            x = sign_extend32(x, 16);
        }
        if y_sign {
            y = sign_extend32(y, 16);
        }
        self.regs.p[unit] = x.wrapping_mul(y);
        if x_sign || y_sign {
            self.regs.pe[unit] = (self.regs.p[unit] >> 31) as u16;
        } else {
            self.regs.pe[unit] = 0;
        }
    }

    /// `AddSub`
    fn add_sub_value(&mut self, mut a: u64, mut b: u64, sub: bool) -> u64 {
        a &= 0xFF_FFFF_FFFF;
        b &= 0xFF_FFFF_FFFF;
        let result = if sub { a.wrapping_sub(b) } else { a.wrapping_add(b) };
        self.regs.fc0 = ((result >> 40) & 1) as u16;
        if sub {
            b = !b;
        }
        self.regs.fv = (((!(a ^ b) & (a ^ result)) >> 39) & 1) as u16;
        if self.regs.fv != 0 {
            self.regs.fvl = 1;
        }
        se(result, 40)
    }

    fn product_sum(
        &mut self,
        base: SumBase,
        acc: RegName,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        let mut value_a = self.product_to_bus40(Px::new(0));
        let mut value_b = self.product_to_bus40(Px::new(1));
        if p0_align {
            value_a = se(value_a >> 16, 24);
        }
        if p1_align {
            value_b = se(value_b >> 16, 24);
        }
        let value_c = match base {
            SumBase::Zero => 0,
            SumBase::Acc => self.get_acc(acc),
            SumBase::Sv => se(u64::from(self.regs.sv) << 16, 32),
            SumBase::SvRnd => se(u64::from(self.regs.sv) << 16, 32) | 0x8000,
        };
        let mut result = self.add_sub_value(value_c, value_a, sub_p0);
        let temp_c = self.regs.fc0;
        let temp_v = self.regs.fv;
        result = self.add_sub_value(result, value_b, sub_p1);
        // Is this correct?
        if sub_p0 == sub_p1 {
            self.regs.fc0 |= temp_c;
            self.regs.fv |= temp_v;
        } else {
            self.regs.fc0 ^= temp_c;
            self.regs.fv ^= temp_v;
        }
        self.sat_and_set_acc_and_flag(acc, result);
    }

    fn alm_generic(&mut self, op: AlmOp, a: u64, b: Ax) {
        match op {
            AlmOp::Or => {
                let mut value = self.get_acc(b.name());
                value |= a;
                value = se(value, 40);
                self.set_acc_and_flag(b.name(), value);
            }
            AlmOp::And => {
                let mut value = self.get_acc(b.name());
                value &= a;
                value = se(value, 40);
                self.set_acc_and_flag(b.name(), value);
            }
            AlmOp::Xor => {
                let mut value = self.get_acc(b.name());
                value ^= a;
                value = se(value, 40);
                self.set_acc_and_flag(b.name(), value);
            }
            AlmOp::Tst0 => {
                let value = self.get_acc(b.name()) & 0xFFFF;
                self.regs.fz = u16::from((value & a) == 0);
            }
            AlmOp::Tst1 => {
                let value = self.get_acc(b.name()) & 0xFFFF;
                self.regs.fz = u16::from((value & !a) == 0);
            }
            AlmOp::Cmp
            | AlmOp::Cmpu
            | AlmOp::Sub
            | AlmOp::Subl
            | AlmOp::Subh
            | AlmOp::Add
            | AlmOp::Addl
            | AlmOp::Addh => {
                let value = self.get_acc(b.name());
                let sub = !(op == AlmOp::Add || op == AlmOp::Addl || op == AlmOp::Addh);
                let result = self.add_sub_value(value, a, sub);
                if op == AlmOp::Cmp || op == AlmOp::Cmpu {
                    self.set_acc_flag(result);
                } else {
                    self.sat_and_set_acc_and_flag(b.name(), result);
                }
            }
            AlmOp::Msu => {
                let value = self.get_acc(b.name());
                let product = self.product_to_bus40(Px::new(0));
                let result = self.add_sub_value(value, product, true);
                self.sat_and_set_acc_and_flag(b.name(), result);

                self.regs.x[0] = (a & 0xFFFF) as u16;
                self.do_multiplication(0, true, true);
            }
            AlmOp::Sqra | AlmOp::Sqr => {
                if op == AlmOp::Sqra {
                    let value = self.get_acc(b.name());
                    let product = self.product_to_bus40(Px::new(0));
                    let result = self.add_sub_value(value, product, false);
                    self.sat_and_set_acc_and_flag(b.name(), result);
                }
                // [[fallthrough]]
                self.regs.x[0] = (a & 0xFFFF) as u16;
                self.regs.y[0] = self.regs.x[0];
                self.do_multiplication(0, true, true);
            }
            AlmOp::Reserved => self.unimplemented("alm reserved"),
        }
    }

    const fn extend_operand_for_alm(op: AlmOp, a: u16) -> u64 {
        match op {
            AlmOp::Cmp | AlmOp::Sub | AlmOp::Add => se(a as u64, 16),
            AlmOp::Addh | AlmOp::Subh => se((a as u64) << 16, 32),
            _ => a as u64,
        }
    }

    pub fn alm_alm_mem_imm8_ax(&mut self, op: Alm, a: MemImm8, b: Ax) {
        let value = self.load_from_memory_imm8(a);
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }
    pub fn alm_alm_rn_step_zids_ax(&mut self, op: Alm, a: Rn, as_: StepZIDS, b: Ax) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = self.data_read(address);
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }
    pub fn alm_alm_register_ax(&mut self, op: Alm, a: Register, b: Ax) {
        let check_bus40_operand_allowed = |this: &Self| {
            let allowed = matches!(
                op.name(),
                AlmOp::Or | AlmOp::And | AlmOp::Xor | AlmOp::Add | AlmOp::Cmp | AlmOp::Sub
            );
            if !allowed {
                this.unimplemented("weird alm"); // weird effect. probably undefined
            }
            allowed
        };
        let value = match a.name() {
            // need more test
            RegName::p => {
                if !check_bus40_operand_allowed(self) {
                    return;
                }
                self.product_to_bus40(Px::new(0))
            }
            RegName::a0 | RegName::a1 => {
                if !check_bus40_operand_allowed(self) {
                    return;
                }
                self.get_acc(a.name())
            }
            name => {
                let bus = self.reg_to_bus16(name, false);
                Self::extend_operand_for_alm(op.name(), bus)
            }
        };
        self.alm_generic(op.name(), value, b);
    }
    pub fn alm_r6(&mut self, op: Alm, b: Ax) {
        let value = self.regs.r[6];
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }

    pub fn alu_alu_mem_imm16_ax(&mut self, op: Alu, a: MemImm16, b: Ax) {
        let value = self.load_from_memory_imm16(a);
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }
    pub fn alu_alu_mem_r7_imm16_ax(&mut self, op: Alu, a: MemR7Imm16, b: Ax) {
        let value = self.load_from_memory_r7_imm16(a);
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }
    pub fn alu_alu_imm16_ax(&mut self, op: Alu, a: Imm16, b: Ax) {
        let value = a.unsigned16();
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }
    pub fn alu_alu_imm8_ax(&mut self, op: Alu, a: Imm8, b: Ax) {
        let value = a.unsigned16();
        let mut and_backup = 0;
        if op.name() == AlmOp::And {
            // AND instruction has a special treatment:
            // bit 8~15 are unaffected in the accumulator, but the flags are set as if they are
            // affected
            and_backup = self.get_acc(b.name()) & 0xFF00;
        }
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
        if op.name() == AlmOp::And {
            let and_new = self.get_acc(b.name()) & 0xFFFF_FFFF_FFFF_00FF;
            self.set_acc(b.name(), and_backup | and_new);
        }
    }
    pub fn alu_alu_mem_r7_imm7s_ax(&mut self, op: Alu, a: MemR7Imm7s, b: Ax) {
        let value = self.load_from_memory_r7_imm7s(a);
        self.alm_generic(op.name(), Self::extend_operand_for_alm(op.name(), value), b);
    }

    pub fn or_ab_ax_ax(&mut self, a: Ab, b: Ax, c: Ax) {
        let value = self.get_acc(a.name()) | self.get_acc(b.name());
        self.set_acc_and_flag(c.name(), value);
    }
    pub fn or_ax_bx_ax(&mut self, a: Ax, b: Bx, c: Ax) {
        let value = self.get_acc(a.name()) | self.get_acc(b.name());
        self.set_acc_and_flag(c.name(), value);
    }
    pub fn or_bx_bx_ax(&mut self, a: Bx, b: Bx, c: Ax) {
        let value = self.get_acc(a.name()) | self.get_acc(b.name());
        self.set_acc_and_flag(c.name(), value);
    }

    fn generic_alb(&mut self, op: Alb, a: u16, b: u16) -> u16 {
        let result;
        match op.name() {
            AlbOp::Set => {
                result = a | b;
                self.regs.fm = result >> 15;
            }
            AlbOp::Rst => {
                result = !a & b;
                self.regs.fm = result >> 15;
            }
            AlbOp::Chng => {
                result = a ^ b;
                self.regs.fm = result >> 15;
            }
            AlbOp::Addv => {
                let r = u32::from(a).wrapping_add(u32::from(b));
                self.regs.fc0 = u16::from((r >> 16) != 0);
                self.regs.fm = (sign_extend32(u32::from(b), 16)
                    .wrapping_add(sign_extend32(u32::from(a), 16))
                    >> 31) as u16; // !
                result = r as u16;
            }
            AlbOp::Tst0 => result = u16::from((a & b) != 0),
            AlbOp::Tst1 => result = u16::from((a & !b) != 0),
            AlbOp::Cmpv | AlbOp::Subv => {
                let r = u32::from(b).wrapping_sub(u32::from(a));
                self.regs.fc0 = u16::from((r >> 16) != 0);
                self.regs.fm = (sign_extend32(u32::from(b), 16)
                    .wrapping_sub(sign_extend32(u32::from(a), 16))
                    >> 31) as u16; // !
                result = r as u16;
            }
        }
        self.regs.fz = u16::from(result == 0);
        result
    }

    const fn is_alb_modifying(op: Alb) -> bool {
        match op.name() {
            AlbOp::Set | AlbOp::Rst | AlbOp::Chng | AlbOp::Addv | AlbOp::Subv => true,
            AlbOp::Tst0 | AlbOp::Tst1 | AlbOp::Cmpv => false,
        }
    }

    pub fn alb_alb_imm16_mem_imm8(&mut self, op: Alb, a: Imm16, b: MemImm8) {
        let bv = self.load_from_memory_imm8(b);
        let result = self.generic_alb(op, a.unsigned16(), bv);
        if Self::is_alb_modifying(op) {
            self.store_to_memory_imm8(b, result);
        }
    }
    pub fn alb_alb_imm16_rn_step_zids(&mut self, op: Alb, a: Imm16, b: Rn, bs: StepZIDS) {
        let address = self.rn_address_and_modify(usize::from(b.index()), bs.name(), false);
        let bv = self.data_read(address);
        let result = self.generic_alb(op, a.unsigned16(), bv);
        if Self::is_alb_modifying(op) {
            self.data_write(address, result);
        }
    }
    pub fn alb_alb_imm16_register(&mut self, op: Alb, a: Imm16, b: Register) {
        let bv = if b.name() == RegName::p {
            (self.product_to_bus40(Px::new(0)) >> 16) as u16
        } else if b.name() == RegName::a0 || b.name() == RegName::a1 {
            self.unimplemented("weird alb"); // weird effect;
            return;
        } else {
            self.reg_to_bus16(b.name(), false)
        };
        let result = self.generic_alb(op, a.unsigned16(), bv);
        if Self::is_alb_modifying(op) {
            match b.name() {
                RegName::a0 | RegName::a1 => self.unimplemented("alb on a0/a1"),
                // operation on accumulators doesn't go through regular bus with flag and saturation
                RegName::a0l => {
                    self.regs.a[0] = (self.regs.a[0] & 0xFFFF_FFFF_FFFF_0000) | u64::from(result)
                }
                RegName::a1l => {
                    self.regs.a[1] = (self.regs.a[1] & 0xFFFF_FFFF_FFFF_0000) | u64::from(result)
                }
                RegName::b0l => {
                    self.regs.b[0] = (self.regs.b[0] & 0xFFFF_FFFF_FFFF_0000) | u64::from(result)
                }
                RegName::b1l => {
                    self.regs.b[1] = (self.regs.b[1] & 0xFFFF_FFFF_FFFF_0000) | u64::from(result)
                }
                RegName::a0h => {
                    self.regs.a[0] =
                        (self.regs.a[0] & 0xFFFF_FFFF_0000_FFFF) | (u64::from(result) << 16);
                }
                RegName::a1h => {
                    self.regs.a[1] =
                        (self.regs.a[1] & 0xFFFF_FFFF_0000_FFFF) | (u64::from(result) << 16);
                }
                RegName::b0h => {
                    self.regs.b[0] =
                        (self.regs.b[0] & 0xFFFF_FFFF_0000_FFFF) | (u64::from(result) << 16);
                }
                RegName::b1h => {
                    self.regs.b[1] =
                        (self.regs.b[1] & 0xFFFF_FFFF_0000_FFFF) | (u64::from(result) << 16);
                }
                name => self.reg_from_bus16(name, result), // including RegName:p (p0h)
            }
        }
    }
    pub fn alb_r6(&mut self, op: Alb, a: Imm16) {
        let bv = self.regs.r[6];
        let result = self.generic_alb(op, a.unsigned16(), bv);
        if Self::is_alb_modifying(op) {
            self.regs.r[6] = result;
        }
    }
    pub fn alb_alb_imm16_stt_mod(&mut self, op: Alb, a: Imm16, b: SttMod) {
        let bv = self.reg_to_bus16(b.name(), false);
        let result = self.generic_alb(op, a.unsigned16(), bv);
        if Self::is_alb_modifying(op) {
            self.reg_from_bus16(b.name(), result);
        }
    }

    pub fn add_ab_bx(&mut self, a: Ab, b: Bx) {
        let value_a = self.get_acc(a.name());
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn add_bx_ax(&mut self, a: Bx, b: Ax) {
        let value_a = self.get_acc(a.name());
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn add_p1(&mut self, b: Ax) {
        let value_a = self.product_to_bus40(Px::new(1));
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn add_px_bx(&mut self, a: Px, b: Bx) {
        let value_a = self.product_to_bus40(a);
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }

    pub fn sub_ab_bx(&mut self, a: Ab, b: Bx) {
        let value_a = self.get_acc(a.name());
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, true);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn sub_bx_ax(&mut self, a: Bx, b: Ax) {
        let value_a = self.get_acc(a.name());
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, true);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn sub_p1(&mut self, b: Ax) {
        let value_a = self.product_to_bus40(Px::new(1));
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, true);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn sub_px_bx(&mut self, a: Px, b: Bx) {
        let value_a = self.product_to_bus40(a);
        let value_b = self.get_acc(b.name());
        let result = self.add_sub_value(value_b, value_a, true);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }

    pub fn app(
        &mut self,
        c: Ab,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, c.name(), sub_p0, p0_align, sub_p1, p1_align);
    }

    pub fn add_add(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let (dj, di) = (self.data_read(j), self.data_read(i));
        let high = se(u64::from(dj), 16).wrapping_add(se(u64::from(di), 16));
        let oj_addr = self.offset_address(uj, j, oj, false);
        let lj = self.data_read(oj_addr);
        let oi_addr = self.offset_address(ui, i, oi, false);
        let li = self.data_read(oi_addr);
        let low = lj.wrapping_add(li);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn add_sub(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let (dj, di) = (self.data_read(j), self.data_read(i));
        let high = se(u64::from(dj), 16).wrapping_add(se(u64::from(di), 16));
        let oj_addr = self.offset_address(uj, j, oj, false);
        let lj = self.data_read(oj_addr);
        let oi_addr = self.offset_address(ui, i, oi, false);
        let li = self.data_read(oi_addr);
        let low = lj.wrapping_sub(li);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn sub_add(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let (dj, di) = (self.data_read(j), self.data_read(i));
        let high = se(u64::from(dj), 16).wrapping_sub(se(u64::from(di), 16));
        let oj_addr = self.offset_address(uj, j, oj, false);
        let lj = self.data_read(oj_addr);
        let oi_addr = self.offset_address(ui, i, oi, false);
        let li = self.data_read(oi_addr);
        let low = lj.wrapping_add(li);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn sub_sub(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let (dj, di) = (self.data_read(j), self.data_read(i));
        let high = se(u64::from(dj), 16).wrapping_sub(se(u64::from(di), 16));
        let oj_addr = self.offset_address(uj, j, oj, false);
        let lj = self.data_read(oj_addr);
        let oi_addr = self.offset_address(ui, i, oi, false);
        let li = self.data_read(oi_addr);
        let low = lj.wrapping_sub(li);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn add_sub_sv(&mut self, a: ArRn1, as_: ArStep1, b: Ab) {
        let u = self.get_ar_rn_unit(a);
        let s = self.get_ar_step(as_);
        let o = self.get_ar_offset(as_);
        let address = self.rn_address_and_modify(u, s, false);
        let d = self.data_read(address);
        let high = se(u64::from(d), 16).wrapping_add(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(u, address, o, false);
        let low = self.data_read(oaddr).wrapping_sub(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn sub_add_sv(&mut self, a: ArRn1, as_: ArStep1, b: Ab) {
        let u = self.get_ar_rn_unit(a);
        let s = self.get_ar_step(as_);
        let o = self.get_ar_offset(as_);
        let address = self.rn_address_and_modify(u, s, false);
        let d = self.data_read(address);
        let high = se(u64::from(d), 16).wrapping_sub(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(u, address, o, false);
        let low = self.data_read(oaddr).wrapping_add(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
    }
    pub fn sub_add_i_mov_j_sv(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, _) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let d = self.data_read(i);
        let high = se(u64::from(d), 16).wrapping_sub(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(ui, i, oi, false);
        let low = self.data_read(oaddr).wrapping_add(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
        self.regs.sv = self.data_read(j);
    }
    pub fn sub_add_j_mov_i_sv(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (_, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let d = self.data_read(j);
        let high = se(u64::from(d), 16).wrapping_sub(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(uj, j, oj, false);
        let low = self.data_read(oaddr).wrapping_add(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        self.set_acc(b.name(), result);
        self.regs.sv = self.data_read(i);
    }
    pub fn add_sub_i_mov_j(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (oi, _) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let d = self.data_read(i);
        let high = se(u64::from(d), 16).wrapping_add(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(ui, i, oi, false);
        let low = self.data_read(oaddr).wrapping_sub(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        let exchange = (self.get_and_sat_acc_no_flag(b.name()) & 0xFFFF) as u16;
        self.set_acc(b.name(), result);
        self.data_write(j, exchange);
    }
    pub fn add_sub_j_mov_i(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let (_, oj) = self.get_arp_offset(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let d = self.data_read(j);
        let high = se(u64::from(d), 16).wrapping_add(se(u64::from(self.regs.sv), 16));
        let oaddr = self.offset_address(uj, j, oj, false);
        let low = self.data_read(oaddr).wrapping_sub(self.regs.sv);
        let result = (high << 16) | u64::from(low);
        let exchange = (self.get_and_sat_acc_no_flag(b.name()) & 0xFFFF) as u16;
        self.set_acc(b.name(), result);
        self.data_write(i, exchange);
    }

    fn moda(&mut self, op: ModaOp, a: RegName, cond: Cond) {
        if !self.regs.condition_pass(cond.name()) {
            return;
        }
        match op {
            ModaOp::Shr => {
                let v = self.get_acc(a);
                self.shift_bus40(v, 0xFFFF, a);
            }
            ModaOp::Shr4 => {
                let v = self.get_acc(a);
                self.shift_bus40(v, 0xFFFC, a);
            }
            ModaOp::Shl => {
                let v = self.get_acc(a);
                self.shift_bus40(v, 1, a);
            }
            ModaOp::Shl4 => {
                let v = self.get_acc(a);
                self.shift_bus40(v, 4, a);
            }
            ModaOp::Ror => {
                let mut value = self.get_acc(a) & 0xFF_FFFF_FFFF;
                let old_fc = self.regs.fc0;
                self.regs.fc0 = (value & 1) as u16;
                value >>= 1;
                value |= u64::from(old_fc) << 39;
                value = se(value, 40);
                self.set_acc_and_flag(a, value);
            }
            ModaOp::Rol => {
                let mut value = self.get_acc(a);
                let old_fc = self.regs.fc0;
                self.regs.fc0 = ((value >> 39) & 1) as u16;
                value <<= 1;
                value |= u64::from(old_fc);
                value = se(value, 40);
                self.set_acc_and_flag(a, value);
            }
            ModaOp::Clr => self.sat_and_set_acc_and_flag(a, 0),
            ModaOp::Not => {
                let result = !self.get_acc(a);
                self.set_acc_and_flag(a, result);
            }
            ModaOp::Neg => {
                let value = self.get_acc(a);
                self.regs.fc0 = u16::from(value != 0); // ?
                self.regs.fv = u16::from(value == 0xFFFF_FF80_0000_0000); // ?
                if self.regs.fv != 0 {
                    self.regs.fvl = 1;
                }
                let result = se((!self.get_acc(a)).wrapping_add(1), 40);
                self.sat_and_set_acc_and_flag(a, result);
            }
            ModaOp::Rnd => {
                let value = self.get_acc(a);
                let result = self.add_sub_value(value, 0x8000, false);
                self.sat_and_set_acc_and_flag(a, result);
            }
            ModaOp::Pacr => {
                let value = self.product_to_bus40(Px::new(0));
                let result = self.add_sub_value(value, 0x8000, false);
                self.sat_and_set_acc_and_flag(a, result);
            }
            ModaOp::Clrr => self.sat_and_set_acc_and_flag(a, 0x8000),
            ModaOp::Inc => {
                let value = self.get_acc(a);
                let result = self.add_sub_value(value, 1, false);
                self.sat_and_set_acc_and_flag(a, result);
            }
            ModaOp::Dec => {
                let value = self.get_acc(a);
                let result = self.add_sub_value(value, 1, true);
                self.sat_and_set_acc_and_flag(a, result);
            }
            ModaOp::Copy => {
                // note: bX doesn't support
                let value = self.get_acc(if a == RegName::a0 { RegName::a1 } else { RegName::a0 });
                self.sat_and_set_acc_and_flag(a, value);
            }
            ModaOp::Reserved => self.unimplemented("moda reserved"),
        }
    }

    pub fn moda4(&mut self, op: Moda4, a: Ax, cond: Cond) {
        self.moda(op.name(), a.name(), cond);
    }

    pub fn moda3(&mut self, op: Moda3, a: Bx, cond: Cond) {
        self.moda(op.name(), a.name(), cond);
    }

    pub fn pacr1(&mut self, a: Ax) {
        let value = self.product_to_bus40(Px::new(1));
        let result = self.add_sub_value(value, 0x8000, false);
        self.sat_and_set_acc_and_flag(a.name(), result);
    }

    const fn filter_double_clr(a: RegName, b: &mut RegName) {
        if matches!(a, RegName::b0) {
            *b = RegName::b1;
        } else if matches!(a, RegName::b1) {
            *b = RegName::b0;
        } else if matches!(a, RegName::a0) {
            if matches!(*b, RegName::a0) {
                *b = RegName::a1;
            }
        } else {
            *b = if matches!(*b, RegName::b1) { RegName::b1 } else { RegName::b0 };
        }
    }

    pub fn clr(&mut self, a: Ab, b: Ab) {
        let a_name = a.name();
        let mut b_name = b.name();
        Self::filter_double_clr(a_name, &mut b_name);
        self.sat_and_set_acc_and_flag(a_name, 0);
        self.sat_and_set_acc_and_flag(b_name, 0);
    }
    pub fn clrr(&mut self, a: Ab, b: Ab) {
        let a_name = a.name();
        let mut b_name = b.name();
        Self::filter_double_clr(a_name, &mut b_name);
        self.sat_and_set_acc_and_flag(a_name, 0x8000);
        self.sat_and_set_acc_and_flag(b_name, 0x8000);
    }

    fn block_repeat(&mut self, lc: u16, address: u32) {
        if self.regs.bcn > 3 {
            self.unimplemented("block repeat nested too deep");
            return;
        }
        let bcn = usize::from(self.regs.bcn);
        self.regs.bkrep_stack[bcn].start = self.regs.pc;
        self.regs.bkrep_stack[bcn].end = address;
        self.regs.bkrep_stack[bcn].lc = lc;
        self.regs.lp = 1;
        self.regs.bcn = self.regs.bcn.wrapping_add(1);
    }

    pub fn bkrep_imm8_address16(&mut self, a: Imm8, addr: Address16) {
        let lc = a.unsigned16();
        let address = addr.address32() | (self.regs.pc & 0x30000);
        self.block_repeat(lc, address);
    }
    pub fn bkrep_register_address18_16_address18_2(
        &mut self,
        a: Register,
        addr_low: Address18_16,
        addr_high: Address18_2,
    ) {
        let lc = self.reg_to_bus16(a.name(), false);
        let address = address32(addr_low, addr_high);
        self.block_repeat(lc, address);
    }
    pub fn bkrep_r6(&mut self, addr_low: Address18_16, addr_high: Address18_2) {
        let lc = self.regs.r[6];
        let address = address32(addr_low, addr_high);
        self.block_repeat(lc, address);
    }

    /// `RestoreBlockRepeat(address_reg)`: `address_reg` is a copy of the
    /// register, put back by the caller (nothing here touches the registers
    /// it can be).
    fn restore_block_repeat(&mut self, address_reg: &mut u16) {
        if self.regs.lp != 0 {
            if self.regs.bcn > 3 {
                self.unimplemented("block repeat restore nested too deep");
                return;
            }
            let bcn = usize::from(self.regs.bcn);
            self.regs.bkrep_stack.copy_within(0..bcn, 1);
            self.regs.bcn = self.regs.bcn.wrapping_add(1);
        }
        let mut next = |this: &mut Self| {
            let v = this.data_read(*address_reg);
            *address_reg = address_reg.wrapping_add(1);
            v
        };
        let flag = u32::from(next(self));
        let valid = flag >> 15;
        if self.regs.lp != 0 {
            if valid == 0 {
                self.unimplemented("block repeat restore not valid");
            }
        } else if valid != 0 {
            self.regs.lp = 1;
            self.regs.bcn = 1;
        }
        self.regs.bkrep_stack[0].end = u32::from(next(self)) | (((flag >> 8) & 3) << 16);
        self.regs.bkrep_stack[0].start = u32::from(next(self)) | ((flag & 3) << 16);
        self.regs.bkrep_stack[0].lc = next(self);
    }

    /// `StoreBlockRepeat(address_reg)`, as [`Self::restore_block_repeat`].
    fn store_block_repeat(&mut self, address_reg: &mut u16) {
        let mut push = |this: &mut Self, value: u16| {
            *address_reg = address_reg.wrapping_sub(1);
            this.data_write(*address_reg, value);
        };
        let top = self.regs.bkrep_stack[0];
        push(self, top.lc);
        push(self, top.start as u16);
        push(self, top.end as u16);
        let mut flag = self.regs.lp << 15;
        flag |= (top.start >> 16) as u16;
        flag |= ((top.end >> 16) << 8) as u16;
        push(self, flag);
        if self.regs.lp != 0 {
            let bcn = usize::from(self.regs.bcn).min(4);
            if bcn > 1 {
                self.regs.bkrep_stack.copy_within(1..bcn, 0);
            }
            self.regs.bcn = self.regs.bcn.wrapping_sub(1);
            if self.regs.bcn == 0 {
                self.regs.lp = 0;
            }
        }
    }
    pub fn bkreprst(&mut self, a: ArRn2) {
        let unit = self.get_ar_rn_unit(a);
        let mut reg = self.regs.r[unit];
        self.restore_block_repeat(&mut reg);
        self.regs.r[unit] = reg;
    }
    pub fn bkreprst_memsp(&mut self) {
        let mut reg = self.regs.sp;
        self.restore_block_repeat(&mut reg);
        self.regs.sp = reg;
    }
    pub fn bkrepsto(&mut self, a: ArRn2) {
        let unit = self.get_ar_rn_unit(a);
        let mut reg = self.regs.r[unit];
        self.store_block_repeat(&mut reg);
        self.regs.r[unit] = reg;
    }
    pub fn bkrepsto_memsp(&mut self) {
        let mut reg = self.regs.sp;
        self.store_block_repeat(&mut reg);
        self.regs.sp = reg;
    }

    pub const fn banke(&mut self, flags: BankFlags) {
        let regs = &mut self.regs;
        if flags.cfgi() {
            std::mem::swap(&mut regs.stepi, &mut regs.stepib);
            std::mem::swap(&mut regs.modi, &mut regs.modib);
            if regs.stp16 != 0 {
                std::mem::swap(&mut regs.stepi0, &mut regs.stepi0b);
            }
        }
        if flags.r4() {
            std::mem::swap(&mut regs.r[4], &mut regs.r4b);
        }
        if flags.r1() {
            std::mem::swap(&mut regs.r[1], &mut regs.r1b);
        }
        if flags.r0() {
            std::mem::swap(&mut regs.r[0], &mut regs.r0b);
        }
        if flags.r7() {
            std::mem::swap(&mut regs.r[7], &mut regs.r7b);
        }
        if flags.cfgj() {
            std::mem::swap(&mut regs.stepj, &mut regs.stepjb);
            std::mem::swap(&mut regs.modj, &mut regs.modjb);
            if regs.stp16 != 0 {
                std::mem::swap(&mut regs.stepj0, &mut regs.stepj0b);
            }
        }
    }
    pub fn bankr(&mut self) {
        self.regs.swap_all_ar_arp();
    }
    pub fn bankr_ar(&mut self, a: Ar) {
        self.regs.swap_ar(a.index());
    }
    pub fn bankr_ar_arp(&mut self, a: Ar, b: Arp) {
        self.regs.swap_ar(a.index());
        self.regs.swap_arp(b.index());
    }
    pub fn bankr_arp(&mut self, a: Arp) {
        self.regs.swap_arp(a.index());
    }

    pub const fn bitrev(&mut self, a: Rn) {
        let unit = a.index() as usize;
        self.regs.r[unit] = self.regs.r[unit].reverse_bits();
    }
    pub const fn bitrev_dbrv(&mut self, a: Rn) {
        let unit = a.index() as usize;
        self.regs.r[unit] = self.regs.r[unit].reverse_bits();
        self.regs.br[unit] = 0;
    }
    pub const fn bitrev_ebrv(&mut self, a: Rn) {
        let unit = a.index() as usize;
        self.regs.r[unit] = self.regs.r[unit].reverse_bits();
        self.regs.br[unit] = 1;
    }

    pub fn br(&mut self, addr_low: Address18_16, addr_high: Address18_2, cond: Cond) {
        if self.regs.condition_pass(cond.name()) {
            self.set_pc(address32(addr_low, addr_high));
        }
    }

    pub fn brr(&mut self, addr: RelAddr7, cond: Cond) {
        if self.regs.condition_pass(cond.name()) {
            self.regs.pc = self.regs.pc.wrapping_add(addr.relative32()); // note: pc is the address of the NEXT instruction
            if addr.relative32() == 0xFFFF_FFFF {
                self.idle = true;
            }
        }
    }

    pub fn break_(&mut self) {
        if self.regs.lp == 0 {
            self.unimplemented("break outside a loop");
        }
        self.regs.bcn = self.regs.bcn.wrapping_sub(1);
        self.regs.lp = u16::from(self.regs.bcn != 0);
        // Note: unlike one would expect, the "break" instruction doesn't jump out of the block
    }

    pub fn call(&mut self, addr_low: Address18_16, addr_high: Address18_2, cond: Cond) {
        if self.regs.condition_pass(cond.name()) {
            self.push_pc();
            self.set_pc(address32(addr_low, addr_high));
        }
    }
    pub fn calla_axl(&mut self, a: Axl) {
        self.push_pc();
        let pc = self.reg_to_bus16(a.name(), false);
        self.set_pc(u32::from(pc)); // use pcmhi?
    }
    pub fn calla_ax(&mut self, a: Ax) {
        self.push_pc();
        let pc = self.get_acc(a.name()) & 0x3FFFF;
        self.set_pc(pc as u32); // no saturation ?
    }
    pub fn callr(&mut self, addr: RelAddr7, cond: Cond) {
        if self.regs.condition_pass(cond.name()) {
            self.push_pc();
            self.regs.pc = self.regs.pc.wrapping_add(addr.relative32());
        }
    }

    fn context_store(&mut self) {
        self.regs.shadow_store();
        self.regs.shadow_swap();
        if self.regs.crep == 0 {
            self.regs.repcs = self.regs.repc;
        }
        if self.regs.ccnta == 0 {
            self.regs.a1s = self.regs.a[1];
            self.regs.b1s = self.regs.b[1];
        } else {
            let a = self.regs.a[1];
            let b = self.regs.b[1];
            self.regs.b[1] = a;
            self.set_acc_and_flag(RegName::a1, b); // Flag set on b1->a1
        }
    }

    fn context_restore(&mut self) {
        self.regs.shadow_restore();
        self.regs.shadow_swap();
        if self.regs.crep == 0 {
            self.regs.repc = self.regs.repcs;
        }
        if self.regs.ccnta == 0 {
            self.regs.a[1] = self.regs.a1s;
            self.regs.b[1] = self.regs.b1s;
        } else {
            std::mem::swap(&mut self.regs.a[1], &mut self.regs.b[1]);
        }
    }

    pub fn cntx_s(&mut self) {
        self.context_store();
    }
    pub fn cntx_r(&mut self) {
        self.context_restore();
    }

    pub fn ret(&mut self, c: Cond) {
        if self.regs.condition_pass(c.name()) {
            self.pop_pc();
        }
    }
    pub fn retd(&mut self) {
        // TODO: this is grossly inaccurate
        // retd is supposed to kick in after 2 cycles

        for _ in 0..2 {
            let opcode = self.fetch();
            let decoder = self.decoders.decode(opcode);
            let mut expand_value = 0;
            if decoder.need_expansion() {
                expand_value = self.fetch();
            }

            decoder.call(self, opcode, expand_value);
        }

        self.pop_pc();
    }
    pub fn reti(&mut self, c: Cond) {
        if self.regs.condition_pass(c.name()) {
            self.pop_pc();
            self.regs.ie = 1;
        }
    }
    pub fn retic(&mut self, c: Cond) {
        if self.regs.condition_pass(c.name()) {
            self.pop_pc();
            self.regs.ie = 1;
            self.context_restore();
        }
    }
    pub fn retid(&mut self) {
        self.unimplemented("retid");
    }
    pub fn retidc(&mut self) {
        self.unimplemented("retidc");
    }
    pub fn rets(&mut self, a: Imm8) {
        self.pop_pc();
        self.regs.sp = self.regs.sp.wrapping_add(a.unsigned16());
    }

    pub const fn load_ps(&mut self, a: Imm2) {
        self.regs.ps[0] = a.unsigned16();
    }
    pub const fn load_stepi(&mut self, a: Imm7s) {
        // Although this is signed, we still only store the lower 7 bits
        self.regs.stepi = a.signed16() & 0x7F;
    }
    pub const fn load_stepj(&mut self, a: Imm7s) {
        self.regs.stepj = a.signed16() & 0x7F;
    }
    pub const fn load_page(&mut self, a: Imm8) {
        self.regs.page = a.unsigned16();
    }
    pub const fn load_modi(&mut self, a: Imm9) {
        self.regs.modi = a.unsigned16();
    }
    pub const fn load_modj(&mut self, a: Imm9) {
        self.regs.modj = a.unsigned16();
    }
    pub const fn load_movpd(&mut self, a: Imm2) {
        self.regs.pcmhi = a.unsigned16();
    }
    pub const fn load_ps01(&mut self, a: Imm4) {
        self.regs.ps[0] = a.unsigned16() & 3;
        self.regs.ps[1] = a.unsigned16() >> 2;
    }

    /// `mem.DataWrite(--regs.sp, value)`
    fn push_data(&mut self, value: u16) {
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        self.data_write(self.regs.sp, value);
    }
    /// `mem.DataRead(regs.sp++)`
    fn pop_data(&mut self) -> u16 {
        let value = self.data_read(self.regs.sp);
        self.regs.sp = self.regs.sp.wrapping_add(1);
        value
    }

    pub fn push_imm16(&mut self, a: Imm16) {
        self.push_data(a.unsigned16());
    }
    pub fn push_register(&mut self, a: Register) {
        let value = self.reg_to_bus16(a.name(), true);
        self.push_data(value);
    }
    pub fn push_abe(&mut self, a: Abe) {
        let value = ((self.get_and_sat_acc(a.name()) >> 32) & 0xFFFF) as u16;
        self.push_data(value);
    }
    pub fn push_ar_arp_stt_mod(&mut self, a: ArArpSttMod) {
        let value = self.reg_to_bus16(a.name(), false);
        self.push_data(value);
    }
    pub fn push_prpage(&mut self) {
        self.push_data(self.regs.prpage);
    }
    pub fn push_px(&mut self, a: Px) {
        let value = self.product_to_bus40(a) as u32;
        let h = (value >> 16) as u16;
        let l = (value & 0xFFFF) as u16;
        self.push_data(l);
        self.push_data(h);
    }
    pub fn push_r6(&mut self) {
        self.push_data(self.regs.r[6]);
    }
    pub fn push_repc(&mut self) {
        self.push_data(self.regs.repc);
    }
    pub fn push_x0(&mut self) {
        self.push_data(self.regs.x[0]);
    }
    pub fn push_x1(&mut self) {
        self.push_data(self.regs.x[1]);
    }
    pub fn push_y1(&mut self) {
        self.push_data(self.regs.y[1]);
    }
    fn pusha_generic(&mut self, a: RegName) {
        let value = (self.get_and_sat_acc(a) & 0xFFFF_FFFF) as u32;
        let h = (value >> 16) as u16;
        let l = (value & 0xFFFF) as u16;
        self.push_data(l);
        self.push_data(h);
    }
    pub fn pusha_ax(&mut self, a: Ax) {
        self.pusha_generic(a.name());
    }
    pub fn pusha_bx(&mut self, a: Bx) {
        self.pusha_generic(a.name());
    }

    pub fn pop_register(&mut self, a: Register) {
        let value = self.pop_data();
        self.reg_from_bus16(a.name(), value);
    }
    pub fn pop_abe(&mut self, a: Abe) {
        let value32 = sign_extend32(u32::from(self.pop_data() & 0xFF), 8);
        let acc = self.get_acc(a.name());
        self.set_acc_and_flag(a.name(), (acc & 0xFFFF_FFFF) | (u64::from(value32) << 32));
    }
    pub fn pop_ar_arp_stt_mod(&mut self, a: ArArpSttMod) {
        let value = self.pop_data();
        self.reg_from_bus16(a.name(), value);
    }
    pub fn pop_bx(&mut self, a: Bx) {
        let value = self.pop_data();
        self.reg_from_bus16(a.name(), value);
    }
    pub fn pop_prpage(&mut self) {
        self.regs.prpage = self.pop_data();
    }
    pub fn pop_px(&mut self, a: Px) {
        let h = self.pop_data();
        let l = self.pop_data();
        let value = (u32::from(h) << 16) | u32::from(l);
        self.product_from_bus32(a, value);
    }
    pub fn pop_r6(&mut self) {
        self.regs.r[6] = self.pop_data();
    }
    pub fn pop_repc(&mut self) {
        self.regs.repc = self.pop_data();
    }
    pub fn pop_x0(&mut self) {
        self.regs.x[0] = self.pop_data();
    }
    pub fn pop_x1(&mut self) {
        self.regs.x[1] = self.pop_data();
    }
    pub fn pop_y1(&mut self) {
        self.regs.y[1] = self.pop_data();
    }
    pub fn popa(&mut self, a: Ab) {
        let h = self.pop_data();
        let l = self.pop_data();
        let value = se((u64::from(h) << 16) | u64::from(l), 32);
        self.set_acc_and_flag(a.name(), value);
    }

    const fn repeat(&mut self, repc: u16) {
        self.regs.repc = repc;
        self.regs.rep = true;
    }

    pub const fn rep_imm8(&mut self, a: Imm8) {
        self.repeat(a.unsigned16());
    }
    pub fn rep_register(&mut self, a: Register) {
        let repc = self.reg_to_bus16(a.name(), false);
        self.repeat(repc);
    }
    pub const fn rep_r6(&mut self) {
        self.repeat(self.regs.r[6]);
    }

    pub fn shfc(&mut self, a: Ab, b: Ab, cond: Cond) {
        if self.regs.condition_pass(cond.name()) {
            let value = self.get_acc(a.name());
            let sv = self.regs.sv;
            self.shift_bus40(value, sv, b.name());
        }
    }
    pub fn shfi(&mut self, a: Ab, b: Ab, s: Imm6s) {
        let value = self.get_acc(a.name());
        let sv = s.signed16();
        self.shift_bus40(value, sv, b.name());
    }

    pub fn tst4b_ar_rn2_ar_step2(&mut self, b: ArRn2, bs: ArStep2) {
        let unit = self.get_ar_rn_unit(b);
        let step = self.get_ar_step(bs);
        let address = self.rn_address_and_modify(unit, step, false);
        let value = self.data_read(address);
        let bit = self.get_acc(RegName::a0) & 0xF;
        // Is this correct? an why?
        self.regs.fc0 = (value >> bit) & 1;
        self.regs.fz = self.regs.fc0;
    }
    pub fn tst4b_ar_rn2_ar_step2_ax(&mut self, b: ArRn2, bs: ArStep2, c: Ax) {
        let a = self.get_acc(RegName::a0);
        let bit = a & 0xF;
        let fv = self.regs.fv;
        let fvl = self.regs.fvl;
        let fm = self.regs.fm;
        let fn_ = self.regs.fn_;
        let fe = self.regs.fe;
        let sv = self.regs.sv;
        self.shift_bus40(a, sv, c.name());
        self.regs.fc1 = self.regs.fc0;
        self.regs.fv = fv;
        self.regs.fvl = fvl;
        self.regs.fm = fm;
        self.regs.fn_ = fn_;
        self.regs.fe = fe;
        let unit = self.get_ar_rn_unit(b);
        let step = self.get_ar_step(bs);
        let address = self.rn_address_and_modify(unit, step, false);
        let value = self.data_read(address);
        self.regs.fc0 = (value >> bit) & 1;
        self.regs.fz = self.regs.fc0;
    }
    pub fn tstb_mem_imm8_imm4(&mut self, a: MemImm8, b: Imm4) {
        let value = self.load_from_memory_imm8(a);
        self.regs.fz = (value >> b.unsigned16()) & 1;
    }
    pub fn tstb_rn_step_zids_imm4(&mut self, a: Rn, as_: StepZIDS, b: Imm4) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = self.data_read(address);
        self.regs.fz = (value >> b.unsigned16()) & 1;
    }
    pub fn tstb_register_imm4(&mut self, a: Register, b: Imm4) {
        let value = self.reg_to_bus16(a.name(), false);
        self.regs.fz = (value >> b.unsigned16()) & 1;
    }
    pub const fn tstb_r6(&mut self, b: Imm4) {
        let value = self.regs.r[6];
        self.regs.fz = (value >> b.unsigned16()) & 1;
    }
    pub fn tstb_stt_mod_imm16(&mut self, a: SttMod, b: Imm16) {
        let value = self.reg_to_bus16(a.name(), false);
        self.regs.fz = value.checked_shr(u32::from(b.unsigned16())).unwrap_or(0) & 1;
    }

    pub fn and_(&mut self, a: Ab, b: Ab, c: Ax) {
        let value = self.get_acc(a.name()) & self.get_acc(b.name());
        self.set_acc_and_flag(c.name(), value);
    }

    pub const fn dint(&mut self) {
        self.regs.ie = 0;
    }
    pub const fn eint(&mut self) {
        self.regs.ie = 1;
    }

    fn mul_generic(&mut self, op: MulOp, a: Ax) {
        if op != MulOp::Mpy && op != MulOp::Mpysu {
            let value = self.get_acc(a.name());
            let mut product = self.product_to_bus40(Px::new(0));
            if op == MulOp::Maa || op == MulOp::Maasu {
                product >>= 16;
                product = se(product, 24);
            }
            let result = self.add_sub_value(value, product, false);
            self.sat_and_set_acc_and_flag(a.name(), result);
        }

        match op {
            MulOp::Mpy | MulOp::Mac | MulOp::Maa => self.do_multiplication(0, true, true),
            // Note: the naming conventin of "mpysu" is "multiply signed *y* by unsigned *x*"
            MulOp::Mpysu | MulOp::Macsu | MulOp::Maasu => self.do_multiplication(0, false, true),
            MulOp::Macus => self.do_multiplication(0, true, false),
            MulOp::Macuu => self.do_multiplication(0, false, false),
        }
    }

    pub fn mul_mul3_rn_step_zids_imm16_ax(
        &mut self,
        op: Mul3,
        y: Rn,
        ys: StepZIDS,
        x: Imm16,
        a: Ax,
    ) {
        let address = self.rn_address_and_modify(usize::from(y.index()), ys.name(), false);
        self.regs.y[0] = self.data_read(address);
        self.regs.x[0] = x.unsigned16();
        self.mul_generic(op.name(), a);
    }
    pub fn mul_y0_mul3_rn_step_zids_ax(&mut self, op: Mul3, x: Rn, xs: StepZIDS, a: Ax) {
        let address = self.rn_address_and_modify(usize::from(x.index()), xs.name(), false);
        self.regs.x[0] = self.data_read(address);
        self.mul_generic(op.name(), a);
    }
    pub fn mul_y0_mul3_register_ax(&mut self, op: Mul3, x: Register, a: Ax) {
        self.regs.x[0] = self.reg_to_bus16(x.name(), false);
        self.mul_generic(op.name(), a);
    }
    pub fn mul_mul3_r45_step_zids_r0123_step_zids_ax(
        &mut self,
        op: Mul3,
        y: R45,
        ys: StepZIDS,
        x: R0123,
        xs: StepZIDS,
        a: Ax,
    ) {
        let address_y = self.rn_address_and_modify(usize::from(y.index()), ys.name(), false);
        let address_x = self.rn_address_and_modify(usize::from(x.index()), xs.name(), false);
        self.regs.y[0] = self.data_read(address_y);
        self.regs.x[0] = self.data_read(address_x);
        self.mul_generic(op.name(), a);
    }
    pub fn mul_y0_r6(&mut self, op: Mul3, a: Ax) {
        self.regs.x[0] = self.regs.r[6];
        self.mul_generic(op.name(), a);
    }
    pub fn mul_y0_mul2_mem_imm8_ax(&mut self, op: Mul2, x: MemImm8, a: Ax) {
        self.regs.x[0] = self.load_from_memory_imm8(x);
        self.mul_generic(op.name(), a);
    }

    pub fn mpyi(&mut self, x: Imm8s) {
        self.regs.x[0] = x.signed16();
        self.do_multiplication(0, true, true);
    }

    /// The accumulate-then-subtract head `msu`, `msusu` share.
    fn msu_head(&mut self, a: Ax) {
        let value = self.get_acc(a.name());
        let product = self.product_to_bus40(Px::new(0));
        let result = self.add_sub_value(value, product, true);
        self.sat_and_set_acc_and_flag(a.name(), result);
    }

    pub fn msu_r45_step_zids_r0123_step_zids_ax(
        &mut self,
        y: R45,
        ys: StepZIDS,
        x: R0123,
        xs: StepZIDS,
        a: Ax,
    ) {
        let yi = self.rn_address_and_modify(usize::from(y.index()), ys.name(), false);
        let xi = self.rn_address_and_modify(usize::from(x.index()), xs.name(), false);
        self.msu_head(a);
        self.regs.y[0] = self.data_read(yi);
        self.regs.x[0] = self.data_read(xi);
        self.do_multiplication(0, true, true);
    }
    pub fn msu_rn_step_zids_imm16_ax(&mut self, y: Rn, ys: StepZIDS, x: Imm16, a: Ax) {
        let yi = self.rn_address_and_modify(usize::from(y.index()), ys.name(), false);
        self.msu_head(a);
        self.regs.y[0] = self.data_read(yi);
        self.regs.x[0] = x.unsigned16();
        self.do_multiplication(0, true, true);
    }
    pub fn msusu(&mut self, x: ArRn2, xs: ArStep2, a: Ax) {
        let unit = self.get_ar_rn_unit(x);
        let step = self.get_ar_step(xs);
        let xi = self.rn_address_and_modify(unit, step, false);
        self.msu_head(a);
        self.regs.x[0] = self.data_read(xi);
        self.do_multiplication(0, false, true);
    }
    pub fn mac_x1to0(&mut self, a: Ax) {
        let value = self.get_acc(a.name());
        let product = self.product_to_bus40(Px::new(0));
        let result = self.add_sub_value(value, product, false);
        self.sat_and_set_acc_and_flag(a.name(), result);
        self.regs.x[0] = self.regs.x[1];
        self.do_multiplication(0, true, true);
    }
    pub fn mac1(&mut self, xy: ArpRn1, xis: ArpStep1, yjs: ArpStep1, a: Ax) {
        let (ui, uj) = self.get_arp_rn_unit(xy);
        let (si, sj) = self.get_arp_step(xis, yjs);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        let value = self.get_acc(a.name());
        let product = self.product_to_bus40(Px::new(1));
        let result = self.add_sub_value(value, product, false);
        self.sat_and_set_acc_and_flag(a.name(), result);
        self.regs.x[1] = self.data_read(i);
        self.regs.y[1] = self.data_read(j);
        self.do_multiplication(1, true, true);
    }

    fn modr_generic(&mut self, a: Rn, step: StepValue, dmod: bool) {
        let unit = usize::from(a.index());
        self.rn_and_modify(unit, step, dmod);
        self.regs.fr = u16::from(self.regs.r[unit] == 0);
    }
    pub fn modr(&mut self, a: Rn, as_: StepZIDS) {
        self.modr_generic(a, as_.name(), false);
    }
    pub fn modr_dmod(&mut self, a: Rn, as_: StepZIDS) {
        self.modr_generic(a, as_.name(), true);
    }
    pub fn modr_i2(&mut self, a: Rn) {
        self.modr_generic(a, StepValue::Increase2Mode1, false);
    }
    pub fn modr_i2_dmod(&mut self, a: Rn) {
        self.modr_generic(a, StepValue::Increase2Mode1, true);
    }
    pub fn modr_d2(&mut self, a: Rn) {
        self.modr_generic(a, StepValue::Decrease2Mode1, false);
    }
    pub fn modr_d2_dmod(&mut self, a: Rn) {
        self.modr_generic(a, StepValue::Decrease2Mode1, true);
    }
    fn modr_arp(&mut self, a: ArpRn2, asi: ArpStep2, asj: ArpStep2, dmodi: bool, dmodj: bool) {
        let (uniti, unitj) = self.get_arp_rn_unit(a);
        let (stepi, stepj) = self.get_arp_step(asi, asj);
        self.rn_and_modify(uniti, stepi, dmodi);
        self.rn_and_modify(unitj, stepj, dmodj);
    }
    pub fn modr_eemod(&mut self, a: ArpRn2, asi: ArpStep2, asj: ArpStep2) {
        self.modr_arp(a, asi, asj, false, false);
    }
    pub fn modr_edmod(&mut self, a: ArpRn2, asi: ArpStep2, asj: ArpStep2) {
        self.modr_arp(a, asi, asj, false, true);
    }
    pub fn modr_demod(&mut self, a: ArpRn2, asi: ArpStep2, asj: ArpStep2) {
        self.modr_arp(a, asi, asj, true, false);
    }
    pub fn modr_ddmod(&mut self, a: ArpRn2, asi: ArpStep2, asj: ArpStep2) {
        self.modr_arp(a, asi, asj, true, true);
    }

    pub fn movd(&mut self, a: R0123, as_: StepZIDS, b: R45, bs: StepZIDS) {
        let address_s = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let mut address_d =
            u32::from(self.rn_address_and_modify(usize::from(b.index()), bs.name(), false));
        address_d |= u32::from(self.regs.pcmhi) << 16;
        let value = self.data_read(address_s);
        self.program_write(address_d, value);
    }
    pub fn movp_axl_register(&mut self, a: Axl, b: Register) {
        let mut address = u32::from(self.reg_to_bus16(a.name(), false));
        address |= u32::from(self.regs.pcmhi) << 16;
        let value = self.program_read(address);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn movp_ax_register(&mut self, a: Ax, b: Register) {
        let address = (self.get_acc(a.name()) & 0x3FFFF) as u32; // no saturation
        let value = self.program_read(address);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn movp_rn_step_zids_r0123_step_zids(
        &mut self,
        a: Rn,
        as_: StepZIDS,
        b: R0123,
        bs: StepZIDS,
    ) {
        let mut address_s =
            u32::from(self.rn_address_and_modify(usize::from(a.index()), as_.name(), false));
        let address_d = self.rn_address_and_modify(usize::from(b.index()), bs.name(), false);
        address_s |= u32::from(self.regs.pcmhi) << 16;
        let value = self.program_read(address_s);
        self.data_write(address_d, value);
    }
    pub fn movpdw(&mut self, a: Ax) {
        let address = (self.get_acc(a.name()) & 0x3FFFF) as u32; // no saturation
        // the endianess doesn't seem to be affected by regs.cpc
        let h = self.program_read(address);
        let l = self.program_read(address.wrapping_add(1));
        self.set_pc(u32::from(l) | (u32::from(h) << 16));
    }

    pub fn mov_ab_ab(&mut self, a: Ab, b: Ab) {
        let value = self.get_acc(a.name());
        self.sat_and_set_acc_and_flag(b.name(), value);
    }
    pub fn mov_dvm(&mut self, _a: Abl) {
        self.unimplemented("mov_dvm");
    }
    pub fn mov_x0(&mut self, a: Abl) {
        self.regs.x[0] = self.reg_to_bus16(a.name(), true);
    }
    pub fn mov_x1(&mut self, a: Abl) {
        self.regs.x[1] = self.reg_to_bus16(a.name(), true);
    }
    pub fn mov_y1(&mut self, a: Abl) {
        self.regs.y[1] = self.reg_to_bus16(a.name(), true);
    }

    fn store_to_memory_imm8(&mut self, addr: MemImm8, value: u16) {
        let address = addr.unsigned16().wrapping_add(self.regs.page << 8);
        self.data_write(address, value);
    }
    fn store_to_memory_imm16(&mut self, addr: MemImm16, value: u16) {
        self.data_write(addr.unsigned16(), value);
    }
    fn store_to_memory_r7_imm16(&mut self, addr: MemR7Imm16, value: u16) {
        let address = addr.unsigned16().wrapping_add(self.regs.r[7]);
        self.data_write(address, value);
    }
    fn store_to_memory_r7_imm7s(&mut self, addr: MemR7Imm7s, value: u16) {
        let address = addr.signed16().wrapping_add(self.regs.r[7]);
        self.data_write(address, value);
    }

    pub fn mov_ablh_mem_imm8(&mut self, a: Ablh, b: MemImm8) {
        let value16 = self.reg_to_bus16(a.name(), true);
        self.store_to_memory_imm8(b, value16);
    }
    pub fn mov_axl_mem_imm16(&mut self, a: Axl, b: MemImm16) {
        let value16 = self.reg_to_bus16(a.name(), true);
        self.store_to_memory_imm16(b, value16);
    }
    pub fn mov_axl_mem_r7_imm16(&mut self, a: Axl, b: MemR7Imm16) {
        let value16 = self.reg_to_bus16(a.name(), true);
        self.store_to_memory_r7_imm16(b, value16);
    }
    pub fn mov_axl_mem_r7_imm7s(&mut self, a: Axl, b: MemR7Imm7s) {
        let value16 = self.reg_to_bus16(a.name(), true);
        self.store_to_memory_r7_imm7s(b, value16);
    }

    fn load_from_memory_imm8(&mut self, addr: MemImm8) -> u16 {
        let address = addr.unsigned16().wrapping_add(self.regs.page << 8);
        self.data_read(address)
    }
    fn load_from_memory_imm16(&mut self, addr: MemImm16) -> u16 {
        self.data_read(addr.unsigned16())
    }
    fn load_from_memory_r7_imm16(&mut self, addr: MemR7Imm16) -> u16 {
        let address = addr.unsigned16().wrapping_add(self.regs.r[7]);
        self.data_read(address)
    }
    fn load_from_memory_r7_imm7s(&mut self, addr: MemR7Imm7s) -> u16 {
        let address = addr.signed16().wrapping_add(self.regs.r[7]);
        self.data_read(address)
    }

    pub fn mov_mem_imm16_ax(&mut self, a: MemImm16, b: Ax) {
        let value = self.load_from_memory_imm16(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_mem_imm8_ab(&mut self, a: MemImm8, b: Ab) {
        let value = self.load_from_memory_imm8(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_mem_imm8_ablh(&mut self, a: MemImm8, b: Ablh) {
        let value = self.load_from_memory_imm8(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_eu(&mut self, a: MemImm8, b: Axh) {
        let value = self.load_from_memory_imm8(a);
        let mut acc = self.get_acc(b.name());
        acc &= 0xFFFF_FFFF_0000_0000;
        acc |= u64::from(value) << 16;
        self.set_acc_and_flag(b.name(), acc); // ?
    }
    pub fn mov_mem_imm8_rn_old(&mut self, a: MemImm8, b: RnOld) {
        let value = self.load_from_memory_imm8(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_sv_mem_imm8(&mut self, a: MemImm8) {
        self.regs.sv = self.load_from_memory_imm8(a);
    }
    pub fn mov_dvm_to(&mut self, _b: Ab) {
        self.unimplemented("mov_dvm_to");
    }
    pub fn mov_icr_to(&mut self, b: Ab) {
        let value = self.regs.get_icr();
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_imm16_bx(&mut self, a: Imm16, b: Bx) {
        self.reg_from_bus16(b.name(), a.unsigned16());
    }
    pub fn mov_imm16_register(&mut self, a: Imm16, b: Register) {
        self.reg_from_bus16(b.name(), a.unsigned16());
    }
    pub const fn mov_icr_imm5(&mut self, a: Imm5) {
        let mut value = self.regs.get_icr();
        value &= !0x1F;
        value |= a.unsigned16();
        self.regs.set_icr(value);
    }
    pub fn mov_imm8s_axh(&mut self, a: Imm8s, b: Axh) {
        self.reg_from_bus16(b.name(), a.signed16());
    }
    pub fn mov_imm8s_rn_old(&mut self, a: Imm8s, b: RnOld) {
        self.reg_from_bus16(b.name(), a.signed16());
    }
    pub const fn mov_sv_imm8s(&mut self, a: Imm8s) {
        self.regs.sv = a.signed16();
    }
    pub fn mov_imm8_axl(&mut self, a: Imm8, b: Axl) {
        self.reg_from_bus16(b.name(), a.unsigned16());
    }
    pub fn mov_mem_r7_imm16_ax(&mut self, a: MemR7Imm16, b: Ax) {
        let value = self.load_from_memory_r7_imm16(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_mem_r7_imm7s_ax(&mut self, a: MemR7Imm7s, b: Ax) {
        let value = self.load_from_memory_r7_imm7s(a);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_rn_step_zids_bx(&mut self, a: Rn, as_: StepZIDS, b: Bx) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = self.data_read(address);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_rn_step_zids_register(&mut self, a: Rn, as_: StepZIDS, b: Register) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = self.data_read(address);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_memsp_to(&mut self, b: Register) {
        let value = self.data_read(self.regs.sp);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_mixp_to_register(&mut self, b: Register) {
        self.reg_from_bus16(b.name(), self.regs.mixp);
    }
    pub fn mov_rn_old_mem_imm8(&mut self, a: RnOld, b: MemImm8) {
        let value = self.reg_to_bus16(a.name(), false);
        self.store_to_memory_imm8(b, value);
    }
    pub fn mov_icr_register(&mut self, a: Register) {
        let value = self.reg_to_bus16(a.name(), true);
        self.regs.set_icr(value);
    }
    pub fn mov_mixp(&mut self, a: Register) {
        self.regs.mixp = self.reg_to_bus16(a.name(), true);
    }
    pub fn mov_register_rn_step_zids(&mut self, a: Register, b: Rn, bs: StepZIDS) {
        // a = a0 or a1 is overrided
        let value = self.reg_to_bus16(a.name(), true);
        let address = self.rn_address_and_modify(usize::from(b.index()), bs.name(), false);
        self.data_write(address, value);
    }
    pub fn mov_register_bx(&mut self, a: Register, b: Bx) {
        let a_name = a.name();
        if a_name == RegName::p {
            let value = self.product_to_bus40(Px::new(0));
            self.sat_and_set_acc_and_flag(b.name(), value);
        } else if a_name == RegName::a0 || a_name == RegName::a1 {
            // Is there any difference from the mov(Ab, Ab) instruction?
            let value = self.get_acc(a_name);
            self.sat_and_set_acc_and_flag(b.name(), value);
        } else {
            let value = self.reg_to_bus16(a_name, true);
            self.reg_from_bus16(b.name(), value);
        }
    }
    pub fn mov_register_register(&mut self, a: Register, b: Register) {
        // a = a0 or a1 is overrided
        let a_name = a.name();
        if a_name == RegName::p {
            // b loses its typical meaning in this case
            let b_name = b.get_name_for_mov_from_p();
            let value = self.product_to_bus40(Px::new(0));
            self.sat_and_set_acc_and_flag(b_name, value);
        } else if a_name == RegName::pc {
            let b_name = b.name();
            if b_name == RegName::a0 || b_name == RegName::a1 {
                self.sat_and_set_acc_and_flag(b_name, u64::from(self.regs.pc));
            } else {
                self.reg_from_bus16(b_name, (self.regs.pc & 0xFFFF) as u16);
            }
        } else {
            let value = self.reg_to_bus16(a_name, true);
            self.reg_from_bus16(b.name(), value);
        }
    }
    pub fn mov_repc_to_ab(&mut self, b: Ab) {
        self.reg_from_bus16(b.name(), self.regs.repc);
    }
    pub fn mov_sv_to(&mut self, b: MemImm8) {
        self.store_to_memory_imm8(b, self.regs.sv);
    }
    pub fn mov_x0_to(&mut self, b: Ab) {
        self.reg_from_bus16(b.name(), self.regs.x[0]);
    }
    pub fn mov_x1_to(&mut self, b: Ab) {
        self.reg_from_bus16(b.name(), self.regs.x[1]);
    }
    pub fn mov_y1_to(&mut self, b: Ab) {
        self.reg_from_bus16(b.name(), self.regs.y[1]);
    }
    pub fn mov_imm16_ar_arp(&mut self, a: Imm16, b: ArArp) {
        self.reg_from_bus16(b.name(), a.unsigned16());
    }
    pub const fn mov_r6_imm16(&mut self, a: Imm16) {
        self.regs.r[6] = a.unsigned16();
    }
    pub const fn mov_repc_imm16(&mut self, a: Imm16) {
        self.regs.repc = a.unsigned16();
    }
    pub const fn mov_stepi0(&mut self, a: Imm16) {
        self.regs.stepi0 = a.unsigned16();
    }
    pub const fn mov_stepj0(&mut self, a: Imm16) {
        self.regs.stepj0 = a.unsigned16();
    }
    pub fn mov_imm16_stt_mod(&mut self, a: Imm16, b: SttMod) {
        self.reg_from_bus16(b.name(), a.unsigned16());
    }
    pub const fn mov_prpage_imm4(&mut self, a: Imm4) {
        self.regs.prpage = a.unsigned16();
    }

    pub fn mov_a0h_stepi0(&mut self) {
        self.regs.stepi0 = self.reg_to_bus16(RegName::a0h, true);
    }
    pub fn mov_a0h_stepj0(&mut self) {
        self.regs.stepj0 = self.reg_to_bus16(RegName::a0h, true);
    }
    pub fn mov_stepi0_a0h(&mut self) {
        self.reg_from_bus16(RegName::a0h, self.regs.stepi0);
    }
    pub fn mov_stepj0_a0h(&mut self) {
        self.reg_from_bus16(RegName::a0h, self.regs.stepj0);
    }

    pub fn mov_prpage_abl(&mut self, a: Abl) {
        self.regs.prpage = (self.get_acc(a.name()) & 0xF) as u16; // ?
    }
    pub fn mov_repc_abl(&mut self, a: Abl) {
        self.regs.repc = self.reg_to_bus16(a.name(), true);
    }
    pub fn mov_abl_ar_arp(&mut self, a: Abl, b: ArArp) {
        let value = self.reg_to_bus16(a.name(), true);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_abl_stt_mod(&mut self, a: Abl, b: SttMod) {
        let value = self.reg_to_bus16(a.name(), true);
        self.reg_from_bus16(b.name(), value);
    }

    pub fn mov_prpage_to(&mut self, b: Abl) {
        self.reg_from_bus16(b.name(), self.regs.prpage); // ?
    }
    pub fn mov_repc_to_abl(&mut self, b: Abl) {
        self.reg_from_bus16(b.name(), self.regs.repc);
    }
    pub fn mov_ar_arp_abl(&mut self, a: ArArp, b: Abl) {
        let value = self.reg_to_bus16(a.name(), false);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_stt_mod_abl(&mut self, a: SttMod, b: Abl) {
        let value = self.reg_to_bus16(a.name(), false);
        self.reg_from_bus16(b.name(), value);
    }

    /// `RnAddressAndModify(GetArRnUnit(a), GetArStep(as))`
    fn ar_address_and_modify(&mut self, a: impl ArIdx, as_: impl ArIdx) -> u16 {
        let unit = self.get_ar_rn_unit(a);
        let step = self.get_ar_step(as_);
        self.rn_address_and_modify(unit, step, false)
    }

    pub fn mov_repc_to_ar_rn1_ar_step1(&mut self, b: ArRn1, bs: ArStep1) {
        let address = self.ar_address_and_modify(b, bs);
        self.data_write(address, self.regs.repc);
    }
    pub fn mov_ar_arp_ar_rn1_ar_step1(&mut self, a: ArArp, b: ArRn1, bs: ArStep1) {
        let address = self.ar_address_and_modify(b, bs);
        let value = self.reg_to_bus16(a.name(), false);
        self.data_write(address, value);
    }
    pub fn mov_stt_mod_ar_rn1_ar_step1(&mut self, a: SttMod, b: ArRn1, bs: ArStep1) {
        let address = self.ar_address_and_modify(b, bs);
        let value = self.reg_to_bus16(a.name(), false);
        self.data_write(address, value);
    }

    pub fn mov_repc_ar_rn1_ar_step1(&mut self, a: ArRn1, as_: ArStep1) {
        let address = self.ar_address_and_modify(a, as_);
        self.regs.repc = self.data_read(address);
    }
    pub fn mov_ar_rn1_ar_step1_ar_arp(&mut self, a: ArRn1, as_: ArStep1, b: ArArp) {
        let address = self.ar_address_and_modify(a, as_);
        let value = self.data_read(address);
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_ar_rn1_ar_step1_stt_mod(&mut self, a: ArRn1, as_: ArStep1, b: SttMod) {
        let address = self.ar_address_and_modify(a, as_);
        let value = self.data_read(address);
        self.reg_from_bus16(b.name(), value);
    }

    pub fn mov_repc_to_mem_r7_imm16(&mut self, b: MemR7Imm16) {
        self.store_to_memory_r7_imm16(b, self.regs.repc);
    }
    pub fn mov_ar_arp_stt_mod_mem_r7_imm16(&mut self, a: ArArpSttMod, b: MemR7Imm16) {
        let value = self.reg_to_bus16(a.name(), false);
        self.store_to_memory_r7_imm16(b, value);
    }

    pub fn mov_repc_mem_r7_imm16(&mut self, a: MemR7Imm16) {
        self.regs.repc = self.load_from_memory_r7_imm16(a);
    }
    pub fn mov_mem_r7_imm16_ar_arp_stt_mod(&mut self, a: MemR7Imm16, b: ArArpSttMod) {
        let value = self.load_from_memory_r7_imm16(a);
        self.reg_from_bus16(b.name(), value);
    }

    pub fn mov_pc_ax(&mut self, a: Ax) {
        let value = self.get_acc(a.name());
        self.set_pc((value & 0xFFFF_FFFF) as u32);
    }
    pub fn mov_pc_bx(&mut self, a: Bx) {
        let value = self.get_acc(a.name());
        self.set_pc((value & 0xFFFF_FFFF) as u32);
    }

    pub fn mov_mixp_to_bx(&mut self, b: Bx) {
        self.reg_from_bus16(b.name(), self.regs.mixp);
    }
    pub const fn mov_mixp_r6(&mut self) {
        self.regs.r[6] = self.regs.mixp;
    }
    fn p0h(&mut self) -> u16 {
        ((self.product_to_bus40(Px::new(0)) >> 16) & 0xFFFF) as u16
    }
    pub fn mov_p0h_to_bx(&mut self, b: Bx) {
        let value = self.p0h();
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_p0h_r6(&mut self) {
        self.regs.r[6] = self.p0h();
    }
    pub fn mov_p0h_to_register(&mut self, b: Register) {
        let value = self.p0h();
        self.reg_from_bus16(b.name(), value);
    }
    pub fn mov_p0(&mut self, a: Ab) {
        let value = (self.get_and_sat_acc(a.name()) & 0xFFFF_FFFF) as u32;
        self.product_from_bus32(Px::new(0), value);
    }
    pub fn mov_p1_to(&mut self, b: Ab) {
        let value = self.product_to_bus40(Px::new(1));
        self.sat_and_set_acc_and_flag(b.name(), value);
    }

    /// The address pair (`RnAddressAndModify`, `OffsetAddress`) of an
    /// `ArRn2`/`ArStep2` or `ArRn1`/`ArStep1` operand.
    fn ar_address_pair(&mut self, a: impl ArIdx, as_: impl ArIdx) -> (u16, u16) {
        let unit = self.get_ar_rn_unit(a);
        let step = self.get_ar_step(as_);
        let offset = self.get_ar_offset(as_);
        let address = self.rn_address_and_modify(unit, step, false);
        let address2 = self.offset_address(unit, address, offset, false);
        (address, address2)
    }

    pub fn mov2_px_ar_rn2_ar_step2(&mut self, a: Px, b: ArRn2, bs: ArStep2) {
        let value = self.product_to_bus32_no_shift(a);
        let l = (value & 0xFFFF) as u16;
        let h = ((value >> 16) & 0xFFFF) as u16;
        let (address, address2) = self.ar_address_pair(b, bs);
        // NOTE: keep the write order exactly like this.
        self.data_write(address2, l);
        self.data_write(address, h);
    }
    pub fn mov2s(&mut self, a: Px, b: ArRn2, bs: ArStep2) {
        let value = self.product_to_bus40(a);
        let l = (value & 0xFFFF) as u16;
        let h = ((value >> 16) & 0xFFFF) as u16;
        let (address, address2) = self.ar_address_pair(b, bs);
        // NOTE: keep the write order exactly like this.
        self.data_write(address2, l);
        self.data_write(address, h);
    }
    pub fn mov2_ar_rn2_ar_step2_px(&mut self, a: ArRn2, as_: ArStep2, b: Px) {
        let (address, address2) = self.ar_address_pair(a, as_);
        let l = self.data_read(address2);
        let h = self.data_read(address);
        let value = (u32::from(h) << 16) | u32::from(l);
        self.product_from_bus32(b, value);
    }
    pub fn mova_ab_ar_rn2_ar_step2(&mut self, a: Ab, b: ArRn2, bs: ArStep2) {
        let value = self.get_and_sat_acc(a.name());
        let l = (value & 0xFFFF) as u16;
        let h = ((value >> 16) & 0xFFFF) as u16;
        let (address, address2) = self.ar_address_pair(b, bs);
        // NOTE: keep the write order exactly like this. The second one overrides the first one if
        // the offset is zero.
        self.data_write(address2, l);
        self.data_write(address, h);
    }
    pub fn mova_ar_rn2_ar_step2_ab(&mut self, a: ArRn2, as_: ArStep2, b: Ab) {
        let (address, address2) = self.ar_address_pair(a, as_);
        let l = self.data_read(address2);
        let h = self.data_read(address);
        let value = se((u64::from(h) << 16) | u64::from(l), 32);
        self.sat_and_set_acc_and_flag(b.name(), value);
    }

    pub fn mov_r6_to_bx(&mut self, b: Bx) {
        self.reg_from_bus16(b.name(), self.regs.r[6]);
    }
    pub const fn mov_r6_mixp(&mut self) {
        self.regs.mixp = self.regs.r[6];
    }
    pub fn mov_r6_to_register(&mut self, b: Register) {
        self.reg_from_bus16(b.name(), self.regs.r[6]);
    }
    pub fn mov_r6_register(&mut self, a: Register) {
        self.regs.r[6] = self.reg_to_bus16(a.name(), true);
    }
    pub fn mov_memsp_r6(&mut self) {
        self.regs.r[6] = self.data_read(self.regs.sp);
    }
    pub fn mov_r6_to_rn_step_zids(&mut self, b: Rn, bs: StepZIDS) {
        let value = self.regs.r[6];
        let address = self.rn_address_and_modify(usize::from(b.index()), bs.name(), false);
        self.data_write(address, value);
    }
    pub fn mov_r6_rn_step_zids(&mut self, a: Rn, as_: StepZIDS) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        self.regs.r[6] = self.data_read(address);
    }

    pub fn mov2_axh_m_y0_m(&mut self, a: Axh, b: ArRn2, bs: ArStep2) {
        let u = ((self.get_and_sat_acc_no_flag(a.name()) >> 16) & 0xFFFF) as u16;
        let v = self.regs.y[0];
        let (ua, va) = self.ar_address_pair(b, bs);
        // keep the order
        self.data_write(va, v);
        self.data_write(ua, u);
    }

    /// The address pair `i`, `j` of an `ArpRn`/`ArpStep` operand.
    fn arp_address_pair(&mut self, a: impl ArIdx, asi: impl ArIdx, asj: impl ArIdx) -> (u16, u16) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let i = self.rn_address_and_modify(ui, si, false);
        let j = self.rn_address_and_modify(uj, sj, false);
        (i, j)
    }

    pub fn mov2_ax_mij(&mut self, a: Ab, b: ArpRn1, bsi: ArpStep1, bsj: ArpStep1) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        let value = self.get_and_sat_acc_no_flag(a.name());
        self.data_write(i, ((value >> 16) & 0xFFFF) as u16);
        self.data_write(j, (value & 0xFFFF) as u16);
    }
    pub fn mov2_ax_mji(&mut self, a: Ab, b: ArpRn1, bsi: ArpStep1, bsj: ArpStep1) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        let value = self.get_and_sat_acc_no_flag(a.name());
        self.data_write(j, ((value >> 16) & 0xFFFF) as u16);
        self.data_write(i, (value & 0xFFFF) as u16);
    }
    pub fn mov2_mij_ax(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let ia = self.rn_address_and_modify(ui, si, false);
        let h = self.data_read(ia);
        let ja = self.rn_address_and_modify(uj, sj, false);
        let l = self.data_read(ja);
        let value = se((u64::from(h) << 16) | u64::from(l), 32);
        self.set_acc(b.name(), value);
    }
    pub fn mov2_mji_ax(&mut self, a: ArpRn1, asi: ArpStep1, asj: ArpStep1, b: Ab) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let ia = self.rn_address_and_modify(ui, si, false);
        let l = self.data_read(ia);
        let ja = self.rn_address_and_modify(uj, sj, false);
        let h = self.data_read(ja);
        let value = se((u64::from(h) << 16) | u64::from(l), 32);
        self.set_acc(b.name(), value);
    }
    pub fn mov2_abh_m(&mut self, ax: Abh, ay: Abh, b: ArRn1, bs: ArStep1) {
        let u = ((self.get_and_sat_acc_no_flag(ax.name()) >> 16) & 0xFFFF) as u16;
        let v = ((self.get_and_sat_acc_no_flag(ay.name()) >> 16) & 0xFFFF) as u16;
        let (ua, va) = self.ar_address_pair(b, bs);
        // keep the order
        self.data_write(va, v);
        self.data_write(ua, u);
    }
    /// `exchange_iaj` and its kin: `store` gets `a`'s high half, `a` gets
    /// what `load` holds (rounded when `round`).
    fn exchange_generic(&mut self, a: Axh, store: u16, load: u16, round: bool) {
        let value = self.get_and_sat_acc_no_flag(a.name());
        self.data_write(store, ((value >> 16) & 0xFFFF) as u16);
        let loaded = u64::from(self.data_read(load)) << 16;
        let value = se(if round { loaded | 0x8000 } else { loaded }, 32);
        self.set_acc(a.name(), value);
    }
    pub fn exchange_iaj(&mut self, a: Axh, b: ArpRn2, bsi: ArpStep2, bsj: ArpStep2) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        self.exchange_generic(a, j, i, false);
    }
    pub fn exchange_riaj(&mut self, a: Axh, b: ArpRn2, bsi: ArpStep2, bsj: ArpStep2) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        self.exchange_generic(a, j, i, true);
    }
    pub fn exchange_jai(&mut self, a: Axh, b: ArpRn2, bsi: ArpStep2, bsj: ArpStep2) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        self.exchange_generic(a, i, j, false);
    }
    pub fn exchange_rjai(&mut self, a: Axh, b: ArpRn2, bsi: ArpStep2, bsj: ArpStep2) {
        let (i, j) = self.arp_address_pair(b, bsi, bsj);
        self.exchange_generic(a, i, j, true);
    }

    fn shift_bus40(&mut self, mut value: u64, sv: u16, dest: RegName) {
        value &= 0xFF_FFFF_FFFF;
        let original_sign = value >> 39;
        if (sv >> 15) == 0 {
            // left shift
            if sv >= 40 {
                if self.regs.s == 0 {
                    self.regs.fv = u16::from(value != 0);
                    if self.regs.fv != 0 {
                        self.regs.fvl = 1;
                    }
                }
                value = 0;
                self.regs.fc0 = 0;
            } else {
                if self.regs.s == 0 {
                    self.regs.fv =
                        u16::from(se(value, 40) != se(value, 40_u32.wrapping_sub(u32::from(sv))));
                    if self.regs.fv != 0 {
                        self.regs.fvl = 1;
                    }
                }
                value = value.wrapping_shl(u32::from(sv));
                self.regs.fc0 = u16::from((value & (1_u64 << 40)) != 0);
            }
        } else {
            // right shift
            let nsv = (!sv).wrapping_add(1);
            if nsv >= 40 {
                if self.regs.s == 0 {
                    self.regs.fc0 = ((value >> 39) & 1) as u16;
                    value = if self.regs.fc0 != 0 { 0xFF_FFFF_FFFF } else { 0 };
                } else {
                    value = 0;
                    self.regs.fc0 = 0;
                }
            } else {
                let bit = 1_u64.wrapping_shl(u32::from(nsv.wrapping_sub(1)));
                self.regs.fc0 = u16::from((value & bit) != 0);
                value = value.wrapping_shr(u32::from(nsv));
                if self.regs.s == 0 {
                    value = se(value, 40_u32.wrapping_sub(u32::from(nsv)));
                }
            }

            if self.regs.s == 0 {
                self.regs.fv = 0;
            }
        }

        value = se(value, 40);
        self.set_acc_flag(value);
        if self.regs.s == 0 && self.regs.sata == 0 && (self.regs.fv != 0 || se(value, 32) != value)
        {
            self.regs.flm = 1;
            value = if original_sign == 1 { 0xFFFF_FFFF_8000_0000 } else { 0x7FFF_FFFF };
        }
        self.set_acc(dest, value);
    }

    pub fn movs_mem_imm8_ab(&mut self, a: MemImm8, b: Ab) {
        let value = se(u64::from(self.load_from_memory_imm8(a)), 16);
        let sv = self.regs.sv;
        self.shift_bus40(value, sv, b.name());
    }
    pub fn movs_rn_step_zids_ab(&mut self, a: Rn, as_: StepZIDS, b: Ab) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = se(u64::from(self.data_read(address)), 16);
        let sv = self.regs.sv;
        self.shift_bus40(value, sv, b.name());
    }
    pub fn movs_register_ab(&mut self, a: Register, b: Ab) {
        let value = se(u64::from(self.reg_to_bus16(a.name(), false)), 16);
        let sv = self.regs.sv;
        self.shift_bus40(value, sv, b.name());
    }
    pub fn movs_r6_to(&mut self, b: Ax) {
        let value = se(u64::from(self.regs.r[6]), 16);
        let sv = self.regs.sv;
        self.shift_bus40(value, sv, b.name());
    }
    pub fn movsi(&mut self, a: RnOld, b: Ab, s: Imm5s) {
        let value = se(u64::from(self.reg_to_bus16(a.name(), false)), 16);
        let sv = s.signed16();
        self.shift_bus40(value, sv, b.name());
    }

    pub fn movr_ar_rn2_ar_step2_abh(&mut self, a: ArRn2, as_: ArStep2, b: Abh) {
        let address = self.ar_address_and_modify(a, as_);
        let value16 = self.data_read(address);
        let value = se(u64::from(value16) << 16, 32);
        let result = self.add_sub_value(value, 0x8000, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    /// The 16-bit rounding `movr` does on a plain register: flag C is set
    /// according to bit 16 but flag V is always cleared.
    fn round16(&mut self, value16: u16) -> u64 {
        let result = u64::from(value16).wrapping_add(0x8000);
        self.regs.fc0 = (result >> 16) as u16;
        self.regs.fv = 0;
        result & 0xFFFF
    }

    pub fn movr_rn_step_zids_ax(&mut self, a: Rn, as_: StepZIDS, b: Ax) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value16 = self.data_read(address);
        // Do 16-bit arithmetic. Flag C is set according to bit 16 but Flag V is always cleared
        // Looks like a hardware bug to me
        let result = self.round16(value16);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn movr_register_ax(&mut self, a: Register, b: Ax) {
        let a_name = a.name();
        let result = if a_name == RegName::a0 || a_name == RegName::a1 {
            let value = self.get_acc(a_name);
            self.add_sub_value(value, 0x8000, false)
        } else if a_name == RegName::p {
            let value = self.product_to_bus40(Px::new(0));
            self.add_sub_value(value, 0x8000, false)
        } else {
            let value16 = self.reg_to_bus16(a_name, false);
            self.round16(value16)
        };
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn movr_bx_ax(&mut self, a: Bx, b: Ax) {
        let value = self.get_acc(a.name());
        let result = self.add_sub_value(value, 0x8000, false);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }
    pub fn movr_r6_to(&mut self, b: Ax) {
        let result = self.round16(self.regs.r[6]);
        self.sat_and_set_acc_and_flag(b.name(), result);
    }

    const fn exp_count(value: u64) -> u16 {
        let sign = (value >> 39) & 1;
        let mut bit: u16 = 38;
        let mut count: u16 = 0;
        loop {
            if ((value >> bit) & 1) != sign {
                break;
            }
            count = count.wrapping_add(1);
            if bit == 0 {
                break;
            }
            bit = bit.wrapping_sub(1);
        }
        count.wrapping_sub(8)
    }

    fn exp_store(&mut self, b: Ax) {
        self.set_acc(b.name(), se(u64::from(self.regs.sv), 16));
    }

    pub fn exp_bx(&mut self, a: Bx) {
        let value = self.get_acc(a.name());
        self.regs.sv = Self::exp_count(value);
    }
    pub fn exp_bx_ax(&mut self, a: Bx, b: Ax) {
        self.exp_bx(a);
        self.exp_store(b);
    }
    pub fn exp_rn_step_zids(&mut self, a: Rn, as_: StepZIDS) {
        let address = self.rn_address_and_modify(usize::from(a.index()), as_.name(), false);
        let value = se(u64::from(self.data_read(address)) << 16, 32);
        self.regs.sv = Self::exp_count(value);
    }
    pub fn exp_rn_step_zids_ax(&mut self, a: Rn, as_: StepZIDS, b: Ax) {
        self.exp_rn_step_zids(a, as_);
        self.exp_store(b);
    }
    pub fn exp_register(&mut self, a: Register) {
        let a_name = a.name();
        let value = if a_name == RegName::a0 || a_name == RegName::a1 {
            self.get_acc(a_name)
        } else {
            // RegName::p follows the usual rule
            se(u64::from(self.reg_to_bus16(a_name, false)) << 16, 32)
        };
        self.regs.sv = Self::exp_count(value);
    }
    pub fn exp_register_ax(&mut self, a: Register, b: Ax) {
        self.exp_register(a);
        self.exp_store(b);
    }
    pub fn exp_r6(&mut self) {
        let value = se(u64::from(self.reg_to_bus16(RegName::r6, false)) << 16, 32);
        self.regs.sv = Self::exp_count(value);
    }
    pub fn exp_r6_ax(&mut self, b: Ax) {
        self.exp_r6();
        self.exp_store(b);
    }

    pub fn lim(&mut self, a: Ax, b: Ax) {
        let value = self.get_acc(a.name());
        let value = self.saturate_acc(value);
        self.set_acc_and_flag(b.name(), value);
    }

    pub const fn vtrclr0(&mut self) {
        self.regs.vtr0 = 0;
    }
    pub const fn vtrclr1(&mut self) {
        self.regs.vtr1 = 0;
    }
    pub const fn vtrclr(&mut self) {
        self.regs.vtr0 = 0;
        self.regs.vtr1 = 0;
    }
    pub fn vtrmov0(&mut self, a: Axl) {
        self.sat_and_set_acc_and_flag(a.name(), u64::from(self.regs.vtr0));
    }
    pub fn vtrmov1(&mut self, a: Axl) {
        self.sat_and_set_acc_and_flag(a.name(), u64::from(self.regs.vtr1));
    }
    pub fn vtrmov(&mut self, a: Axl) {
        let value = (self.regs.vtr1 & 0xFF00) | (self.regs.vtr0 >> 8);
        self.sat_and_set_acc_and_flag(a.name(), u64::from(value));
    }
    pub const fn vtrshr(&mut self) {
        // TODO: This instruction has one cycle delay on vtr0, but not on vtr1
        self.regs.vtr0 = (self.regs.vtr0 >> 1) | (self.regs.fc0 << 15);
        self.regs.vtr1 = (self.regs.vtr1 >> 1) | (self.regs.fc1 << 15);
    }

    pub fn clrp0(&mut self) {
        self.product_from_bus32(Px::new(0), 0);
    }
    pub fn clrp1(&mut self) {
        self.product_from_bus32(Px::new(1), 0);
    }
    pub fn clrp(&mut self) {
        self.product_from_bus32(Px::new(0), 0);
        self.product_from_bus32(Px::new(1), 0);
    }

    /// `max_ge`, `max_gt`, `min_le`, `min_lt` against the counter
    /// accumulator (`from_r0` false) or against what `r0` points at.
    fn max_min_generic(&mut self, a: Ax, bs: StepZIDS, from_r0: bool, pass: fn(u64) -> bool) {
        let u = self.get_acc(a.name());
        let (v, r0) = if from_r0 {
            let r0 = self.rn_and_modify(0, bs.name(), false);
            let address = self.rn_address(0, r0);
            (se(u64::from(self.data_read(address)), 16), r0)
        } else {
            let v = self.get_acc(Self::counter_acc(a.name()));
            (v, self.rn_and_modify(0, bs.name(), false))
        };
        let d = v.wrapping_sub(u);
        if pass(d) {
            self.regs.fm = 1;
            self.regs.mixp = r0;
            self.set_acc(a.name(), v);
        } else {
            self.regs.fm = 0;
        }
    }
    const fn ge(d: u64) -> bool {
        ((d >> 63) & 1) == 0
    }
    const fn gt(d: u64) -> bool {
        ((d >> 63) & 1) == 0 && d != 0
    }
    const fn le(d: u64) -> bool {
        ((d >> 63) & 1) == 1 || d == 0
    }
    const fn lt(d: u64) -> bool {
        ((d >> 63) & 1) == 1
    }

    pub fn max_ge(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, false, Self::ge);
    }
    pub fn max_gt(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, false, Self::gt);
    }
    pub fn min_le(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, false, Self::le);
    }
    pub fn min_lt(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, false, Self::lt);
    }

    pub fn max_ge_r0(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, true, Self::ge);
    }
    pub fn max_gt_r0(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, true, Self::gt);
    }
    pub fn min_le_r0(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, true, Self::le);
    }
    pub fn min_lt_r0(&mut self, a: Ax, bs: StepZIDS) {
        self.max_min_generic(a, bs, true, Self::lt);
    }

    pub fn divs(&mut self, a: MemImm8, b: Ax) {
        let da = self.load_from_memory_imm8(a);
        let db = self.get_acc(b.name());
        let value = db.wrapping_sub(u64::from(da) << 15);
        if (value >> 63) != 0 {
            self.set_acc_and_flag(b.name(), se(db << 1, 40));
        } else {
            self.set_acc_and_flag(b.name(), se((value << 1).wrapping_add(1), 40));
        }
    }

    pub fn sqr_sqr_add3_ab_ab(&mut self, a: Ab, b: Ab) {
        let value = self.get_acc(a.name());
        self.app(b, SumBase::Acc, false, false, false, false);
        self.regs.x[0] = ((value >> 16) & 0xFFFF) as u16;
        self.regs.y[0] = self.regs.x[0];
        self.regs.x[1] = (value & 0xFFFF) as u16;
        self.regs.y[1] = self.regs.x[1];
        self.do_multiplication(0, true, true);
        self.do_multiplication(1, true, true);
    }

    pub fn sqr_sqr_add3_ar_rn2_ar_step2_ab(&mut self, a: ArRn2, as_: ArStep2, b: Ab) {
        self.app(b, SumBase::Acc, false, false, false, false);
        let (address0, address1) = self.ar_address_pair(a, as_);
        self.regs.x[0] = self.data_read(address0);
        self.regs.y[0] = self.regs.x[0];
        self.regs.x[1] = self.data_read(address1);
        self.regs.y[1] = self.regs.x[1];
        self.do_multiplication(0, true, true);
        self.do_multiplication(1, true, true);
    }
    pub fn sqr_mpysu_add3a(&mut self, a: Ab, b: Ab) {
        let value = self.get_acc(a.name());
        self.app(b, SumBase::Acc, false, false, false, true);
        let h = ((value >> 16) & 0xFFFF) as u16;
        self.regs.x[0] = h;
        self.regs.y[0] = h;
        self.regs.y[1] = h;
        self.regs.x[1] = (value & 0xFFFF) as u16;
        self.do_multiplication(0, true, true);
        self.do_multiplication(1, false, true);
    }

    fn cmp_generic(&mut self, va: u64, vb: u64) {
        let result = self.add_sub_value(vb, va, true);
        self.set_acc_flag(result);
    }
    pub fn cmp_ax_bx(&mut self, a: Ax, b: Bx) {
        let (va, vb) = (self.get_acc(a.name()), self.get_acc(b.name()));
        self.cmp_generic(va, vb);
    }
    pub fn cmp_b0_b1(&mut self) {
        let (va, vb) = (self.get_acc(RegName::b0), self.get_acc(RegName::b1));
        self.cmp_generic(va, vb);
    }
    pub fn cmp_b1_b0(&mut self) {
        let (va, vb) = (self.get_acc(RegName::b1), self.get_acc(RegName::b0));
        self.cmp_generic(va, vb);
    }
    pub fn cmp_bx_ax(&mut self, a: Bx, b: Ax) {
        let (va, vb) = (self.get_acc(a.name()), self.get_acc(b.name()));
        self.cmp_generic(va, vb);
    }
    pub fn cmp_p1_to(&mut self, b: Ax) {
        let va = self.product_to_bus40(Px::new(1));
        let vb = self.get_acc(b.name());
        self.cmp_generic(va, vb);
    }

    fn min_max_vtr(&mut self, a: RegName, b: RegName, min: bool) {
        let u = self.get_acc(a);
        let v = self.get_acc(b);
        let uh = se(u >> 16, 24);
        let ul = se(u & 0xFFFF, 16);
        let vh = se(v >> 16, 24);
        let vl = se(v & 0xFFFF, 16);
        let wh = if min { uh.wrapping_sub(vh) } else { vh.wrapping_sub(uh) };
        let wl = if min { ul.wrapping_sub(vl) } else { vl.wrapping_sub(ul) };

        self.regs.fc0 = u16::from((wh >> 63) == 0);
        self.regs.fc1 = u16::from((wl >> 63) == 0);

        let wh = if self.regs.fc0 != 0 { vh } else { uh };
        let wl = if self.regs.fc1 != 0 { vl } else { ul };

        let w = (wh << 16) | (wl & 0xFFFF);
        self.set_acc(a, w);
        self.vtrshr();
    }

    pub fn max2_vtr_ax(&mut self, a: Ax) {
        self.min_max_vtr(a.name(), Self::counter_acc(a.name()), false);
    }
    pub fn min2_vtr_ax(&mut self, a: Ax) {
        self.min_max_vtr(a.name(), Self::counter_acc(a.name()), true);
    }
    pub fn max2_vtr_ax_bx(&mut self, a: Ax, b: Bx) {
        self.min_max_vtr(a.name(), b.name(), false);
    }
    pub fn min2_vtr_ax_bx(&mut self, a: Ax, b: Bx) {
        self.min_max_vtr(a.name(), b.name(), true);
    }

    /// `max2_vtr_movl` and its kin: after the min/max, one half of the
    /// counter accumulator goes to memory.
    fn min_max_vtr_mov(
        &mut self,
        a: RegName,
        b: RegName,
        min: bool,
        high: bool,
        c: ArRn1,
        cs: ArStep1,
    ) {
        self.min_max_vtr(a, b, min);
        let value = self.get_and_sat_acc_no_flag(Self::counter_acc(a));
        let address = self.ar_address_and_modify(c, cs);
        let value16 = (if high { (value >> 16) & 0xFFFF } else { value & 0xFFFF }) as u16;
        self.data_write(address, value16);
    }
    pub fn max2_vtr_movl_ax_bx_ar_rn1_ar_step1(&mut self, a: Ax, b: Bx, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), false, false, c, cs);
    }
    pub fn max2_vtr_movl_bx_ax_ar_rn1_ar_step1(&mut self, a: Bx, b: Ax, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), false, false, c, cs);
    }
    pub fn max2_vtr_movh_ax_bx_ar_rn1_ar_step1(&mut self, a: Ax, b: Bx, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), false, true, c, cs);
    }
    pub fn max2_vtr_movh_bx_ax_ar_rn1_ar_step1(&mut self, a: Bx, b: Ax, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), false, true, c, cs);
    }
    pub fn min2_vtr_movl_ax_bx_ar_rn1_ar_step1(&mut self, a: Ax, b: Bx, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), true, false, c, cs);
    }
    pub fn min2_vtr_movl_bx_ax_ar_rn1_ar_step1(&mut self, a: Bx, b: Ax, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), true, false, c, cs);
    }
    pub fn min2_vtr_movh_ax_bx_ar_rn1_ar_step1(&mut self, a: Ax, b: Bx, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), true, true, c, cs);
    }
    pub fn min2_vtr_movh_bx_ax_ar_rn1_ar_step1(&mut self, a: Bx, b: Ax, c: ArRn1, cs: ArStep1) {
        self.min_max_vtr_mov(a.name(), b.name(), true, true, c, cs);
    }

    /// `max2_vtr_movij` and its kin: after the min/max, the counter
    /// accumulator goes to memory, its high half at `i` (`ij`) or at `j`.
    fn min_max_vtr_mov_arp(
        &mut self,
        a: Ax,
        b: Bx,
        min: bool,
        high_at_i: bool,
        c: ArpRn1,
        csi: ArpStep1,
        csj: ArpStep1,
    ) {
        self.min_max_vtr(a.name(), b.name(), min);
        let value = self.get_and_sat_acc_no_flag(Self::counter_acc(a.name()));
        let h = ((value >> 16) & 0xFFFF) as u16;
        let l = (value & 0xFFFF) as u16;
        let (i, j) = self.arp_address_pair(c, csi, csj);
        if high_at_i {
            self.data_write(i, h);
            self.data_write(j, l);
        } else {
            self.data_write(i, l);
            self.data_write(j, h);
        }
    }
    pub fn max2_vtr_movij(&mut self, a: Ax, b: Bx, c: ArpRn1, csi: ArpStep1, csj: ArpStep1) {
        self.min_max_vtr_mov_arp(a, b, false, true, c, csi, csj);
    }
    pub fn max2_vtr_movji(&mut self, a: Ax, b: Bx, c: ArpRn1, csi: ArpStep1, csj: ArpStep1) {
        self.min_max_vtr_mov_arp(a, b, false, false, c, csi, csj);
    }
    pub fn min2_vtr_movij(&mut self, a: Ax, b: Bx, c: ArpRn1, csi: ArpStep1, csj: ArpStep1) {
        self.min_max_vtr_mov_arp(a, b, true, true, c, csi, csj);
    }
    pub fn min2_vtr_movji(&mut self, a: Ax, b: Bx, c: ArpRn1, csi: ArpStep1, csj: ArpStep1) {
        self.min_max_vtr_mov_arp(a, b, true, false, c, csi, csj);
    }

    pub fn mov_sv_app_ar_rn1_ar_step1_bx(
        &mut self,
        a: ArRn1,
        as_: ArStep1,
        b: Bx,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        let address = self.ar_address_and_modify(a, as_);
        self.regs.sv = self.data_read(address);
        self.product_sum(base, b.name(), sub_p0, p0_align, sub_p1, p1_align);
    }

    pub fn mov_sv_app_ar_rn1_ar_step1_alt_bx(
        &mut self,
        a: ArRn1,
        as_: ArStep1Alt,
        b: Bx,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        let address = self.ar_address_and_modify(a, as_);
        self.regs.sv = self.data_read(address);
        self.product_sum(base, b.name(), sub_p0, p0_align, sub_p1, p1_align);
    }

    fn codebook_search(&mut self, u: u16, v: u16, r: u16, c: CbsCond) {
        let diff =
            self.product_to_bus40(Px::new(0)).wrapping_sub(self.product_to_bus40(Px::new(1)));
        let cond = match c.name() {
            CbsCondValue::Ge => (diff >> 63) == 0,
            CbsCondValue::Gt => (diff >> 63) == 0 && diff != 0,
            #[expect(unreachable_patterns, reason = "the original's default case")]
            _ => {
                self.unimplemented("cbs condition");
                false
            }
        };
        if cond {
            self.regs.x[1] = self.regs.p0h_cbs;
            self.regs.x[0] = self.regs.y[1];
            self.regs.mixp = r;
        }
        self.regs.y[0] = u;
        let x0 = std::mem::replace(&mut self.regs.x[0], self.regs.y[0]);
        self.do_multiplication(0, true, true);
        self.regs.p0h_cbs = ((self.product_to_bus40(Px::new(0)) >> 16) & 0xFFFF) as u16;
        self.regs.y[0] = self.regs.p0h_cbs;
        self.regs.x[0] = x0;
        self.regs.y[1] = v;
        self.do_multiplication(0, true, true);
        self.do_multiplication(1, true, true);
    }

    pub fn cbs_axh_cbs_cond(&mut self, a: Axh, c: CbsCond) {
        let u = ((self.get_acc(a.name()) >> 16) & 0xFFFF) as u16;
        let v = ((self.get_acc(Self::counter_acc(a.name())) >> 16) & 0xFFFF) as u16;
        let r = self.regs.r[0];
        self.codebook_search(u, v, r, c);
    }
    pub fn cbs_axh_bxh_cbs_cond(&mut self, a: Axh, b: Bxh, c: CbsCond) {
        let u = ((self.get_acc(a.name()) >> 16) & 0xFFFF) as u16;
        let v = ((self.get_acc(b.name()) >> 16) & 0xFFFF) as u16;
        let r = self.regs.r[0];
        self.codebook_search(u, v, r, c);
    }
    pub fn cbs_arp_rn1_arp_step1_arp_step1_cbs_cond(
        &mut self,
        a: ArpRn1,
        asi: ArpStep1,
        asj: ArpStep1,
        c: CbsCond,
    ) {
        let (ui, uj) = self.get_arp_rn_unit(a);
        let (si, sj) = self.get_arp_step(asi, asj);
        let aip = self.rn_and_modify(ui, si, false);
        let ai = self.rn_address(ui, aip);
        let aj = self.rn_address_and_modify(uj, sj, false);
        let u = self.data_read(ai);
        let v = self.data_read(aj);
        let r = aip;
        self.codebook_search(u, v, r, c);
    }

    pub fn mma(
        &mut self,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        self.regs.x.swap(0, 1);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    /// `mma<ArpRnX, ArpStepX>`
    fn mma_arp(
        &mut self,
        xy: impl ArIdx,
        i: impl ArIdx,
        j: impl ArIdx,
        dmodi: bool,
        dmodj: bool,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        let (ui, uj) = self.get_arp_rn_unit(xy);
        let (si, sj) = self.get_arp_step(i, j);
        let (oi, oj) = self.get_arp_offset(i, j);
        let x = self.rn_address_and_modify(ui, si, dmodi);
        let y = self.rn_address_and_modify(uj, sj, dmodj);
        self.regs.x[0] = self.data_read(x);
        self.regs.y[0] = self.data_read(y);
        let xo = self.offset_address(ui, x, oi, dmodi);
        self.regs.x[1] = self.data_read(xo);
        let yo = self.offset_address(uj, y, oj, dmodj);
        self.regs.y[1] = self.data_read(yo);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }
    pub fn mma_arp_rn1_arp_step1_arp_step1(
        &mut self,
        xy: ArpRn1,
        i: ArpStep1,
        j: ArpStep1,
        dmodi: bool,
        dmodj: bool,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.mma_arp(
            xy, i, j, dmodi, dmodj, a, x0_sign, y0_sign, x1_sign, y1_sign, base, sub_p0, p0_align,
            sub_p1, p1_align,
        );
    }
    pub fn mma_arp_rn2_arp_step2_arp_step2(
        &mut self,
        xy: ArpRn2,
        i: ArpStep2,
        j: ArpStep2,
        dmodi: bool,
        dmodj: bool,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.mma_arp(
            xy, i, j, dmodi, dmodj, a, x0_sign, y0_sign, x1_sign, y1_sign, base, sub_p0, p0_align,
            sub_p1, p1_align,
        );
    }

    pub fn mma_mx_xy(
        &mut self,
        y: ArRn1,
        ys: ArStep1,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        self.regs.x.swap(0, 1);
        let address = self.ar_address_and_modify(y, ys);
        self.regs.y[0] = self.data_read(address);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    pub fn mma_xy_mx(
        &mut self,
        y: ArRn1,
        ys: ArStep1,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        self.regs.x.swap(0, 1);
        let address = self.ar_address_and_modify(y, ys);
        self.regs.y[1] = self.data_read(address);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    pub fn mma_my_my(
        &mut self,
        x: ArRn1,
        xs: ArStep1,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        let (address, address2) = self.ar_address_pair(x, xs);
        self.regs.x[0] = self.data_read(address);
        self.regs.x[1] = self.data_read(address2);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    pub fn mma_mov_axh_bxh_ar_rn1_ar_step1(
        &mut self,
        u: Axh,
        v: Bxh,
        w: ArRn1,
        ws: ArStep1,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        let (address, address2) = self.ar_address_pair(w, ws);
        let u_value = ((self.get_and_sat_acc_no_flag(u.name()) >> 16) & 0xFFFF) as u16;
        let v_value = ((self.get_and_sat_acc_no_flag(v.name()) >> 16) & 0xFFFF) as u16;
        // keep the order like this
        self.data_write(address2, v_value);
        self.data_write(address, u_value);
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        self.regs.x.swap(0, 1);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    pub fn mma_mov_ar_rn2_ar_step1(
        &mut self,
        w: ArRn2,
        ws: ArStep1,
        a: RegName,
        x0_sign: bool,
        y0_sign: bool,
        x1_sign: bool,
        y1_sign: bool,
        base: SumBase,
        sub_p0: bool,
        p0_align: bool,
        sub_p1: bool,
        p1_align: bool,
    ) {
        let (address, address2) = self.ar_address_pair(w, ws);
        let u_value = ((self.get_and_sat_acc_no_flag(a) >> 16) & 0xFFFF) as u16;
        let v_value = ((self.get_and_sat_acc_no_flag(Self::counter_acc(a)) >> 16) & 0xFFFF) as u16;
        // keep the order like this
        self.data_write(address2, v_value);
        self.data_write(address, u_value);
        self.product_sum(base, a, sub_p0, p0_align, sub_p1, p1_align);
        self.regs.x.swap(0, 1);
        self.do_multiplication(0, x0_sign, y0_sign);
        self.do_multiplication(1, x1_sign, y1_sign);
    }

    pub fn addhp(&mut self, a: ArRn2, as_: ArStep2, b: Px, c: Ax) {
        let address = self.ar_address_and_modify(a, as_);
        let value = se((u64::from(self.data_read(address)) << 16) | 0x8000, 32);
        let p = self.product_to_bus40(b);
        let result = self.add_sub_value(value, p, false);
        self.sat_and_set_acc_and_flag(c.name(), result);
    }

    pub const fn mov_ext0(&mut self, a: Imm8s) {
        self.regs.ext[0] = a.signed16();
    }
    pub const fn mov_ext1(&mut self, a: Imm8s) {
        self.regs.ext[1] = a.signed16();
    }
    pub const fn mov_ext2(&mut self, a: Imm8s) {
        self.regs.ext[2] = a.signed16();
    }
    pub const fn mov_ext3(&mut self, a: Imm8s) {
        self.regs.ext[3] = a.signed16();
    }

    // ---- Helpers

    fn get_acc(&self, name: RegName) -> u64 {
        use RegName as R;
        match name {
            R::a0 | R::a0h | R::a0l | R::a0e => self.regs.a[0],
            R::a1 | R::a1h | R::a1l | R::a1e => self.regs.a[1],
            R::b0 | R::b0h | R::b0l | R::b0e => self.regs.b[0],
            R::b1 | R::b1h | R::b1l | R::b1e => self.regs.b[1],
            _ => {
                self.unimplemented("GetAcc on a non-accumulator");
                0
            }
        }
    }

    const fn saturate_acc_no_flag(value: u64) -> u64 {
        if value != se(value, 32) {
            if (value >> 39) != 0 {
                return 0xFFFF_FFFF_8000_0000;
            }
            return 0x0000_0000_7FFF_FFFF;
        }
        value
    }

    const fn saturate_acc(&mut self, value: u64) -> u64 {
        if value != se(value, 32) {
            self.regs.flm = 1;
            if (value >> 39) != 0 {
                return 0xFFFF_FFFF_8000_0000;
            }
            return 0x0000_0000_7FFF_FFFF;
        }
        // note: flm doesn't change value otherwise
        value
    }

    fn get_and_sat_acc(&mut self, name: RegName) -> u64 {
        let value = self.get_acc(name);
        if self.regs.sat == 0 {
            return self.saturate_acc(value);
        }
        value
    }

    fn get_and_sat_acc_no_flag(&self, name: RegName) -> u64 {
        let value = self.get_acc(name);
        if self.regs.sat == 0 {
            return Self::saturate_acc_no_flag(value);
        }
        value
    }

    fn reg_to_bus16(&mut self, reg: RegName, enable_sat_for_mov: bool) -> u16 {
        use RegName as R;
        match reg {
            // get aXl, but unlike using RegName::aXl, this does never saturate.
            // This only happen to insturctions using "Register" operand,
            // and doesn't apply to all instructions. Need test and special check.
            R::a0 | R::a1 | R::b0 | R::b1 => (self.get_acc(reg) & 0xFFFF) as u16,
            R::a0l | R::a1l | R::b0l | R::b1l => {
                if enable_sat_for_mov {
                    return (self.get_and_sat_acc(reg) & 0xFFFF) as u16;
                }
                (self.get_acc(reg) & 0xFFFF) as u16
            }
            R::a0h | R::a1h | R::b0h | R::b1h => {
                if enable_sat_for_mov {
                    return ((self.get_and_sat_acc(reg) >> 16) & 0xFFFF) as u16;
                }
                ((self.get_acc(reg) >> 16) & 0xFFFF) as u16
            }

            R::r0 => self.regs.r[0],
            R::r1 => self.regs.r[1],
            R::r2 => self.regs.r[2],
            R::r3 => self.regs.r[3],
            R::r4 => self.regs.r[4],
            R::r5 => self.regs.r[5],
            R::r6 => self.regs.r[6],
            R::r7 => self.regs.r[7],

            R::y0 => self.regs.y[0],
            // This only happen to insturctions using "Register" operand,
            // and doesn't apply to all instructions. Need test and special check.
            R::p => ((self.product_to_bus40(Px::new(0)) >> 16) & 0xFFFF) as u16,

            R::sp => self.regs.sp,
            R::sv => self.regs.sv,
            R::lc => *self.regs.lc(),

            R::ar0 => self.regs.get_ar(0),
            R::ar1 => self.regs.get_ar(1),

            R::arp0 => self.regs.get_arp(0),
            R::arp1 => self.regs.get_arp(1),
            R::arp2 => self.regs.get_arp(2),
            R::arp3 => self.regs.get_arp(3),

            R::ext0 => self.regs.ext[0],
            R::ext1 => self.regs.ext[1],
            R::ext2 => self.regs.ext[2],
            R::ext3 => self.regs.ext[3],

            R::stt0 => self.regs.get_stt0(),
            R::stt1 => self.regs.get_stt1(),
            R::stt2 => self.regs.get_stt2(),

            R::st0 => self.regs.get_st0(),
            R::st1 => self.regs.get_st1(),
            R::st2 => self.regs.get_st2(),

            R::cfgi => self.regs.get_cfgi(),
            R::cfgj => self.regs.get_cfgj(),

            R::mod0 => self.regs.get_mod0(),
            R::mod1 => self.regs.get_mod1(),
            R::mod2 => self.regs.get_mod2(),
            R::mod3 => self.regs.get_mod3(),
            _ => {
                self.unimplemented("RegToBus16 on an unreadable register");
                0
            }
        }
    }

    const fn set_acc_flag(&mut self, value: u64) {
        self.regs.fz = (value == 0) as u16;
        self.regs.fm = ((value >> 39) != 0) as u16;
        self.regs.fe = (value != se(value, 32)) as u16;
        let bit31 = (value >> 31) & 1;
        let bit30 = (value >> 30) & 1;
        self.regs.fn_ = (self.regs.fz != 0 || (self.regs.fe == 0 && (bit31 ^ bit30) != 0)) as u16;
    }

    fn set_acc(&mut self, name: RegName, value: u64) {
        use RegName as R;
        match name {
            R::a0 | R::a0h | R::a0l | R::a0e => self.regs.a[0] = value,
            R::a1 | R::a1h | R::a1l | R::a1e => self.regs.a[1] = value,
            R::b0 | R::b0h | R::b0l | R::b0e => self.regs.b[0] = value,
            R::b1 | R::b1h | R::b1l | R::b1e => self.regs.b[1] = value,
            _ => self.unimplemented("SetAcc on a non-accumulator"),
        }
    }

    fn sat_and_set_acc_and_flag(&mut self, name: RegName, mut value: u64) {
        self.set_acc_flag(value);
        if self.regs.sata == 0 {
            value = self.saturate_acc(value);
        }
        self.set_acc(name, value);
    }

    fn set_acc_and_flag(&mut self, name: RegName, value: u64) {
        self.set_acc_flag(value);
        self.set_acc(name, value);
    }

    fn reg_from_bus16(&mut self, reg: RegName, value: u16) {
        use RegName as R;
        match reg {
            R::a0 | R::a1 | R::b0 | R::b1 => {
                self.sat_and_set_acc_and_flag(reg, se(u64::from(value), 16));
            }
            R::a0l | R::a1l | R::b0l | R::b1l => {
                self.sat_and_set_acc_and_flag(reg, u64::from(value));
            }
            R::a0h | R::a1h | R::b0h | R::b1h => {
                self.sat_and_set_acc_and_flag(reg, se(u64::from(value) << 16, 32));
            }

            R::r0 => self.regs.r[0] = value,
            R::r1 => self.regs.r[1] = value,
            R::r2 => self.regs.r[2] = value,
            R::r3 => self.regs.r[3] = value,
            R::r4 => self.regs.r[4] = value,
            R::r5 => self.regs.r[5] = value,
            R::r6 => self.regs.r[6] = value,
            R::r7 => self.regs.r[7] = value,

            R::y0 => self.regs.y[0] = value,
            R::p => {
                // p0h
                self.regs.pe[0] = u16::from(value > 0x7FFF);
                self.regs.p[0] = (self.regs.p[0] & 0xFFFF) | (u32::from(value) << 16);
            }

            R::sp => self.regs.sp = value,
            R::sv => self.regs.sv = value,
            R::lc => *self.regs.lc() = value,

            R::ar0 => self.regs.set_ar(0, value),
            R::ar1 => self.regs.set_ar(1, value),

            R::arp0 => self.regs.set_arp(0, value),
            R::arp1 => self.regs.set_arp(1, value),
            R::arp2 => self.regs.set_arp(2, value),
            R::arp3 => self.regs.set_arp(3, value),

            R::ext0 => self.regs.ext[0] = value,
            R::ext1 => self.regs.ext[1] = value,
            R::ext2 => self.regs.ext[2] = value,
            R::ext3 => self.regs.ext[3] = value,

            R::stt0 => self.regs.set_stt0(value),
            R::stt1 => self.regs.set_stt1(value),
            R::stt2 => self.regs.set_stt2(value),

            R::st0 => self.regs.set_st0(value),
            R::st1 => self.regs.set_st1(value),
            R::st2 => self.regs.set_st2(value),

            R::cfgi => self.regs.set_cfgi(value),
            R::cfgj => self.regs.set_cfgj(value),

            R::mod0 => self.regs.set_mod0(value),
            R::mod1 => self.regs.set_mod1(value),
            R::mod2 => self.regs.set_mod2(value),
            R::mod3 => self.regs.set_mod3(value),
            _ => self.unimplemented("RegFromBus16 on an unwritable register"),
        }
    }

    /// `GetArRnUnit`: `ArRn1` or `ArRn2`.
    fn get_ar_rn_unit(&self, arrn: impl ArIdx) -> usize {
        usize::from(self.regs.arrn[usize::from(arrn.index())])
    }

    /// `GetArpRnUnit`: `ArpRn1` or `ArpRn2`.
    fn get_arp_rn_unit(&self, arprn: impl ArIdx) -> (usize, usize) {
        let index = usize::from(arprn.index());
        (usize::from(self.regs.arprni[index]), usize::from(self.regs.arprnj[index]).wrapping_add(4))
    }

    const fn convert_ar_step(arvalue: u16) -> StepValue {
        match arvalue & 7 {
            0 => StepValue::Zero,
            1 => StepValue::Increase,
            2 => StepValue::Decrease,
            3 => StepValue::PlusStep,
            4 => StepValue::Increase2Mode1,
            5 => StepValue::Decrease2Mode1,
            6 => StepValue::Increase2Mode2,
            _ => StepValue::Decrease2Mode2,
        }
    }

    /// `GetArStep`: `ArStep1`, `ArStep1Alt` or `ArStep2`.
    fn get_ar_step(&self, arstep: impl ArIdx) -> StepValue {
        Self::convert_ar_step(self.regs.arstep[usize::from(arstep.index())])
    }

    /// `GetArpStep`: `ArpStep1` or `ArpStep2`.
    fn get_arp_step(&self, arpstepi: impl ArIdx, arpstepj: impl ArIdx) -> (StepValue, StepValue) {
        (
            Self::convert_ar_step(self.regs.arpstepi[usize::from(arpstepi.index())]),
            Self::convert_ar_step(self.regs.arpstepj[usize::from(arpstepj.index())]),
        )
    }

    /// `GetArOffset`: `ArStep1` or `ArStep2`.
    fn get_ar_offset(&self, arstep: impl ArIdx) -> OffsetValue {
        OffsetValue::from_u16(self.regs.aroffset[usize::from(arstep.index())])
    }

    /// `GetArpOffset`: `ArpStep1` or `ArpStep2`.
    fn get_arp_offset(
        &self,
        arpstepi: impl ArIdx,
        arpstepj: impl ArIdx,
    ) -> (OffsetValue, OffsetValue) {
        (
            OffsetValue::from_u16(self.regs.arpoffseti[usize::from(arpstepi.index())]),
            OffsetValue::from_u16(self.regs.arpoffsetj[usize::from(arpstepj.index())]),
        )
    }

    const fn rn_address(&self, unit: usize, value: u16) -> u16 {
        let mut ret = value;
        if self.regs.br[unit] != 0 && self.regs.m[unit] == 0 {
            ret = bit_reverse(ret);
        }
        ret
    }

    fn rn_address_and_modify(&mut self, unit: usize, step: StepValue, dmod: bool) -> u16 {
        let value = self.rn_and_modify(unit, step, dmod);
        self.rn_address(unit, value)
    }

    const fn offset_address(
        &self,
        unit: usize,
        address: u16,
        offset: OffsetValue,
        dmod: bool,
    ) -> u16 {
        if matches!(offset, OffsetValue::Zero) {
            return address;
        }
        if matches!(offset, OffsetValue::MinusOneDmod) {
            return address.wrapping_sub(1);
        }
        let emod = self.regs.m[unit] != 0 && self.regs.br[unit] == 0 && !dmod;
        let mod_ = if unit < 4 { self.regs.modi } else { self.regs.modj };
        let mut mask: u16 = 1; // mod = 0 still have one bit mask
        let mut i = 0_u32;
        while i < 9 {
            mask |= mod_ >> i;
            i = i.wrapping_add(1);
        }
        if matches!(offset, OffsetValue::PlusOne) {
            if !emod {
                return address.wrapping_add(1);
            }
            if (address & mask) == mod_ {
                return address & !mask;
            }
            address.wrapping_add(1)
        } else {
            // OffsetValue::MinusOne
            if !emod {
                return address.wrapping_sub(1);
            }
            // TODO: sometimes this would return two addresses,
            // neither of which is the original Rn value.
            // This only happens for memory writing, but not for memory reading.
            // Might be some undefined behaviour.
            if (address & mask) == 0 {
                return address | mod_;
            }
            address.wrapping_sub(1)
        }
    }

    const fn step_address(
        &self,
        unit: usize,
        mut address: u16,
        step: StepValue,
        dmod: bool,
    ) -> u16 {
        let regs = &self.regs;
        let legacy = regs.cmd != 0;
        let mut step2_mode1 = false;
        let mut step2_mode2 = false;
        let mut s: u16 = match step {
            StepValue::Zero => 0,
            StepValue::Increase => 1,
            StepValue::Decrease => 0xFFFF,
            // TODO: Increase/Decrease2Mode1/2 sometimes have wrong result if Offset=+/-1.
            // This however never happens with modr instruction.
            StepValue::Increase2Mode1 => {
                step2_mode1 = !legacy;
                2
            }
            StepValue::Decrease2Mode1 => {
                step2_mode1 = !legacy;
                0xFFFE
            }
            StepValue::Increase2Mode2 => {
                step2_mode2 = !legacy;
                2
            }
            StepValue::Decrease2Mode2 => {
                step2_mode2 = !legacy;
                0xFFFE
            }
            StepValue::PlusStep => {
                let mut s = if regs.br[unit] != 0 && regs.m[unit] == 0 {
                    if unit < 4 { regs.stepi0 } else { regs.stepj0 }
                } else {
                    sign_extend16(if unit < 4 { regs.stepi } else { regs.stepj }, 7)
                };
                if regs.stp16 == 1 && !legacy {
                    s = if unit < 4 { regs.stepi0 } else { regs.stepj0 };
                    if regs.m[unit] != 0 {
                        s = sign_extend16(s, 9);
                    }
                }
                s
            }
        };

        if s == 0 {
            return address;
        }

        if !dmod && regs.br[unit] == 0 && regs.m[unit] != 0 {
            let mod_ = if unit < 4 { regs.modi } else { regs.modj };

            if mod_ == 0 {
                return address;
            }

            if mod_ == 1 && step2_mode2 {
                return address;
            }

            let mut iteration = 1_u32;
            if step2_mode1 {
                iteration = 2;
                s = sign_extend16(s >> 1, 15);
            }

            let mut i = 0_u32;
            while i < iteration {
                i = i.wrapping_add(1);
                if legacy || step2_mode2 {
                    let negative;
                    let mut m = mod_;
                    if (s >> 15) != 0 {
                        negative = true;
                        m |= !s;
                    } else {
                        negative = false;
                        m |= s;
                    }

                    let mask = (1_u16 << log2p1(m as u64)).wrapping_sub(1);
                    let next = if !negative {
                        if (address & mask) == mod_ && (!step2_mode2 || mod_ != mask) {
                            0
                        } else {
                            address.wrapping_add(s) & mask
                        }
                    } else if (address & mask) == 0 && (!step2_mode2 || mod_ != mask) {
                        mod_
                    } else {
                        address.wrapping_add(s) & mask
                    };
                    address &= !mask;
                    address |= next;
                } else {
                    let mask = (1_u16 << log2p1(mod_ as u64)).wrapping_sub(1);
                    let mut next;
                    if s < 0x8000 {
                        next = address.wrapping_add(s) & mask;
                        if next == (mod_.wrapping_add(1) & mask) {
                            next = 0;
                        }
                    } else {
                        next = address & mask;
                        if next == 0 {
                            next = mod_.wrapping_add(1);
                        }
                        next = next.wrapping_add(s);
                        next &= mask;
                    }
                    address &= !mask;
                    address |= next;
                }
            }
        } else {
            address = address.wrapping_add(s);
        }
        address
    }

    fn rn_and_modify(&mut self, unit: usize, step: StepValue, dmod: bool) -> u16 {
        let ret = self.regs.r[unit];
        if ((unit == 3 && self.regs.epi != 0) || (unit == 7 && self.regs.epj != 0))
            && !matches!(
                step,
                StepValue::Increase2Mode1
                    | StepValue::Decrease2Mode1
                    | StepValue::Increase2Mode2
                    | StepValue::Decrease2Mode2
            )
        {
            self.regs.r[unit] = 0;
            return ret;
        }
        self.regs.r[unit] = self.step_address(unit, self.regs.r[unit], step, dmod);
        ret
    }

    const fn product_to_bus32_no_shift(&self, reg: Px) -> u32 {
        self.regs.p[reg.index() as usize]
    }

    const fn product_to_bus40(&self, reg: Px) -> u64 {
        let unit = reg.index() as usize;
        let mut value = self.regs.p[unit] as u64 | ((self.regs.pe[unit] as u64) << 32);
        match self.regs.ps[unit] {
            0 => value = se(value, 33),
            1 => {
                value >>= 1;
                value = se(value, 32);
            }
            2 => {
                value <<= 1;
                value = se(value, 34);
            }
            3 => {
                value <<= 2;
                value = se(value, 35);
            }
            _ => {}
        }
        value
    }

    const fn product_from_bus32(&mut self, reg: Px, value: u32) {
        let unit = reg.index() as usize;
        self.regs.p[unit] = value;
        self.regs.pe[unit] = (value >> 31) as u16;
    }

    const fn counter_acc(in_: RegName) -> RegName {
        use RegName as R;
        match in_ {
            R::a0 => R::a1,
            R::a1 => R::a0,
            R::b0 => R::b1,
            R::b1 => R::b0,
            R::a0l => R::a1l,
            R::a1l => R::a0l,
            R::b0l => R::b1l,
            R::b1l => R::b0l,
            R::a0h => R::a1h,
            R::a1h => R::a0h,
            R::b0h => R::b1h,
            R::b1h => R::b0h,
            R::a0e => R::a1e,
            R::a1e => R::a0e,
            R::b0e => R::b1e,
            R::b1e => R::b0e,
            // `map.at` throws on anything else
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one instruction, as `Run` does after fetching it.
    fn exec(v: &mut Interpreter, opcode: u16, expansion: u16) {
        let decoder = v.decoders.decode(opcode);
        decoder.call(v, opcode, expansion);
    }

    #[test]
    fn moves_and_computes_without_memory() {
        let mut v = Interpreter::new();

        // mov #0x1234, r0
        exec(&mut v, 0x5E00, 0x1234);
        assert_eq!(v.regs.r[0], 0x1234);

        // mov #-1, a0h: the accumulator gets the sign-extended high half
        exec(&mut v, 0x2500 | 0xFF, 0);
        assert_eq!(v.regs.a[0], 0xFFFF_FFFF_FFFF_0000);
        assert_eq!(v.regs.fm, 1, "negative");

        // add #0x10, a0
        exec(&mut v, 0x80C0 | (3 << 9), 0x0010);
        assert_eq!(v.regs.a[0], 0xFFFF_FFFF_FFFF_0010);

        // mpyi #3 with y0 = 5
        v.regs.y[0] = 5;
        exec(&mut v, 0x0800 | 3, 0);
        assert_eq!(v.regs.p[0], 15);

        // rep #5, load_page #0x12
        exec(&mut v, 0x0C05, 0);
        assert!(v.regs.rep);
        assert_eq!(v.regs.repc, 5);
        exec(&mut v, 0x0412, 0);
        assert_eq!(v.regs.page, 0x12);
    }

    #[test]
    fn shift_saturates_and_flags() {
        let mut v = Interpreter::new();
        v.regs.sata = 0; // saturation on (it resets off)
        // shifting 0x4000_0000 left by one leaves 32 bits: saturated
        v.shift_bus40(0x4000_0000, 1, RegName::a1);
        assert_eq!(v.regs.a[1], 0x7FFF_FFFF);
        assert_eq!(v.regs.flm, 1);
        // an arithmetic right shift keeps the sign
        v.shift_bus40(0xFF_FFFF_FF00, 0xFFFC, RegName::b0);
        assert_eq!(v.regs.b[0], 0xFFFF_FFFF_FFFF_FFF0);
    }

    #[test]
    fn modulo_addressing_wraps_within_the_window() {
        let mut v = Interpreter::new();
        // r0 with modulo on, modi = 3: 0..=3 then back to 0
        v.regs.m[0] = 1;
        v.regs.modi = 3;
        v.regs.r[0] = 3;
        v.rn_and_modify(0, StepValue::Increase, false);
        assert_eq!(v.regs.r[0], 0);
        v.rn_and_modify(0, StepValue::Decrease, false);
        assert_eq!(v.regs.r[0], 3);
    }
}
