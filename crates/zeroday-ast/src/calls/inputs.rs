//! Which argument of a call becomes which input of a function.

use crate::std_types::operator;
use crate::{Kind, NodeId, Place, Project};

impl Project {
    /// The inputs of a function or closure, each with what a call gives for it. The `x` in
    /// `x.save(1)` is the one for `self`, and so is the one in `x + 1`. Empty if the numbers do
    /// not fit, as for a function that is only passed on.
    pub fn inputs_of_call(&self, call: Place, function: Place) -> Vec<(NodeId, NodeId)> {
        let tree = &self.file(call.file).tree;
        let given: Vec<NodeId> = match tree.kind(call.node) {
            Kind::Call { args, .. } => args.clone(),
            Kind::MethodCall { receiver, args, .. } => {
                std::iter::once(receiver).chain(args).copied().collect()
            }
            Kind::Binary { op, left, right } if is_comparison(tree.text(*op)) => {
                vec![*left, *right]
            }
            _ => match operator(tree, call.node) {
                Some((_, on, other)) => std::iter::once(on).chain(other).collect(),
                None => return Vec::new(),
            },
        };
        let tree = &self.file(function.file).tree;
        let (Kind::Function { params, .. } | Kind::Closure { params, .. }) =
            tree.kind(function.node)
        else {
            return Vec::new();
        };
        // An input with a `#[cfg]` can be missing.
        let always = params.iter().filter(|&&param| !tree.is_conditional(param));
        let always: Vec<NodeId> = always.copied().collect();
        let inputs = match params.len() == given.len() {
            true => params,
            false => &always,
        };
        if inputs.len() != given.len() {
            return Vec::new();
        }
        inputs.iter().copied().zip(given).collect()
    }
}

/// Whether this goes to the `eq` or `partial_cmp` of a type.
fn is_comparison(op: &str) -> bool {
    matches!(op, "!=" | "<" | "<=" | "==" | ">" | ">=")
}
