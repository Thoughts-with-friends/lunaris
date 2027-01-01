// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `debug/GdbStub.h` and `debug/GdbStub.cpp`: a GDB remote stub for one CPU.
//!
//! melonDS's sockets are std's here: a listener on the CPU's port, and the
//! one client connected to it. The packet layer is in `gdb_proto.rs`, the
//! commands in `gdb_cmds.rs`.

use std::{
    collections::BTreeMap,
    fmt,
    net::{Ipv4Addr, TcpListener, TcpStream},
};

use super::gdb_arch::Register;
use crate::logging::{debug, error, info};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TgtStatus {
    NoEvent,

    None,
    Running,
    SingleStep,
    /// "break" command from gdb client
    BreakReq,
    Bkpt,
    Watchpt,
    /// "bkpt" instruction
    BkptInsn,
    /// data abort
    FaultData,
    /// instruction fetch abort
    FaultIAcc,
    /// illegal instruction
    FaultInsn,
}

/// What the stub asks of the CPU it debugs.
pub trait StubCallbacks {
    /// 7 or 9 (currently, maybe also xtensa in the future?)
    fn get_cpu(&self) -> u32;

    /// 0..14: as usual; 15: pc *pipeline-corrected*; 16: cpsr
    fn read_reg(&mut self, reg: Register) -> u32;
    fn write_reg(&mut self, reg: Register, value: u32);

    /// `len` in bits: 8, 16 or 32.
    fn read_mem(&mut self, addr: u32, len: u32) -> u32;
    fn write_mem(&mut self, addr: u32, len: u32, value: u32);

    fn reset_gdb(&mut self);
    fn remote_cmd(&mut self, cmd: &[u8]) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StubState {
    NoConn,
    None,
    Break,
    Continue,
    Step,
    Disconnect,
    Attach,
    CheckNoHit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadResult {
    NoPacket,
    Eof,
    CksumErr,
    CmdRecvd,
    Wut,
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecResult {
    Ok,
    UnkCmd,
    NetErr,
    InitialBreak,
    MustBreak,
    Detached,
    Step,
    Continue,
}

pub const GDBPROTO_BUFFER_CAPACITY: usize = 1024 + 128;

pub(super) type GdbProtoCmd = fn(&mut GdbStub, &mut dyn StubCallbacks, &[u8]) -> ExecResult;

pub(super) struct SubcmdHandler {
    pub sub_str: &'static [u8],
    pub handler: GdbProtoCmd,
}

pub(super) struct CmdHandler {
    pub cmd: u8,
    pub handler: GdbProtoCmd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BpWp {
    pub addr: u32,
    pub len: u32,
    pub kind: i32,
}

pub struct GdbStub {
    pub(super) port: u16,
    pub(super) listener: Option<TcpListener>,
    pub(super) conn: Option<TcpStream>,

    pub(super) stat: TgtStatus,
    pub(super) cur_bkpt: u32,
    pub(super) cur_watchpt: u32,
    pub(super) stat_flag: bool,
    pub(super) no_ack: bool,

    pub(super) recv_buffer: Box<[u8; GDBPROTO_BUFFER_CAPACITY]>,
    pub(super) recv_buffer_filled: usize,

    pub(super) cmdbuf: Vec<u8>,

    pub(super) bp_list: BTreeMap<u32, BpWp>,
    pub(super) wp_list: Vec<BpWp>,

    /// `Handle_v_Stopped`'s static, one per stub here.
    pub(super) v_stopped_notified: bool,
}

impl Default for GdbStub {
    fn default() -> Self {
        Self::new()
    }
}

impl GdbStub {
    #[must_use]
    pub fn new() -> Self {
        Self {
            port: 0,
            listener: None,
            conn: None,
            stat: TgtStatus::None,
            cur_bkpt: 0,
            cur_watchpt: 0,
            stat_flag: false,
            no_ack: false,
            recv_buffer: Box::new([0; GDBPROTO_BUFFER_CAPACITY]),
            recv_buffer_filled: 0,
            cmdbuf: Vec::new(),
            bp_list: BTreeMap::new(),
            wp_list: Vec::new(),
            v_stopped_notified: true,
        }
    }

    /// Listens on `port` for the client of CPU `cpu` (7 or 9).
    pub fn init(&mut self, cpu: u32, port: u16) -> bool {
        self.port = port;
        info!("[GDB] initializing GDB stub for core {cpu} on port {port}");

        // std sets SO_REUSEADDR where it means what melonDS wants: that the
        // port can be reused immediately after melonDS stops and/or restarts
        match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)) {
            Ok(listener) => {
                let _ = listener.set_nonblocking(true);
                self.listener = Some(listener);
                true
            }
            Err(_) => {
                error!("[GDB] err: can't bind to address <any> and port {port}");
                false
            }
        }
    }

    pub fn close(&mut self) {
        self.disconnect();
        self.listener = None;
    }

    pub(super) fn disconnect(&mut self) {
        self.conn = None;
    }

    #[must_use]
    pub const fn is_connected(&self) -> bool {
        self.conn.is_some()
    }

    /// The port it listens on, once [`Self::init`] succeeded.
    #[must_use]
    pub fn local_port(&self) -> Option<u16> {
        self.listener.as_ref()?.local_addr().ok().map(|a| a.port())
    }

    const HANDLERS_V: &[SubcmdHandler] = &[
        SubcmdHandler { sub_str: b"Attach;", handler: Self::handle_v_attach },
        SubcmdHandler { sub_str: b"Kill;", handler: Self::handle_v_kill },
        SubcmdHandler { sub_str: b"Run", handler: Self::handle_v_run },
        SubcmdHandler { sub_str: b"Stopped", handler: Self::handle_v_stopped },
        SubcmdHandler { sub_str: b"MustReplyEmpty", handler: Self::handle_v_must_reply_empty },
        SubcmdHandler { sub_str: b"Cont?", handler: Self::handle_v_cont_query },
        SubcmdHandler { sub_str: b"Cont", handler: Self::handle_v_cont },
    ];

    const HANDLERS_Q: &[SubcmdHandler] = &[
        SubcmdHandler { sub_str: b"HostInfo", handler: Self::handle_q_host_info },
        SubcmdHandler { sub_str: b"ProcessInfo", handler: Self::handle_q_host_info },
        SubcmdHandler { sub_str: b"Rcmd,", handler: Self::handle_q_rcmd },
        SubcmdHandler { sub_str: b"Supported:", handler: Self::handle_q_supported },
        SubcmdHandler { sub_str: b"CRC:", handler: Self::handle_q_crc },
        SubcmdHandler { sub_str: b"C", handler: Self::handle_q_c },
        SubcmdHandler { sub_str: b"fThreadInfo", handler: Self::handle_q_f_thread_info },
        SubcmdHandler { sub_str: b"sThreadInfo", handler: Self::handle_q_s_thread_info },
        SubcmdHandler { sub_str: b"Attached", handler: Self::handle_q_attached },
        SubcmdHandler {
            sub_str: b"Xfer:features:read:target.xml:",
            handler: Self::handle_q_features,
        },
    ];

    const HANDLERS_UPPER_Q: &[SubcmdHandler] = &[SubcmdHandler {
        sub_str: b"StartNoAckMode",
        handler: Self::handle_upper_q_start_no_ack_mode,
    }];

    pub(super) fn handle_q(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        stub.subcmd_exec(cb, cmd, Self::HANDLERS_Q)
    }

    pub(super) fn handle_v(stub: &mut Self, cb: &mut dyn StubCallbacks, cmd: &[u8]) -> ExecResult {
        stub.subcmd_exec(cb, cmd, Self::HANDLERS_V)
    }

    pub(super) fn handle_upper_q(
        stub: &mut Self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
    ) -> ExecResult {
        stub.subcmd_exec(cb, cmd, Self::HANDLERS_UPPER_Q)
    }

    const HANDLERS_TOP: &[CmdHandler] = &[
        CmdHandler { cmd: b'g', handler: Self::handle_g },
        CmdHandler { cmd: b'G', handler: Self::handle_upper_g },
        CmdHandler { cmd: b'm', handler: Self::handle_m },
        CmdHandler { cmd: b'M', handler: Self::handle_upper_m },
        CmdHandler { cmd: b'X', handler: Self::handle_upper_x },
        CmdHandler { cmd: b'c', handler: Self::handle_c },
        CmdHandler { cmd: b's', handler: Self::handle_s },
        CmdHandler { cmd: b'p', handler: Self::handle_p },
        CmdHandler { cmd: b'P', handler: Self::handle_upper_p },
        CmdHandler { cmd: b'H', handler: Self::handle_upper_h },
        CmdHandler { cmd: b'T', handler: Self::handle_upper_h },
        CmdHandler { cmd: b'?', handler: Self::handle_question },
        CmdHandler { cmd: b'!', handler: Self::handle_exclamation },
        CmdHandler { cmd: b'D', handler: Self::handle_upper_d },
        CmdHandler { cmd: b'r', handler: Self::handle_r },
        CmdHandler { cmd: b'R', handler: Self::handle_upper_r },
        CmdHandler { cmd: b'k', handler: Self::handle_k },
        CmdHandler { cmd: b'z', handler: Self::handle_z },
        CmdHandler { cmd: b'Z', handler: Self::handle_upper_z },
        CmdHandler { cmd: b'q', handler: Self::handle_q },
        CmdHandler { cmd: b'v', handler: Self::handle_v },
        CmdHandler { cmd: b'Q', handler: Self::handle_upper_q },
    ];

    fn handle_packet(&mut self, cb: &mut dyn StubCallbacks) -> StubState {
        let r = self.cmd_exec(cb, Self::HANDLERS_TOP);

        match r {
            ExecResult::MustBreak => {
                if matches!(self.stat, TgtStatus::None | TgtStatus::Running) {
                    self.stat = TgtStatus::BreakReq;
                }
                StubState::Break
            }
            ExecResult::InitialBreak => {
                self.stat = TgtStatus::BreakReq;
                StubState::Attach
            }
            ExecResult::Continue => {
                self.stat = TgtStatus::Running;
                StubState::Continue
            }
            ExecResult::Step => StubState::Step,
            ExecResult::Ok | ExecResult::UnkCmd => StubState::None,
            ExecResult::NetErr | ExecResult::Detached => {
                self.stat = TgtStatus::None;
                StubState::Disconnect
            }
        }
    }

    /// Accepts a client, then handles what it sent; `wait` blocks for either.
    pub fn poll(&mut self, cb: &mut dyn StubCallbacks, wait: bool) -> StubState {
        if self.conn.is_none() {
            // not yet connected, so let's wait for one
            // nonblocking only done in part of read_packet(), so that it can still
            // quickly handle partly-received packets
            let Some(listener) = &self.listener else {
                return StubState::NoConn;
            };
            let _ = listener.set_nonblocking(!wait);
            let Ok((conn, _)) = listener.accept() else {
                return StubState::NoConn;
            };
            self.conn = Some(conn);

            let mut a = 0;
            if self.wait_ack_blocking(&mut a, 1000) < 0 {
                error!("[GDB] inital handshake: didn't receive inital ack!");
                self.conn = None;
                return StubState::Disconnect;
            }

            if a != b'+' {
                error!("[GDB] inital handshake: unexpected character '{}'!", char::from(a));
            }
            self.send_ack();

            self.stat = TgtStatus::Running; // on connected
            self.stat_flag = false;
        }

        if self.stat_flag {
            self.stat_flag = false;

            Self::handle_question(self, cb, &[]); // ugly hack but it should work
        }

        match self.readable(wait) {
            // nothing is happening
            None => return StubState::None,
            Some(false) => {
                // oopsie, something happened
                self.disconnect();
                return StubState::Disconnect;
            }
            Some(true) => {}
        }

        match self.msg_recv() {
            ReadResult::NoPacket => StubState::None,
            ReadResult::Break => StubState::Break,
            ReadResult::Wut => {
                info!("[GDB] WUT");
                self.eof()
            }
            ReadResult::Eof => self.eof(),
            ReadResult::CksumErr => {
                info!("[GDB] checksum err!");
                if self.send_nak() < 0 {
                    error!("[GDB] send nak after cksum fail errored!");
                    return self.eof();
                }
                StubState::None
            }
            ReadResult::CmdRecvd => self.handle_packet(cb),
        }
    }

    fn eof(&mut self) -> StubState {
        info!("[GDB] EOF!");
        self.conn = None;
        StubState::Disconnect
    }

    fn subcmd_exec(
        &mut self,
        cb: &mut dyn StubCallbacks,
        cmd: &[u8],
        handlers: &[SubcmdHandler],
    ) -> ExecResult {
        for h in handlers {
            // check if prefix matches; ack should have already been sent by CmdExec
            if let Some(rest) = cmd.strip_prefix(h.sub_str) {
                return (h.handler)(self, cb, rest);
            }
        }

        info!("[GDB] unknown subcommand '{}'!", String::from_utf8_lossy(cmd));
        self.resp(&[], &[]);
        ExecResult::UnkCmd
    }

    fn cmd_exec(&mut self, cb: &mut dyn StubCallbacks, handlers: &[CmdHandler]) -> ExecResult {
        let cmd = std::mem::take(&mut self.cmdbuf);
        debug!("[GDB] command in: '{}'", String::from_utf8_lossy(&cmd));

        let first = cmd.first().copied().unwrap_or(0);
        let result = if let Some(h) = handlers.iter().find(|h| h.cmd == first) {
            if self.send_ack() < 0 {
                error!("[GDB] send packet ack failed!");
                ExecResult::NetErr
            } else {
                (h.handler)(self, cb, cmd.get(1..).unwrap_or_default())
            }
        } else {
            info!("[GDB] unknown command '{}'!", char::from(first));
            self.resp(&[], &[]);
            ExecResult::UnkCmd
        };
        self.cmdbuf = cmd;
        result
    }

    pub fn signal_status(&mut self, stat: TgtStatus, arg: u32) {
        self.stat = stat;
        self.stat_flag = true;

        if stat == TgtStatus::Bkpt {
            self.cur_bkpt = arg;
        } else if stat == TgtStatus::Watchpt {
            self.cur_watchpt = arg;
        }
    }

    /// Handles the client, until it lets the CPU go on if `stay`.
    pub fn enter(
        &mut self,
        cb: &mut dyn StubCallbacks,
        mut stay: bool,
        stat: TgtStatus,
        arg: u32,
        wait_for_conn: bool,
    ) -> StubState {
        if stat != TgtStatus::NoEvent {
            self.signal_status(stat, arg);
        }

        let mut st;
        let mut do_next = true;
        loop {
            let was_conn = self.is_connected();
            st = self.poll(cb, wait_for_conn);
            let has_conn = self.is_connected();

            if has_conn && !was_conn {
                stay = true;
            }

            match st {
                StubState::Break => {
                    info!("[GDB] break execution");
                    self.signal_status(TgtStatus::BreakReq, !0);
                }
                StubState::Continue => {
                    info!("[GDB] continue execution");
                    do_next = false;
                }
                StubState::Step => {
                    info!("[GDB] single-step");
                    do_next = false;
                }
                StubState::Disconnect => {
                    info!("[GDB] disconnect");
                    self.signal_status(TgtStatus::None, !0);
                    do_next = false;
                }
                _ => {}
            }

            if !(do_next && stay) {
                break;
            }
        }

        if st != StubState::None && st != StubState::NoConn {
            debug!("[GDB] enter exit: {st:?}");
        }
        st
    }

    /// kind: 2=thumb, 3=thumb2 (not relevant), 4=arm
    pub fn add_bkpt(&mut self, addr: u32, kind: i32) {
        // clear lowest bit to not break on thumb mode weirdnesses
        let addr = addr ^ (addr & 1);
        let np = BpWp { addr, len: 0, kind };

        // already in the map
        if self.bp_list.contains_key(&addr) {
            return;
        }

        self.bp_list.insert(addr, np);

        debug!("[GDB] added bkpt:");
        for (i, (addr, bp)) in self.bp_list.iter().enumerate() {
            debug!("\t[{i}]: addr={addr:08x}, kind={}", bp.kind);
        }
    }

    /// kind: 2=read, 3=write, 4=rdwr
    pub fn add_watchpt(&mut self, addr: u32, len: u32, kind: i32) {
        let np = BpWp { addr, len, kind };

        for i in 0..self.wp_list.len() {
            let wp = &mut self.wp_list[i];
            if wp.addr > addr {
                self.wp_list.insert(i, np);
                return;
            } else if wp.addr == addr && wp.kind == kind {
                if wp.len < len {
                    wp.len = len;
                }
                return;
            }
        }

        self.wp_list.push(np);
    }

    pub fn del_bkpt(&mut self, addr: u32, _kind: i32) {
        let addr = addr ^ (addr & 1);
        self.bp_list.remove(&addr);
    }

    pub fn del_watchpt(&mut self, addr: u32, _len: u32, kind: i32) {
        for i in 0..self.wp_list.len() {
            let wp = self.wp_list[i];
            if wp.addr == addr && wp.kind == kind {
                self.wp_list.remove(i);
                return;
            } else if wp.addr > addr {
                return;
            }
        }
    }

    pub fn del_all_bp_wp(&mut self) {
        self.bp_list.clear();
        self.wp_list.clear();
    }

    pub fn check_bkpt(
        &mut self,
        cb: &mut dyn StubCallbacks,
        addr: u32,
        enter: bool,
        stay: bool,
    ) -> StubState {
        // clear lowest bit to not break on thumb mode weirdnesses
        let addr = addr ^ (addr & 1);

        if !self.bp_list.contains_key(&addr) {
            return StubState::CheckNoHit;
        }

        if enter {
            let r = self.enter(cb, stay, TgtStatus::Bkpt, addr, false);
            debug!("[GDB] ENTER st={r:?}");
            r
        } else {
            self.signal_status(TgtStatus::Bkpt, addr);
            StubState::None
        }
    }

    pub fn check_watchpt(
        &mut self,
        cb: &mut dyn StubCallbacks,
        addr: u32,
        kind: i32,
        enter: bool,
        stay: bool,
    ) -> StubState {
        let hit =
            self.wp_list.iter().take_while(|wp| wp.addr <= addr).any(|wp| {
                addr >= wp.addr && addr < wp.addr.wrapping_add(wp.len) && wp.kind == kind
            });
        if !hit {
            return StubState::CheckNoHit;
        }

        if enter {
            self.enter(cb, stay, TgtStatus::Watchpt, addr, false)
        } else {
            self.signal_status(TgtStatus::Watchpt, addr);
            StubState::None
        }
    }

    pub fn resp(&mut self, data1: &[u8], data2: &[u8]) -> i32 {
        self.resp_ack(data1, data2, self.no_ack)
    }

    /// `RespFmt`: what does not fit in a packet is cut off.
    pub fn resp_fmt(&mut self, args: fmt::Arguments<'_>) -> i32 {
        let text = args.to_string();
        let max = GDBPROTO_BUFFER_CAPACITY.wrapping_sub(5);
        let mut len = text.len();
        if len >= max {
            error!(
                "[GDB] truncated response in send_fmt()! (lost {} bytes)",
                len.wrapping_sub(max)
            );
            len = max;
        }
        self.resp(&text.as_bytes()[..len], &[])
    }

    pub fn resp_str(&mut self, s: &str) -> i32 {
        self.resp(s.as_bytes(), &[])
    }
}
