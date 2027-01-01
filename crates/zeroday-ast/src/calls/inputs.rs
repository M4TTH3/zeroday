//! Which argument of a call becomes which input of a function.

use crate::std_types::{comparison, operator};
use crate::{NodeId, Place, Project};

impl Project {
    /// The inputs of a function or closure, each with what a call gives for it. The `x` in
    /// `x.save(1)` is the one for `self`, and so is the one in `x + 1`. Empty if the numbers do
    /// not fit, as for a function that is only passed on. Also empty for `x?`, `x.to_string()`
    /// and `format!("{x}")`, where the code does not have all that the `from` or `fmt` gets.
    pub fn inputs_of_call(&self, call: Place, function: Place) -> Vec<(NodeId, NodeId)> {
        let tree = &self.file(call.file).tree;
        let code = tree.call(call.node).filter(|call| !call.is_macro());
        let given: Vec<NodeId> = match (code, operator(tree, call.node)) {
            (Some(code), _) => code.receiver.iter().chain(code.args).copied().collect(),
            (None, Some((_, on, other))) => std::iter::once(on).chain(other).collect(),
            (None, None) => match comparison(tree, call.node) {
                Some((.., left, right)) => vec![left, right],
                None => return Vec::new(),
            },
        };
        let tree = &self.file(function.file).tree;
        let params = tree.inputs(function.node);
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
