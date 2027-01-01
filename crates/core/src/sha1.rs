//! `sha1/sha1.c`: SHA-1 in C by Steve Reid (public domain), which melonDS's
//! DSi NAND code hashes the eMMC CID and the system settings with.

pub const SHA1_DIGEST_SIZE: usize = 20;

#[derive(Clone)]
pub struct Sha1Ctx {
    state: [u32; 5],
    count: [u32; 2],
    buffer: [u8; 64],
}

impl Default for Sha1Ctx {
    fn default() -> Self {
        Self::new()
    }
}

/// `blk0()`: the initial expand of word `i`, read big-endian.
fn blk0(block: &mut [u32; 16], i: usize) -> u32 {
    let word = block[i];
    block[i] = (word.rotate_left(24) & 0xFF00_FF00) | (word.rotate_left(8) & 0x00FF_00FF);
    block[i]
}

/// `blk()`: the expand of word `i` past the first 16.
fn blk(block: &mut [u32; 16], i: usize) -> u32 {
    let word = block[(i.wrapping_add(13)) & 15]
        ^ block[(i.wrapping_add(8)) & 15]
        ^ block[(i.wrapping_add(2)) & 15]
        ^ block[i & 15];
    block[i & 15] = word.rotate_left(1);
    block[i & 15]
}

/// Hash a single 512-bit block. This is the core of the algorithm.
pub fn sha1_transform(state: &mut [u32; 5], buffer: &[u8; 64]) {
    // SHA1HANDSOFF: the block is a copy, read as host-endian words.
    let mut block = [0_u32; 16];
    for (word, bytes) in block.iter_mut().zip(buffer.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }

    // Copy context->state[] to working vars
    let mut vars = *state;

    // 4 rounds of 20 operations each. In C the loop is unrolled and the
    // variables are renamed instead of rotated, as R0(v,w,x,y,z,i):
    //   z += f(w,x,y) + blk(i) + K + rol(v,5); w = rol(w,30);
    for i in 0..80 {
        let [v, w, x, y, z] = vars;
        let (f, k) = match i {
            0..20 => (((w & (x ^ y)) ^ y), 0x5A82_7999_u32),
            20..40 => ((w ^ x ^ y), 0x6ED9_EBA1),
            40..60 => ((((w | x) & y) | (w & x)), 0x8F1B_BCDC),
            _ => ((w ^ x ^ y), 0xCA62_C1D6),
        };
        let expanded = if i < 16 { blk0(&mut block, i) } else { blk(&mut block, i) };
        let z =
            z.wrapping_add(f).wrapping_add(expanded).wrapping_add(k).wrapping_add(v.rotate_left(5));
        let w = w.rotate_left(30);
        vars = [z, v, w, x, y];
    }

    // Add the working vars back into context.state[]
    for (word, var) in state.iter_mut().zip(vars) {
        *word = word.wrapping_add(var);
    }
}

impl Sha1Ctx {
    /// `SHA1Init`: Initialize new context.
    #[must_use]
    pub const fn new() -> Self {
        // SHA1 initialization constants
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0],
            count: [0, 0],
            buffer: [0; 64],
        }
    }

    /// `SHA1Update`: Run your data through this.
    pub fn update(&mut self, data: &[u8]) {
        #[expect(clippy::cast_possible_truncation, reason = "the C length is a uint32_t")]
        let len = data.len() as u32;
        let mut j = self.count[0];
        self.count[0] = self.count[0].wrapping_add(len << 3);
        if self.count[0] < j {
            self.count[1] = self.count[1].wrapping_add(1);
        }
        self.count[1] = self.count[1].wrapping_add(len >> 29);
        j = (j >> 3) & 63;
        let j = j as usize;
        let mut i = 0_usize;
        let mut start = j;
        if j.wrapping_add(data.len()) > 63 {
            i = 64_usize.wrapping_sub(j);
            self.buffer[j..].copy_from_slice(&data[..i]);
            sha1_transform(&mut self.state, &self.buffer);
            while i.wrapping_add(63) < data.len() {
                let chunk = data[i..].first_chunk::<64>().expect("63 bytes past i are there");
                sha1_transform(&mut self.state, chunk);
                i = i.wrapping_add(64);
            }
            start = 0;
        }
        let rest = &data[i..];
        self.buffer[start..start.wrapping_add(rest.len())].copy_from_slice(rest);
    }

    /// `SHA1Final`: Add padding and return the message digest.
    #[must_use]
    pub fn finalize(mut self) -> [u8; SHA1_DIGEST_SIZE] {
        let mut finalcount = [0_u8; 8];
        for (i, byte) in finalcount.iter_mut().enumerate() {
            // Endian independent
            let word = self.count[if i >= 4 { 0 } else { 1 }];
            *byte = (word >> ((3_usize.wrapping_sub(i & 3)).wrapping_mul(8))) as u8;
        }
        self.update(&[0o200]);
        while (self.count[0] & 504) != 448 {
            self.update(&[0]);
        }
        self.update(&finalcount); // Should cause a SHA1Transform()
        let mut digest = [0_u8; SHA1_DIGEST_SIZE];
        for (i, byte) in digest.iter_mut().enumerate() {
            *byte = (self.state[i >> 2] >> ((3_usize.wrapping_sub(i & 3)).wrapping_mul(8))) as u8;
        }
        digest
    }
}

/// The digest of `data` in one go.
#[must_use]
pub fn sha1(data: &[u8]) -> [u8; SHA1_DIGEST_SIZE] {
    let mut ctx = Sha1Ctx::new();
    ctx.update(data);
    ctx.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(digest: &[u8]) -> String {
        digest.iter().map(|byte| format!("{byte:02X}")).collect()
    }

    /// Test Vectors (from FIPS PUB 180-1)
    #[test]
    fn fips_180_1_vectors() {
        assert_eq!(hex(&sha1(b"abc")), "A9993E364706816ABA3E25717850C26C9CD0D89D");
        assert_eq!(
            hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "84983E441C3BD26EBAAE4AA1F95129E5E54670F1"
        );
        let mut ctx = Sha1Ctx::new();
        for _ in 0..1000 {
            ctx.update(&[b'a'; 1000]);
        }
        assert_eq!(hex(&ctx.finalize()), "34AA973CD4C4DAA4F61EEB2BDBAD27316534016F");
    }

    #[test]
    fn split_updates_match_one_update() {
        let data: Vec<u8> = (0..300_u16).map(|n| n.to_le_bytes()[0]).collect();
        let mut ctx = Sha1Ctx::new();
        for piece in data.chunks(37) {
            ctx.update(piece);
        }
        assert_eq!(ctx.finalize(), sha1(&data));
    }
}
