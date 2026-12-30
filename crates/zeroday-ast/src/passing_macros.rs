//! The project's own macros that do nothing but pass everything on to another one, as in
//! `macro_rules! fail { ($($all:tt)*) => { log::error!($($all)*) } }`.

use std::collections::HashMap;

use crate::{Kind, NodeId, Place, Project, Tree};

/// The macro in each of them that gets everything, by where the `macro_rules` is.
#[derive(Debug, Default)]
pub struct PassingMacros(HashMap<Place, Place>);

impl PassingMacros {
    pub fn of(project: &Project) -> Self {
        let all = project.all_macros().flat_map(|(_, places)| places);
        let passing = all.filter_map(|&at| {
            let node = gets_everything(&project.file(at.file).tree, at.node)?;
            Some((at, Place { node, ..at }))
        });
        PassingMacros(passing.collect())
    }
}

impl Project {
    /// The macro that a `fail!(x)` stands for, if `fail` only passes everything on. That one can
    /// do the same, and then this is the last one.
    pub fn same_macro(&self, call: Place) -> Option<Place> {
        /// Two of them can pass it to each other.
        const MAX: usize = 10;

        let passing = &self
            .passing_macros
            .get_or_init(|| PassingMacros::of(self))
            .0;
        let next = |call: &Place| {
            let Kind::Macro { path, .. } = self.file(call.file).tree.kind(call.node) else {
                return None;
            };
            match self.macro_definitions(Place {
                node: *path,
                ..*call
            })[..]
            {
                [only] => passing.get(&only).copied(),
                _ => None,
            }
        };
        let all = std::iter::successors(next(&call), next);
        all.take(MAX).last()
    }
}

/// The macro that gets all that this `macro_rules` gets, if it does nothing else.
fn gets_everything(tree: &Tree, definition: NodeId) -> Option<NodeId> {
    /// Such a macro is short.
    const MAX_TOKENS: usize = 200;

    let tokens = tree.tokens(tree.node(definition).span);
    if tokens.len() > MAX_TOKENS {
        return None;
    }
    let words: Vec<&str> = tokens.iter().map(|&token| tree.text(token)).collect();
    let start = words.iter().position(|word| matches!(*word, "{" | "("))?;
    let rule = without_semicolon(in_brackets(&words[start..])?);
    let input = in_brackets(rule)?;
    let body = rule[input.len() + 2..].strip_prefix(&["=>"])?;
    // Nothing comes after the body, so there is only one rule.
    let mut code = in_brackets(body).filter(|code| code.len() + 2 == body.len())?;
    if let Some(block) = in_brackets(code).filter(|block| block.len() + 2 == code.len()) {
        code = block;
    }
    let code = without_semicolon(code);
    let end = code.iter().position(|word| *word == "!")?;
    let args = in_brackets(&code[end + 1..]).filter(|args| end + args.len() + 3 == code.len())?;
    let path = code[..end].strip_prefix(&["$"]).unwrap_or(&code[..end]);
    let is_path = path.split(|word| *word == "::").all(|part| part.len() < 2);
    if !is_path || without_kinds(input) != args {
        return None;
    }
    let mut inside = tree.inside(definition);
    inside.find(|&id| matches!(tree.kind(id), Kind::Macro { .. }))
}

fn without_semicolon<'w, 't>(words: &'w [&'t str]) -> &'w [&'t str] {
    words.strip_suffix(&[";"]).unwrap_or(words)
}

/// What is in the brackets that some words start with.
fn in_brackets<'w, 't>(words: &'w [&'t str]) -> Option<&'w [&'t str]> {
    let mut depth = 0;
    for (number, word) in words.iter().enumerate() {
        match *word {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return words.get(1..number);
        }
    }
    None
}

/// Turns `$x:expr` into `$x`, and leaves out a `$(,)?` at the end.
fn without_kinds<'t>(input: &[&'t str]) -> Vec<&'t str> {
    let comma = ["$", "(", ",", ")", "?"];
    let mut words = Vec::new();
    let mut rest = input.strip_suffix(&comma).unwrap_or(input).iter();
    while let Some(&word) = rest.next() {
        match word {
            ":" => {
                rest.next();
            }
            _ => words.push(word),
        }
    }
    words
}
