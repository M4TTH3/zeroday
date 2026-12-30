//! Calls without the name of what they call, such as `x.into()` for the `from` of an own
//! `impl From`. The `?` and `format!("{x}")` do this as well.
//!
//! These are not in the other lists, because whoever follows data already knows what an
//! `into` gives.

use std::collections::HashSet;

use super::{Call, Calls, Found, Function};
use crate::{NodeId, Place, Project};

impl Calls {
    /// Where some code goes without naming it.
    pub(super) fn of_implicit(&self, project: &Project, at: Place) -> Found {
        let has = |interface: &str| self.interfaces.contains(interface);
        let implicit = project.implicit_calls(at, &has);
        let mut found = Found::default();
        for ways in implicit.calls {
            found.add(self.of_places(project, &ways));
        }
        found.is_unsure |= implicit.is_unsure;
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
    /// [`Calls::sure_targets`] only has those with a name.
    pub fn all_sure_targets(&self, project: &Project, call: Place) -> Vec<Place> {
        let mut found = self.targets(project, call, &project.full_names(call));
        if found.is_empty() {
            found = self.of_implicit(project, call);
        }
        let functions = found.sure().iter().map(|&number| &self.functions[number]);
        let functions = functions.filter(|function| !function.is_constant);
        functions.map(|function| function.place).collect()
    }
}
