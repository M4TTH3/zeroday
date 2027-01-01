//! What a function can write into.

use std::collections::BTreeSet;

use zeroday_ast::{CreatedFrom, File, Lent, NodeId, Passes, Project, Through};

use crate::library;

/// Whether some code is a `&mut`, or can be one: `&mut text`, `text.as_mut_str()`, an input such as
/// `text: &mut String`, and a variable with one of these.
pub fn is_lent_to_write(project: &Project, file: &File, value: NodeId) -> bool {
    let tree = &file.tree;
    let mut todo = vec![value];
    // A variable can have itself in its value, as in code that somebody is still writing.
    let mut seen = BTreeSet::new();
    while let Some(node) = todo.pop() {
        if !seen.insert(node) {
            continue;
        }
        match tree.behind(node) {
            Some((_, Through::Ref { is_mutable: true })) => return true,
            Some((value, Through::OrLeave)) => todo.push(value),
            _ => {}
        }
        if let Some(call) = tree.call(node)
            && let Some(receiver) = call.receiver
        {
            if library::gives_a_part(project.libraries(), call.name) {
                return true;
            }
            // As in `find(&mut list).unwrap()`.
            if library::passes(project.libraries(), call.name) == Some(Passes::First) {
                todo.push(receiver);
            }
        }
        for one in file.creations(node) {
            if let CreatedFrom::Input(input) = one.from
                && tree
                    .input(input)
                    .is_some_and(|input| input.lent == Lent::ToWrite)
            {
                return true;
            }
            todo.extend(one.from.code());
        }
    }
    false
}
