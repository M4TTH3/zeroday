//! What a function can write into.

use std::collections::BTreeSet;

use zeroday_ast::{File, Kind, NodeId, Passes, Project};

use crate::library;
use crate::outgoing::made_from;

/// Whether some code is a `&mut`, or can be one: `&mut text`, `text.as_mut_str()`, an input such as
/// `text: &mut String`, and a variable with one of these.
pub fn is_lent_to_write(project: &Project, file: &File, value: NodeId) -> bool {
    let tree = &file.tree;
    let mut todo = vec![value];
    // A value can be made of itself.
    let mut seen = BTreeSet::new();
    while let Some(node) = todo.pop() {
        if !seen.insert(node) {
            continue;
        }
        match tree.kind(node) {
            Kind::Borrow { mutable: true, .. } => return true,
            Kind::OrReturn { value } => todo.push(*value),
            Kind::MethodCall { receiver, .. } => {
                let name = tree.kind(tree.name_node(node)).name();
                let name = name.map_or("", |name| tree.text(name));
                if library::gives_a_part(project.libraries(), name) {
                    return true;
                }
                // As in `find(&mut list).unwrap()`.
                if library::passes(project.libraries(), name) == Some(Passes::First) {
                    todo.push(*receiver);
                }
            }
            Kind::Path { .. } => {
                for one in file.names.versions_of(node) {
                    let binding = file.names.created_at(one);
                    let is_lent =
                        |id: NodeId| matches!(tree.kind(id), Kind::Param { mutable: true, .. });
                    if tree.around(binding).any(is_lent) {
                        return true;
                    }
                    todo.extend(made_from(tree, binding));
                }
            }
            _ => {}
        }
    }
    false
}
