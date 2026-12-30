//! The project's own macros, as if they were functions.
//!
//! In `macro_rules! fail { ($x:expr) => { log::error!("{}", $x) } }`, the code in the macro runs
//! wherever somebody writes `fail!(x)`. So a way can lead through it.

use std::collections::HashMap;

use super::{Caller, Calls, Certainty, calls_in};
use crate::{Kind, NodeId, Place, Project, Tree};

/// Every `macro_rules` of the project, and who uses it. They have numbers after those of all
/// functions.
#[derive(Debug, Default)]
pub(super) struct Macros {
    /// Where each one is.
    pub places: Vec<Place>,
    numbers: HashMap<Place, usize>,
    /// For each function and macro, the code that leads there through a macro. That is a
    /// `fail!(x)`, or a call in the code of a macro.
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
        for (file, code) in project.files() {
            for node in code.tree.nodes() {
                if let Kind::Macro { path, .. } = code.tree.kind(node) {
                    let call = Place { file, node };
                    macros.uses.push(call);
                    for definition in project.macro_definitions(Place { file, node: *path }) {
                        let tree = &project.file(definition.file).tree;
                        let certainty = match has_one_rule(tree, definition.node) {
                            true => Certainty::Sure,
                            false => Certainty::OneOfFew,
                        };
                        macros.add(definition, Caller { call, certainty });
                    }
                }
            }
        }
        for at in macros.places.clone() {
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

/// Whether a `macro_rules` always turns into the same code.
fn has_one_rule(tree: &Tree, definition: NodeId) -> bool {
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
