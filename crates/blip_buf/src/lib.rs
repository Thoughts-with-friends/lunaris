//! Port of blip_buf (Shay Green, LGPL-2.1-or-later), `src/blip-buf` in melonDS.
//!
//! Resamples amplitude changes ("deltas") placed at input-clock times to the
//! output rate, with a band-limited step so the result does not alias.

const PRE_SHIFT: u32 = 32;
const TIME_BITS: u32 = PRE_SHIFT.wrapping_add(20);
const TIME_UNIT: u64 = 1 << TIME_BITS;
const BASS_SHIFT: u32 = 9; // affects high-pass filter breakpoint frequency
const END_FRAME_EXTRA: usize = 2; // allows deltas slightly after frame length
const HALF_WIDTH: usize = 8;
const FULL_WIDTH: usize = HALF_WIDTH.wrapping_mul(2);
const BUF_EXTRA: usize = FULL_WIDTH.wrapping_add(END_FRAME_EXTRA);
const PHASE_BITS: u32 = 5;
const PHASE_COUNT: usize = 1 << PHASE_BITS;
const DELTA_BITS: u32 = 15;
const DELTA_UNIT: i32 = 1 << DELTA_BITS;
const FRAC_BITS: u32 = TIME_BITS.wrapping_sub(PRE_SHIFT);

/// Maximum `clock_rate / sample_rate` ratio.
pub const BLIP_MAX_RATIO: u64 = 1 << 20;
/// Maximum number of samples that can be generated from one time frame.
pub const BLIP_MAX_FRAME: u32 = 4000;

/// Sample buffer that resamples to the output rate and accumulates samples
/// until they are read out.
pub struct Blip {
    factor: u64,
    offset: u64,
    avail: usize,
    size: usize,
    integrator: i32,
    samples: Vec<i32>,
}

impl Blip {
    /// A buffer holding at most `size` samples, at `BLIP_MAX_RATIO` clocks per
    /// sample until [`Self::set_rates`] is called.
    #[must_use]
    pub fn new(size: usize) -> Self {
        let mut blip = Self {
            factor: TIME_UNIT.wrapping_div(BLIP_MAX_RATIO),
            offset: 0,
            avail: 0,
            size,
            integrator: 0,
            samples: vec![0; size.saturating_add(BUF_EXTRA)],
        };
        blip.clear();
        blip
    }

    /// Sets the approximate input clock rate and output sample rate.
    pub fn set_rates(&mut self, clock_rate: f64, sample_rate: f64) {
        let factor = TIME_UNIT as f64 * sample_rate / clock_rate;
        self.factor = factor as u64;

        // Fails if clock_rate exceeds maximum, relative to sample_rate
        debug_assert!((0.0..1.0).contains(&(factor - self.factor as f64)));

        if (self.factor as f64) < factor {
            self.factor = self.factor.wrapping_add(1);
        }
    }

    /// Clears the entire buffer.
    pub fn clear(&mut self) {
        // factor/2 accommodates either rounding direction of factor.
        self.offset = self.factor.wrapping_div(2);
        self.avail = 0;
        self.integrator = 0;
        self.samples.fill(0);
    }

    /// Length of time frame, in clocks, needed to make `samples` more samples available.
    #[must_use]
    pub fn clocks_needed(&self, samples: usize) -> u32 {
        debug_assert!(self.avail.saturating_add(samples) <= self.size);

        let needed = (samples as u64).wrapping_mul(TIME_UNIT);
        if needed < self.offset {
            return 0;
        }
        needed.wrapping_sub(self.offset).div_ceil(self.factor) as u32
    }

    /// Makes input clocks before `t` available for reading as output samples
    /// and begins a new time frame at `t`.
    pub fn end_frame(&mut self, t: u32) {
        let off = u64::from(t).wrapping_mul(self.factor).wrapping_add(self.offset);
        self.avail = self.avail.wrapping_add((off >> TIME_BITS) as usize);
        self.offset = off & TIME_UNIT.wrapping_sub(1);

        // Fails if buffer size was exceeded
        debug_assert!(self.avail <= self.size);
    }

    /// Number of buffered samples available for reading.
    #[must_use]
    pub const fn samples_avail(&self) -> usize {
        self.avail
    }

    fn remove_samples(&mut self, count: usize) {
        let remain = self.avail.wrapping_add(BUF_EXTRA).wrapping_sub(count);
        self.avail = self.avail.wrapping_sub(count);
        self.samples.copy_within(count..count.wrapping_add(remain), 0);
        self.samples[remain..remain.wrapping_add(count)].fill(0);
    }

    /// Reads and removes at most `count` samples into `out`, writing every
    /// other element if `stereo`. Returns the number of samples read.
    pub fn read_samples(&mut self, out: &mut [i16], count: usize, stereo: bool) -> usize {
        let count = count.min(self.avail);
        if count == 0 {
            return 0;
        }

        let step = if stereo { 2 } else { 1 };
        let mut sum = self.integrator;
        for (i, &delta) in self.samples[..count].iter().enumerate() {
            // Eliminate fraction
            let s = (sum >> DELTA_BITS).clamp(-32768, 32767);
            sum = sum.wrapping_add(delta);
            out[i.wrapping_mul(step)] = s as i16;
            // High-pass filter
            sum = sum.wrapping_sub(s.wrapping_shl(DELTA_BITS.wrapping_sub(BASS_SHIFT)));
        }
        self.integrator = sum;
        self.remove_samples(count);
        count
    }

    /// Fixed-point output position of a clock time, and the sample it falls on.
    fn position(&self, time: u32) -> (u32, usize) {
        let pos = u64::from(time).wrapping_mul(self.factor).wrapping_add(self.offset);
        let fixed = (pos >> PRE_SHIFT) as u32;
        (fixed, self.avail.wrapping_add((fixed >> FRAC_BITS) as usize))
    }

    /// Adds a positive/negative delta into the buffer at the given clock time.
    pub fn add_delta(&mut self, time: u32, delta: i32) {
        let (fixed, start) = self.position(time);
        let out = &mut self.samples[start..start.wrapping_add(FULL_WIDTH)];

        let phase_shift = FRAC_BITS.wrapping_sub(PHASE_BITS);
        let phase = fixed.wrapping_shr(phase_shift) as usize & PHASE_COUNT.wrapping_sub(1);
        let interp = fixed.wrapping_shr(phase_shift.wrapping_sub(DELTA_BITS)) as i32
            & DELTA_UNIT.wrapping_sub(1);
        let delta2 = delta.wrapping_mul(interp) >> DELTA_BITS;
        let delta = delta.wrapping_sub(delta2);

        let mut add = |i: usize, a: i16, b: i16| {
            let v =
                i32::from(a).wrapping_mul(delta).wrapping_add(i32::from(b).wrapping_mul(delta2));
            out[i] = out[i].wrapping_add(v);
        };
        for i in 0..HALF_WIDTH {
            add(i, BL_STEP[phase][i], BL_STEP[phase.wrapping_add(1)][i]);
            // The second half of the step is the first one mirrored.
            let rev = PHASE_COUNT.wrapping_sub(phase);
            let mirrored = FULL_WIDTH.wrapping_sub(1).wrapping_sub(i);
            add(mirrored, BL_STEP[rev][i], BL_STEP[rev.wrapping_sub(1)][i]);
        }
    }

    /// Same as [`Self::add_delta`], but uses faster, lower-quality synthesis.
    pub fn add_delta_fast(&mut self, time: u32, delta: i32) {
        let (fixed, start) = self.position(time);

        let interp = fixed.wrapping_shr(FRAC_BITS.wrapping_sub(DELTA_BITS)) as i32
            & DELTA_UNIT.wrapping_sub(1);
        let delta2 = delta.wrapping_mul(interp);

        let out = &mut self.samples[start.wrapping_add(7)..start.wrapping_add(9)];
        out[0] = out[0].wrapping_add(delta.wrapping_mul(DELTA_UNIT).wrapping_sub(delta2));
        out[1] = out[1].wrapping_add(delta2);
    }
}

/// `Sinc_Generator( 0.9, 0.55, 4.5 )`
#[rustfmt::skip]
static BL_STEP: [[i16; HALF_WIDTH]; PHASE_COUNT.wrapping_add(1)] = [
    [   43, -115,  350, -488, 1136, -914, 5861,21022],
    [   44, -118,  348, -473, 1076, -799, 5274,21001],
    [   45, -121,  344, -454, 1011, -677, 4706,20936],
    [   46, -122,  336, -431,  942, -549, 4156,20829],
    [   47, -123,  327, -404,  868, -418, 3629,20679],
    [   47, -122,  316, -375,  792, -285, 3124,20488],
    [   47, -120,  303, -344,  714, -151, 2644,20256],
    [   46, -117,  289, -310,  634,  -17, 2188,19985],
    [   46, -114,  273, -275,  553,  117, 1758,19675],
    [   44, -108,  255, -237,  471,  247, 1356,19327],
    [   43, -103,  237, -199,  390,  373,  981,18944],
    [   42,  -98,  218, -160,  310,  495,  633,18527],
    [   40,  -91,  198, -121,  231,  611,  314,18078],
    [   38,  -84,  178,  -81,  153,  722,   22,17599],
    [   36,  -76,  157,  -43,   80,  824, -241,17092],
    [   34,  -68,  135,   -3,    8,  919, -476,16558],
    [   32,  -61,  115,   34,  -60, 1006, -683,16001],
    [   29,  -52,   94,   70, -123, 1083, -862,15422],
    [   27,  -44,   73,  106, -184, 1152,-1015,14824],
    [   25,  -36,   53,  139, -239, 1211,-1142,14210],
    [   22,  -27,   34,  170, -290, 1261,-1244,13582],
    [   20,  -20,   16,  199, -335, 1301,-1322,12942],
    [   18,  -12,   -3,  226, -375, 1331,-1376,12293],
    [   15,   -4,  -19,  250, -410, 1351,-1408,11638],
    [   13,    3,  -35,  272, -439, 1361,-1419,10979],
    [   11,    9,  -49,  292, -464, 1362,-1410,10319],
    [    9,   16,  -63,  309, -483, 1354,-1383, 9660],
    [    7,   22,  -75,  322, -496, 1337,-1339, 9005],
    [    6,   26,  -85,  333, -504, 1312,-1280, 8355],
    [    4,   31,  -94,  341, -507, 1278,-1205, 7713],
    [    3,   35, -102,  347, -506, 1238,-1119, 7082],
    [    1,   40, -110,  350, -499, 1190,-1021, 6464],
    [    0,   43, -115,  350, -488, 1136, -914, 5861],
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The same calls as the C library, FNV-1a over the output. Expected value
    /// printed by melonDS's `blip_buf.c`.
    #[test]
    fn matches_the_c_library() {
        let mut blip = Blip::new(2048);
        blip.set_rates(33_513_982.0 / 2.0, 48_000.0);
        let mut rng = 0x1234_5678_u32;
        let mut hash = 0x811C_9DC5_u32;
        for frame in 0..50 {
            for i in 0..200_u32 {
                rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let delta = (((rng >> 8) & 0x3FFF) as i32).wrapping_sub(0x2000);
                if frame & 1 == 0 {
                    blip.add_delta(i.wrapping_mul(700), delta);
                } else {
                    blip.add_delta_fast(i.wrapping_mul(700), delta);
                }
            }
            blip.end_frame(140_000);
            let n = blip.samples_avail();
            let mut out = vec![0_i16; n.wrapping_mul(2)];
            assert_eq!(blip.read_samples(&mut out, n, true), n);
            for s in out.iter().step_by(2) {
                hash = (hash ^ u32::from(*s as u16)).wrapping_mul(0x0100_0193);
            }
        }
        assert_eq!((hash, blip.clocks_needed(100)), (0x893E426D, 34795));
    }
}
