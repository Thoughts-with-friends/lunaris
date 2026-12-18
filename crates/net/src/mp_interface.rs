//! `MPInterface.h`: what carries the local wireless of one console to the
//! others.
//!
//! The core's MP callbacks end up here, with the number of the instance that
//! called; [`MpInterface::process`] is called once every video frame.

/// `MPInterfaceType`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MpInterfaceType {
    Dummy = -1,
    Local = 0,
    Lan = 1,
    Netplay = 2,
}

/// `MPPacketHeader`, in front of every frame on the wire: little-endian, 24
/// bytes, as melonDS lays it out on x86.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MpPacketHeader {
    pub magic: u32,
    pub sender_id: u32,
    /// 0=regular 1=CMD 2=reply 3=ack
    pub kind: u32,
    pub length: u32,
    pub timestamp: u64,
}

impl MpPacketHeader {
    pub const SIZE: usize = 24;

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[0..4].copy_from_slice(&self.magic.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.sender_id.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.kind.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.length.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.timestamp.to_le_bytes());
        bytes
    }

    /// `None` if `bytes` is shorter than a header.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; Self::SIZE] = bytes.get(..Self::SIZE)?.try_into().ok()?;
        let word = |at: usize| {
            let mut word = [0; 4];
            word.copy_from_slice(&bytes[at..][..4]);
            u32::from_le_bytes(word)
        };
        let mut timestamp = [0; 8];
        timestamp.copy_from_slice(&bytes[16..24]);
        Some(Self {
            magic: word(0),
            sender_id: word(4),
            kind: word(8),
            length: word(12),
            timestamp: u64::from_le_bytes(timestamp),
        })
    }
}

/// `MPInterface`. `inst` is the number of the calling instance.
///
/// The receive calls return the length of the frame written to the start of
/// `data`, 0 for none; `recv_host_packet` returns -1 when the host is gone.
pub trait MpInterface: Send {
    fn recv_timeout(&self) -> i32;
    fn set_recv_timeout(&mut self, timeout: i32);

    /// Called every video frame.
    fn process(&mut self);

    fn begin(&mut self, inst: i32);
    fn end(&mut self, inst: i32);

    fn send_packet(&mut self, inst: i32, data: &[u8], timestamp: u64) -> i32;
    fn recv_packet(&mut self, inst: i32, data: &mut [u8], timestamp: &mut u64) -> i32;
    fn send_cmd(&mut self, inst: i32, data: &[u8], timestamp: u64) -> i32;
    fn send_reply(&mut self, inst: i32, data: &[u8], timestamp: u64, aid: u16) -> i32;
    fn send_ack(&mut self, inst: i32, data: &[u8], timestamp: u64) -> i32;
    fn recv_host_packet(&mut self, inst: i32, data: &mut [u8], timestamp: &mut u64) -> i32;
    /// Writes the reply of client `aid` at `(aid - 1) * 1024`; returns a bit
    /// per client that replied.
    fn recv_replies(&mut self, inst: i32, data: &mut [u8], timestamp: u64, aidmask: u16) -> u16;
}

#[cfg(test)]
mod tests {
    use super::MpPacketHeader;

    #[test]
    fn headers_round_trip_in_melonds_layout() {
        let header = MpPacketHeader {
            magic: 0x4946_494E,
            sender_id: 1,
            kind: 2 | (3 << 16),
            length: 5,
            timestamp: 6,
        };
        let bytes = header.to_bytes();
        assert_eq!(&bytes[..4], b"NIFI");
        assert_eq!(bytes[16], 6);
        assert_eq!(MpPacketHeader::from_bytes(&bytes), Some(header));
        assert_eq!(MpPacketHeader::from_bytes(&bytes[..23]), None);
    }
}
