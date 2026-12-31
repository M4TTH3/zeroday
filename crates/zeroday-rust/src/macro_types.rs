//! Reads the types in a macro that could not be read as code.
//!
//! In `config!(Mail { hosts: Vec<String> })`, the `Vec<String>` is neither a value nor a part of a
//! definition, so the parser gives up. The macro can still use it as the type of a field.

use std::ops::Range;

use tree_sitter::{Node, Tree};

use crate::parser::{child, children, is_comment};
use crate::translate::Translator;

/// Each one is parsed by itself, and somebody can give thousands to one macro.
const MAX_TYPES: usize = 1_000;

/// Longer ones are no types.
const MAX_LENGTH: usize = 1_000;

/// How many brackets we look into. If something is no type, each part of it is parsed again.
const MAX_LEVELS: usize = 8;

/// A type that was parsed by itself, as the `type T = ..` in [`BEFORE`].
pub struct TypeAlone {
    parsed: Tree,
    /// Where it is in the file.
    pub place: Range<usize>,
}

/// A type alone is no program.
const BEFORE: &str = "type T = ";

impl TypeAlone {
    pub fn node(&self) -> Option<Node<'_>> {
        let root = self.parsed.root_node();
        let alias = child(root, "type_item").filter(|_| !root.has_error());
        let is_alone = children(root).len() == 1;
        alias?.child_by_field_name("type").filter(|_| is_alone)
    }

    /// How far it is from where it was parsed to where it is in the file.
    pub fn shift(&self) -> i64 {
        self.place.start as i64 - BEFORE.len() as i64
    }
}

impl Translator<'_> {
    /// Every type in the brackets of a macro that is no value too, such as `Vec<u8>` or `&'a str`.
    /// The `u8` in `one: u8` is a normal name, and already known.
    pub fn types_in(&mut self, group: Node) -> Vec<TypeAlone> {
        let mut found = Vec::new();
        let mut groups = vec![(group, 1)];
        while let Some((group, level)) = groups.pop() {
            let mut cursor = group.walk();
            let all = group
                .children(&mut cursor)
                .filter(|part| !is_comment(*part));
            let all: Vec<Node> = all.collect();
            let Some(parts) = all.get(1..all.len().saturating_sub(1)) else {
                continue;
            };
            for part in self.split_types(parts) {
                if found.len() == MAX_TYPES {
                    return found;
                }
                match self.type_of_words(part) {
                    Some(ty) => found.push(ty),
                    None if level < MAX_LEVELS => {
                        let inner = part.iter().filter(|part| part.kind() == "token_tree");
                        groups.extend(inner.map(|&inner| (inner, level + 1)));
                    }
                    None => {}
                }
            }
        }
        found
    }

    /// Splits `one: Vec<(u8, u8)>, two: u8` into the names and the types.
    fn split_types<'e, 't>(&self, parts: &'e [Node<'t>]) -> Vec<&'e [Node<'t>]> {
        let mut found = Vec::new();
        let mut start = 0;
        // How many `<` are open.
        let mut depth = 0;
        for (at, part) in parts.iter().enumerate() {
            let is_type = |before: usize| {
                let before = self.text(parts[before]);
                before == "::" || before.starts_with(char::is_uppercase)
            };
            match part.kind() {
                "<" if at.checked_sub(1).is_none_or(is_type) => depth += 1,
                ">" if depth > 0 => depth -= 1,
                ">>" if depth > 1 => depth -= 2,
                "," | ";" | ":" | "=" | "=>" | "->" if depth == 0 => {
                    found.push(&parts[start..at]);
                    start = at + 1;
                }
                _ => {}
            }
        }
        found.push(&parts[start..]);
        found
    }

    fn type_of_words(&mut self, words: &[Node]) -> Option<TypeAlone> {
        let (first, last) = (self.span(*words.first()?), self.span(*words.last()?));
        let place = first.start as usize..last.end as usize;
        let text = self.text.get(place.clone())?;
        // Something like `User` or `(u8, u8)` can also be read as a value.
        let is_only_a_type = |text: &str| {
            let signs = ["<", "&'", "dyn ", "fn(", "impl "];
            signs.iter().any(|sign| text.contains(sign))
        };
        if text.len() > MAX_LENGTH || !is_only_a_type(text) {
            return None;
        }
        let parsed = self.parser.parse(&format!("{BEFORE}{text};"))?;
        let found = TypeAlone { parsed, place };
        found.node().is_some().then_some(found)
    }
}
