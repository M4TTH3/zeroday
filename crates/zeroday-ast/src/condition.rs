//! Finds out whether some code is compiled, by the conditions in `#[cfg(..)]` and `cfg_if!`.

use crate::project::{File, Place, Project};
use crate::{Kind, NodeId, Tree};

/// Says whether an option such as `unix` or `feature = "web"` is on. `None` if that is not
/// known.
type Ask<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<bool>;

impl Project {
    /// Whether some code is compiled, if `ask` says which options are on. `None` if that
    /// depends on options that `ask` does not know.
    pub fn is_built(&self, at: Place, ask: Ask) -> Option<bool> {
        let file = self.file(at.file);
        let ways = file.ways.iter().map(|way| {
            let lines = way.iter().map(|line| {
                let file = self.file(line.file);
                built_in_file(file, line.node, ask)
            });
            both(lines)
        });
        both([built_in_file(file, at.node, ask), one_of(ways)])
    }
}

/// Whether some code is compiled if its file is.
fn built_in_file(file: &File, node: NodeId, ask: Ask) -> Option<bool> {
    let tree = &file.tree;
    let span = tree.node(node).span;
    let around = std::iter::once(node).chain(tree.around(node));
    let attributes = around.flat_map(|id| {
        // `#![cfg(unix)]` is in the module it is about.
        let inner = match tree.kind(id) {
            Kind::File { items }
            | Kind::Module {
                items: Some(items), ..
            } => items.as_slice(),
            _ => &[],
        };
        tree.extra(id).iter().chain(inner).copied()
    });
    let attributes = attributes.filter_map(|id| condition_in(tree, id));
    let attributes = attributes.map(|condition| holds(condition, ask));
    let choices = tree.choices().iter();
    let choices = choices.filter(|choice| choice.code.contains(span));
    let choices = choices.map(|choice| {
        let condition = holds(inside_brackets(tree.text(choice.condition)), ask);
        condition.map(|holds| holds == choice.is)
    });
    both(attributes.chain(choices))
}

/// The `unix` of `#[cfg(unix)]`.
fn condition_in(tree: &Tree, id: NodeId) -> Option<&str> {
    let Kind::Attribute { path, .. } = tree.kind(id) else {
        return None;
    };
    let is_it = tree.text(tree.node(*path).span) == "cfg";
    is_it.then(|| inside_brackets(tree.text(tree.node(id).span)))
}

/// The `unix` of `[cfg(unix)]`.
fn inside_brackets(text: &str) -> &str {
    let start = text.find('(').map_or(0, |at| at + 1);
    let end = text.rfind(')').unwrap_or(text.len());
    text.get(start..end).unwrap_or_default()
}

/// Whether all of them are true. One that is not known can be both.
fn both(all: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut result = Some(true);
    for one in all {
        match one {
            Some(false) => return Some(false),
            Some(true) => {}
            None => result = None,
        }
    }
    result
}

/// Whether one of them is true.
fn one_of(all: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    both(all.into_iter().map(opposite)).map(|none| !none)
}

fn opposite(one: Option<bool>) -> Option<bool> {
    one.map(|one| !one)
}

/// The `all(..)`, `any(..)` or `not(..)` that we are in.
struct Group<'a> {
    name: &'a str,
    parts: Vec<Option<bool>>,
}

impl Group<'_> {
    fn holds(self) -> Option<bool> {
        match self.name {
            "all" => both(self.parts),
            "any" => one_of(self.parts),
            "not" => opposite(both(self.parts)),
            // Something like `version("1.90")`.
            _ => None,
        }
    }
}

/// Whether a condition such as `all(unix, feature = "web")` is true. This is not a function
/// that calls itself, because somebody can put thousands of them into each other.
fn holds(condition: &str, ask: Ask) -> Option<bool> {
    let mut open = vec![Group {
        name: "all",
        parts: Vec::new(),
    }];
    let mut words = words(condition).into_iter().peekable();
    while let Some(word) = words.next() {
        let is_name = word.starts_with(|first: char| first.is_alphanumeric() || first == '_');
        let part = match word {
            ")" if open.len() > 1 => open.pop()?.holds(),
            _ if !is_name => continue,
            _ if words.next_if_eq(&"(").is_some() => {
                open.push(Group {
                    name: word,
                    parts: Vec::new(),
                });
                continue;
            }
            _ if words.next_if_eq(&"=").is_some() => {
                let value = words.next()?;
                ask(word, Some(value.trim_matches('"')))
            }
            "true" => Some(true),
            "false" => Some(false),
            _ => ask(word, None),
        };
        open.last_mut()?.parts.push(part);
    }
    open.into_iter().next()?.holds()
}

/// The names, texts and signs in a condition.
fn words(condition: &str) -> Vec<&str> {
    let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let mut found = Vec::new();
    let mut rest = condition.trim_start();
    while let Some(first) = rest.chars().next() {
        let end = match first {
            '"' => rest[1..].find('"').map(|end| end + 2),
            _ if is_word(first) => rest.find(|letter| !is_word(letter)),
            _ => Some(first.len_utf8()),
        };
        let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
        found.push(word);
        rest = after.trim_start();
    }
    found
}
