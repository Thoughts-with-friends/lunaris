//! `ARDatabaseDAT.cpp`: the cheat database of R4 cartridges, `usrcheat.dat`.
//!
//! ```text
//! 000  "R4 CheatCode", version 0x100
//! 010  description
//! 04C  ??? (gets set by r4cce.exe, but zero in usrcheat.dat)
//! 050  database active flag
//! 100  entries, 16 bytes each, up to one of zeroes:
//!        game code, NOT of the CRC32 of the header's 0x200 bytes,
//!        offset of the cheat data, zero
//!
//! cheat data:
//!   game name, padded to 4 bytes
//!   flags: bit0-27 = total number of items, bit28-31 = game active (F)
//!   master codes (8 words) - use unclear
//!   items
//!
//! item:
//!   flags: bit0-23 = length, bit24 = flag, bit28 = type
//!   name, description (both null-terminated), padded to 4 bytes
//!   type=0: cheat, length in words of all of it, bit24 = cheat active;
//!           number of code words, code
//!   type=1: category, length = number of cheats that follow,
//!           bit24 = only one cheat may be active in this category
//! ```

use crate::{
    ar_code::{ArCategory, ArCode, ArItem, finalize_list},
    logging::error,
};

const HEADER: &[u8; 16] = b"R4 CheatCode\x00\x01\x00\x00";
const FIRST_ENTRY: usize = 0x100;

#[derive(Debug, Clone, Copy)]
struct EntryInfo {
    game_code: u32,
    checksum: u32,
    offset: u32,
}

/// The cheats of a game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArDatabaseEntry {
    pub game_code: u32,
    pub checksum: u32,
    pub name: String,
    pub items: Vec<ArItem>,
}

pub struct ArDatabase {
    data: Vec<u8>,
    name: String,
    entries: Vec<EntryInfo>,
}

/// Reads from a position on; everything returns `None` past the end.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let bytes = self.data.get(self.pos..)?.get(..len)?;
        self.pos = self.pos.saturating_add(len);
        Some(bytes)
    }

    fn word(&mut self) -> Option<u32> {
        self.bytes(4)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes))
    }

    /// Without its terminator.
    fn string(&mut self) -> &'a [u8] {
        let rest = self.data.get(self.pos..).unwrap_or_default();
        let string = rest.split(|byte| *byte == 0).next().unwrap_or_default();
        self.pos = self.pos.saturating_add(string.len()).saturating_add(1);
        string
    }

    const fn align(&mut self) {
        self.pos = self.pos.saturating_add(3) & !3;
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

impl ArDatabase {
    /// `None` if `data` is no such database.
    #[must_use]
    pub fn parse(data: Vec<u8>) -> Option<Self> {
        if !data.starts_with(HEADER) {
            return None;
        }
        let name = text(Reader { data: data.get(..0x4C)?, pos: 0x10 }.string());

        let mut entries = Vec::new();
        let mut reader = Reader { data: &data, pos: FIRST_ENTRY };
        // a zero entry marks the end of the entry list
        while let Some(game_code) = reader.word()
            && game_code != 0
        {
            let (checksum, offset, _) = (reader.word()?, reader.word()?, reader.word()?);
            if !(FIRST_ENTRY..data.len()).contains(&(offset as usize)) {
                error!("AR: malformed database file (invalid offset {offset:08X})");
                return None;
            }
            entries.push(EntryInfo { game_code, checksum, offset });
        }
        Some(Self { data, name, entries })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn has_game_code(&self, game_code: u32) -> bool {
        self.entries.iter().any(|info| info.game_code == game_code)
    }

    /// One entry for each version of the game.
    #[must_use]
    pub fn entries_by_game_code(&self, game_code: u32) -> Vec<ArDatabaseEntry> {
        let infos = self.entries.iter().filter(|info| info.game_code == game_code);
        infos.map(|info| self.load_cheat_codes(*info)).collect()
    }

    fn load_cheat_codes(&self, info: EntryInfo) -> ArDatabaseEntry {
        let mut reader = Reader { data: &self.data, pos: info.offset as usize };
        let name = text(reader.string());
        reader.align();

        let mut items = Vec::new();
        if Self::load_items(&mut reader, &mut items).is_none() {
            // Those before it are fine.
            error!("AR: malformed cheats, game={name}, offset={:08X}", info.offset);
        }
        finalize_list(&mut items);
        ArDatabaseEntry { game_code: info.game_code, checksum: info.checksum, name, items }
    }

    /// Returns `None` when something is malformed.
    fn load_items(reader: &mut Reader<'_>, items: &mut Vec<ArItem>) -> Option<()> {
        let num_items = reader.word()? & 0xFF_FFFF;
        reader.bytes(4 * 8)?; // master codes

        // cheats the current category still gets
        let mut category_left = 0_u32;
        for _ in 0..num_items {
            let flags = reader.word()?;
            let total_len = flags & 0xFF_FFFF;
            let (name, description) = (reader.string(), reader.string());
            reader.align();
            let strings_len = name.len().saturating_add(description.len()).saturating_add(2);
            let (name, description) = (text(name), text(description));
            let flag = flags & (1 << 24) != 0;

            if flags & (1 << 28) != 0 {
                if !(1..0x1_0000).contains(&total_len) {
                    error!("AR: unreasonable category length {total_len:08X}");
                    return None;
                }
                items.push(ArItem::Category(ArCategory {
                    name,
                    description,
                    only_one_code_enabled: flag,
                    codes: Vec::new(),
                }));
                category_left = total_len;
                continue;
            }

            let code_len = reader.word()?;
            let expected = strings_len.div_ceil(4).saturating_add(1);
            if expected.saturating_add(code_len as usize) != total_len as usize
                || code_len >= 0x10_0000
                || code_len & 1 != 0
            {
                error!("AR: malformed code entry, code_len={code_len:08X}, total={total_len:08X}");
                return None;
            }
            let words = reader.bytes((code_len << 2) as usize)?.as_chunks().0;
            let code = ArCode {
                name,
                description,
                enabled: flag,
                code: words.iter().map(|word| u32::from_le_bytes(*word)).collect(),
            };
            match items.last_mut() {
                Some(ArItem::Category(cat)) if category_left != 0 => cat.codes.push(code),
                _ => items.push(ArItem::Code(code)),
            }
            category_left = category_left.saturating_sub(1);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `flags` contains the length of a category; that of a code is added.
    fn item(data: &mut Vec<u8>, flags: u32, names: &[u8], code: Option<&[u32]>) {
        let len = code.map_or(0, |code| {
            (names.len().div_ceil(4) as u32).wrapping_add(code.len() as u32).wrapping_add(1)
        });
        data.extend((flags | len).to_le_bytes());
        data.extend(names);
        data.resize(data.len().next_multiple_of(4), 0);
        if let Some(code) = code {
            data.extend((code.len() as u32).to_le_bytes());
            data.extend(code.iter().flat_map(|word| word.to_le_bytes()));
        }
    }

    fn database() -> Vec<u8> {
        let mut data = HEADER.to_vec();
        data.extend(b"My cheats");
        data.resize(FIRST_ENTRY, 0);
        for word in [0x4543_4241, 0x1234_5678, 0x120, 0, 0, 0, 0, 0_u32] {
            data.extend(word.to_le_bytes());
        }
        data.extend(b"Game\0\0\0\0");
        data.extend(0xF000_0004_u32.to_le_bytes());
        data.extend([0; 32]);
        item(&mut data, (1 << 28) | (1 << 24) | 2, b"Speed\0\0", None);
        item(&mut data, 1 << 24, b"Slow\0half\0", Some(&[0x1200_0010, 1]));
        item(&mut data, 1 << 24, b"Fast\0\0", Some(&[0x1200_0010, 4, 0xD200_0000, 0]));
        item(&mut data, 0, b"Lives\0\0", Some(&[0x0200_0000, 99]));
        data
    }

    #[test]
    fn reads_categories_and_codes() {
        let database = ArDatabase::parse(database()).expect("valid");
        assert_eq!(database.name(), "My cheats");
        assert!(database.has_game_code(0x4543_4241) && !database.has_game_code(1));
        let entries = database.entries_by_game_code(0x4543_4241);
        assert_eq!((entries.len(), &*entries[0].name), (1, "Game"));
        let [ArItem::Category(cat), ArItem::Code(lives)] = &entries[0].items[..] else {
            panic!("{:?}", entries[0].items)
        };
        assert_eq!((&*cat.codes[0].description, cat.codes[0].enabled), ("half", true));
        assert_eq!((cat.codes[1].code.len(), cat.codes[1].enabled), (4, false));
        assert_eq!(lives.code, [0x0200_0000, 99]);
    }

    #[test]
    fn damaged_files_keep_what_is_readable() {
        assert!(ArDatabase::parse(b"R4 CheatCode".to_vec()).is_none());
        let mut data = database();
        data.truncate(data.len().wrapping_sub(4));
        let entries = ArDatabase::parse(data).expect("valid").entries_by_game_code(0x4543_4241);
        assert_eq!(entries[0].items.len(), 1);
    }
}
