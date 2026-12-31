//! Calls without the name of what they call, such as `x.into()` for the `from` of an own
//! `impl From`. The `?` and `format!("{x}")` do this as well.
//!
//! These are not in the other lists, because whoever follows data already knows what an
//! `into` gives.

use std::collections::HashSet;

use super::{Call, Calls, Found, Function, find_call};
use crate::types::Implicit;
use crate::{NodeId, Place, Project};

impl Calls {
    /// Where some code goes without naming it.
    pub(super) fn of_implicit(&self, project: &Project, at: Place) -> Found {
        let has = |interface: &str| self.interfaces.contains(interface);
        self.of_ways(project, at, &project.implicit_calls(at, &has))
    }

    pub(super) fn of_ways(&self, project: &Project, at: Place, implicit: &Implicit) -> Found {
        let mut found = Found::default();
        for ways in &implicit.calls {
            found.add(self.of_places(project, ways));
        }
        found.limit(implicit.certainty);
        self.keep_together(project, at, &mut found);
        found
    }

    /// All of these in a function, in the order of the code. What names a function of the
    /// project itself goes there, as the `into` of an own `impl Into`.
    pub(super) fn implicit_in(&self, project: &Project, function: &Function) -> Vec<(usize, Call)> {
        let named = function.calls.iter().filter(|call| !call.found.is_empty());
        let named: HashSet<NodeId> = named.map(|call| call.node).collect();
        let find = |at: Place| match named.contains(&at.node) {
            true => None,
            false => Some(self.of_implicit(project, at)),
        };
        let mut all = self.found_in(project, function.place, find);
        let tree = &project.file(function.place.file).tree;
        let span = |call: &Call| tree.node(call.node).span;
        all.sort_by_key(span);
        let before = |call: &Call| {
            let calls = &function.calls;
            calls.partition_point(|other| span(other) < span(call))
        };
        all.into_iter().map(|call| (before(&call), call)).collect()
    }

    /// Where the functions are that some code goes to for sure, also if it does not name them.
    /// Only the project's own, and no constants.
    pub fn sure_targets(&self, project: &Project, call: Place) -> Vec<Place> {
        let named = self.targets(project, call, &project.full_names(call));
        if !named.is_empty() {
            return self.sure_functions(&named);
        }
        let tree = &project.file(call.file).tree;
        let function = self.function_around(project, call);
        let known = function
            .and_then(|function| find_call(tree, &function.implicit, |(_, call)| call, call.node));
        match known {
            Some((_, known)) => self.sure_functions(&known.found),
            None => self.sure_functions(&self.of_implicit(project, call)),
        }
    }
}
