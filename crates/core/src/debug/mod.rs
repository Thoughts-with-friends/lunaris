// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `src/debug/`: the GDB stub, one per CPU.
//!
//! A CPU with a stub runs its GDB interpreter (`execute::<true>`), which asks
//! the stub before each instruction whether a breakpoint or a step stops it
//! there. It is off while the JIT is on, as in melonDS.

pub mod gdb_arch;
mod gdb_cmds;
mod gdb_proto;
pub mod gdb_stub;
pub mod hexutil;

/// `GDBArgs` (`Args.h`): the ports the CPUs' stubs listen on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GdbArgs {
    pub port_arm7: u16,
    pub port_arm9: u16,
    pub arm7_break_on_startup: bool,
    pub arm9_break_on_startup: bool,
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        io::{Read, Write},
        net::TcpStream,
        thread,
        time::Duration,
    };

    use super::{
        gdb_arch::Register,
        gdb_stub::{GdbStub, StubCallbacks, StubState, TgtStatus},
    };

    /// A CPU of 39 registers and 64 KiB of memory.
    struct Fake {
        regs: [u32; 39],
        mem: Vec<u8>,
        resets: u32,
    }

    impl StubCallbacks for Fake {
        fn get_cpu(&self) -> u32 {
            9
        }
        fn read_reg(&mut self, reg: Register) -> u32 {
            self.regs[reg.index()]
        }
        fn write_reg(&mut self, reg: Register, value: u32) {
            self.regs[reg.index()] = value;
        }
        fn read_mem(&mut self, addr: u32, len: u32) -> u32 {
            let at = (addr & 0xFFFF) as usize;
            let n = (len >> 3) as usize;
            let mut bytes = [0; 4];
            bytes[..n].copy_from_slice(&self.mem[at..at.wrapping_add(n)]);
            u32::from_le_bytes(bytes)
        }
        fn write_mem(&mut self, addr: u32, len: u32, value: u32) {
            let at = (addr & 0xFFFF) as usize;
            let n = (len >> 3) as usize;
            self.mem[at..at.wrapping_add(n)].copy_from_slice(&value.to_le_bytes()[..n]);
        }
        fn reset_gdb(&mut self) {
            self.resets = self.resets.wrapping_add(1);
        }
        fn remote_cmd(&mut self, cmd: &[u8]) -> i32 {
            i32::from(cmd != b"reset")
        }
    }

    pub(crate) fn packet(body: &str) -> Vec<u8> {
        let sum = body.bytes().fold(0_u8, u8::wrapping_add);
        format!("${body}#{sum:02x}").into_bytes()
    }

    /// What the stub answers to `body`, acked.
    pub(crate) fn ask(client: &mut TcpStream, body: &str) -> String {
        client.write_all(&packet(body)).unwrap();
        reply(client)
    }

    /// The next packet the stub sends, acked; acks before it are skipped.
    pub(crate) fn reply(client: &mut TcpStream) -> String {
        let mut got = Vec::new();
        let mut byte = [0];
        // its ack, then the answer up to the checksum
        loop {
            client.read_exact(&mut byte).unwrap();
            got.push(byte[0]);
            if got.len() >= 3 && got[got.len().wrapping_sub(3)] == b'#' {
                break;
            }
        }
        client.write_all(b"+").unwrap();
        let text = String::from_utf8(got).unwrap();
        let start = text.find('$').unwrap().wrapping_add(1);
        text[start..text.len().wrapping_sub(3)].to_owned()
    }

    /// A client of the stub on `port`, past the handshake.
    pub(crate) fn connect(port: u16) -> TcpStream {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.write_all(b"+").unwrap();
        let mut ack = [0];
        c.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"+");
        c
    }

    #[test]
    fn a_client_reads_and_writes_the_cpu() {
        let mut stub = GdbStub::new();
        assert!(stub.init(9, 0));
        let port = stub.local_port().unwrap();
        let mut cpu = Fake { regs: [0; 39], mem: vec![0; 0x1_0000], resets: 0 };
        cpu.regs[Register::Pc.index()] = 0x0200_0000;

        let client = thread::spawn(move || {
            let mut c = connect(port);
            let mut ack = [0];

            let mut answers = vec![
                ask(&mut c, "qSupported:swbreak+"),
                ask(&mut c, "?"),
                ask(&mut c, "p f"),
                ask(&mut c, "M100,6:112233445566"),
                ask(&mut c, "m101,4"),
                ask(&mut c, "Z0,2000100,4"),
                ask(&mut c, "qRcmd,7265736574"),
                ask(&mut c, "qXfer:features:read:target.xml:0,10"),
            ];
            answers.push(ask(&mut c, "g")[..8].to_owned());
            // "c" has no answer until the CPU stops again
            c.write_all(&packet("c")).unwrap();
            c.read_exact(&mut ack).unwrap();
            answers
        });

        // as GdbCheckA does at the start of a frame, with break on startup
        let st = stub.enter(&mut cpu, false, TgtStatus::NoEvent, !0, true);
        assert_eq!(st, StubState::Continue);
        let answers = client.join().unwrap();

        assert!(answers[0].starts_with("PacketSize=47B;qXfer:features:read+"));
        assert_eq!(answers[1], "S02");
        // the pc, little-endian
        assert_eq!(answers[2], "00000002");
        assert_eq!(answers[3], "OK");
        assert_eq!(answers[4], "22334455");
        assert_eq!(&cpu.mem[0x100..0x106], &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        assert_eq!(answers[5], "OK");
        assert_eq!(answers[6], "OK");
        assert_eq!(answers[7], "m<target version=");
        assert_eq!(answers[8], "00000000");

        // the breakpoint stops the CPU, and reports why
        assert_eq!(stub.check_bkpt(&mut cpu, 0x0200_0104, false, false), StubState::CheckNoHit);
        assert_eq!(stub.check_bkpt(&mut cpu, 0x0200_0101, false, false), StubState::None);
    }
}
