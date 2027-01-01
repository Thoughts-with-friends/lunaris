//! The AAC decoder the DSi's DSP HLE hands its frames to, melonDS's
//! `Platform_AAC.cpp` on Symphonia's AAC-LC decoder rather than FAAD2.

use melon_core::platform::AacDecoder;
use symphonia_codec_aac::AacDecoder as Decoder;
use symphonia_core::{
    audio::{Channels, Position},
    codecs::audio::{
        AudioCodecParameters, AudioDecoder, AudioDecoderOptions, well_known::CODEC_ID_AAC,
    },
    packet::PacketRef,
    units::{Duration, Timestamp},
};

/// The sampling frequencies an MPEG-4 audio config can name; any other is
/// taken as 48 kHz, as `AAC_Configure` does.
const FREQUENCIES: [u32; 9] = [48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000];

/// `AACDecoder`: `None` until configured.
#[derive(Default)]
pub struct Aac {
    decoder: Option<Decoder>,
    /// The samples of the last frame, interleaved.
    samples: Vec<i16>,
}

impl AacDecoder for Aac {
    /// `AAC_Configure`.
    fn configure(&mut self, frequency: i32, channels: i32) -> bool {
        self.decoder = None;
        let rate = u32::try_from(frequency)
            .ok()
            .filter(|rate| FREQUENCIES.contains(rate))
            .unwrap_or(FREQUENCIES[0]);
        let channels = match channels & 0xF {
            1 => Channels::Positioned(Position::FRONT_CENTER),
            2 => Channels::Positioned(Position::FRONT_LEFT | Position::FRONT_RIGHT),
            _ => return false,
        };
        let mut params = AudioCodecParameters::new();
        params.for_codec(CODEC_ID_AAC).with_sample_rate(rate).with_channels(channels);
        self.decoder = Decoder::try_new(&params, &AudioDecoderOptions::default()).ok();
        self.decoder.is_some()
    }

    /// `AAC_DecodeFrame`. Like FAAD2's, the output is stereo either way: a mono
    /// frame is in both channels.
    fn decode_frame(&mut self, input: &[u8], output: &mut [i16]) -> bool {
        let Some(decoder) = &mut self.decoder else { return false };
        let packet = PacketRef::new(0, Timestamp::ZERO, Duration::ZERO, input);
        let Ok(decoded) = decoder.decode_ref(&packet) else { return false };
        let mono = decoded.num_planes() == 1;
        decoded.copy_to_vec_interleaved(&mut self.samples);
        let pairs = output.as_chunks_mut::<2>().0;
        if mono {
            for (pair, sample) in pairs.iter_mut().zip(&self.samples) {
                *pair = [*sample; 2];
            }
        } else {
            for (pair, samples) in pairs.iter_mut().zip(self.samples.as_chunks::<2>().0) {
                *pair = *samples;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configures_what_the_ucode_asks_for() {
        let mut aac = Aac::default();
        assert!(!aac.decode_frame(&[0x21, 0x10], &mut [0; 2048]), "not configured yet");
        assert!(aac.configure(32000, 2));
        assert!(aac.configure(12345, 1), "an unknown rate is 48 kHz");
        assert!(!aac.configure(48000, 3));
        assert!(aac.decoder.is_none());
    }

    /// A raw frame of two channels of silence: a channel pair element whose
    /// channels have no spectral data, then the end element.
    #[test]
    fn decodes_a_silent_stereo_frame() {
        let mut aac = Aac::default();
        assert!(aac.configure(32000, 2));
        let mut output = [1; 2048];
        // CPE, tag 0, common window off; each ICS: global gain 100, long
        // window, max_sfb 0, no pulse/TNS/gain control; then END.
        let frame = silent_cpe();
        assert!(aac.decode_frame(&frame, &mut output));
        assert!(output.iter().all(|&sample| sample == 0));
    }

    /// Packs fields MSB first.
    fn bits(fields: &[(u32, u32)]) -> Vec<u8> {
        let mut bytes: Vec<u8> = Vec::new();
        let mut used = 0_u32;
        for &(value, width) in fields {
            for bit in (0..width).rev() {
                let at = used.wrapping_rem(8);
                if at == 0 {
                    bytes.push(0);
                }
                if let Some(last) = bytes.last_mut() {
                    *last |= u8::from((value >> bit) & 1 != 0) << 7_u32.wrapping_sub(at);
                }
                used = used.wrapping_add(1);
            }
        }
        bytes
    }

    fn silent_cpe() -> Vec<u8> {
        // individual_channel_stream without common window: global_gain(8),
        // ics_info: reserved(1) window_sequence(2) window_shape(1)
        // max_sfb(6) predictor_data_present(1); section data for 0 bands is
        // empty; scale factors for none; pulse(1) tns(1) gain control(1).
        let ics = [(100, 8), (0, 1), (0, 2), (0, 1), (0, 6), (0, 1), (0, 1), (0, 1), (0, 1)];
        let mut fields = vec![(1, 3), (0, 4), (0, 1)];
        fields.extend_from_slice(&ics);
        fields.extend_from_slice(&ics);
        fields.push((7, 3));
        bits(&fields)
    }
}
