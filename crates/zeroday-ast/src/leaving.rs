//! The project's own macros that can leave the function that uses them, as in
//! `macro_rules! fail { ($x:expr) => { return Err($x) } }`.

use std::collections::HashMap;

use crate::{ExitKind, Kind, NodeId, Order, Place, Project, Span, Tree, Why};

/// How a macro can leave the code around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaving {
    /// How the function can end in it, each kind once.
    pub exits: Vec<ExitKind>,
    /// Whether the code after it can run.
    pub goes_on: bool,
    /// Whether it has a `break` or `continue` for a loop around it.
    pub leaves_loop: bool,
}

/// A macro that never does it, or that we know nothing about.
static NOT: Leaving = Leaving {
    exits: Vec::new(),
    goes_on: true,
    leaves_loop: false,
};

impl Leaving {
    /// If it can be this macro or another one.
    fn or(mut self, other: &Leaving) -> Self {
        self.exits.extend(&other.exits);
        self.exits.sort_unstable();
        self.exits.dedup();
        self.goes_on |= other.goes_on;
        self.leaves_loop |= other.leaves_loop;
        self
    }
}

/// Every `macro_rules` that can leave the code around it.
#[derive(Debug, Default)]
pub struct LeavingMacros(HashMap<Place, Leaving>);

impl LeavingMacros {
    pub fn of(project: &Project) -> Self {
        /// One can use another one. With each round, we know one more level.
        const MAX_ROUNDS: usize = 5;

        let all: Vec<Place> = project
            .all_macros()
            .flat_map(|(_, places)| places)
            .copied()
            .collect();
        let mut known = LeavingMacros::default();
        for _ in 0..MAX_ROUNDS {
            let found = all.iter().map(|&at| {
                let tree = &project.file(at.file).tree;
                let mut leaving = Order::leaving(project, &known, at, &rules(tree, at.node));
                leaving.goes_on |= !is_read(tree, at.node);
                (at, leaving)
            });
            let found: HashMap<Place, Leaving> =
                found.filter(|(_, leaving)| *leaving != NOT).collect();
            let is_done = found == known.0;
            known = LeavingMacros(found);
            if is_done {
                break;
            }
        }
        known
    }

    /// How a call of a macro can leave the code around it. `None` for one of a library, and for
    /// those that never do it.
    pub fn at(&self, project: &Project, call: Place) -> Option<Leaving> {
        if self.0.is_empty() {
            return None;
        }
        let Kind::Macro { path, .. } = *project.file(call.file).tree.kind(call.node) else {
            return None;
        };
        let all = project.macro_definitions(Place { node: path, ..call });
        let mut all = all.iter().map(|at| self.0.get(at).unwrap_or(&NOT));
        let first = all.next()?.clone();
        Some(all.fold(first, Leaving::or)).filter(|leaving| *leaving != NOT)
    }
}

/// The code of each rule of a `macro_rules`. A rule such as `() => {}` has none.
fn rules(tree: &Tree, definition: NodeId) -> Vec<Vec<NodeId>> {
    let Kind::Other { children, .. } = tree.kind(definition) else {
        return Vec::new();
    };
    let mut children = children.iter().copied().peekable();
    let mut rules = Vec::new();
    let mut depth = 0;
    let mut is_body = false;
    for &token in tree.tokens(tree.node(definition).span) {
        match tree.text(token) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth -= 1;
                if depth == 1 && is_body {
                    is_body = false;
                    let is_inside = |&id: &NodeId| tree.node(id).span.start < token.start;
                    rules.push(std::iter::from_fn(|| children.next_if(is_inside)).collect());
                }
            }
            "=>" if depth == 1 => is_body = true,
            _ => {}
        }
    }
    rules
}

/// Whether we could read all of it.
fn is_read(tree: &Tree, definition: NodeId) -> bool {
    let Span { start, end } = tree.node(definition).span;
    let mut unread = tree.unread().iter();
    !unread.any(|unread| {
        matches!(unread.why, Why::Macro(_)) && unread.span.start < end && start < unread.span.end
    })
}
