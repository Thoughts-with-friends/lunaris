//! Port of Steve Reid's public domain SHA-1, `src/sha1` in melonDS.

/// `SHA1_CTX`
#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    /// Message length in bits.
    count: u64,
    buffer: [u8; 64],
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1 {
    /// `SHA1Init`
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0],
            count: 0,
            buffer: [0; 64],
        }
    }

    /// `SHA1Transform`: hashes a single 512-bit block.
    fn transform(state: &mut [u32; 5], block: &[u8]) {
        let mut w = [0_u32; 80];
        for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80_usize {
            let back = |n: usize| w[i.wrapping_sub(n)];
            w[i] = (back(3) ^ back(8) ^ back(14) ^ back(16)).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, &w) in w.iter().enumerate() {
            let (f, k) = match i {
                0..20 => ((b & (c ^ d)) ^ d, 0x5A82_7999),
                20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..60 => (((b | c) & d) | (b & c), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t =
                a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }

    /// `SHA1Update`
    pub fn update(&mut self, mut data: &[u8]) {
        let used = (self.count >> 3) as usize & 63;
        self.count = self.count.wrapping_add((data.len() as u64) << 3);

        let end = used.wrapping_add(data.len());
        if end >= 64 {
            let (head, rest) = data.split_at(64_usize.wrapping_sub(used));
            self.buffer[used..].copy_from_slice(head);
            Self::transform(&mut self.state, &self.buffer);
            let mut blocks = rest.chunks_exact(64);
            for block in &mut blocks {
                Self::transform(&mut self.state, block);
            }
            data = blocks.remainder();
            self.buffer[..data.len()].copy_from_slice(data);
        } else {
            self.buffer[used..end].copy_from_slice(data);
        }
    }

    /// `SHA1Final`: adds padding and returns the message digest.
    #[must_use]
    pub fn finish(mut self) -> [u8; 20] {
        let count = self.count.to_be_bytes();
        self.update(&[0x80]);
        while self.count & 504 != 448 {
            self.update(&[0]);
        }
        self.update(&count);

        let mut digest = [0; 20];
        for (out, s) in digest.chunks_exact_mut(4).zip(self.state) {
            out.copy_from_slice(&s.to_be_bytes());
        }
        digest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(digest: [u8; 20]) -> String {
        digest.iter().map(|b| format!("{b:02X}")).collect()
    }

    fn sha1(data: &[u8]) -> String {
        let mut ctx = Sha1::new();
        ctx.update(data);
        hex(ctx.finish())
    }

    /// The vectors quoted in `sha1.c` (FIPS PUB 180-1).
    #[test]
    fn fips_180_1_vectors() {
        assert_eq!(sha1(b"abc"), "A9993E364706816ABA3E25717850C26C9CD0D89D");
        assert_eq!(
            sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983E441C3BD26EBAAE4AA1F95129E5E54670F1"
        );
        assert_eq!(sha1(&vec![b'a'; 1_000_000]), "34AA973CD4C4DAA4F61EEB2BDBAD27316534016F");
    }

    #[test]
    fn split_updates_hash_the_same() {
        let data: Vec<u8> = (0..=255).cycle().take(1000).collect();
        let whole = sha1(&data);
        for size in [1, 3, 63, 64, 65, 200] {
            let mut ctx = Sha1::new();
            data.chunks(size).for_each(|c| ctx.update(c));
            assert_eq!(hex(ctx.finish()), whole, "chunks of {size}");
        }
    }
}
