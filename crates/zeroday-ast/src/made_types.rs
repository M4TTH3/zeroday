//! The types that the macros of a file make.
//!
//! With `macro_rules! make { () => { pub struct Conn; } }`, a `make!();` gives its module a type
//! `Conn`. This only knows the macros of the same file, because each file is read by itself.

use std::collections::HashMap;

use crate::calls::has_one_rule;
use crate::{Kind, NodeId, Tree};

/// Somebody can use a very large macro thousands of times.
const MAX_IN_MACRO: usize = 100;

/// By the name of the macro.
#[derive(Default)]
pub struct MadeTypes<'t>(HashMap<&'t str, Made>);

/// What one macro makes.
#[derive(Default)]
pub struct Made {
    /// Types with a name of their own.
    pub types: Vec<NodeId>,
    /// Whether it also makes one like `struct $name`.
    pub takes_a_name: bool,
    /// Whether it makes all of them each time.
    pub is_sure: bool,
}

impl<'t> MadeTypes<'t> {
    pub fn of(tree: &'t Tree) -> Self {
        let mut found: HashMap<&str, Made> = HashMap::new();
        for id in tree.nodes() {
            let Kind::Other { name, children } = tree.kind(id) else {
                continue;
            };
            // `macro_rules!` and the name
            let tokens = tree.tokens(tree.node(id).span);
            let (true, Some(&own)) = (*name == "macro_rules", tokens.get(1)) else {
                continue;
            };
            let is_first = !found.contains_key(tree.text(own));
            let made = found.entry(tree.text(own)).or_default();
            made.is_sure = is_first && !tree.is_conditional(id) && has_one_rule(tree, id);
            for &rule in children {
                let items = match tree.kind(rule) {
                    Kind::Block { body, .. } => body,
                    _ => std::slice::from_ref(&rule),
                };
                for &item in items {
                    let (Kind::TypeDef { name, .. } | Kind::Interface { name, .. }) =
                        tree.kind(item)
                    else {
                        continue;
                    };
                    if tree.text(*name).starts_with('$') {
                        made.takes_a_name = true;
                    } else if made.types.len() < MAX_IN_MACRO {
                        made.types.push(item);
                    }
                }
            }
        }
        found.retain(|_, made| made.takes_a_name || !made.types.is_empty());
        MadeTypes(found)
    }

    /// What `make!()` or `crate::make!()` makes. `path` is the name of the macro.
    pub fn by(&self, tree: &'t Tree, path: NodeId) -> Option<&Made> {
        if self.0.is_empty() {
            return None;
        }
        let Kind::Path { segments, .. } = tree.kind(path) else {
            return None;
        };
        let (last, before) = segments.split_last()?;
        let is_here = before.is_empty() || before.len() == 1 && tree.text(before[0]) == "crate";
        self.0.get(tree.text(*last)).filter(|_| is_here)
    }
}

/// The name that a macro gets for a type, as in `make!(User, "user")`. `None` if there are several.
pub fn given_name(tree: &Tree, args: &[NodeId]) -> Option<NodeId> {
    let is_type = |id: &&NodeId| match tree.kind(**id) {
        Kind::Path { segments, .. } => {
            segments.len() == 1 && tree.text(segments[0]).starts_with(char::is_uppercase)
        }
        _ => false,
    };
    let mut types = args.iter().filter(is_type);
    let first = types.next()?;
    types.next().is_none().then_some(*first)
}
