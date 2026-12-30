//! The project's own macros, as if they were functions.
//!
//! In `macro_rules! fail { ($x:expr) => { log::error!("{}", $x) } }`, the code in the macro runs
//! wherever somebody writes `fail!(x)`. So a way can lead through it.

use std::collections::HashMap;

use super::leads::is_owner;
use super::{Caller, Calls, Certainty, calls_in};
use crate::{Kind, NodeId, Place, Project, Tree};

/// Every `macro_rules` of the project, and who uses it. They have numbers after those of all
/// functions.
#[derive(Debug, Default)]
pub(super) struct Macros {
    /// Where each one is.
    pub places: Vec<Place>,
    numbers: HashMap<Place, usize>,
    /// For each function and macro, the code that leads there without a function around it, or
    /// through a macro. That is a `fail!(x)`, a call in the code of a macro, or one in an
    /// attribute such as `#[error("{}", show(.0))]`.
    callers: HashMap<usize, Vec<Caller>>,
    /// The `fail!(x)` of all macros, also of those from libraries.
    pub uses: Vec<Place>,
}

impl Macros {
    pub fn of(calls: &Calls, project: &Project) -> Self {
        let first = calls.functions.len();
        let mut macros = Macros::default();
        for (_, places) in project.all_macros() {
            macros.places.extend(places);
        }
        // The names come in no order.
        macros.places.sort_unstable();
        macros.numbers = macros.places.iter().copied().zip(first..).collect();
        let certainty = |at: &Place| match has_one_rule(&project.file(at.file).tree, at.node) {
            true => Certainty::Sure,
            false => Certainty::OneOfFew,
        };
        let certainties = macros.places.iter().map(|at| (*at, certainty(at)));
        let certainties: HashMap<Place, Certainty> = certainties.collect();
        let mut outside = macros.places.clone();
        for (file, code) in project.files() {
            for node in code.tree.nodes() {
                if let Kind::Attribute { .. } = code.tree.kind(node) {
                    let has_function =
                        |id| is_owner(code.tree.kind(id)) || is_constant(&code.tree, id);
                    if !code.tree.around(node).any(has_function) {
                        outside.push(Place { file, node });
                    }
                }
                if let Kind::Macro { path, .. } = code.tree.kind(node) {
                    let call = Place { file, node };
                    macros.uses.push(call);
                    for definition in project.macro_definitions(Place { file, node: *path }) {
                        let certainty = certainties[&definition];
                        macros.add(definition, Caller { call, certainty });
                    }
                }
            }
        }
        for at in outside {
            for node in calls_in(project.file(at.file), at.node) {
                let call = Place { node, ..at };
                let found = calls.targets(project, call, &project.full_names(call));
                let certainty = found.certainty();
                for to in found.functions {
                    let callers = macros.callers.entry(to).or_default();
                    callers.push(Caller { call, certainty });
                }
            }
        }
        macros
    }

    fn add(&mut self, definition: Place, caller: Caller) {
        if let Some(&number) = self.numbers.get(&definition) {
            self.callers.entry(number).or_default().push(caller);
        }
    }

    pub fn number(&self, definition: Place) -> Option<usize> {
        self.numbers.get(&definition).copied()
    }

    pub fn callers(&self, number: usize) -> &[Caller] {
        self.callers.get(&number).map_or(&[], Vec::as_slice)
    }
}

fn is_constant(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Global { .. })
}

/// Whether a `macro_rules` always turns into the same code.
pub(crate) fn has_one_rule(tree: &Tree, definition: NodeId) -> bool {
    let mut depth = 0;
    let mut rules = 0;
    for &token in tree.tokens(tree.node(definition).span) {
        match tree.text(token) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            // The rules themselves are in one pair of brackets.
            "=>" if depth == 1 => rules += 1,
            _ => {}
        }
    }
    rules == 1
}
