//! Directory entries, and the long names that are kept in some of them.

use crate::{
    AM_LFN, ld_word,
    name::{dbc_1st, has_dbc_2nd},
    st_word,
    unicode::to_upper,
};

pub const DIR_NAME: usize = 0;
pub const DIR_ATTR: usize = 11;
/// Lower case flags
pub const DIR_NT_RES: usize = 12;
pub const DIR_CRT_TIME: usize = 14;
pub const DIR_LST_ACC_DATE: usize = 18;
pub const DIR_FST_CLUS_HI: usize = 20;
pub const DIR_MOD_TIME: usize = 22;
pub const DIR_FST_CLUS_LO: usize = 26;
pub const DIR_FILE_SIZE: usize = 28;
// of long names
pub const LDIR_ORD: usize = 0;
const LDIR_ATTR: usize = 11;
const LDIR_TYPE: usize = 12;
pub const LDIR_CHKSUM: usize = 13;
const LDIR_FST_CLUS_LO: usize = 26;

/// Size of a directory entry
pub const SZDIRE: usize = 32;
/// Deleted directory entry mark set to `DIR_NAME`
pub const DDEM: u8 = 0xE5;
/// Replacement of the character collides with `DDEM`
pub const RDDEM: u8 = 0x05;
/// Last long entry flag in `LDIR_ORD`
pub const LLEF: u8 = 0x40;

/// Offset of LFN characters in the directory entry
const LFN_OFS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

type Entry = [u8; SZDIRE];
type LfnBuf = [u16; 256];

/// Where the part of a name with this order is in the LFN buffer.
const fn lfn_offset(ord: u8) -> usize {
    (ord as usize).wrapping_sub(1).wrapping_mul(13)
}

/// Compare a part of file name with an LFN entry.
pub fn cmp_lfn(lfnbuf: &LfnBuf, dir: &Entry) -> bool {
    if ld_word(dir, LDIR_FST_CLUS_LO) != 0 {
        return false;
    }
    let mut i = lfn_offset(dir[LDIR_ORD] & 0x3F);
    let mut last = 1;
    for at in LFN_OFS {
        let chr = ld_word(dir, at);
        if last != 0 {
            let Some(expected) = lfnbuf.get(i) else { return false };
            if to_upper(chr) != to_upper(*expected) {
                return false;
            }
            i = i.wrapping_add(1);
            last = chr;
        } else if chr != 0xFFFF {
            return false; // Check filler
        }
    }
    // Last segment matched but different length?
    let longer = last != 0 && lfnbuf.get(i).is_some_and(|chr| *chr != 0);
    dir[LDIR_ORD] & LLEF == 0 || !longer
}

/// Pick a part of file name from an LFN entry, returning whether it is valid.
pub fn pick_lfn(lfnbuf: &mut LfnBuf, dir: &Entry) -> bool {
    if ld_word(dir, LDIR_FST_CLUS_LO) != 0 {
        return false;
    }
    let mut i = lfn_offset(dir[LDIR_ORD] & !LLEF);
    let mut last = 1;
    for at in LFN_OFS {
        let chr = ld_word(dir, at);
        if last != 0 {
            let Some(stored) = lfnbuf.get_mut(i) else { return false };
            *stored = chr;
            i = i.wrapping_add(1);
            last = chr;
        } else if chr != 0xFFFF {
            return false; // Check filler
        }
    }
    if dir[LDIR_ORD] & LLEF != 0 && last != 0 {
        // Put terminator if it is the last LFN part and not terminated
        let Some(stored) = lfnbuf.get_mut(i) else { return false };
        *stored = 0;
    }
    true
}

/// Create an entry of LFN entries, number `ord`, of the SFN with this checksum.
pub fn put_lfn(lfnbuf: &LfnBuf, dir: &mut Entry, ord: u8, sum: u8) {
    dir[LDIR_CHKSUM] = sum;
    dir[LDIR_ATTR] = AM_LFN;
    dir[LDIR_TYPE] = 0;
    st_word(dir, LDIR_FST_CLUS_LO, 0);

    let mut chars = lfnbuf.iter().skip(lfn_offset(ord)).copied();
    let mut chr = 0;
    for at in LFN_OFS {
        if chr != 0xFFFF {
            chr = chars.next().unwrap_or(0);
        }
        st_word(dir, at, chr);
        if chr == 0 {
            chr = 0xFFFF; // Padding characters for following items
        }
    }
    // Last LFN part is the start of LFN sequence
    let last = chr == 0xFFFF || chars.next().unwrap_or(0) == 0;
    dir[LDIR_ORD] = if last { ord | LLEF } else { ord };
}

/// Create a Numbered SFN.
pub fn gen_numname(src: &[u8; 12], lfnbuf: &LfnBuf, mut seq: u32) -> [u8; 12] {
    let mut dst = *src;

    if seq > 5 {
        // In case of many collisions, generate a hash number instead of sequential number
        for chr in lfnbuf.iter().take_while(|chr| **chr != 0) {
            for bit in 0..16 {
                seq = (seq << 1).wrapping_add(u32::from(chr >> bit & 1));
                if seq & 0x10000 != 0 {
                    seq ^= 0x11021;
                }
            }
        }
    }

    // Make suffix (~ + hexdecimal)
    let mut suffix = [0; 8];
    let mut i = 7_usize;
    loop {
        suffix[i] = b"0123456789ABCDEF"[(seq & 0xF) as usize];
        seq >>= 4;
        i = i.wrapping_sub(1);
        if i == 0 || seq == 0 {
            break;
        }
    }
    suffix[i] = b'~';

    // Append the suffix to the SFN body
    let mut j = 0_usize;
    while j < i && dst[j] != b' ' {
        if dbc_1st(dst[j]) {
            // To avoid DBC break up
            if j == i.wrapping_sub(1) {
                break;
            }
            j = j.wrapping_add(1);
        }
        j = j.wrapping_add(1);
    }
    let mut suffix = suffix[i..].iter();
    for chr in dst.iter_mut().take(8).skip(j) {
        *chr = suffix.next().copied().unwrap_or(b' ');
    }
    dst
}

/// Checksum of the name in an SFN entry.
pub fn sum_sfn(name: &[u8]) -> u8 {
    name.iter().take(11).fold(0, |sum: u8, chr| sum.rotate_right(1).wrapping_add(*chr))
}

/// The name of an SFN entry in code page 932, with its dot.
pub fn sfn_chars(name: &[u8; 11]) -> impl Iterator<Item = u16> {
    let mut at = 0_usize;
    let mut dot = false;
    std::iter::from_fn(move || {
        loop {
            let byte = *name.get(at)?;
            if byte == b' ' {
                at = at.wrapping_add(1); // Skip padding spaces
                continue;
            }
            if at == 8 && !dot {
                dot = true;
                return Some(u16::from(b'.'));
            }
            at = at.wrapping_add(1);
            let byte = if byte == RDDEM { DDEM } else { byte };
            // Make a DBC if needed
            if at != 8 && dbc_1st(byte) && has_dbc_2nd(name, at) {
                let second = name[at];
                at = at.wrapping_add(1);
                return Some(u16::from_be_bytes([byte, second]));
            }
            return Some(byte.into());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lfn(name: &str) -> LfnBuf {
        let mut units = name.encode_utf16();
        std::array::from_fn(|_| units.next().unwrap_or(0))
    }

    #[test]
    fn parts_of_long_names() {
        let name = lfn("a long file name.text");
        let mut parts = [[0; SZDIRE]; 2];
        put_lfn(&name, &mut parts[0], 1, 0x12);
        put_lfn(&name, &mut parts[1], 2, 0x12);
        assert_eq!([parts[0][0], parts[1][0]], [1, 2 | LLEF]);

        assert!(parts.iter().all(|part| cmp_lfn(&lfn("A Long File Name.TEXT"), part)));
        assert!(!cmp_lfn(&lfn("a long file name.txt"), &parts[1]));

        let mut read = [0xFFFF; 256];
        assert!(parts.iter().all(|part| pick_lfn(&mut read, part)));
        assert_eq!(read[..22], name[..22]);
    }

    #[test]
    fn full_entries_are_no_prefixes() {
        let mut part = [0; SZDIRE];
        put_lfn(&lfn("thirteen char"), &mut part, 1, 0);
        assert_eq!(part[0], 1 | LLEF);
        assert!(cmp_lfn(&lfn("thirteen char"), &part));
        assert!(!cmp_lfn(&lfn("thirteen chars"), &part));
    }

    #[test]
    fn numbered_names() {
        let name = |seq| gen_numname(b"LONGNAMETXT\0", &lfn("long name.txt"), seq);
        assert_eq!(&name(1), b"LONGNA~1TXT\0");
        assert_ne!(name(6), name(7));
        assert_eq!(&gen_numname(b"A       TXT\0", &lfn("a"), 2), b"A~2     TXT\0");
    }
}
