//! What can leave some code before its end.

use std::collections::HashSet;

use crate::life::left_by;
use crate::{ExitKind, Kind, NodeId, Order, Place, Project, Tree};

impl Order {
    /// Everything in some code that can leave it, and how. The end of the code itself is not in the
    /// list. `code` has to be in the function of this order.
    pub fn ways_out(&self, project: &Project, code: Place) -> Vec<(NodeId, ExitKind)> {
        let tree = &project.file(code.file).tree;
        let inside: Vec<NodeId> = tree.inside(code.node).collect();
        // What is in a closure has no point here, as that is one piece.
        let is_reached = |&node: &NodeId| self.is_reached(node);
        let returns = |node: &NodeId| match *tree.kind(*node) {
            Kind::Return { value: Some(value) } => tree.last_values(value),
            _ => Vec::new(),
        };
        // These are the values of a `return match x { .. }`, which is in the list itself.
        let returned: HashSet<NodeId> = inside.iter().flat_map(returns).collect();
        let mut exits: Vec<(NodeId, ExitKind)> = self.exits().collect();
        exits.sort_unstable();
        let mut found = Vec::new();
        for node in inside.into_iter().filter(is_reached) {
            let first = exits.partition_point(|&(other, _)| other < node);
            let own = exits[first..].iter().take_while(|exit| exit.0 == node);
            let own = own.map(|&(_, kind)| kind);
            match *tree.kind(node) {
                Kind::Return { .. } => {
                    found.push((node, own.max().unwrap_or(ExitKind::Return)));
                }
                Kind::OrReturn { .. } => found.push((node, ExitKind::Error)),
                Kind::Break { label, .. } => {
                    let left = left_by(tree, node, label);
                    if left.is_some_and(|left| left == code.node || !is_in(tree, left, code.node)) {
                        found.push((node, ExitKind::Break));
                    }
                }
                Kind::Continue { label } => {
                    let left = left_by(tree, node, label);
                    if left.is_some_and(|left| !is_in(tree, left, code.node)) {
                        found.push((node, ExitKind::Continue));
                    }
                }
                Kind::Macro { .. } => {
                    let is_value = |kind| {
                        kind == ExitKind::End
                            || kind == ExitKind::Return && returned.contains(&node)
                    };
                    let own = own.filter(|&kind| !is_value(kind));
                    found.extend(own.map(|kind| (node, kind)));
                    if self.is_break(project, Place { node, ..code }, code.node) {
                        found.push((node, ExitKind::Break));
                    }
                }
                // For `Err(x)` at the end, the kind is another one.
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    let own = own.filter(|&kind| kind == ExitKind::Panic);
                    found.extend(own.map(|kind| (node, kind)));
                }
                _ => {}
            }
        }
        found.dedup();
        found
    }

    /// Whether this is one of your own macros with a `break` for a loop that is not in `code`, or
    /// that is all of it.
    fn is_break(&self, project: &Project, call: Place, code: NodeId) -> bool {
        let tree = &project.file(call.file).tree;
        let leaving = project.leaving_macros().at(project, call);
        leaving.is_some_and(|leaving| leaving.leaves_loop)
            && left_by(tree, call.node, None)
                .is_some_and(|left| left == code || !is_in(tree, left, code))
    }
}

/// Whether some code is in other code, or the same.
fn is_in(tree: &Tree, node: NodeId, code: NodeId) -> bool {
    node == code || tree.around(node).any(|around| around == code)
}
