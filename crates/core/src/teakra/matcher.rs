//! `matcher.h`: one line of the decode table, a mask and the bits it expects
//! under it, with the exceptions that leave an opcode to another line.

use super::interpreter::Interpreter;

/// What runs an instruction: the interpreter, the opcode and its expansion
/// word.
pub type Handler = fn(&mut Interpreter, u16, u16);

/// `Rejector`
#[derive(Clone, Copy, Debug)]
pub struct Rejector {
    pub mask: u16,
    pub unexpected: u16,
}

impl Rejector {
    #[must_use]
    pub const fn rejects(self, instruction: u16) -> bool {
        (instruction & self.mask) == self.unexpected
    }
}

/// `Matcher<Interpreter>`
#[derive(Clone)]
pub struct Matcher {
    name: &'static str,
    mask: u16,
    expected: u16,
    expanded: bool,
    func: Handler,
    rejectors: Vec<Rejector>,
}

impl Matcher {
    #[must_use]
    pub const fn new(
        name: &'static str,
        mask: u16,
        expected: u16,
        expanded: bool,
        func: Handler,
    ) -> Self {
        Self { name, mask, expected, expanded, func, rejectors: Vec::new() }
    }

    /// `AllMatcher`: every opcode.
    #[must_use]
    pub const fn all_matcher(func: Handler) -> Self {
        Self::new("*", 0, 0, false, func)
    }

    #[must_use]
    pub const fn get_name(&self) -> &'static str {
        self.name
    }

    #[must_use]
    pub const fn need_expansion(&self) -> bool {
        self.expanded
    }

    #[must_use]
    pub fn matches(&self, instruction: u16) -> bool {
        (instruction & self.mask) == self.expected
            && !self.rejectors.iter().any(|rejector| rejector.rejects(instruction))
    }

    #[must_use]
    pub fn except(mut self, rejector: Rejector) -> Self {
        self.rejectors.push(rejector);
        self
    }

    pub fn call(&self, v: &mut Interpreter, instruction: u16, instruction_expansion: u16) {
        (self.func)(v, instruction, instruction_expansion);
    }
}
