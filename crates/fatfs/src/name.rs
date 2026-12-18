//! Names in paths: from UTF-8 to UTF-16, and to the short form in directory
//! entries.

use crate::{
    Error, Result,
    entry::{DDEM, RDDEM},
    unicode::{to_upper, uni_to_oem},
};

/// Index of the name status byte in a [`ShortName`].
pub const NSFLAG: usize = 11;
/// Out of 8.3 format
pub const NS_LOSS: u8 = 0x01;
/// Force to create LFN entry
pub const NS_LFN: u8 = 0x02;
/// Last segment
pub const NS_LAST: u8 = 0x04;
/// Lower case flag (body)
pub const NS_BODY: u8 = 0x08;
/// Lower case flag (ext)
pub const NS_EXT: u8 = 0x10;
/// Do not find LFN
pub const NS_NOLFN: u8 = 0x40;
/// Not followed
pub const NS_NONAME: u8 = 0x80;

/// SFN: body[8], ext[3], status[1]
pub type ShortName = [u8; 12];

const FF_MAX_LFN: usize = 255;

/// Test if the byte is DBC 1st byte, of code page 932.
pub const fn dbc_1st(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9F | 0xE0..=0xFC)
}

/// Whether there is a DBC 2nd byte at `at`.
pub fn has_dbc_2nd(name: &[u8], at: usize) -> bool {
    matches!(name.get(at), Some(0x40..=0x7E | 0x80..=0xFC))
}

const fn is_separator(chr: u16) -> bool {
    chr == b'/' as u16 || chr == b'\\' as u16
}

/// The rest of a path, which ends with zeroes.
#[derive(Clone, Copy)]
pub struct Path<'a>(pub &'a [u8]);

impl Path<'_> {
    pub fn peek(&self) -> u8 {
        self.0.first().copied().unwrap_or(0)
    }

    fn next(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0)
    }

    pub fn skip_separators(&mut self) {
        while is_separator(self.peek().into()) {
            self.next();
        }
    }

    /// Null, or a control character.
    pub fn is_end(&self) -> bool {
        self.peek() < b' '
    }

    /// Get a Unicode code point in UTF-16: a surrogate pair from 0x10000 on.
    fn next_utf16(&mut self) -> Option<u32> {
        let first = u32::from(self.next());
        let (mut chr, trailing) = match first {
            0..0x80 => return Some(first),
            0xC0..0xE0 => (first & 0x1F, 1),
            0xE0..0xF0 => (first & 0x0F, 2),
            0xF0..0xF8 => (first & 0x07, 3),
            _ => return None, // Wrong sequence
        };
        for _ in 0..trailing {
            let byte = u32::from(self.next());
            if byte & 0xC0 != 0x80 {
                return None;
            }
            chr = (chr << 6) | (byte & 0x3F);
        }
        match chr {
            0..0x80 | 0xD800..0xE000 | 0x11_0000.. => None, // Wrong code
            0x1_0000.. => {
                let high = (chr.wrapping_sub(0x1_0000) << 6) & 0x3FF_0000;
                Some(0xD800_DC00 | high | (chr & 0x3FF))
            }
            _ => Some(chr),
        }
    }
}

/// Pick a top segment of the path, and create the object name in directory
/// form, and in `lfn`.
pub fn create_name(lfn: &mut [u16; 256], path: &mut Path<'_>) -> Result<ShortName> {
    let mut len = 0_usize;
    let mut push = |chr: u16| {
        // A high surrogate still fits where the low one is too much.
        *lfn.get_mut(len).ok_or(Error::InvalidName)? = chr;
        len = len.wrapping_add(1);
        Ok(len)
    };
    let end = loop {
        let chr = path.next_utf16().ok_or(Error::InvalidName)?;
        if chr >= 0x1_0000 {
            push((chr >> 16) as u16)?;
        }
        let chr = chr as u16;
        if chr < 0x20 || is_separator(chr) {
            break chr;
        }
        if chr < 0x80 && b"*:<>|\"?\x7F".contains(&(chr as u8)) {
            return Err(Error::InvalidName);
        }
        if push(chr)? > FF_MAX_LFN {
            return Err(Error::InvalidName);
        }
    };
    let mut flags = NS_LAST;
    if end >= 0x20 {
        path.skip_separators();
        if !path.is_end() {
            flags = 0; // Next segment may follow
        }
    }

    // Snip off trailing spaces and dots if exist
    let dot = u16::from(b'.');
    let space = u16::from(b' ');
    let kept = lfn[..len].iter().rposition(|chr| ![space, dot].contains(chr));
    let len = kept.ok_or(Error::InvalidName)?.wrapping_add(1);
    lfn[len..].fill(0);

    let mut short = [b' '; 12];
    short[NSFLAG] = flags | create_sfn(&mut short, &lfn[..len]);
    Ok(short)
}

/// Create SFN in directory form, returning its status flags.
fn create_sfn(short: &mut ShortName, lfn: &[u16]) -> u8 {
    const LOSSY: u8 = NS_LOSS | NS_LFN;
    let (dot, space) = (u16::from(b'.'), u16::from(b' '));
    let mut flags = 0;

    // Remove leading spaces
    let mut si = lfn.iter().take_while(|chr| **chr == space).count();
    if si > 0 || lfn.get(si) == Some(&dot) {
        flags |= LOSSY; // Is there any leading space or dot?
    }
    // Where the extension starts, 0 if there is none
    let ext = lfn.iter().rposition(|chr| *chr == dot).map_or(0, |at| at.wrapping_add(1));

    let mut case = 0_u8; // bit 0: lower, bit 1: upper; shifted for the body
    let mut i = 0_usize;
    let mut field_end = 8_usize;
    while let Some(&chr) = lfn.get(si) {
        si = si.wrapping_add(1);
        if chr == space || (chr == dot && si != ext) {
            flags |= LOSSY; // Remove embedded spaces and dots
            continue;
        }
        if i >= field_end || si == ext {
            if field_end == 11 {
                flags |= LOSSY; // Name extension overflow
                break;
            }
            if si != ext {
                flags |= LOSSY; // Name body overflow
            }
            if si > ext {
                break; // No name extension
            }
            si = ext;
            (i, field_end) = (8, 11);
            case <<= 2;
            continue;
        }

        let mut oem = chr;
        if chr >= 0x80 {
            flags |= NS_LFN;
            oem = uni_to_oem(to_upper(chr));
        }
        let [high, mut low] = oem.to_be_bytes();
        if high != 0 {
            if i >= field_end.wrapping_sub(1) {
                flags |= LOSSY; // Field overflow
                i = field_end;
                continue;
            }
            short[i] = high;
            i = i.wrapping_add(1);
        } else if low == 0 || b"+,;=[]".contains(&low) {
            low = b'_'; // Replace illegal characters for SFN
            flags |= LOSSY;
        } else if low.is_ascii_uppercase() {
            case |= 2;
        } else if low.is_ascii_lowercase() {
            case |= 1;
            low = low.to_ascii_uppercase();
        }
        short[i] = low;
        i = i.wrapping_add(1);
    }

    if short[0] == DDEM {
        short[0] = RDDEM;
    }
    if field_end == 8 {
        case <<= 2;
    }
    if case & 0x0C == 0x0C || case & 0x03 == 0x03 {
        flags |= NS_LFN; // LFN entry needs to be created if composite capitals
    }
    if flags & NS_LFN == 0 {
        // When LFN is in 8.3 format without extended character, NT flags are created
        if case & 0x01 != 0 {
            flags |= NS_EXT;
        }
        if case & 0x04 != 0 {
            flags |= NS_BODY;
        }
    }
    flags
}

/// Converts UTF-16 to UTF-8 of at most `max` bytes; `None` if it is invalid or
/// too long.
pub fn to_utf8(chars: impl Iterator<Item = u16>, max: usize) -> Option<String> {
    let text: Option<String> = char::decode_utf16(chars).map(std::result::Result::ok).collect();
    text.filter(|text| text.len() <= max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(path: &str) -> Result<(ShortName, String)> {
        let mut lfn = [0; 256];
        let short = create_name(&mut lfn, &mut Path(path.as_bytes()))?;
        let long = to_utf8(lfn.iter().copied().take_while(|chr| *chr != 0), 1000);
        Ok((short, long.expect("valid")))
    }

    #[test]
    fn short_names() {
        for (path, short, flags, long) in [
            ("readme.txt", b"README  TXT", NS_LAST | NS_BODY | NS_EXT, "readme.txt"),
            ("DIR/x", b"DIR        ", 0, "DIR"),
            ("DIR//", b"DIR        ", NS_LAST, "DIR"),
            ("Mixed.c", b"MIXED   C  ", NS_LAST | NS_LFN, "Mixed.c"),
            ("a.b.c. .", b"AB      C  ", NS_LAST | NS_LOSS | NS_LFN, "a.b.c"),
            ("あ.txt", b"\x82\xA0      TXT", NS_LAST | NS_LFN, "あ.txt"),
            ("a+😀", b"A___       ", NS_LAST | NS_LOSS | NS_LFN, "a+😀"),
        ] {
            let (found, found_long) = name(path).expect("valid");
            assert_eq!((&found[..11], found[NSFLAG]), (&short[..], flags), "{path}");
            assert_eq!(found_long, long);
        }
    }

    #[test]
    fn invalid_names() {
        let long = "a".repeat(255);
        assert!(name(&long).is_ok());
        for path in ["a*", "...", "", &(long + "a")] {
            assert_eq!(name(path), Err(Error::InvalidName), "{path}");
        }
        let mut lfn = [0; 256];
        assert!(create_name(&mut lfn, &mut Path(b"a\x80")).is_err());
        assert!(create_name(&mut lfn, &mut Path(b"a\xE3\x81")).is_err());
    }
}
