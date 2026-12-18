//! `ARCodeFile.cpp`: Action Replay codes and the text files they are kept in.
//!
//! ```text
//!   ROOT                      what follows belongs to no category
//!   CAT <only one> <name>     a category, in which maybe one code may be on
//!   CODE <enabled> <name>
//!   DESC <description>        of the category or code before it
//!   XXXXXXXX YYYYYYYY         the code itself
//!   # comment
//! ```

use std::fmt;

use crate::logging::error;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArCode {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Pairs of words.
    pub code: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArCategory {
    pub name: String,
    pub description: String,
    pub only_one_code_enabled: bool,
    pub codes: Vec<ArCode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArItem {
    Category(ArCategory),
    Code(ArCode),
}

/// The number of the line that could not be understood, from 1 on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArCodeError {
    pub line: usize,
}

impl fmt::Display for ArCodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {} of the cheat file is malformed or misplaced", self.line)
    }
}

impl std::error::Error for ArCodeError {}

/// for categories that only allow one code to be enabled:
/// make sure we don't have multiple ones enabled
pub(crate) fn finalize_list(items: &mut [ArItem]) {
    for item in items {
        if let ArItem::Category(cat) = item
            && cat.only_one_code_enabled
        {
            cat.codes.iter_mut().filter(|code| code.enabled).skip(1).for_each(|code| {
                code.enabled = false;
            });
        }
    }
}

/// The rest of the line if it starts with `keyword`, in any case.
fn after_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let (start, rest) = line.split_at_checked(keyword.len())?;
    start.eq_ignore_ascii_case(keyword).then_some(rest)
}

/// `%d %[^\r\n]`
fn flag_and_name(text: &str) -> Option<(bool, &str)> {
    let (flag, name) = text.trim_start().split_once([' ', '\t'])?;
    let name = name.trim_start();
    (!name.is_empty()).then_some((flag.parse::<i32>().ok()? != 0, name))
}

/// `%08X`, and what comes after it.
fn hex_word(text: &str) -> Option<(u32, &str)> {
    let text = text.trim_start();
    let end = text.bytes().take(8).take_while(u8::is_ascii_hexdigit).count();
    let (digits, rest) = text.split_at(end);
    Some((u32::from_str_radix(digits, 16).ok()?, rest))
}

/// What DESC and data lines belong to.
#[derive(PartialEq, Eq)]
enum Last {
    Nothing,
    Root,
    Category,
    Code,
}

/// What a cheat file contains.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArCodeFile {
    pub items: Vec<ArItem>,
}

impl ArCodeFile {
    /// # Errors
    /// If a line is malformed, or belongs to nothing before it.
    pub fn parse(text: &str) -> Result<Self, ArCodeError> {
        let mut file = Self::default();
        let mut last = Last::Nothing;
        // whether codes go into the last category, which then is the last item
        let mut in_category = false;

        for (i, line) in text.lines().enumerate() {
            let line = line.trim_start_matches([' ', '\t']);
            if line.is_empty() || line.starts_with(['#', '\r']) {
                continue;
            }
            if file.parse_line(line, &mut last, &mut in_category).is_none() {
                error!("AR: malformed or misplaced line: {line}");
                return Err(ArCodeError { line: i.saturating_add(1) });
            }
        }

        finalize_list(&mut file.items);
        Ok(file)
    }

    fn parse_line(&mut self, line: &str, last: &mut Last, in_category: &mut bool) -> Option<()> {
        if after_keyword(line, "ROOT").is_some() {
            *last = Last::Root;
            *in_category = false;
        } else if let Some(text) = after_keyword(line, "CAT") {
            let has_flag = matches!(text.as_bytes(), [b' ', b'0' | b'1', b' ', ..]);
            let (only_one, name) = if has_flag {
                flag_and_name(text)?
            } else {
                (false, text.trim_start()) // backwards compatibility
            };
            if name.is_empty() {
                return None;
            }
            self.items.push(ArItem::Category(ArCategory {
                name: name.into(),
                only_one_code_enabled: only_one,
                ..ArCategory::default()
            }));
            *last = Last::Category;
            *in_category = true;
        } else if let Some(text) = after_keyword(line, "CODE") {
            let (enabled, name) = flag_and_name(text)?;
            if *last == Last::Nothing {
                return None;
            }
            let code = ArCode { name: name.into(), enabled, ..ArCode::default() };
            match self.items.last_mut() {
                Some(ArItem::Category(cat)) if *in_category => cat.codes.push(code),
                _ => self.items.push(ArItem::Code(code)),
            }
            *last = Last::Code;
        } else if let Some(text) = after_keyword(line, "DESC") {
            let text = text.trim_start();
            if !text.is_empty() {
                *self.last_description(last)? = text.into();
            }
        } else {
            let (first, rest) = hex_word(line)?;
            let (second, _) = hex_word(rest)?;
            if *last != Last::Code {
                return None;
            }
            self.last_code()?.code.extend([first, second]);
        }
        Some(())
    }

    fn last_description(&mut self, last: &Last) -> Option<&mut String> {
        match last {
            Last::Code => self.last_code().map(|code| &mut code.description),
            Last::Category => match self.items.last_mut()? {
                ArItem::Category(cat) => Some(&mut cat.description),
                ArItem::Code(_) => None,
            },
            Last::Root | Last::Nothing => None,
        }
    }

    fn last_code(&mut self) -> Option<&mut ArCode> {
        match self.items.last_mut()? {
            ArItem::Category(cat) => cat.codes.last_mut(),
            ArItem::Code(code) => Some(code),
        }
    }

    /// All codes, for [`crate::ar_engine::ArEngine::cheats`].
    #[must_use]
    pub fn codes(&self) -> Vec<ArCode> {
        let codes = self.items.iter().flat_map(|item| match item {
            ArItem::Category(cat) => cat.codes.as_slice(),
            ArItem::Code(code) => std::slice::from_ref(code),
        });
        codes.cloned().collect()
    }

    /// Adds the codes of a database entry that are `selected`, or all of them,
    /// replacing those there are if `clear`.
    pub fn import(
        &mut self,
        items: &[ArItem],
        selected: Option<&dyn Fn(&ArCode) -> bool>,
        clear: bool,
    ) {
        if clear {
            self.items.clear();
        }
        let wanted = |code: &ArCode| selected.is_none_or(|selected| selected(code));
        for item in items {
            match item {
                ArItem::Category(cat) => {
                    let codes: Vec<_> = cat.codes.iter().filter(|c| wanted(c)).cloned().collect();
                    if selected.is_none() || !codes.is_empty() {
                        self.items.push(ArItem::Category(ArCategory { codes, ..cat.clone() }));
                    }
                }
                ArItem::Code(code) if wanted(code) => self.items.push(item.clone()),
                ArItem::Code(_) => {}
            }
        }
        finalize_list(&mut self.items);
    }
}

impl fmt::Display for ArCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "CODE {} {}", u8::from(self.enabled), self.name)?;
        if !self.description.is_empty() {
            writeln!(f, "DESC {}", self.description)?;
        }
        for [a, b] in self.code.as_chunks().0 {
            writeln!(f, "{a:08X} {b:08X}")?;
        }
        writeln!(f)
    }
}

/// The text of the file.
impl fmt::Display for ArCodeFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut in_category = true;
        for item in &self.items {
            match item {
                ArItem::Category(cat) => {
                    writeln!(f, "CAT {} {}", u8::from(cat.only_one_code_enabled), cat.name)?;
                    if !cat.description.is_empty() {
                        writeln!(f, "DESC {}", cat.description)?;
                    }
                    writeln!(f)?;
                    in_category = true;
                    cat.codes.iter().try_for_each(|code| code.fmt(f))?;
                }
                ArItem::Code(code) => {
                    if in_category {
                        in_category = false;
                        writeln!(f, "ROOT\n")?;
                    }
                    code.fmt(f)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
ROOT

CODE 1 Lives
DESC all of them
02000000 00000063

CAT 1 Speed
DESC pick one

CODE 1 Slow
12000010 00000001

CODE 0 Fast
12000010 00000004
D2000000 00000000

";

    #[test]
    fn round_trip() {
        let file = ArCodeFile::parse(FILE).expect("valid");
        assert_eq!(file.to_string(), FILE);
        let codes = file.codes();
        let names: Vec<_> = codes.iter().map(|code| &*code.name).collect();
        assert_eq!(names, ["Lives", "Slow", "Fast"]);
        assert_eq!(codes[2].code, [0x1200_0010, 4, 0xD200_0000, 0]);
    }

    #[test]
    fn one_code_per_category() {
        let file = ArCodeFile::parse(&FILE.replace("CODE 0", "code 1")).expect("valid");
        let enabled: Vec<_> = file.codes().iter().map(|code| code.enabled).collect();
        assert_eq!(enabled, [true, true, false]);
    }

    #[test]
    fn old_categories_have_no_flag() {
        let file = ArCodeFile::parse("# old\r\nCAT 2 many\r\n\tCODE 1 a b\r\n").expect("valid");
        let ArItem::Category(cat) = &file.items[0] else { panic!("no category") };
        assert_eq!((&*cat.name, cat.only_one_code_enabled), ("2 many", false));
        assert_eq!(cat.codes[0].name, "a b");
    }

    #[test]
    fn errors_have_their_line() {
        for (text, line) in [
            ("\nCODE 1 x", 2),
            ("ROOT\nDESC x", 2),
            ("ROOT\nCODE x", 2),
            ("ROOT\nCODE 1 x\nCAT 0 y\n00000000 00000000", 4),
            ("ROOT\nCODE 1 x\n00000000", 3),
        ] {
            assert_eq!(ArCodeFile::parse(text), Err(ArCodeError { line }), "{text}");
        }
    }

    #[test]
    fn imports_what_is_selected() {
        let source = ArCodeFile::parse(FILE).expect("valid");
        let mut file = ArCodeFile::default();
        file.import(&source.items, Some(&|code: &ArCode| code.name == "Fast"), false);
        assert_eq!(file.codes().len(), 1);
        assert!(matches!(&file.items[..], [ArItem::Category(cat)] if cat.name == "Speed"));
        file.import(&source.items, None, true);
        assert_eq!(file, source);
    }
}
