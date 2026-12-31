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
            Kind::Return { value: Some(node) } => project.last_values(Place { node, ..code }),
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
                    let call = Place { node, ..code };
                    found.extend(leaves_loop(project, call, code.node).map(|kind| (node, kind)));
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
}

/// Whether one of your own macros has a `break` or a `continue` that leaves `code`. A `continue` for
/// a loop that is all of the code does not.
fn leaves_loop(project: &Project, call: Place, code: NodeId) -> impl Iterator<Item = ExitKind> {
    let tree = &project.file(call.file).tree;
    let jump = MacroJump::of(project, call);
    let kinds = jump.into_iter().flat_map(move |jump| {
        let is_left = !is_in(tree, jump.left, code);
        let is_break = jump.has_break && (is_left || jump.left == code);
        let is_continue = jump.has_continue && is_left;
        [
            is_break.then_some(ExitKind::Break),
            is_continue.then_some(ExitKind::Continue),
        ]
    });
    kinds.flatten()
}

/// One of your own macros with a `break` or a `continue` for a loop around it.
pub(crate) struct MacroJump {
    /// The loop.
    pub left: NodeId,
    pub has_break: bool,
    pub has_continue: bool,
}

impl MacroJump {
    pub fn of(project: &Project, call: Place) -> Option<Self> {
        let leaving = project.leaving_macros().at(project, call)?;
        let is_jump = leaving.has_break || leaving.has_continue;
        let tree = &project.file(call.file).tree;
        let left = left_by(tree, call.node, None).filter(|_| is_jump)?;
        Some(MacroJump {
            left,
            has_break: leaving.has_break,
            has_continue: leaving.has_continue,
        })
    }
}

/// Whether some code is in other code, or the same.
fn is_in(tree: &Tree, node: NodeId, code: NodeId) -> bool {
    node == code || tree.around(node).any(|around| around == code)
}
