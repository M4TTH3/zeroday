//! How long a value is there.

use std::collections::HashSet;

use crate::{File, Kind, NodeId, Order, Tree, VariableId};

/// Everything that can run while the value of some code is still there, as for a lock. `order`
/// is the one of `root`, the function that the code is in.
pub fn while_alive(file: &File, order: &Order, root: NodeId, value: NodeId) -> Vec<NodeId> {
    let tree = &file.tree;
    let life = Life::of(file, value, root);
    let inside: HashSet<NodeId> = tree.inside(life.scope).collect();
    // The last call in a line still has the value, and what comes after a block does not.
    let is_in_scope = !life.is_given_away && !matches!(tree.kind(life.scope), Kind::Block { .. });
    let is_gone = |node: NodeId| {
        !inside.contains(&node)
            || node == life.scope && !is_in_scope
            || life.is_given_away_at(file, node)
            || starts_again(tree, node, life.scope)
    };
    let after = order.after(tree, value, &is_gone);
    after.map_or_else(Vec::new, |after| after.nodes)
}

/// How long a value is there.
struct Life {
    /// The variables that have it. Empty if it has no name.
    variables: Vec<VariableId>,
    /// It is gone at the end of this code.
    scope: NodeId,
    /// Whether that is a call that gets the value.
    is_given_away: bool,
}

impl Life {
    fn of(file: &File, value: NodeId, root: NodeId) -> Self {
        let tree = &file.tree;
        let mut node = value;
        let until = |scope| Life {
            variables: Vec::new(),
            scope,
            is_given_away: false,
        };
        // Whether `node` is still the value, and not something that only uses it.
        let mut is_it = true;
        while let Some(parent) = tree.node(node).parent.filter(|_| node != root) {
            match tree.kind(parent) {
                Kind::MethodCall {
                    receiver, method, ..
                } => is_it &= *receiver == node && keeps_it(tree.text(*method)),
                Kind::Call { args, .. } if args.contains(&node) && is_it => {
                    // `drop(x)` ends it, but `Some(x)` still has it.
                    let name = tree.kind(tree.name_node(parent)).name();
                    let name = name.map_or("", |name| tree.text(name));
                    if name != "new" && !name.starts_with(char::is_uppercase) {
                        return Life {
                            is_given_away: true,
                            ..until(parent)
                        };
                    }
                }
                Kind::Let { pattern, .. } if is_it => {
                    let created = tree.inside(*pattern);
                    let is_new = |id: &NodeId| matches!(tree.kind(*id), Kind::Binding { .. });
                    let variables = created.filter(is_new);
                    let variables: Vec<VariableId> =
                        variables.filter_map(|id| file.names.variable(id)).collect();
                    let block = tree.node(parent).parent.filter(|_| !variables.is_empty());
                    return Life {
                        variables,
                        ..until(block.unwrap_or(parent))
                    };
                }
                Kind::Let { .. } | Kind::Return { .. } | Kind::Break { .. } => {
                    return until(parent);
                }
                // The value of a block is the one that comes out of it.
                Kind::Block { value, .. } if *value != Some(node) => return until(node),
                Kind::If { condition, .. } | Kind::While { condition, .. }
                    if *condition == node =>
                {
                    return until(match has_a_pattern(tree, node) {
                        true => parent,
                        false => node,
                    });
                }
                Kind::Match { on, .. } if *on == node => return until(parent),
                Kind::For { over, .. } if *over == node => return until(parent),
                Kind::Loop { .. } | Kind::While { .. } | Kind::For { .. } => return until(node),
                Kind::Arm { body, .. } if *body != node => is_it = false,
                Kind::Assign { target, value, .. } if *value == node && is_it => {
                    // A field stays, so nobody knows for how long.
                    let variable = file.names.variable(*target);
                    let created = variable.map(|variable| file.names.created_at(variable));
                    let blocks = |id| {
                        let mut around = tree.around(id);
                        around.find(|&id| matches!(tree.kind(id), Kind::Block { .. }))
                    };
                    return Life {
                        variables: variable.into_iter().collect(),
                        ..until(created.and_then(blocks).unwrap_or(root))
                    };
                }
                Kind::Await { .. }
                | Kind::OrReturn { .. }
                | Kind::Block { .. }
                | Kind::If { .. }
                | Kind::Match { .. }
                | Kind::Arm { .. }
                | Kind::Call { .. }
                | Kind::List { .. }
                | Kind::Named { .. }
                | Kind::New { .. }
                | Kind::Borrow { .. } => {}
                _ => is_it = false,
            }
            node = parent;
        }
        until(root)
    }

    /// Whether a node is one of its variables, and somebody else has the value from now on.
    fn is_given_away_at(&self, file: &File, node: NodeId) -> bool {
        let tree = &file.tree;
        let variable = file.names.variable(node);
        variable.is_some_and(|variable| self.variables.contains(&variable))
            && tree
                .node(node)
                .parent
                .is_some_and(|parent| match tree.kind(parent) {
                    Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args.contains(&node),
                    Kind::Return { .. } | Kind::Break { .. } => true,
                    Kind::Block { value, .. } => *value == Some(node),
                    _ => false,
                })
    }
}

/// Whether what a method gives still holds the value it is called on, as `x.lock().unwrap()`
/// does.
pub fn keeps_it(method: &str) -> bool {
    matches!(
        method,
        "context"
            | "expect"
            | "inspect_err"
            | "map_err"
            | "ok"
            | "ok_or"
            | "ok_or_else"
            | "unwrap"
            | "unwrap_or"
            | "unwrap_or_default"
            | "unwrap_or_else"
            | "with_context"
            | "wrap_err"
            | "wrap_err_with"
    )
}

/// Whether a condition is something like `let Some(x) = y`.
fn has_a_pattern(tree: &Tree, condition: NodeId) -> bool {
    let mut inside = tree.inside(condition);
    inside.any(|id| matches!(tree.kind(id), Kind::LetCondition { .. }))
}

/// Whether a loop starts again here, so that the values in `scope` are gone. That is so for a
/// `continue` of a loop around it. A `while` makes the values in its condition each time.
fn starts_again(tree: &Tree, node: NodeId, scope: NodeId) -> bool {
    let is_while = match tree.kind(scope) {
        Kind::While { body, .. } if *body == node => return true,
        kind => matches!(kind, Kind::While { .. }),
    };
    let Kind::Continue { label } = tree.kind(node) else {
        return false;
    };
    let text = |label: &Option<_>| label.map(|label| tree.text(label));
    let wanted = text(label);
    let mut around = tree.around(node);
    let leaves = around.find(|&id| match tree.kind(id) {
        Kind::Loop { label, .. } | Kind::While { label, .. } | Kind::For { label, .. } => {
            wanted.is_none() || text(label) == wanted
        }
        _ => false,
    });
    leaves.is_some_and(|left| {
        is_while && left == scope || tree.around(scope).any(|around| around == left)
    })
}
