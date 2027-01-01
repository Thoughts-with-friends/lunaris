// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `debug/GdbCmds.cpp`: what the stub does for each command.

use super::{
    gdb_arch::{GDB_ARCH_N_REG, Register},
    gdb_stub::{ExecResult, GDBPROTO_BUFFER_CAPACITY, GdbStub, StubCallbacks, TgtStatus},
    hexutil::{hexfmt8, hexfmt16, hexfmt32, unhex8, unhex16, unhex32},
};
use crate::{
    crc32::crc32,
    logging::{debug, error},
};

#[derive(Clone, Copy)]
#[repr(i32)]
enum GdbSignal {
    Int = 2,
    Trap = 5,
    #[expect(dead_code, reason = "as in melonDS")]
    /// "emulation trap"
    Emt = 7,
    Segv = 11,
    Ill = 4,
}

impl GdbSignal {
    const fn num(self) -> i32 {
        self as i32
    }
}

// 12: llvm::MachO::CPU_TYPE_ARM
// 5: llvm::MachO::CPU_SUBTYPE_ARM_V4T
// 7: llvm::MachO::CPU_SUBTYPE_ARM_V5TEJ
const TARGET_INFO_ARM7: &str =
    "cputype:12;cpusubtype:5;triple:arm-none-eabi;ostype:none;vendor:none;endian:little;ptrsize:4;";
const TARGET_INFO_ARM9: &str =
    "cputype:12;cpusubtype:7;triple:arm-none-eabi;ostype:none;vendor:none;endian:little;ptrsize:4;";

macro_rules! target_xml__core_regs {
    () => {
        concat!(
            "<reg name=\"r0\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r1\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r2\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r3\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r4\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r5\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r6\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r7\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r8\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r9\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r10\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r11\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"r12\" bitsize=\"32\" type=\"uint32\"/>",
            "<reg name=\"sp\" bitsize=\"32\" type=\"data_ptr\"/>",
            "<reg name=\"lr\" bitsize=\"32\" type=\"code_ptr\"/>",
            "<reg name=\"pc\" bitsize=\"32\" type=\"code_ptr\"/>",
            // 16 regs
        )
    };
}

macro_rules! target_xml__mode_regs {
    () => {
        concat!(
            "<reg name=\"cpsr\" bitsize=\"32\" regnum=\"25\"/>",
            "<reg name=\"sp_usr\" bitsize=\"32\" regnum=\"26\" type=\"data_ptr\"/>",
            "<reg name=\"lr_usr\" bitsize=\"32\" regnum=\"27\" type=\"code_ptr\"/>",
            "<reg name=\"r8_fiq\" bitsize=\"32\" type=\"uint32\" regnum=\"28\"/>",
            "<reg name=\"r9_fiq\" bitsize=\"32\" type=\"uint32\" regnum=\"29\"/>",
            "<reg name=\"r10_fiq\" bitsize=\"32\" type=\"uint32\" regnum=\"30\"/>",
            "<reg name=\"r11_fiq\" bitsize=\"32\" type=\"uint32\" regnum=\"31\"/>",
            "<reg name=\"r12_fiq\" bitsize=\"32\" type=\"uint32\" regnum=\"32\"/>",
            "<reg name=\"sp_fiq\" bitsize=\"32\" regnum=\"33\" type=\"data_ptr\"/>",
            "<reg name=\"lr_fiq\" bitsize=\"32\" regnum=\"34\" type=\"code_ptr\"/>",
            "<reg name=\"sp_irq\" bitsize=\"32\" regnum=\"35\" type=\"data_ptr\"/>",
            "<reg name=\"lr_irq\" bitsize=\"32\" regnum=\"36\" type=\"code_ptr\"/>",
            "<reg name=\"sp_svc\" bitsize=\"32\" regnum=\"37\" type=\"data_ptr\"/>",
            "<reg name=\"lr_svc\" bitsize=\"32\" regnum=\"38\" type=\"code_ptr\"/>",
            "<reg name=\"sp_abt\" bitsize=\"32\" regnum=\"39\" type=\"data_ptr\"/>",
            "<reg name=\"lr_abt\" bitsize=\"32\" regnum=\"40\" type=\"code_ptr\"/>",
            "<reg name=\"sp_und\" bitsize=\"32\" regnum=\"41\" type=\"data_ptr\"/>",
            "<reg name=\"lr_und\" bitsize=\"32\" regnum=\"42\" type=\"code_ptr\"/>",
            "<reg name=\"spsr_fiq\" bitsize=\"32\" regnum=\"43\"/>",
            "<reg name=\"spsr_irq\" bitsize=\"32\" regnum=\"44\"/>",
            "<reg name=\"spsr_svc\" bitsize=\"32\" regnum=\"45\"/>",
            "<reg name=\"spsr_abt\" bitsize=\"32\" regnum=\"46\"/>",
            "<reg name=\"spsr_und\" bitsize=\"32\" regnum=\"47\"/>",
            // 23 regs
        )
    };
}

const TARGET_XML_ARM7: &str = concat!(
    "<target version=\"1.0\">",
    "<architecture>armv4t</architecture>",
    "<osabi>none</osabi>",
    "<feature name=\"org.gnu.gdb.arm.core\">",
    target_xml__core_regs!(),
    target_xml__mode_regs!(),
    // 39 regs total
    "</feature>",
    "</target>",
);

const TARGET_XML_ARM9: &str = concat!(
    "<target version=\"1.0\">",
    "<architecture>armv5te</architecture>",
    "<osabi>none</osabi>",
    "<feature name=\"org.gnu.gdb.arm.core\">",
    target_xml__core_regs!(),
    target_xml__mode_regs!(),
    // 39 regs total
    "</feature>",
    "</target>",
);
// TODO: CP15?

/// What the commands' `sscanf` formats ask for: once a conversion fails, so
/// do the ones after it.
struct Scan<'a> {
    s: &'a [u8],
    pos: usize,
    failed: bool,
}

impl<'a> Scan<'a> {
    const fn new(s: &'a [u8]) -> Self {
        Self { s, pos: 0, failed: false }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn bump(&mut self) {
        self.pos = self.pos.wrapping_add(1);
    }

    /// A literal character of the format.
    fn lit(&mut self, c: u8) -> bool {
        if !self.failed && self.peek() == Some(c) {
            self.bump();
            return true;
        }
        self.failed = true;
        false
    }

    /// `%x`/`%d`/`%u`, at most `width` characters: leading white space, a sign,
    /// for hex an `0x`, then at least one digit. The value wraps as
    /// `strtoul`'s does when it is stored.
    fn num(&mut self, radix: u32, width: usize) -> Option<u64> {
        if self.failed {
            return None;
        }
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.bump();
        }
        let start = self.pos;
        let left = |scan: &Self| width.saturating_sub(scan.pos.wrapping_sub(start));

        let mut negative = false;
        if let Some(c @ (b'+' | b'-')) = self.peek() {
            negative = c == b'-';
            self.bump();
        }
        if radix == 16
            && left(self) >= 3
            && self.peek() == Some(b'0')
            && matches!(self.s.get(self.pos.wrapping_add(1)), Some(b'x' | b'X'))
            && self.s.get(self.pos.wrapping_add(2)).is_some_and(u8::is_ascii_hexdigit)
        {
            self.pos = self.pos.wrapping_add(2);
        }

        let mut value = 0_u64;
        let mut digits = 0_usize;
        while left(self) > 0 {
            let Some(d) = self.peek().and_then(|c| char::from(c).to_digit(radix)) else {
                break;
            };
            value = value.wrapping_mul(u64::from(radix)).wrapping_add(u64::from(d));
            digits = digits.wrapping_add(1);
            self.bump();
        }
        if digits == 0 {
            self.failed = true;
            return None;
        }
        Some(if negative { value.wrapping_neg() } else { value })
    }

    fn hex(&mut self, width: usize) -> Option<u64> {
        self.num(16, width)
    }

    fn dec(&mut self) -> Option<u64> {
        self.num(10, usize::MAX)
    }

    /// `%n`: how far it has read.
    const fn pos(&self) -> usize {
        self.pos
    }
}

/// `%08X` into a `u32`.
fn hex32(scan: &mut Scan<'_>) -> Option<u32> {
    scan.hex(8).map(|v| v as u32)
}

/// `%x` into a `u32`.
fn hex(scan: &mut Scan<'_>) -> Option<u32> {
    scan.hex(usize::MAX).map(|v| v as u32)
}

/// `%08X,%08X`
fn addr_len(cmd: &[u8]) -> Option<(u32, u32, usize)> {
    let mut scan = Scan::new(cmd);
    let addr = hex32(&mut scan)?;
    scan.lit(b',').then_some(())?;
    let len = hex32(&mut scan)?;
    Some((addr, len, scan.pos()))
}

fn do_q_response(stub: &mut GdbStub, query: &[u8], data: &[u8]) -> i32 {
    debug!("[GDB qresp] query='{}'", String::from_utf8_lossy(query));
    let mut scan = Scan::new(query);
    let parsed = scan.hex(usize::MAX).and_then(|qaddr| {
        scan.lit(b',').then_some(())?;
        Some((qaddr as usize, scan.hex(usize::MAX)? as usize))
    });
    let len = data.len();
    let Some((qaddr, qlen)) = parsed else {
        return stub.resp_str("E01");
    };
    if qaddr > len {
        return stub.resp_str("E01");
    } else if qaddr == len {
        return stub.resp_str("l");
    }

    let bleft = len.wrapping_sub(qaddr);
    let outlen = qlen.min(bleft);
    debug!("[GDB qresp] qaddr={qaddr} qlen={qlen} left={bleft} outlen={outlen}");

    stub.resp(b"m", &data[qaddr..qaddr.wrapping_add(outlen)])
}

/// `m`, `M` and `X` split a range into what is before the first word, the
/// words and what is after them: (address, access size in bits).
fn accesses(addr: u32, len: u32) -> Vec<(u32, u32)> {
    accesses_tagged(addr, len).into_iter().map(|(addr, size, _)| (addr, size)).collect()
}

/// [`accesses`], telling which is the byte after the words.
fn accesses_tagged(mut addr: u32, len: u32) -> Vec<(u32, u32, bool)> {
    let end = addr.wrapping_add(len);
    let mut out = Vec::new();

    // pre-align: byte
    if addr & 1 != 0 {
        if end.wrapping_sub(addr) >= 1 {
            out.push((addr, 8, false));
            addr = addr.wrapping_add(1);
        } else {
            return out;
        }
    }

    // pre-align: short
    if addr & 2 != 0 {
        if end.wrapping_sub(addr) >= 2 {
            out.push((addr, 16, false));
            addr = addr.wrapping_add(2);
        } else if end.wrapping_sub(addr) == 1 {
            // last byte
            out.push((addr, 8, false));
            addr = addr.wrapping_add(1);
        } else {
            return out;
        }
    }

    // main loop: 4-byte chunks
    while addr < end {
        if end.wrapping_sub(addr) < 4 {
            break; // post-align stuff
        }

        out.push((addr, 32, false));
        addr = addr.wrapping_add(4);
    }

    // post-align: short
    if end.wrapping_sub(addr) & 2 != 0 {
        out.push((addr, 16, false));
        addr = addr.wrapping_add(2);
    }

    // post-align: byte
    if end.wrapping_sub(addr) == 1 {
        out.push((addr, 8, true));
    }

    out
}

fn get(data: &[u8], i: usize) -> u8 {
    data.get(i).copied().unwrap_or(0)
}

impl GdbStub {
    pub(super) fn handle_g(stub: &mut Self, cb: &mut dyn StubCallbacks, _cmd: &[u8]) -> ExecResult {
        let mut regstrbuf = Vec::with_capacity(GDB_ARCH_N_REG.wrapping_mul(8));

        for i in 0..GDB_ARCH_N_REG {
            if let Some(reg) = Register::from_index(i) {
                hexfmt32(&mut regstrbuf, cb.read_reg(reg));
            }
        }

        stub.resp(&regstrbuf, &[]);

        ExecResult::Ok
    }

    pub(super) fn handle_upper_g(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let want = GDB_ARCH_N_REG.wrapping_mul(8);
        if cmd.len() != want {
            error!("[GDB] REG WRITE ERR: BAD LEN: {} != {want}!", cmd.len());
            stub.resp_str("E01");
            return ExecResult::Ok;
        }

        for (i, hex) in cmd.as_chunks::<8>().0.iter().enumerate() {
            if let Some(reg) = Register::from_index(i) {
                cb.write_reg(reg, unhex32(hex));
            }
        }

        stub.resp_str("OK");

        ExecResult::Ok
    }

    pub(super) fn handle_m(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        let Some((addr, llen, _)) = addr_len(cmd) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };
        if llen as usize > GDBPROTO_BUFFER_CAPACITY.wrapping_div(2) {
            stub.resp_str("E02");
            return ExecResult::Ok;
        }

        let mut datastr = Vec::with_capacity((llen as usize).wrapping_mul(2));
        for (addr, size) in accesses(addr, llen) {
            let v = cb.read_mem(addr, size);
            match size {
                8 => hexfmt8(&mut datastr, v as u8),
                16 => hexfmt16(&mut datastr, v as u16),
                _ => hexfmt32(&mut datastr, v),
            }
        }

        stub.resp(&datastr, &[]);

        ExecResult::Ok
    }

    /// `%08X,%08X:%n`, whose data must follow the colon.
    fn write_args(cmd: &[u8]) -> Option<(u32, u32, &[u8])> {
        let (addr, llen, pos) = addr_len(cmd)?;
        let data = cmd.get(pos..)?.strip_prefix(b":")?;
        Some((addr, llen, data))
    }

    pub(super) fn handle_upper_m(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let Some((addr, llen, data)) = Self::write_args(cmd) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };
        if llen as usize > GDBPROTO_BUFFER_CAPACITY.wrapping_div(2) {
            stub.resp_str("E02");
            return ExecResult::Ok;
        }

        let mut at = 0_usize;
        for (addr, size) in accesses(addr, llen) {
            let hex = data.get(at..).unwrap_or_default();
            let v = match size {
                8 => u32::from(unhex8(hex)),
                16 => u32::from(unhex16(hex)),
                _ => unhex32(hex),
            };
            cb.write_mem(addr, size, v);
            at = at.wrapping_add(size.wrapping_div(4) as usize);
        }

        stub.resp_str("OK");

        ExecResult::Ok
    }

    pub(super) fn handle_upper_x(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let Some((addr, llen, data)) = Self::write_args(cmd) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };
        if llen as usize > GDBPROTO_BUFFER_CAPACITY.wrapping_div(2) {
            stub.resp_str("E02");
            return ExecResult::Ok;
        }

        let mut at = 0_usize;
        let le = |at: usize, n: usize| {
            (0..n).fold(0_u32, |v, i| {
                v | u32::from(get(data, at.wrapping_add(i))).wrapping_shl(i.wrapping_mul(8) as u32)
            })
        };
        for (addr, size, post_align) in accesses_tagged(addr, llen) {
            let v = match size {
                // melonDS reads the byte after the words as hex, though the
                // data is binary
                8 if post_align => u32::from(unhex8(data.get(at..).unwrap_or_default())),
                8 => le(at, 1),
                16 => le(at, 2),
                _ => le(at, 4),
            };
            cb.write_mem(addr, size, v);
            at = at.wrapping_add(size.wrapping_div(8) as usize);
        }

        stub.resp_str("OK");

        ExecResult::Ok
    }

    /// `c` and `s`: where to go on from, `Err` after a bad one.
    fn resume_addr(stub: &mut Self, cmd: &[u8]) -> Result<u32, ()> {
        let mut addr = !0;

        if !cmd.is_empty() {
            if cmd.len() <= 8 {
                match hex32(&mut Scan::new(cmd)) {
                    Some(a) => addr = a,
                    None => {
                        stub.resp_str("E01");
                        return Err(());
                    }
                }
            } else {
                stub.resp_str("E01");
                return Err(());
            }
        } // else: continue at current

        Ok(addr)
    }

    pub(super) fn handle_c(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        // a bad address is reported, and it goes on anyway
        let addr = Self::resume_addr(stub, cmd).unwrap_or(!0);

        if addr != !0 {
            cb.write_reg(Register::Pc, addr);
        }

        ExecResult::Continue
    }

    pub(super) fn handle_s(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        let Ok(addr) = Self::resume_addr(stub, cmd) else {
            return ExecResult::Ok;
        };

        if addr != !0 {
            cb.write_reg(Register::Pc, addr);
        }

        ExecResult::Step
    }

    /// `%x` as a register number.
    fn reg_number(scan: &mut Scan<'_>) -> Option<Register> {
        let reg = hex(scan)?.cast_signed();
        usize::try_from(reg).ok().and_then(Register::from_index)
    }

    pub(super) fn handle_p(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        let Some(reg) = Self::reg_number(&mut Scan::new(cmd)) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };

        let mut buf = Vec::with_capacity(8);
        hexfmt32(&mut buf, cb.read_reg(reg));
        stub.resp(&buf, &[]);

        ExecResult::Ok
    }

    pub(super) fn handle_upper_p(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let mut scan = Scan::new(cmd);
        let reg = Self::reg_number(&mut scan);
        let parsed = reg.filter(|_| scan.lit(b'=')).map(|reg| (reg, scan.pos()));
        let Some((reg, dataoff)) = parsed.filter(|&(_, off)| off.wrapping_add(8) <= cmd.len())
        else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };

        cb.write_reg(reg, unhex32(&cmd[dataoff..]));

        stub.resp_str("OK");

        ExecResult::Ok
    }

    pub(super) fn handle_upper_h(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        // cmd[0] is the operation, which does not matter
        let thread_id = Scan::new(cmd.get(1..).unwrap_or_default()).dec().map_or(0, |v| v as u32);

        if thread_id <= 1 {
            stub.resp_str("OK");
        } else {
            stub.resp_str("E01");
        }

        ExecResult::Ok
    }

    /// "request reason for target halt" (which must also halt)
    pub(super) fn handle_question(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        match stub.stat {
            // no target!
            TgtStatus::None => {
                stub.resp_str("W00");
            }

            // will break very soon due to retval
            TgtStatus::Running | TgtStatus::BreakReq => {
                stub.resp_fmt(format_args!("S{:02X}", GdbSignal::Int.num()));
            }

            // the breakpoint and watchpoint forms are commented out in melonDS:
            // "T%02Xhwbreak:;" and "T%02Xwatch:;"
            TgtStatus::SingleStep | TgtStatus::Bkpt | TgtStatus::Watchpt => {
                stub.resp_fmt(format_args!("S{:02X}", GdbSignal::Trap.num()));
            }
            TgtStatus::BkptInsn => {
                let pc = cb.read_reg(Register::Pc);
                stub.resp_fmt(format_args!("T{:02X}swbreak:{pc:08X};", GdbSignal::Trap.num()));
            }

            // these three should technically be a SIGBUS but gdb etc don't really
            // like that (plus it sounds confusing)
            TgtStatus::FaultData | TgtStatus::FaultIAcc => {
                stub.resp_fmt(format_args!("S{:02X}", GdbSignal::Segv.num()));
            }
            TgtStatus::FaultInsn => {
                stub.resp_fmt(format_args!("S{:02X}", GdbSignal::Ill.num()));
            }
            TgtStatus::NoEvent => {}
        }

        ExecResult::InitialBreak
    }

    pub(super) fn handle_exclamation(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("OK");
        ExecResult::Ok
    }

    pub(super) fn handle_upper_d(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("OK");
        ExecResult::Detached
    }

    pub(super) fn handle_r(
        _stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        cb.reset_gdb();
        ExecResult::Ok
    }

    pub(super) fn handle_upper_r(
        _stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        cb.reset_gdb();
        ExecResult::Ok
    }

    pub(super) const fn handle_k(
        _stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        ExecResult::Detached
    }

    /// `%d,%x,%u`
    fn point_args(cmd: &[u8]) -> Option<(i32, u32, u32)> {
        let mut scan = Scan::new(cmd);
        let typ = scan.dec()? as i32;
        scan.lit(b',').then_some(())?;
        let addr = hex(&mut scan)?;
        scan.lit(b',').then_some(())?;
        let kind = scan.dec()? as u32;
        Some((typ, addr, kind))
    }

    pub(super) fn handle_z(stub: &mut Self, _cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        let Some((typ, addr, kind)) = Self::point_args(cmd) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };

        match typ {
            // remove breakpoint (we cheat & always insert a hardware breakpoint)
            0 | 1 => stub.del_bkpt(addr, kind.cast_signed()),
            // watchpoint. currently not distinguishing between reads & writes oops
            // (melonDS passes the kind as the length, and the type as the kind)
            2..=4 => stub.del_watchpt(addr, kind, typ),
            _ => {
                stub.resp_str("E02");
                return ExecResult::Ok;
            }
        }

        stub.resp_str("OK");
        ExecResult::Ok
    }

    pub(super) fn handle_upper_z(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let Some((typ, addr, kind)) = Self::point_args(cmd) else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };

        match typ {
            // insert breakpoint (we cheat & always insert a hardware breakpoint)
            0 | 1 => stub.add_bkpt(addr, kind.cast_signed()),
            // watchpoint. currently not distinguishing between reads & writes oops
            2..=4 => stub.add_watchpt(addr, kind, typ),
            _ => {
                stub.resp_str("E02");
                return ExecResult::Ok;
            }
        }

        stub.resp_str("OK");
        ExecResult::Ok
    }

    pub(super) fn handle_q_host_info(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        let resp = match cb.get_cpu() {
            7 => TARGET_INFO_ARM7,
            9 => TARGET_INFO_ARM9,
            _ => "",
        };

        stub.resp_str(resp);
        ExecResult::Ok
    }

    pub(super) fn handle_q_rcmd(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let buf: Vec<u8> = cmd.as_chunks::<2>().0.iter().map(|c| unhex8(c)).collect();

        let r = cb.remote_cmd(&buf);

        if r != 0 {
            stub.resp_fmt(format_args!("E{:02X}", r & 0xFF));
        } else {
            stub.resp_str("OK");
        }

        ExecResult::Ok
    }

    pub(super) fn handle_q_supported(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        // TODO: support Xfer:memory-map:read::
        //       but NWRAM is super annoying with that
        stub.resp_fmt(format_args!(
            "PacketSize={:X};qXfer:features:read+;swbreak-;hwbreak+;QStartNoAckMode+",
            GDBPROTO_BUFFER_CAPACITY.wrapping_sub(5)
        ));
        ExecResult::Ok
    }

    pub(super) fn handle_q_crc(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let mut scan = Scan::new(cmd);
        let parsed = hex(&mut scan).and_then(|addr| {
            scan.lit(b',').then_some(())?;
            Some((addr, hex(&mut scan)?))
        });
        let Some((addr, len)) = parsed else {
            stub.resp_str("E01");
            return ExecResult::Ok;
        };

        let mut crcbuf = [0_u8; 128];
        let mut val = 0; // start at 0
        let mut caddr = addr;
        let realend = addr.wrapping_add(len);

        while caddr < realend {
            // calc partial CRC in 128-byte chunks
            let end = caddr.wrapping_add(crcbuf.len() as u32).min(realend);
            let clen = end.wrapping_sub(caddr) as usize;

            for byte in &mut crcbuf[..clen] {
                *byte = cb.read_mem(caddr, 8) as u8;
                caddr = caddr.wrapping_add(1);
            }

            val = crc32(&crcbuf[..clen], val);
        }

        stub.resp_fmt(format_args!("C{val:x}"));

        ExecResult::Ok
    }

    pub(super) fn handle_q_c(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("QC1"); // current thread ID is 1
        ExecResult::Ok
    }

    pub(super) fn handle_q_f_thread_info(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("m1"); // one thread
        ExecResult::Ok
    }

    pub(super) fn handle_q_s_thread_info(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("l"); // end of thread list
        ExecResult::Ok
    }

    pub(super) fn handle_q_features(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        let cpu = cb.get_cpu();
        debug!("[GDB] CPU type = {cpu}");
        let resp = match cpu {
            7 => TARGET_XML_ARM7,
            9 => TARGET_XML_ARM9,
            _ => "",
        };

        do_q_response(stub, cmd, resp.as_bytes());
        ExecResult::Ok
    }

    pub(super) fn handle_q_attached(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("1"); // always "attach to a process"
        ExecResult::Ok
    }

    pub(super) fn handle_v_attach(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        let st = stub.stat;

        if st == TgtStatus::None {
            // no target
            stub.resp_str("E01");
            return ExecResult::Ok;
        }

        stub.resp_str("T05thread:1;");

        if st == TgtStatus::Running { ExecResult::MustBreak } else { ExecResult::Ok }
    }

    pub(super) fn handle_v_kill(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        let st = stub.stat;

        cb.reset_gdb();

        stub.resp_str("OK");

        if st != TgtStatus::Running && st != TgtStatus::None {
            ExecResult::Detached
        } else {
            ExecResult::Ok
        }
    }

    pub(super) fn handle_v_run(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        let st = stub.stat;

        cb.reset_gdb();

        // TODO: handle cmdline for homebrew?

        if st != TgtStatus::Running && st != TgtStatus::None {
            ExecResult::Continue
        } else {
            ExecResult::Ok
        }
    }

    pub(super) fn handle_v_stopped(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        // not sure if i understand this correctly
        if stub.stat != TgtStatus::Running {
            if stub.v_stopped_notified {
                stub.resp_str("OK");
            } else {
                stub.resp_str("W00");
            }

            stub.v_stopped_notified = !stub.v_stopped_notified;
        } else {
            stub.resp_str("OK");
        }

        ExecResult::Ok
    }

    pub(super) fn handle_v_must_reply_empty(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        debug!("must reply empty");
        stub.resp(&[], &[]);
        ExecResult::Ok
    }

    pub(super) fn handle_v_cont(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        if cmd.len() < 2 {
            debug!("insufficient length");
            stub.resp_str("E01");
            return ExecResult::Ok;
        }

        match cmd[1] {
            b'c' => {
                stub.resp_str("OK");
                ExecResult::Continue
            }
            b's' => {
                stub.resp_str("OK");
                ExecResult::Step
            }
            b't' => {
                stub.resp_str("OK");
                ExecResult::MustBreak
            }
            c => {
                debug!("invalid continue {} {}", char::from(c), String::from_utf8_lossy(cmd));
                stub.resp_str("E01");
                ExecResult::Ok
            }
        }
    }

    pub(super) fn handle_v_cont_query(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.resp_str("vCont;c;s;t");
        ExecResult::Ok
    }

    pub(super) fn handle_upper_q_start_no_ack_mode(
        stub: &mut Self,
        _cb: &mut dyn StubCallbacks,
        _cmd: &[u8],
    ) -> ExecResult {
        stub.no_ack = true;
        stub.resp_str("OK");
        ExecResult::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_like_sscanf() {
        assert_eq!(addr_len(b"02000000,10"), Some((0x0200_0000, 0x10, 11)));
        // %08X reads at most eight digits
        assert_eq!(addr_len(b"123456789,1"), None);
        assert_eq!(addr_len(b"zz,1"), None);
        assert_eq!(GdbStub::point_args(b"0,2000100,4"), Some((0, 0x0200_0100, 4)));
        assert_eq!(GdbStub::point_args(b"2,0x10,-1"), Some((2, 0x10, u32::MAX)));
        assert_eq!(GdbStub::write_args(b"10,2:abcd"), Some((0x10, 2, &b"abcd"[..])));
        assert_eq!(GdbStub::write_args(b"10,2"), None);
    }

    #[test]
    fn ranges_split_around_words() {
        assert_eq!(accesses(0x1001, 8), vec![(0x1001, 8), (0x1002, 16), (0x1004, 32), (0x1008, 8)]);
        assert_eq!(accesses(0x1000, 6), vec![(0x1000, 32), (0x1004, 16)]);
        assert_eq!(accesses(0x1002, 1), vec![(0x1002, 8)]);
        assert!(accesses(0x1000, 0).is_empty());
    }

    #[test]
    fn target_descriptions_list_every_register() {
        for xml in [TARGET_XML_ARM7, TARGET_XML_ARM9] {
            assert_eq!(xml.matches("<reg ").count(), GDB_ARCH_N_REG);
        }
    }
}
