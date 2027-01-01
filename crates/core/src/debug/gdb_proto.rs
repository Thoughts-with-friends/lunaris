// Copyright 2016-2026 melonDS team
// Ported to Rust from melonDS. GPL-3.0-or-later.

//! `debug/GdbProto.cpp`: packets in and out, with their acks.

use std::{
    io::{ErrorKind, Read, Write},
    time::Duration,
};

use super::{
    gdb_stub::{GDBPROTO_BUFFER_CAPACITY, GdbStub, ReadResult},
    hexutil::{hex2nyb, hexfmt8},
};
use crate::logging::{debug, error};

/*
 * TODO commands to support:
 * m M g G c s p P H
 * ? D r
 * qC qfThreadInfo qsThreadInfo
 * z0 Z0 z1 Z1 z4 Z4
 * qCRC
 * vAttach;addr
 * vKill;pid
 * qRcmd? qSupported?
 */

/// Where [`GdbStub::try_parse_packet`] found a packet.
#[derive(Clone, Copy)]
struct Packet {
    start: usize,
    size: usize,
    content_size: usize,
}

impl GdbStub {
    fn try_parse_packet(&self, start: usize) -> (ReadResult, Option<Packet>) {
        let buf = &self.recv_buffer[..self.recv_buffer_filled];
        let mut i = start;
        while i < buf.len() {
            let cur_char = buf[i];
            i = i.wrapping_add(1);
            match cur_char {
                b'\x04' => return (ReadResult::Eof, None),
                b'\x03' => {
                    let start = i.wrapping_sub(1);
                    return (ReadResult::Break, Some(Packet { start, size: 1, content_size: 1 }));
                }
                b'+' | b'-' => {}
                b'$' => {
                    let packet_start = i;
                    let mut checksum_got = 0_u8;
                    while i < buf.len() {
                        let cur_char = buf[i];
                        if cur_char == b'#' && i.wrapping_add(2) < buf.len() {
                            let checksum_should = hex2nyb(buf[i.wrapping_add(1)]).wrapping_shl(4)
                                | hex2nyb(buf[i.wrapping_add(2)]);

                            debug!(
                                "[GDB] found pkt, checksumGot: {checksum_should:02x} vs {checksum_got:02x}"
                            );

                            if checksum_should != checksum_got {
                                return (ReadResult::CksumErr, None);
                            }

                            let content_size = i.wrapping_sub(packet_start);
                            let packet = Packet {
                                start: packet_start,
                                size: content_size.wrapping_add(3),
                                content_size,
                            };
                            return (ReadResult::CmdRecvd, Some(packet));
                        }
                        checksum_got = checksum_got.wrapping_add(cur_char);

                        i = i.wrapping_add(1);
                    }
                }
                _ => {
                    error!(
                        "[GDB] Received unknown character {} ({cur_char})",
                        char::from(cur_char)
                    );
                    return (ReadResult::Wut, None);
                }
            }
        }

        (ReadResult::NoPacket, None)
    }

    fn parse_and_setup_packet(&mut self) -> ReadResult {
        // This complicated logic seems to be unfortunately necessary
        // to handle the case of packet resends when we answered too slowly.
        // GDB only expects a single response (as it assumes the previous packet was dropped)
        let mut i = 0;
        let mut prev: Option<(Packet, ReadResult)> = None;
        loop {
            let (result, packet) = self.try_parse_packet(i);
            let packet = match (result, packet) {
                (ReadResult::NoPacket, _) => break,
                (ReadResult::CmdRecvd | ReadResult::Break, Some(packet)) => packet,
                _ => return result,
            };

            // looks like there is a different packet coming up
            // so we quit here
            if let Some((p, _)) = prev {
                let content =
                    &self.recv_buffer[packet.start..packet.start.wrapping_add(packet.content_size)];
                let prev_content = &self.recv_buffer[p.start..p.start.wrapping_add(p.content_size)];
                if content != prev_content {
                    debug!(
                        "[GDB] found differing packet further back {} {}",
                        packet.content_size, p.content_size
                    );
                    break;
                }
            }

            i = packet.start.wrapping_add(packet.size);
            prev = Some((packet, result));
        }

        let Some((p, result)) = prev else {
            return ReadResult::NoPacket;
        };

        self.cmdbuf.clear();
        self.cmdbuf
            .extend_from_slice(&self.recv_buffer[p.start..p.start.wrapping_add(p.content_size)]);

        let end = p.start.wrapping_add(p.size);
        self.recv_buffer.copy_within(end..self.recv_buffer_filled, 0);
        self.recv_buffer_filled = self.recv_buffer_filled.wrapping_sub(end);

        result
    }

    pub(super) fn msg_recv(&mut self) -> ReadResult {
        let result = self.parse_and_setup_packet();
        if result != ReadResult::NoPacket {
            return result;
        }

        loop {
            let Some(conn) = self.conn.as_mut() else {
                return ReadResult::NoPacket;
            };
            let _ = conn.set_nonblocking(true);
            let received = conn.read(&mut self.recv_buffer[self.recv_buffer_filled..]);
            debug!("[GDB] receiving from stream {received:?}");
            match received {
                Ok(n) if n > 0 => self.recv_buffer_filled = self.recv_buffer_filled.wrapping_add(n),
                _ => return ReadResult::NoPacket,
            }

            let result = self.parse_and_setup_packet();
            if result != ReadResult::NoPacket {
                return result;
            }
        }
    }

    /// `poll()` on the client: `Some(true)` when it sent something,
    /// `Some(false)` when it hung up, `None` when nothing happens.
    pub(super) fn readable(&mut self, wait: bool) -> Option<bool> {
        let conn = self.conn.as_mut()?;
        let _ = conn.set_nonblocking(!wait);
        let _ = conn.set_read_timeout(None);
        let mut byte = [0];
        match conn.peek(&mut byte) {
            Ok(0) => Some(false),
            Ok(_) => Some(true),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => None,
            Err(_) => Some(false),
        }
    }

    /// `send()`: bytes sent, or -1.
    fn send(&mut self, data: &[u8]) -> isize {
        let Some(conn) = self.conn.as_mut() else {
            return -1;
        };
        let _ = conn.set_nonblocking(false);
        match conn.write_all(data) {
            Ok(()) => data.len().cast_signed(),
            Err(_) => -1,
        }
    }

    pub(super) fn send_ack(&mut self) -> isize {
        if self.no_ack {
            return 1;
        }

        debug!("[GDB] send ack");
        self.send(b"+")
    }

    pub(super) fn send_nak(&mut self) -> isize {
        if self.no_ack {
            return 1;
        }

        debug!("[GDB] send nak");
        self.send(b"-")
    }

    pub(super) fn wait_ack_blocking(&mut self, ackp: &mut u8, to_ms: u64) -> i32 {
        let Some(conn) = self.conn.as_mut() else {
            return -1;
        };
        let _ = conn.set_nonblocking(false);
        let _ = conn.set_read_timeout(Some(Duration::from_millis(to_ms)));
        let mut byte = [0];
        let r = conn.read(&mut byte);
        let _ = conn.set_read_timeout(None);
        match r {
            Ok(1) => {
                *ackp = byte[0];
                0
            }
            _ => -1,
        }
    }

    pub(super) fn resp_ack(&mut self, data1: &[u8], data2: &[u8], noack: bool) -> i32 {
        let totallen = data1.len().wrapping_add(data2.len());

        if totallen >= GDBPROTO_BUFFER_CAPACITY {
            error!("[GDB] packet with len {totallen} can't fit in buffer!");
            return -42;
        }

        let mut resp_buf = Vec::with_capacity(totallen.wrapping_add(4));
        resp_buf.push(b'$');
        let mut cksum = 0_u8;
        for &b in data1.iter().chain(data2) {
            cksum = cksum.wrapping_add(b);
            resp_buf.push(b);
        }
        resp_buf.push(b'#');
        hexfmt8(&mut resp_buf, cksum);

        let mut tries = 0_u32;
        loop {
            debug!("[GDB] send resp: '{}'", String::from_utf8_lossy(&resp_buf));
            if self.send(&resp_buf) < 0 {
                return -1;
            }

            if noack {
                break;
            }

            let mut ack = 0;
            let r = self.wait_ack_blocking(&mut ack, 2000);
            debug!("[GDB] got ack: '{}'", char::from(ack));
            if r == 0 && ack == b'+' {
                break;
            }

            tries = tries.wrapping_add(1);
            if tries >= 3 {
                break;
            }
        }

        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_with(input: &[u8]) -> GdbStub {
        let mut stub = GdbStub::new();
        stub.recv_buffer[..input.len()].copy_from_slice(input);
        stub.recv_buffer_filled = input.len();
        stub
    }

    #[test]
    fn a_packet_needs_its_checksum() {
        let mut stub = stub_with(b"+$g#67");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::CmdRecvd);
        assert_eq!(stub.cmdbuf, b"g");
        assert_eq!(stub.recv_buffer_filled, 0);

        let mut stub = stub_with(b"$g#00");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::CksumErr);

        // the checksum is not all there yet
        let mut stub = stub_with(b"$g#6");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::NoPacket);
    }

    #[test]
    fn resent_packets_count_once() {
        // GDB resends when the stub answered too slowly; the next one waits
        let mut stub = stub_with(b"$g#67$g#67$?#3f");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::CmdRecvd);
        assert_eq!(stub.cmdbuf, b"g");
        assert_eq!(&stub.recv_buffer[..stub.recv_buffer_filled], b"$?#3f");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::CmdRecvd);
        assert_eq!(stub.cmdbuf, b"?");
    }

    #[test]
    fn control_characters() {
        let mut stub = stub_with(b"\x03");
        assert_eq!(stub.parse_and_setup_packet(), ReadResult::Break);
        assert_eq!(stub_with(b"\x04").parse_and_setup_packet(), ReadResult::Eof);
        assert_eq!(stub_with(b"x").parse_and_setup_packet(), ReadResult::Wut);
    }
}
