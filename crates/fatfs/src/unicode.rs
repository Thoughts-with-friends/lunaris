//! `ffunicode.c`: character conversions for long file names.

use Case::{Add, Pairs, Table};

use crate::cp932::{OEM_TO_UNI, UNI_TO_OEM};

fn convert(table: &[(u16, u16)], chr: u16) -> u16 {
    if chr < 0x80 {
        return chr;
    }
    table
        .binary_search_by_key(&chr, |(from, _)| *from)
        .ok()
        .and_then(|i| table.get(i))
        .map_or(0, |(_, to)| *to)
}

/// Shift JIS code of a character, 0 if there is none.
pub fn uni_to_oem(uni: u16) -> u16 {
    convert(&UNI_TO_OEM, uni)
}

/// Character of a Shift JIS code, 0 if it is invalid.
pub fn oem_to_uni(oem: u16) -> u16 {
    convert(&OEM_TO_UNI, oem)
}

/// How a block of characters becomes upper case.
enum Case {
    /// Each has its own.
    Table(&'static [u16]),
    /// Upper and lower case alternate.
    Pairs,
    Add(i16),
}

/// First character, number of characters, conversion.
type Block = (u16, u16, Case);

const UPCASE_LOW: &[Block] = &[
    (0x0061, 26, Add(-32)),
    (0x00E0, 23, Add(-32)),
    (0x00F8, 7, Add(-32)),
    (0x00FF, 1, Table(&[0x0178])),
    (0x0100, 48, Pairs),
    (0x0132, 6, Pairs),
    (0x0139, 16, Pairs),
    (0x014A, 46, Pairs),
    (0x0179, 6, Pairs),
    (
        0x0180,
        77,
        Table(&[
            0x0243, 0x0181, 0x0182, 0x0182, 0x0184, 0x0184, 0x0186, 0x0187, 0x0187, 0x0189, 0x018A,
            0x018B, 0x018B, 0x018D, 0x018E, 0x018F, 0x0190, 0x0191, 0x0191, 0x0193, 0x0194, 0x01F6,
            0x0196, 0x0197, 0x0198, 0x0198, 0x023D, 0x019B, 0x019C, 0x019D, 0x0220, 0x019F, 0x01A0,
            0x01A0, 0x01A2, 0x01A2, 0x01A4, 0x01A4, 0x01A6, 0x01A7, 0x01A7, 0x01A9, 0x01AA, 0x01AB,
            0x01AC, 0x01AC, 0x01AE, 0x01AF, 0x01AF, 0x01B1, 0x01B2, 0x01B3, 0x01B3, 0x01B5, 0x01B5,
            0x01B7, 0x01B8, 0x01B8, 0x01BA, 0x01BB, 0x01BC, 0x01BC, 0x01BE, 0x01F7, 0x01C0, 0x01C1,
            0x01C2, 0x01C3, 0x01C4, 0x01C5, 0x01C4, 0x01C7, 0x01C8, 0x01C7, 0x01CA, 0x01CB, 0x01CA,
        ]),
    ),
    (0x01CD, 16, Pairs),
    (0x01DD, 1, Table(&[0x018E])),
    (0x01DE, 18, Pairs),
    (0x01F3, 3, Table(&[0x01F1, 0x01F4, 0x01F4])),
    (0x01F8, 40, Pairs),
    (0x0222, 18, Pairs),
    (0x023A, 9, Table(&[0x2C65, 0x023B, 0x023B, 0x023D, 0x2C66, 0x023F, 0x0240, 0x0241, 0x0241])),
    (0x0246, 10, Pairs),
    (
        0x0253,
        64,
        Table(&[
            0x0181, 0x0186, 0x0255, 0x0189, 0x018A, 0x0258, 0x018F, 0x025A, 0x0190, 0x025C, 0x025D,
            0x025E, 0x025F, 0x0193, 0x0261, 0x0262, 0x0194, 0x0264, 0x0265, 0x0266, 0x0267, 0x0197,
            0x0196, 0x026A, 0x2C62, 0x026C, 0x026D, 0x026E, 0x019C, 0x0270, 0x0271, 0x019D, 0x0273,
            0x0274, 0x019F, 0x0276, 0x0277, 0x0278, 0x0279, 0x027A, 0x027B, 0x027C, 0x2C64, 0x027E,
            0x027F, 0x01A6, 0x0281, 0x0282, 0x01A9, 0x0284, 0x0285, 0x0286, 0x0287, 0x01AE, 0x0244,
            0x01B1, 0x01B2, 0x0245, 0x028D, 0x028E, 0x028F, 0x0290, 0x0291, 0x01B7,
        ]),
    ),
    (0x037B, 3, Table(&[0x03FD, 0x03FE, 0x03FF])),
    (0x03AC, 4, Table(&[0x0386, 0x0388, 0x0389, 0x038A])),
    (0x03B1, 17, Add(-32)),
    (0x03C2, 2, Table(&[0x03A3, 0x03A3])),
    (0x03C4, 8, Add(-32)),
    (0x03CC, 3, Table(&[0x038C, 0x038E, 0x038F])),
    (0x03D8, 24, Pairs),
    (
        0x03F2,
        10,
        Table(&[0x03F9, 0x03F3, 0x03F4, 0x03F5, 0x03F6, 0x03F7, 0x03F7, 0x03F9, 0x03FA, 0x03FA]),
    ),
    (0x0430, 32, Add(-32)),
    (0x0450, 16, Add(-80)),
    (0x0460, 34, Pairs),
    (0x048A, 54, Pairs),
    (0x04C1, 14, Pairs),
    (0x04CF, 1, Table(&[0x04C0])),
    (0x04D0, 68, Pairs),
    (0x0561, 38, Add(-48)),
];

const UPCASE_HIGH: &[Block] = &[
    (0x1D7D, 1, Table(&[0x2C63])),
    (0x1E00, 150, Pairs),
    (0x1EA0, 90, Pairs),
    (0x1F00, 8, Add(8)),
    (0x1F10, 6, Add(8)),
    (0x1F20, 8, Add(8)),
    (0x1F30, 8, Add(8)),
    (0x1F40, 6, Add(8)),
    (0x1F51, 7, Table(&[0x1F59, 0x1F52, 0x1F5B, 0x1F54, 0x1F5D, 0x1F56, 0x1F5F])),
    (0x1F60, 8, Add(8)),
    (
        0x1F70,
        14,
        Table(&[
            0x1FBA, 0x1FBB, 0x1FC8, 0x1FC9, 0x1FCA, 0x1FCB, 0x1FDA, 0x1FDB, 0x1FF8, 0x1FF9, 0x1FEA,
            0x1FEB, 0x1FFA, 0x1FFB,
        ]),
    ),
    (0x1F80, 8, Add(8)),
    (0x1F90, 8, Add(8)),
    (0x1FA0, 8, Add(8)),
    (0x1FB0, 4, Table(&[0x1FB8, 0x1FB9, 0x1FB2, 0x1FBC])),
    (0x1FCC, 1, Table(&[0x1FC3])),
    (0x1FD0, 2, Add(8)),
    (0x1FE0, 2, Add(8)),
    (0x1FE5, 1, Table(&[0x1FEC])),
    (0x1FF3, 1, Table(&[0x1FFC])),
    (0x214E, 1, Table(&[0x2132])),
    (0x2170, 16, Add(-16)),
    (0x2184, 1, Table(&[0x2183])),
    (0x24D0, 26, Add(-26)),
    (0x2C30, 47, Add(-48)),
    (0x2C60, 2, Pairs),
    (0x2C67, 6, Pairs),
    (0x2C75, 2, Pairs),
    (0x2C80, 100, Pairs),
    (0x2D00, 38, Add(-0x1C60)),
    (0xFF41, 26, Add(-32)),
];

/// Unicode up-case conversion.
pub fn to_upper(uni: u16) -> u16 {
    let blocks = if uni < 0x1000 { UPCASE_LOW } else { UPCASE_HIGH };
    for (base, len, case) in blocks {
        let Some(at) = uni.checked_sub(*base) else { break };
        if at < *len {
            return match case {
                Table(table) => table.get(usize::from(at)).copied().unwrap_or(uni),
                Pairs => uni.wrapping_sub(at & 1),
                Add(offset) => uni.wrapping_add_signed(*offset),
            };
        }
    }
    uni
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_case() {
        let upper = |text: &str| {
            let units: Vec<_> = text.encode_utf16().map(to_upper).collect();
            String::from_utf16(&units).expect("valid")
        };
        assert_eq!(upper("az{ éÿ ω я ｚ あ"), "AZ{ ÉŸ Ω Я Ｚ あ");
        assert_eq!(upper("ǆ ᾳ ⅷ"), "Ǆ ᾼ Ⅷ");
    }

    #[test]
    fn shift_jis() {
        assert_eq!(uni_to_oem(0x3042), 0x82A0);
        assert_eq!(oem_to_uni(0x82A0), 0x3042);
        assert_eq!((uni_to_oem(0x41), uni_to_oem(0xE9)), (0x41, 0));
        let round_trips = UNI_TO_OEM.iter().all(|(uni, oem)| oem_to_uni(*oem) == *uni);
        assert!(round_trips);
    }
}
