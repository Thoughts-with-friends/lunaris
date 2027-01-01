//! `processor.h`, `processor.cpp`: the Teak core, its registers and the
//! interpreter that runs it.

use super::interpreter::Interpreter;
use crate::savestate::Savestate;

pub struct Processor {
    pub(crate) interpreter: Interpreter,
}

impl Processor {
    pub(crate) fn new() -> Self {
        Self { interpreter: Interpreter::new() }
    }

    pub fn reset(&mut self) {
        self.interpreter.regs = Default::default();
        self.interpreter.reset();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"TKpr");
        self.interpreter.regs.do_savestate(file);
        self.interpreter.do_savestate(file);
    }

    pub fn run(&mut self, cycles: u64) {
        self.interpreter.run(cycles);
    }

    pub const fn signal_interrupt(&mut self, i: u32) {
        self.interpreter.signal_interrupt(i);
    }

    pub const fn signal_vectored_interrupt(&mut self, address: u32, context_switch: bool) {
        self.interpreter.signal_vectored_interrupt(address, context_switch);
    }
}
