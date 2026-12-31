//! Writes code that the grammar does not know in a way that it does. Every letter keeps its
//! place, so the spans in the new tree are also right for the code as it was written.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use tree_sitter::Tree;

use crate::parser::{Next, Parser, after_mut, children, last_child, walk};
use crate::translate::skip_space_and_comments;

impl Parser {
    /// Parses code again if there is something in it that the grammar does not know. If there
    /// is no time for that, the tree stays as it is.
    pub fn corrected(&mut self, tree: Tree, text: &str) -> Tree {
        let (tree, text) = self.without_unknown_parts(tree, text);
        let plain = with_plain_signs(&tree, &text);
        let again = plain.and_then(|plain| self.parse_as_written(&plain));
        again.unwrap_or(tree)
    }

    /// Gives the code without the parts that lead to an error, and the tree of that.
    fn without_unknown_parts<'t>(&mut self, tree: Tree, text: &'t str) -> (Tree, Cow<'t, str>) {
        let as_it_was = |tree| (tree, Cow::Borrowed(text));
        if !tree.root_node().has_error() {
            return as_it_was(tree);
        }
        let Unknown { attributes, others } = Unknown::parts_in(&tree, text);
        if attributes.is_empty() && others.is_empty() {
            return as_it_was(tree);
        }
        let without = |attributes: &[Attribute]| {
            let mut plain = text.as_bytes().to_vec();
            for (place, letter) in &others {
                plain[place.clone()].fill(*letter);
            }
            // These come last, because one of the others can be in an attribute.
            for attribute in attributes {
                plain[attribute.place.clone()].fill(b' ');
            }
            String::from_utf8(plain).expect("these places have only whole letters")
        };
        let plain = without(&attributes);
        let Some(all_gone) = self.parse_as_written(&plain) else {
            return as_it_was(tree);
        };
        // The grammar does know most attributes, and those have to stay.
        let parts = parts_of_lists(&all_gone);
        let is_unknown = |attribute: &Attribute| parts.contains(&attribute.about);
        let count = attributes.len();
        let unknown: Vec<Attribute> = attributes.into_iter().filter(is_unknown).collect();
        if unknown.len() == count {
            return (all_gone, Cow::Owned(plain));
        }
        if unknown.is_empty() && others.is_empty() {
            return as_it_was(tree);
        }
        let plain = without(&unknown);
        match self.parse_as_written(&plain) {
            Some(again) => (again, Cow::Owned(plain)),
            None => as_it_was(tree),
        }
    }
}

/// An attribute such as `#[cfg(unix)]`.
struct Attribute {
    place: Range<usize>,
    /// Where the code starts that it is about.
    about: usize,
}

/// What could be the reason for an error.
#[derive(Default)]
struct Unknown {
    attributes: Vec<Attribute>,
    /// Other places, and the letter to write there instead.
    others: Vec<(Range<usize>, u8)>,
}

impl Unknown {
    fn parts_in(tree: &Tree, text: &str) -> Unknown {
        let mut found = Unknown::default();
        let mut is_closed = true;
        walk(tree.root_node(), |node| {
            let start = node.start_byte();
            let before = || text[..start].trim_end();
            match node.kind() {
                "[" if is_closed && before().ends_with('#') => {
                    // This one can be in the brackets of the last one.
                    let end = found.attributes.last().map_or(0, |last| last.place.end);
                    if start >= end {
                        // Without an end, looking for more would read the rest again each time.
                        is_closed = found.add_attribute(text, before().len() - 1, start);
                    }
                }
                "dyn" => found.add_lifetimes(text, node.end_byte()),
                // For the grammar, the name in `default @ 0` and `bool @ true` is no name. No
                // such word has only one letter, and `_` alone would be no name either.
                "@" if last_word(before()).len() > 1 => {
                    let end = before().len();
                    let name = end - last_word(before()).len()..end;
                    found.others.push((name, b'_'));
                }
                // For the grammar, a `str!["a"]` or `char!('a')` starts with a type, and those
                // are no macros.
                "!" if is_basic_type(last_word(before())) => {
                    let end = before().len();
                    let name = end - last_word(before()).len()..end;
                    found.others.push((name, b'_'));
                }
                "::" if skip_space_and_comments(&text[node.end_byte()..]).starts_with('<') => {
                    let before = before();
                    let name = last_word(before);
                    if is_basic_type(name) {
                        // Such as the `char` of a parser library in `char::<_, E>('+')`.
                        let name = before.len() - name.len()..before.len();
                        found.others.push((name, b'_'));
                    } else if is_surely_a_type(before) {
                        // For the grammar, only a value can have the signs in `Arc::<u8>`.
                        found.others.push((node.byte_range(), b' '));
                    }
                }
                _ => {}
            }
            Next::Children
        });
        // The first one can have others below it.
        for number in (1..found.attributes.len()).rev() {
            let Attribute { place, about } = &found.attributes[number];
            let (start, about) = (place.start, *about);
            let above = &mut found.attributes[number - 1];
            if above.about == start {
                above.about = about;
            }
        }
        found
    }

    /// Adds the attribute from the `#` on. Gives `false` if it has no end.
    fn add_attribute(&mut self, text: &str, start: usize, bracket: usize) -> bool {
        let Some(length) = length_in_brackets(&text[bracket..]) else {
            return false;
        };
        let end = bracket + length;
        let after = skip_space_and_comments(&text[end..]);
        self.attributes.push(Attribute {
            place: start..end,
            about: text.len() - after.len(),
        });
        true
    }

    /// Adds the lifetimes after a `dyn`. `dyn 'a + Load` is the same as `dyn Load + 'a`, and
    /// nobody needs them here.
    fn add_lifetimes(&mut self, text: &str, start: usize) {
        let mut rest = skip_space_and_comments(&text[start..]);
        let start = text.len() - rest.len();
        while let Some(lifetime) = rest.strip_prefix('\'') {
            let after = lifetime.trim_start_matches(is_in_word);
            let Some(after) = skip_space_and_comments(after).strip_prefix('+') else {
                break;
            };
            rest = skip_space_and_comments(after);
        }
        let end = text.len() - rest.len();
        if end > start {
            self.others.push((start..end, b' '));
        }
    }
}

/// Where the parts of a list start that can have attributes which the grammar does not know.
/// Those are parameters, and the fields in a pattern.
fn parts_of_lists(tree: &Tree) -> HashSet<usize> {
    let mut found = HashSet::new();
    walk(tree.root_node(), |node| {
        if matches!(
            node.kind(),
            "parameters" | "closure_parameters" | "struct_pattern"
        ) {
            let mut cursor = node.walk();
            let starts = node.children(&mut cursor).map(|part| part.start_byte());
            // In front of the `User` in `User { id }`, the attributes are about more than that.
            found.extend(starts.filter(|&start| start > node.start_byte()));
        }
        Next::Children
    });
    found
}

fn is_in_word(letter: char) -> bool {
    letter == '_' || letter.is_alphanumeric()
}

fn last_word(text: &str) -> &str {
    &text[text.trim_end_matches(is_in_word).len()..]
}

/// Whether the path at the end is a type, as in `x as sync::Arc`, `-> Arc` and `let x: &Arc`.
/// After another `:`, it can also be the value of a field.
fn is_surely_a_type(text: &str) -> bool {
    let is_in_path = |letter: char| is_in_word(letter) || letter == ':';
    let mut before = text.trim_end_matches(is_in_path).trim_end();
    loop {
        let without = before.strip_suffix('&').or_else(|| {
            let start = without_last_word(before, "mut").or(without_last_word(before, "const"))?;
            start.strip_suffix(['&', '*'])
        });
        match without {
            Some(rest) => before = rest.trim_end(),
            None => break,
        }
    }
    let is_of_let = || {
        let name = before.strip_suffix(':')?.trim_end();
        let start = name[..name.len() - last_word(name).len()].trim_end();
        let start = without_last_word(start, "mut").unwrap_or(start);
        Some(last_word(start) == "let")
    };
    last_word(before) == "as" || before.ends_with("->") || is_of_let() == Some(true)
}

fn without_last_word<'t>(text: &'t str, word: &str) -> Option<&'t str> {
    (last_word(text) == word).then(|| text[..text.len() - word.len()].trim_end())
}

/// Whether the grammar has its own kind for the name of this type.
fn is_basic_type(word: &str) -> bool {
    let numbers = ["8", "16", "32", "64", "128", "size"];
    let is_number = |word: &str| {
        let bits = word.strip_prefix(['u', 'i', 'f']);
        bits.is_some_and(|bits| numbers.contains(&bits))
    };
    matches!(word, "bool" | "char" | "str") || is_number(word)
}

/// How long the text in brackets at the start is. `None` if they do not close.
fn length_in_brackets(text: &str) -> Option<usize> {
    let mut depth = 0;
    let mut rest = text;
    loop {
        rest = skip_space_and_comments(rest);
        let first = rest.chars().next()?;
        match first {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth -= 1,
            _ => {}
        }
        rest = match first {
            '"' => after_text(&rest[1..])?,
            // `'['`, but not the lifetime in `'a[`.
            '\'' if rest[1..].chars().nth(1) == Some('\'') => {
                let letter = rest[1..].chars().next()?;
                &rest[2 + letter.len_utf8()..]
            }
            _ if is_in_word(first) => {
                let after = rest.trim_start_matches(is_in_word);
                match &rest[..rest.len() - after.len()] {
                    "r" | "br" | "cr" => after_raw_text(after)?,
                    _ => after,
                }
            }
            _ => &rest[first.len_utf8()..],
        };
        if depth == 0 {
            return Some(text.len() - rest.len());
        }
    }
}

/// What comes after a text, where `inside` starts after the first quote.
fn after_text(inside: &str) -> Option<&str> {
    let mut is_escaped = false;
    let end = inside.find(|letter| {
        let is_end = letter == '"' && !is_escaped;
        is_escaped = letter == '\\' && !is_escaped;
        is_end
    })?;
    Some(&inside[end + 1..])
}

/// The same for a text such as `r#".."#`, without the `r`. The name `r#type` is no text.
fn after_raw_text(text: &str) -> Option<&str> {
    let inside = text.trim_start_matches('#');
    let signs = &text[..text.len() - inside.len()];
    let Some(inside) = inside.strip_prefix('"') else {
        return Some(text);
    };
    let (_, after) = inside.split_once(&format!("\"{signs}"))?;
    Some(after)
}

/// The grammar has no `..=b`. It also reads `..*b` and `break *b` as if they were `a * b`,
/// but it does know `..b` and `break !b`. So this writes them like that, and every letter
/// keeps its place. Gives `None` if nothing has to change.
fn with_plain_signs(tree: &Tree, text: &str) -> Option<String> {
    if !["..", "break", "return"]
        .iter()
        .any(|word| text.contains(word))
    {
        return None;
    }
    let mut plain = text.as_bytes().to_vec();
    walk(tree.root_node(), |node| {
        let end = node.end_byte();
        match node.kind() {
            "range_expression" if last_child(node).is_some_and(|last| last.kind() == "..") => {
                let is_equal = text[end..].starts_with('=');
                if is_equal {
                    plain[end] = b' ';
                }
                write_plain_signs(&mut plain, text, end + usize::from(is_equal));
            }
            "break_expression" | "return_expression" if children(node).is_empty() => {
                write_plain_signs(&mut plain, text, end);
            }
            _ => {}
        }
        Next::Children
    });
    let plain = String::from_utf8(plain).ok()?;
    (plain != text).then_some(plain)
}

/// Writes a `!` for all signs in front of the value that starts at `at`.
fn write_plain_signs(plain: &mut [u8], text: &str, at: usize) {
    let mut rest = skip_space_and_comments(&text[at..]);
    while let Some(after) = rest.strip_prefix(['&', '*', '-']) {
        plain[text.len() - rest.len()] = b'!';
        let next = skip_space_and_comments(after);
        rest = match after_mut(next) {
            Some(after) if rest.starts_with('&') => {
                plain[text.len() - next.len()..][..3].fill(b' ');
                skip_space_and_comments(after)
            }
            _ => next,
        };
    }
}
