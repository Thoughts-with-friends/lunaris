//! `WifiAP.cpp`: an access point in range of the console, its way to the
//! network.
//!
//! ```text
//!   Wifi ── 802.11 frame ──► send_packet ─┬─ management: the AP replies itself
//!        ◄─ beacon, replies ─ recv_packet  └─ data: Ethernet frame ──► Platform
//! ```
//!
//! Packet format: 12-byte TX header + original 802.11 frame.

use crate::{
    logging::{debug, error, warn},
    platform::Platform,
    spi_firmware::read16,
};

pub const AP_NAME: &str = "melonAP";
pub const AP_MAC: [u8; 6] = [0x00, 0xF0, 0x77, 0x77, 0x77, 0x77];
pub const AP_CHANNEL: u8 = 6;

const BROADCAST: [u8; 6] = [0xFF; 6];

/// Supported rates, as an information element.
const RATES: [u8; 4] = [0x01, 0x02, 0x82, 0x84];
/// What encapsulates Ethernet types in 802.11 data.
const SNAP_HEADER: [u8; 6] = [0xAA, 0xAA, 0x03, 0x00, 0x00, 0x00];

/// this is a lazy AP, we only keep track of one client
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClientStatus {
    Disconnected,
    Authenticated,
    Associated,
}

pub struct WifiAp {
    us_counter: u64,
    seq_no: u16,
    beacon_due: bool,
    /// The reply to the last management frame, until the client takes it.
    reply: Option<Vec<u8>>,
    lan_buffer: Box<[u8; 2048]>,
    client_status: ClientStatus,
}

impl Default for WifiAp {
    fn default() -> Self {
        Self {
            // random starting point for the counter
            us_counter: 0x4_2888_8000,
            seq_no: 0x0120,
            beacon_due: false,
            reply: None,
            lan_buffer: Box::new([0; 2048]),
            client_status: ClientStatus::Disconnected,
        }
    }
}

impl WifiAp {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub const fn ms_timer(&mut self) {
        self.us_counter = self.us_counter.wrapping_add(0x400);

        if self.us_counter & 0x1_FC00 == 0 {
            // send beacon every 128ms
            self.beacon_due = true;
        }
    }

    /// An 802.11 header; the duration is 0.
    fn frame(&mut self, control: u16, addresses: [&[u8]; 3]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(0x80);
        frame.extend(control.to_le_bytes());
        frame.extend([0; 2]);
        addresses.iter().for_each(|mac| frame.extend_from_slice(mac));
        frame.extend(self.seq_no.to_le_bytes());
        self.seq_no = self.seq_no.wrapping_add(0x10);
        frame
    }

    /// What beacons and probe responses start with.
    fn add_beacon_body(&self, frame: &mut Vec<u8>, tim: &[u8]) {
        frame.extend(self.us_counter.to_le_bytes());
        frame.extend(128_u16.to_le_bytes()); // beacon interval
        frame.extend(0x0021_u16.to_le_bytes()); // capability
        frame.extend(RATES);
        frame.extend([0x03, 0x01, AP_CHANNEL]); // current channel
        frame.extend_from_slice(tim);
        frame.extend([0x00, AP_NAME.len() as u8]);
        frame.extend(AP_NAME.bytes());
    }

    /// Returns how much of the frame was taken.
    fn handle_management_frame(&mut self, data: &[u8]) -> usize {
        // TODO: perfect this
        // noting that frames sent pre-auth/assoc don't have a proper BSSID

        if self.reply.is_some() {
            warn!("wifiAP: can't reply!!");
            return 0;
        }

        let subtype = (read16(data, 0) >> 4) & 0xF;
        if subtype != 0x4 && data[16..22] != AP_MAC {
            return 0; // check BSSID
        }

        let client = &data[10..16];
        let reply = |ap: &mut Self, control| ap.frame(control, [client, &AP_MAC, &AP_MAC]);
        let halves = |vals: [u16; 3]| vals.into_iter().flat_map(u16::to_le_bytes);
        let reply = match subtype {
            // assoc request
            0x0 => {
                if self.client_status != ClientStatus::Authenticated {
                    error!("wifiAP: bad assoc request, needs auth prior");
                    return 0;
                }

                let mut frame = reply(self, 0x0010);
                // capability, status (success), assoc ID
                frame.extend(halves([0x0021, 0, 0xC001]));
                frame.extend(RATES);
                self.client_status = ClientStatus::Associated;
                debug!("wifiAP: client associated");
                frame
            }
            // probe request
            // Nintendo's WFC setup util sends probe requests when searching for APs
            // these should be replied with a probe response, which is almost like a beacon
            0x4 => {
                let mut frame = reply(self, 0x0050);
                self.add_beacon_body(&mut frame, &[]);
                frame
            }
            // deassoc
            0xA => {
                let mut frame = reply(self, 0x00A0);
                frame.extend(3_u16.to_le_bytes()); // reason code
                self.client_status = ClientStatus::Authenticated;
                debug!("wifiAP: client deassociated");
                frame
            }
            // auth
            0xB => {
                let mut frame = reply(self, 0x00B0);
                // auth algorithm (open), auth sequence, status code (success)
                frame.extend(halves([0, 2, 0]));
                self.client_status = ClientStatus::Authenticated;
                debug!("wifiAP: client authenticated");
                frame
            }
            // deauth
            0xC => {
                let mut frame = reply(self, 0x00C0);
                frame.extend(3_u16.to_le_bytes()); // reason code
                self.client_status = ClientStatus::Disconnected;
                debug!("wifiAP: client deauthenticated");
                frame
            }
            _ => {
                warn!("wifiAP: unknown management frame type {subtype:X}");
                return 0;
            }
        };
        self.reply = Some(reply);
        data.len()
    }

    /// Returns how much of the frame was taken.
    pub fn send_packet(&mut self, platform: &mut dyn Platform, data: &[u8]) -> usize {
        // Shorter than the headers is nothing an AP understands.
        if data.len() < 12 + 24 || data[9] != AP_CHANNEL {
            return 0;
        }
        let data = &data[12..];

        let framectl = read16(data, 0);
        match (framectl >> 2) & 0x3 {
            0 => self.handle_management_frame(data),
            2 => {
                if framectl & 0x0300 != 0x0100 {
                    error!("wifiAP: got data frame with bad fromDS/toDS bits {framectl:04X}");
                    return 0;
                }

                // TODO: WFC patch??

                if data.get(24..30) == Some(&SNAP_HEADER) && data.len() >= 36 {
                    if self.client_status != ClientStatus::Associated {
                        warn!("wifiAP: trying to send shit without being associated");
                        return 0;
                    }

                    // destination, source, then the type and the payload without the FCS
                    let payload = &data[30..data.len().saturating_sub(4)];
                    let frame = [&data[16..22], &data[10..16], payload].concat();
                    platform.net_send_packet(&frame);
                }
                data.len()
            }
            // control: TODO ???
            _ => 0,
        }
    }

    /// Puts a whole packet into `data`.
    fn deliver(data: &mut [u8], mut frame: Vec<u8>) -> usize {
        // no idea what is the ideal padding there
        // but in the case of management frames the padding shouldn't be counted as an information
        // element (theory: the hardware just doesn't touch the space between the frame and the FCS)
        frame.resize(frame.len().next_multiple_of(4), 0xFF);
        frame.extend(0xDEAD_BEEF_u32.to_le_bytes()); // checksum. doesn't matter for now

        let [len_lo, len_hi] = (frame.len() as u16).to_le_bytes();
        data[..12].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 20, AP_CHANNEL, len_lo, len_hi]);
        data[12..][..frame.len()].copy_from_slice(&frame);
        frame.len().wrapping_add(12)
    }

    /// The length of the packet written to `data`, 0 if there was none. `mac`
    /// is the client's.
    pub fn recv_packet(
        &mut self,
        platform: &mut dyn Platform,
        data: &mut [u8; 2048],
        mac: [u8; 6],
    ) -> usize {
        if self.beacon_due {
            self.beacon_due = false;

            // craft beacon
            let mut frame = self.frame(0x0080, [&BROADCAST, &AP_MAC, &AP_MAC]);
            self.add_beacon_body(&mut frame, &[0x05, 0x04, 0, 0, 0, 0]);
            return Self::deliver(data, frame);
        }

        if let Some(reply) = self.reply.take() {
            return Self::deliver(data, reply);
        }

        if self.client_status != ClientStatus::Associated {
            return 0;
        }

        loop {
            let len = platform.net_recv_packet(&mut *self.lan_buffer);
            if len == 0 {
                return 0;
            }
            // What does not fit a frame with its headers is no Ethernet frame either.
            if !(14..=1900).contains(&len) {
                continue;
            }

            let (headers, payload) = self.lan_buffer[..len].split_at(12);
            let (headers, payload) = (headers.to_vec(), payload.to_vec());
            let (dst, src) = headers.split_at(6);
            // check destination MAC
            if (dst != BROADCAST && dst != mac) || src == mac {
                continue;
            }

            // packet is good
            let mut frame = self.frame(0x0208, [dst, &AP_MAC, src]);
            frame.extend(SNAP_HEADER);
            frame.extend(payload);
            return Self::deliver(data, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: [u8; 6] = [0x00, 0x09, 0xBF, 1, 2, 3];

    #[derive(Default)]
    struct Lan {
        sent: Vec<Vec<u8>>,
        waiting: Vec<Vec<u8>>,
    }

    impl Platform for Lan {
        fn net_send_packet(&mut self, data: &[u8]) {
            self.sent.push(data.into());
        }

        fn net_recv_packet(&mut self, data: &mut [u8]) -> usize {
            let packet = self.waiting.pop().unwrap_or_default();
            data[..packet.len()].copy_from_slice(&packet);
            packet.len()
        }
    }

    fn packet(control: u16, body: &[u8]) -> Vec<u8> {
        let mut packet = vec![0; 12];
        packet[9] = AP_CHANNEL;
        packet.extend(control.to_le_bytes());
        packet.extend([0; 2]);
        packet.extend([AP_MAC, CLIENT, AP_MAC].concat());
        packet.extend([0; 2]);
        packet.extend(body);
        packet
    }

    #[test]
    fn connects_and_passes_data() {
        let (mut ap, mut lan) = (WifiAp::default(), Lan::default());
        let mut data = [0; 2048];

        assert_eq!(ap.send_packet(&mut lan, &packet(0x0000, &[0; 4])), 0, "not authenticated");
        for (request, response) in [(0x00B0, 0x00B0), (0x0000, 0x0010)] {
            assert_ne!(ap.send_packet(&mut lan, &packet(request, &[0; 10])), 0);
            let len = ap.recv_packet(&mut lan, &mut data, CLIENT);
            assert_eq!(usize::from(read16(&data, 10)), len.wrapping_sub(12));
            assert_eq!((read16(&data, 12), &data[16..22]), (response, &CLIENT[..]));
            assert_eq!(ap.recv_packet(&mut lan, &mut data, CLIENT), 0);
        }

        let body = [&SNAP_HEADER[..], b"\x08\x00payload", &[9; 4]].concat();
        ap.send_packet(&mut lan, &packet(0x0108, &body));
        assert_eq!(lan.sent, [[&AP_MAC[..], &CLIENT, b"\x08\x00payload"].concat()]);

        lan.waiting.push([&CLIENT[..], &AP_MAC, b"\x08\x06abc"].concat());
        lan.waiting.push([&AP_MAC[..], &CLIENT, b"\x08\x06for another"].concat());
        let len = ap.recv_packet(&mut lan, &mut data, CLIENT);
        assert_eq!(data[12..14], [0x08, 0x02]);
        assert_eq!(data[42..48], *b"\x08\x06abc\xFF");
        assert_eq!(data[len.wrapping_sub(4)..len], [0xEF, 0xBE, 0xAD, 0xDE]);
    }

    #[test]
    fn beacons_every_128_ms() {
        let mut ap = WifiAp::default();
        let mut data = [0; 2048];
        let beacons = (0..256).filter(|_| {
            ap.ms_timer();
            ap.recv_packet(&mut Lan::default(), &mut data, CLIENT) != 0
        });
        assert_eq!(beacons.count(), 2);
        assert!(data.windows(7).any(|name| name == AP_NAME.as_bytes()));
    }
}
