//! `tiny-AES-c` (kokke/tiny-AES-c, public domain): the AES-128 that
//! melonDS's `DSi_AES` and its NAND code use, in ECB, CBC and CTR modes.

/// Block length in bytes; AES is 128b block only.
pub const AES_BLOCKLEN: usize = 16;
/// Key length in bytes.
pub const AES_KEYLEN: usize = 16;
pub const AES_KEY_EXP_SIZE: usize = 176;

/// The number of columns comprising a state in AES. This is a constant in AES. Value=4
const NB: usize = 4;
/// The number of 32 bit words in a key.
const NK: usize = 4;
/// The number of rounds in AES Cipher.
const NR: usize = 10;

/// state - array holding the intermediate results during decryption.
type State = [[u8; 4]; 4];

#[derive(Clone)]
pub struct AesCtx {
    pub round_key: [u8; AES_KEY_EXP_SIZE],
    pub iv: [u8; AES_BLOCKLEN],
}

impl Default for AesCtx {
    fn default() -> Self {
        Self { round_key: [0; AES_KEY_EXP_SIZE], iv: [0; AES_BLOCKLEN] }
    }
}

// The lookup-tables are marked const so they can be placed in read-only storage instead of RAM
#[rustfmt::skip]
const SBOX: [u8; 256] = [
    0x63, 0x7C, 0x77, 0x7B, 0xF2, 0x6B, 0x6F, 0xC5, 0x30, 0x01, 0x67, 0x2B, 0xFE, 0xD7, 0xAB, 0x76, //
    0xCA, 0x82, 0xC9, 0x7D, 0xFA, 0x59, 0x47, 0xF0, 0xAD, 0xD4, 0xA2, 0xAF, 0x9C, 0xA4, 0x72, 0xC0, //
    0xB7, 0xFD, 0x93, 0x26, 0x36, 0x3F, 0xF7, 0xCC, 0x34, 0xA5, 0xE5, 0xF1, 0x71, 0xD8, 0x31, 0x15, //
    0x04, 0xC7, 0x23, 0xC3, 0x18, 0x96, 0x05, 0x9A, 0x07, 0x12, 0x80, 0xE2, 0xEB, 0x27, 0xB2, 0x75, //
    0x09, 0x83, 0x2C, 0x1A, 0x1B, 0x6E, 0x5A, 0xA0, 0x52, 0x3B, 0xD6, 0xB3, 0x29, 0xE3, 0x2F, 0x84, //
    0x53, 0xD1, 0x00, 0xED, 0x20, 0xFC, 0xB1, 0x5B, 0x6A, 0xCB, 0xBE, 0x39, 0x4A, 0x4C, 0x58, 0xCF, //
    0xD0, 0xEF, 0xAA, 0xFB, 0x43, 0x4D, 0x33, 0x85, 0x45, 0xF9, 0x02, 0x7F, 0x50, 0x3C, 0x9F, 0xA8, //
    0x51, 0xA3, 0x40, 0x8F, 0x92, 0x9D, 0x38, 0xF5, 0xBC, 0xB6, 0xDA, 0x21, 0x10, 0xFF, 0xF3, 0xD2, //
    0xCD, 0x0C, 0x13, 0xEC, 0x5F, 0x97, 0x44, 0x17, 0xC4, 0xA7, 0x7E, 0x3D, 0x64, 0x5D, 0x19, 0x73, //
    0x60, 0x81, 0x4F, 0xDC, 0x22, 0x2A, 0x90, 0x88, 0x46, 0xEE, 0xB8, 0x14, 0xDE, 0x5E, 0x0B, 0xDB, //
    0xE0, 0x32, 0x3A, 0x0A, 0x49, 0x06, 0x24, 0x5C, 0xC2, 0xD3, 0xAC, 0x62, 0x91, 0x95, 0xE4, 0x79, //
    0xE7, 0xC8, 0x37, 0x6D, 0x8D, 0xD5, 0x4E, 0xA9, 0x6C, 0x56, 0xF4, 0xEA, 0x65, 0x7A, 0xAE, 0x08, //
    0xBA, 0x78, 0x25, 0x2E, 0x1C, 0xA6, 0xB4, 0xC6, 0xE8, 0xDD, 0x74, 0x1F, 0x4B, 0xBD, 0x8B, 0x8A, //
    0x70, 0x3E, 0xB5, 0x66, 0x48, 0x03, 0xF6, 0x0E, 0x61, 0x35, 0x57, 0xB9, 0x86, 0xC1, 0x1D, 0x9E, //
    0xE1, 0xF8, 0x98, 0x11, 0x69, 0xD9, 0x8E, 0x94, 0x9B, 0x1E, 0x87, 0xE9, 0xCE, 0x55, 0x28, 0xDF, //
    0x8C, 0xA1, 0x89, 0x0D, 0xBF, 0xE6, 0x42, 0x68, 0x41, 0x99, 0x2D, 0x0F, 0xB0, 0x54, 0xBB, 0x16, //
];

#[rustfmt::skip]
const RSBOX: [u8; 256] = [
    0x52, 0x09, 0x6A, 0xD5, 0x30, 0x36, 0xA5, 0x38, 0xBF, 0x40, 0xA3, 0x9E, 0x81, 0xF3, 0xD7, 0xFB, //
    0x7C, 0xE3, 0x39, 0x82, 0x9B, 0x2F, 0xFF, 0x87, 0x34, 0x8E, 0x43, 0x44, 0xC4, 0xDE, 0xE9, 0xCB, //
    0x54, 0x7B, 0x94, 0x32, 0xA6, 0xC2, 0x23, 0x3D, 0xEE, 0x4C, 0x95, 0x0B, 0x42, 0xFA, 0xC3, 0x4E, //
    0x08, 0x2E, 0xA1, 0x66, 0x28, 0xD9, 0x24, 0xB2, 0x76, 0x5B, 0xA2, 0x49, 0x6D, 0x8B, 0xD1, 0x25, //
    0x72, 0xF8, 0xF6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xD4, 0xA4, 0x5C, 0xCC, 0x5D, 0x65, 0xB6, 0x92, //
    0x6C, 0x70, 0x48, 0x50, 0xFD, 0xED, 0xB9, 0xDA, 0x5E, 0x15, 0x46, 0x57, 0xA7, 0x8D, 0x9D, 0x84, //
    0x90, 0xD8, 0xAB, 0x00, 0x8C, 0xBC, 0xD3, 0x0A, 0xF7, 0xE4, 0x58, 0x05, 0xB8, 0xB3, 0x45, 0x06, //
    0xD0, 0x2C, 0x1E, 0x8F, 0xCA, 0x3F, 0x0F, 0x02, 0xC1, 0xAF, 0xBD, 0x03, 0x01, 0x13, 0x8A, 0x6B, //
    0x3A, 0x91, 0x11, 0x41, 0x4F, 0x67, 0xDC, 0xEA, 0x97, 0xF2, 0xCF, 0xCE, 0xF0, 0xB4, 0xE6, 0x73, //
    0x96, 0xAC, 0x74, 0x22, 0xE7, 0xAD, 0x35, 0x85, 0xE2, 0xF9, 0x37, 0xE8, 0x1C, 0x75, 0xDF, 0x6E, //
    0x47, 0xF1, 0x1A, 0x71, 0x1D, 0x29, 0xC5, 0x89, 0x6F, 0xB7, 0x62, 0x0E, 0xAA, 0x18, 0xBE, 0x1B, //
    0xFC, 0x56, 0x3E, 0x4B, 0xC6, 0xD2, 0x79, 0x20, 0x9A, 0xDB, 0xC0, 0xFE, 0x78, 0xCD, 0x5A, 0xF4, //
    0x1F, 0xDD, 0xA8, 0x33, 0x88, 0x07, 0xC7, 0x31, 0xB1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xEC, 0x5F, //
    0x60, 0x51, 0x7F, 0xA9, 0x19, 0xB5, 0x4A, 0x0D, 0x2D, 0xE5, 0x7A, 0x9F, 0x93, 0xC9, 0x9C, 0xEF, //
    0xA0, 0xE0, 0x3B, 0x4D, 0xAE, 0x2A, 0xF5, 0xB0, 0xC8, 0xEB, 0xBB, 0x3C, 0x83, 0x53, 0x99, 0x61, //
    0x17, 0x2B, 0x04, 0x7E, 0xBA, 0x77, 0xD6, 0x26, 0xE1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0C, 0x7D, //
];

// The round constant word array, Rcon[i], contains the values given by
// x to the power (i-1) being powers of x (x is denoted as {02}) in the field GF(2^8)
const RCON: [u8; 11] = [0x8D, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1B, 0x36];

const fn get_sbox_value(num: u8) -> u8 {
    SBOX[num as usize]
}

const fn get_sbox_invert(num: u8) -> u8 {
    RSBOX[num as usize]
}

/// This function produces Nb(Nr+1) round keys. The round keys are used in each round to decrypt
/// the states.
fn key_expansion(round_key: &mut [u8; AES_KEY_EXP_SIZE], key: &[u8; AES_KEYLEN]) {
    // The first round key is the key itself.
    round_key[..AES_KEYLEN].copy_from_slice(key);

    // All other round keys are found from the previous round keys.
    for i in NK..NB.wrapping_mul(NR.wrapping_add(1)) {
        let k = i.wrapping_sub(1).wrapping_mul(4);
        let mut tempa = [0; 4];
        tempa.copy_from_slice(&round_key[k..k.wrapping_add(4)]);

        if i.is_multiple_of(NK) {
            // This function shifts the 4 bytes in a word to the left once.
            // [a0,a1,a2,a3] becomes [a1,a2,a3,a0]
            tempa.rotate_left(1);

            // SubWord() is a function that takes a four-byte input word and
            // applies the S-box to each of the four bytes to produce an output word.
            tempa = tempa.map(get_sbox_value);

            tempa[0] ^= RCON[i.wrapping_div(NK)];
        }
        let j = i.wrapping_mul(4);
        let k = i.wrapping_sub(NK).wrapping_mul(4);
        for (n, temp) in tempa.iter().enumerate() {
            round_key[j.wrapping_add(n)] = round_key[k.wrapping_add(n)] ^ temp;
        }
    }
}

impl AesCtx {
    /// `AES_init_ctx`
    pub fn init(&mut self, key: &[u8; AES_KEYLEN]) {
        key_expansion(&mut self.round_key, key);
    }

    /// `AES_init_ctx_iv`
    pub fn init_iv(&mut self, key: &[u8; AES_KEYLEN], iv: &[u8; AES_BLOCKLEN]) {
        key_expansion(&mut self.round_key, key);
        self.iv = *iv;
    }

    /// `AES_ctx_set_iv`
    pub const fn set_iv(&mut self, iv: &[u8; AES_BLOCKLEN]) {
        self.iv = *iv;
    }

    /// `AES_ECB_encrypt`
    pub fn ecb_encrypt(&self, buf: &mut [u8; AES_BLOCKLEN]) {
        // The next function call encrypts the PlainText with the Key using AES algorithm.
        let mut state = to_state(buf);
        cipher(&mut state, &self.round_key);
        *buf = from_state(&state);
    }

    /// `AES_ECB_decrypt`
    pub fn ecb_decrypt(&self, buf: &mut [u8; AES_BLOCKLEN]) {
        // The next function call decrypts the PlainText with the Key using AES algorithm.
        let mut state = to_state(buf);
        inv_cipher(&mut state, &self.round_key);
        *buf = from_state(&state);
    }

    /// `AES_CBC_encrypt_buffer`
    pub fn cbc_encrypt_buffer(&mut self, buf: &mut [u8]) {
        let mut iv = self.iv;
        for block in buf.as_chunks_mut::<AES_BLOCKLEN>().0 {
            xor_with_iv(block, &iv);
            let mut state = to_state(block);
            cipher(&mut state, &self.round_key);
            block.copy_from_slice(&from_state(&state));
            iv.copy_from_slice(block);
        }
        // store Iv in ctx for next call
        self.iv = iv;
    }

    /// `AES_CBC_decrypt_buffer`
    pub fn cbc_decrypt_buffer(&mut self, buf: &mut [u8]) {
        for block in buf.as_chunks_mut::<AES_BLOCKLEN>().0 {
            let mut store_next_iv = [0; AES_BLOCKLEN];
            store_next_iv.copy_from_slice(block);
            let mut state = to_state(block);
            inv_cipher(&mut state, &self.round_key);
            block.copy_from_slice(&from_state(&state));
            xor_with_iv(block, &self.iv);
            self.iv = store_next_iv;
        }
    }

    /// `AES_CTR_xcrypt_buffer`: symmetrical operation, the same function for encrypting as for
    /// decrypting. Note any IV/nonce should never be reused with the same key.
    pub fn ctr_xcrypt_buffer(&mut self, buf: &mut [u8]) {
        let mut buffer = [0_u8; AES_BLOCKLEN];
        let mut bi = AES_BLOCKLEN;
        for byte in buf {
            if bi == AES_BLOCKLEN {
                // we need to regen xor compliment in buffer
                let mut state = to_state(&self.iv);
                cipher(&mut state, &self.round_key);
                buffer = from_state(&state);

                // Increment Iv and handle overflow
                for iv in self.iv.iter_mut().rev() {
                    // inc will overflow
                    if *iv == 255 {
                        *iv = 0;
                        continue;
                    }
                    *iv = iv.wrapping_add(1);
                    break;
                }
                bi = 0;
            }

            *byte ^= buffer[bi];
            bi = bi.wrapping_add(1);
        }
    }
}

fn to_state(buf: &[u8]) -> State {
    let mut state = [[0; 4]; 4];
    for (column, bytes) in state.iter_mut().zip(buf.as_chunks::<4>().0) {
        column.copy_from_slice(bytes);
    }
    state
}

fn from_state(state: &State) -> [u8; AES_BLOCKLEN] {
    let mut buf = [0; AES_BLOCKLEN];
    for (column, bytes) in state.iter().zip(buf.as_chunks_mut::<4>().0) {
        bytes.copy_from_slice(column);
    }
    buf
}

fn xor_with_iv(buf: &mut [u8], iv: &[u8; AES_BLOCKLEN]) {
    // The block in AES is always 128bit no matter the key size
    for (b, i) in buf.iter_mut().zip(iv) {
        *b ^= i;
    }
}

/// This function adds the round key to state.
/// The round key is added to the state by an XOR function.
fn add_round_key(round: usize, state: &mut State, round_key: &[u8; AES_KEY_EXP_SIZE]) {
    let key = &round_key[round.wrapping_mul(NB).wrapping_mul(4)..][..16];
    for (column, bytes) in state.iter_mut().zip(key.as_chunks::<NB>().0) {
        for (cell, byte) in column.iter_mut().zip(bytes) {
            *cell ^= byte;
        }
    }
}

/// The SubBytes Function Substitutes the values in the
/// state matrix with values in an S-box.
fn sub_bytes(state: &mut State) {
    for column in state.iter_mut() {
        *column = column.map(get_sbox_value);
    }
}

/// The ShiftRows() function shifts the rows in the state to the left.
/// Each row is shifted with different offset.
/// Offset = Row number. So the first row is not shifted.
const fn shift_rows(state: &mut State) {
    // Rotate first row 1 columns to left
    let temp = state[0][1];
    state[0][1] = state[1][1];
    state[1][1] = state[2][1];
    state[2][1] = state[3][1];
    state[3][1] = temp;

    // Rotate second row 2 columns to left
    let temp = state[0][2];
    state[0][2] = state[2][2];
    state[2][2] = temp;

    let temp = state[1][2];
    state[1][2] = state[3][2];
    state[3][2] = temp;

    // Rotate third row 3 columns to left
    let temp = state[0][3];
    state[0][3] = state[3][3];
    state[3][3] = state[2][3];
    state[2][3] = state[1][3];
    state[1][3] = temp;
}

const fn xtime(x: u8) -> u8 {
    (x << 1) ^ ((x >> 7) & 1).wrapping_mul(0x1b)
}

/// MixColumns function mixes the columns of the state matrix
fn mix_columns(state: &mut State) {
    for column in state.iter_mut() {
        let t = column[0];
        let tmp = column[0] ^ column[1] ^ column[2] ^ column[3];
        column[0] ^= xtime(column[0] ^ column[1]) ^ tmp;
        column[1] ^= xtime(column[1] ^ column[2]) ^ tmp;
        column[2] ^= xtime(column[2] ^ column[3]) ^ tmp;
        column[3] ^= xtime(column[3] ^ t) ^ tmp;
    }
}

/// Multiply is used to multiply numbers in the field GF(2^8)
const fn multiply(x: u8, y: u8) -> u8 {
    (y & 1).wrapping_mul(x)
        ^ (y >> 1 & 1).wrapping_mul(xtime(x))
        ^ (y >> 2 & 1).wrapping_mul(xtime(xtime(x)))
        ^ (y >> 3 & 1).wrapping_mul(xtime(xtime(xtime(x))))
        ^ (y >> 4 & 1).wrapping_mul(xtime(xtime(xtime(xtime(x)))))
}

/// MixColumns function mixes the columns of the state matrix.
fn inv_mix_columns(state: &mut State) {
    for column in state.iter_mut() {
        let [a, b, c, d] = *column;

        column[0] = multiply(a, 0x0e) ^ multiply(b, 0x0b) ^ multiply(c, 0x0d) ^ multiply(d, 0x09);
        column[1] = multiply(a, 0x09) ^ multiply(b, 0x0e) ^ multiply(c, 0x0b) ^ multiply(d, 0x0d);
        column[2] = multiply(a, 0x0d) ^ multiply(b, 0x09) ^ multiply(c, 0x0e) ^ multiply(d, 0x0b);
        column[3] = multiply(a, 0x0b) ^ multiply(b, 0x0d) ^ multiply(c, 0x09) ^ multiply(d, 0x0e);
    }
}

/// The SubBytes Function Substitutes the values in the
/// state matrix with values in an S-box.
fn inv_sub_bytes(state: &mut State) {
    for column in state.iter_mut() {
        *column = column.map(get_sbox_invert);
    }
}

const fn inv_shift_rows(state: &mut State) {
    // Rotate first row 1 columns to right
    let temp = state[3][1];
    state[3][1] = state[2][1];
    state[2][1] = state[1][1];
    state[1][1] = state[0][1];
    state[0][1] = temp;

    // Rotate second row 2 columns to right
    let temp = state[0][2];
    state[0][2] = state[2][2];
    state[2][2] = temp;

    let temp = state[1][2];
    state[1][2] = state[3][2];
    state[3][2] = temp;

    // Rotate third row 3 columns to right
    let temp = state[0][3];
    state[0][3] = state[1][3];
    state[1][3] = state[2][3];
    state[2][3] = state[3][3];
    state[3][3] = temp;
}

/// Cipher is the main function that encrypts the PlainText.
fn cipher(state: &mut State, round_key: &[u8; AES_KEY_EXP_SIZE]) {
    // Add the First round key to the state before starting the rounds.
    add_round_key(0, state, round_key);

    // There will be Nr rounds.
    // The first Nr-1 rounds are identical.
    // These Nr-1 rounds are executed in the loop below.
    for round in 1..NR {
        sub_bytes(state);
        shift_rows(state);
        mix_columns(state);
        add_round_key(round, state, round_key);
    }

    // The last round is given below.
    // The MixColumns function is not here in the last round.
    sub_bytes(state);
    shift_rows(state);
    add_round_key(NR, state, round_key);
}

fn inv_cipher(state: &mut State, round_key: &[u8; AES_KEY_EXP_SIZE]) {
    // Add the First round key to the state before starting the rounds.
    add_round_key(NR, state, round_key);

    // There will be Nr rounds.
    // The first Nr-1 rounds are identical.
    // These Nr-1 rounds are executed in the loop below.
    for round in (1..NR).rev() {
        inv_shift_rows(state);
        inv_sub_bytes(state);
        add_round_key(round, state, round_key);
        inv_mix_columns(state);
    }

    // The last round is given below.
    // The MixColumns function is not here in the last round.
    inv_shift_rows(state);
    inv_sub_bytes(state);
    add_round_key(0, state, round_key);
}

#[cfg(test)]
mod tests {
    use super::*;

    // FIPS-197 appendix C.1.
    const KEY: [u8; 16] = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
        0x0f,
    ];
    const PLAIN: [u8; 16] = [
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ];
    const CIPHER: [u8; 16] = [
        0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4, 0xc5,
        0x5a,
    ];

    #[test]
    fn ecb_matches_fips_197() {
        let mut ctx = AesCtx::default();
        ctx.init(&KEY);
        let mut buf = PLAIN;
        ctx.ecb_encrypt(&mut buf);
        assert_eq!(buf, CIPHER);
        ctx.ecb_decrypt(&mut buf);
        assert_eq!(buf, PLAIN);
    }

    #[test]
    fn cbc_and_ctr_round_trip() {
        let iv = [7; 16];
        let mut data: Vec<u8> = (0..48).collect();
        let mut ctx = AesCtx::default();
        ctx.init_iv(&KEY, &iv);
        ctx.cbc_encrypt_buffer(&mut data);
        ctx.set_iv(&iv);
        ctx.cbc_decrypt_buffer(&mut data);
        assert_eq!(data, (0..48).collect::<Vec<u8>>());

        let mut ctx = AesCtx::default();
        ctx.init_iv(&KEY, &[0xFF; 16]);
        let mut data = [0_u8; 40];
        ctx.ctr_xcrypt_buffer(&mut data);
        assert_eq!(
            ctx.iv,
            {
                let mut iv = [0; 16];
                iv[15] = 2;
                iv
            },
            "wrapped, then counted on"
        );
        ctx.set_iv(&[0xFF; 16]);
        ctx.ctr_xcrypt_buffer(&mut data);
        assert_eq!(data, [0; 40]);
    }
}
