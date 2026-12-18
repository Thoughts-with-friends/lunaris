//! `NonStupidBitfield.h`: like a bitset but less stupid and optimised for our
//! use case (keeping track of memory invalidations).

/// `WORDS * 64` bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitField<const WORDS: usize> {
    pub data: [u64; WORDS],
}

impl<const WORDS: usize> Default for BitField<WORDS> {
    fn default() -> Self {
        Self { data: [0; WORDS] }
    }
}

/// `count` ones from bit `start` on; `start + count` may not exceed 64.
const fn ones(start: u32, count: u32) -> u64 {
    (u64::MAX >> 64_u32.wrapping_sub(count).wrapping_rem(64)).wrapping_shl(start)
}

impl<const WORDS: usize> BitField<WORDS> {
    pub const fn clear(&mut self) {
        self.data = [0; WORDS];
    }

    #[inline(always)]
    pub const fn set(&mut self, idx: u32) {
        self.data[(idx >> 6) as usize] |= 1_u64.wrapping_shl(idx);
    }

    #[inline(always)]
    #[must_use]
    pub const fn get(&self, idx: u32) -> bool {
        self.data[(idx >> 6) as usize] & 1_u64.wrapping_shl(idx) != 0
    }

    /// The words `start..start + count` touches, with the bits it covers.
    pub(crate) fn range_masks(start: u32, count: u32) -> impl Iterator<Item = (usize, u64)> {
        let end = start.wrapping_add(count);
        (start >> 6..end.wrapping_add(0x3F) >> 6).map(move |word| {
            let base = word << 6;
            let from = start.max(base).wrapping_sub(base);
            let to = end.min(base.wrapping_add(64)).wrapping_sub(base);
            (word as usize, ones(from, to.wrapping_sub(from)))
        })
    }

    pub fn set_range(&mut self, start: u32, count: u32) {
        for (word, mask) in Self::range_masks(start, count) {
            self.data[word] |= mask;
        }
    }

    #[must_use]
    pub fn check_range(&self, start: u32, count: u32) -> bool {
        Self::range_masks(start, count).any(|(word, mask)| self.data[word] & mask != 0)
    }

    #[must_use]
    pub fn any(&self) -> bool {
        self.data.iter().any(|word| *word != 0)
    }

    /// The set bits in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = u32> {
        self.data.into_iter().zip(0_u32..).flat_map(|(mut word, i)| {
            std::iter::from_fn(move || {
                let bit = word.trailing_zeros();
                (bit < 64).then(|| {
                    word &= word.wrapping_sub(1);
                    (i << 6) | bit
                })
            })
        })
    }

    pub fn merge(&mut self, other: &Self) {
        for (word, other) in self.data.iter_mut().zip(other.data) {
            *word |= other;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_cross_words() {
        for (start, count) in [(0, 1), (0, 64), (60, 8), (3, 189), (64, 128), (191, 1)] {
            let mut field = BitField::<3>::default();
            field.set_range(start, count);
            let end = start + count;
            assert!(field.iter().eq(start..end), "{start}+{count}");
            assert!((0..192).all(|bit| field.get(bit) == (start..end).contains(&bit)));
            assert!(field.check_range(end - 1, 1) && field.any());
            assert!(end == 192 || !field.check_range(end, 192 - end));
        }
    }
}
