//! Reads [SCIP](https://scip-code.org) files. They say what each name in the code refers
//! to, for any language. A program that knows the types writes them, such as
//! `rust-analyzer scip`, `scip-typescript` or `scip-python`.
//!
//! Only what zeroday needs is kept: where each name is, and its symbol. For something that
//! nothing outside of a function can see, such as a local variable, that is only the place
//! that defines it.

mod symbol;
mod wire;

use std::collections::HashMap;

pub use symbol::{Part, PartKind, Symbol};
use wire::{Fields, Value, numbers};

/// Everything in one file.
#[derive(Debug, Default)]
pub struct Index {
    /// The files of the project.
    pub documents: Vec<Document>,
    symbols: Vec<String>,
}

/// The number of a symbol in an [`Index`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymbolId(u32);

/// One file of code.
#[derive(Debug, Default)]
pub struct Document {
    /// Where it is, from the folder of the project.
    pub path: String,
    /// Its names, in any order.
    pub names: Vec<Name>,
    unit: Unit,
}

/// One use of a name, or the place that defines it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Name {
    /// What it refers to.
    pub symbol: SymbolId,
    /// Whether this is the place that defines it.
    pub is_definition: bool,
    line: u32,
    start: u32,
    end: u32,
}

/// What a position in a line counts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Unit {
    #[default]
    Bytes,
    Utf16,
    Letters,
}

/// Why a file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("this is not a SCIP file, or only a part of one")
    }
}

impl std::error::Error for Broken {}

impl Index {
    /// Reads a file.
    ///
    /// # Errors
    ///
    /// If it is something else, or cut off.
    pub fn read(bytes: &[u8]) -> Result<Self, Broken> {
        let mut index = Index::default();
        let mut ids = HashMap::new();
        let mut has_start = false;
        for field in Fields::of(bytes) {
            match field? {
                (1, Value::Bytes(_)) => has_start = true,
                (2, Value::Bytes(document)) => {
                    let document = Document::read(document, |symbol| {
                        let next = SymbolId(ids.len() as u32);
                        *ids.entry(symbol.to_owned()).or_insert(next)
                    })?;
                    index.documents.push(document);
                }
                _ => {}
            }
        }
        if !has_start {
            return Err(Broken);
        }
        let mut symbols: Vec<(String, SymbolId)> = ids.into_iter().collect();
        symbols.sort_unstable_by_key(|(_, id)| *id);
        index.symbols = symbols.into_iter().map(|(symbol, _)| symbol).collect();
        Ok(index)
    }

    /// What a symbol stands for. `None` if it is not written in the usual way.
    pub fn symbol(&self, id: SymbolId) -> Option<Symbol> {
        Symbol::read(self.symbols.get(id.0 as usize)?)
    }
}

impl Document {
    fn read(bytes: &[u8], mut id: impl FnMut(&str) -> SymbolId) -> Result<Self, Broken> {
        let mut document = Document::default();
        for field in Fields::of(bytes) {
            match field? {
                (1, Value::Bytes(path)) => {
                    let path = std::str::from_utf8(path).map_err(|_| Broken)?;
                    path.clone_into(&mut document.path);
                }
                (2, Value::Bytes(name)) => document.names.extend(Name::read(name, &mut id)?),
                (6, Value::Number(unit)) => {
                    document.unit = match unit {
                        2 => Unit::Utf16,
                        3 => Unit::Letters,
                        _ => Unit::Bytes,
                    }
                }
                _ => {}
            }
        }
        Ok(document)
    }

    /// Where a name is in the text of this file. `lines` has the first byte of each line.
    /// `None` if there is no such place, so the text is another version.
    pub fn place(&self, name: &Name, text: &str, lines: &[u32]) -> Option<std::ops::Range<usize>> {
        let start = *lines.get(name.line as usize)? as usize;
        let end = lines.get(name.line as usize + 1);
        let line = text.get(start..end.map_or(text.len(), |&end| end as usize))?;
        let byte = |column: u32| match self.unit {
            Unit::Bytes => Some(column as usize).filter(|&byte| byte <= line.len()),
            Unit::Letters => {
                let letters = line.char_indices().map(|(byte, _)| byte);
                letters.chain([line.len()]).nth(column as usize)
            }
            Unit::Utf16 => {
                let mut left = column as usize;
                let mut letters = line.char_indices().chain([(line.len(), ' ')]);
                letters.find_map(|(byte, letter)| {
                    let is_it = left == 0;
                    left = left.saturating_sub(letter.len_utf16());
                    is_it.then_some(byte)
                })
            }
        };
        let place = start + byte(name.start)?..start + byte(name.end)?;
        text.get(place.clone()).map(|_| place)
    }
}

impl Name {
    /// `None` for the use of a local variable, or a name with several lines.
    fn read(bytes: &[u8], id: &mut impl FnMut(&str) -> SymbolId) -> Result<Option<Self>, Broken> {
        const DEFINITION: u64 = 1;

        let mut place = Vec::new();
        let mut symbol = "";
        let mut roles = 0;
        for field in Fields::of(bytes) {
            match field? {
                (1, value) => numbers(value, &mut place)?,
                (2, Value::Bytes(text)) => {
                    symbol = std::str::from_utf8(text).map_err(|_| Broken)?
                }
                (3, Value::Number(number)) => roles = number,
                _ => {}
            }
        }
        let is_definition = roles & DEFINITION != 0;
        if symbol.starts_with("local ") {
            // The rest is a number that only means something in this file.
            symbol = "local";
        }
        if symbol.is_empty() || symbol == "local" && !is_definition {
            return Ok(None);
        }
        let place = place.iter().map(|&number| u32::try_from(number).ok());
        let place: Option<Vec<u32>> = place.collect();
        let (line, start, end) = match place.as_deref() {
            Some(&[line, start, end]) => (line, start, end),
            Some(&[line, start, last, end]) if line == last => (line, start, end),
            _ => return Ok(None),
        };
        Ok(Some(Name {
            symbol: id(symbol),
            is_definition,
            line,
            start,
            end,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field with bytes. Everything here is shorter than 128.
    fn field(number: u8, value: &[u8]) -> Vec<u8> {
        [&[number << 3 | 2, value.len() as u8], value].concat()
    }

    /// An index with one name in one file.
    fn index(unit: u8, place: &[u8], symbol: &str) -> Index {
        with_role(unit, place, symbol, 0)
    }

    fn with_role(unit: u8, place: &[u8], symbol: &str, role: u8) -> Index {
        let role = vec![3 << 3, role];
        let name = [field(1, place), field(2, symbol.as_bytes()), role].concat();
        let document = [field(1, b"a.rs"), field(2, &name), vec![6 << 3, unit]].concat();
        Index::read(&[field(1, b""), field(2, &document)].concat()).unwrap()
    }

    #[test]
    fn a_column_can_count_different_things() {
        // The first letter has four bytes, or two parts in UTF-16.
        let text = "ab\n🦀é name\n";
        for (unit, start) in [(0, 7), (1, 7), (2, 4), (3, 3)] {
            let index = index(unit, &[1, start, start + 4], "s m p v name.");
            let document = &index.documents[0];
            let find = |text, lines: &[u32]| document.place(&document.names[0], text, lines);
            assert_eq!(find(text, &[0, 3, 15]), Some(10..14), "{unit}");
            // Another version of the file.
            assert_eq!(find("ab\n", &[0, 3]), None);
            assert_eq!(find("ab", &[0]), None);
        }
    }

    #[test]
    fn a_place_can_have_the_line_twice() {
        let count = |place: &[u8]| index(1, place, "s m p v a.").documents[0].names.len();
        assert_eq!(count(&[1, 2, 3]), 1);
        assert_eq!(count(&[1, 2, 1, 3]), 1);
        // These have several lines, or make no sense.
        assert_eq!(count(&[1, 2, 2, 3]), 0);
        assert_eq!(count(&[1]), 0);
        assert_eq!(count(&[]), 0);
    }

    #[test]
    fn local_names_have_no_symbol() {
        assert_eq!(index(1, &[1, 2, 3], "local 1").documents[0].names, []);
        let local = with_role(1, &[1, 2, 3], "local 1", 1);
        let name = local.documents[0].names[0];
        assert!(name.is_definition && local.symbol(name.symbol).is_none());
        let odd = index(1, &[1, 2, 3], "odd");
        assert_eq!(odd.symbol(odd.documents[0].names[0].symbol), None);
    }

    #[test]
    fn half_a_letter_is_no_place() {
        let index = index(1, &[0, 1, 2], "s m p v a.");
        let document = &index.documents[0];
        assert_eq!(document.place(&document.names[0], "é", &[0]), None);
    }
}
