//! Finds out if what a function gives can have its input in it.

use std::collections::HashSet;

use crate::std_types::USUAL;
use crate::{Kind, Lent, NodeId, Place, Project, Tree};

/// Whether the result of one of your functions can have an input in it. This goes by the types.
/// For `fn wrap(guard: Guard) -> Locked`, it is so if `Locked` has a `Guard` somewhere. `None` if
/// a part of the result is a type that we do not know.
pub fn result_holds(project: &Project, function: Place, input: usize) -> Option<bool> {
    /// Real results have a few types.
    const MAX_TYPES: usize = 100;

    let tree = &project.file(function.file).tree;
    let Some(result) = tree.result(function.node) else {
        return Some(false);
    };
    let input = tree.input(*tree.inputs(function.node).get(input)?)?;
    let wanted = match tree.is_self_name(input.pattern) {
        true => own_type(tree, input.pattern)?,
        false => type_name(tree, input.ty?)?,
    };
    let mut is_sure = true;
    let first = Place {
        node: result,
        ..function
    };
    let mut known = HashSet::from([first]);
    let mut todo = vec![first];
    while let Some(at) = todo.pop() {
        let tree = &project.file(at.file).tree;
        for node in tree.inside(at.node) {
            let Some(name) = type_name(tree, node) else {
                continue;
            };
            if name == wanted {
                return Some(true);
            }
            if USUAL.contains(&name) {
                continue;
            }
            let names = project.full_names(Place { node, ..at });
            let own = names.iter().flat_map(|name| project.defined(name));
            let own: Vec<Place> = own.copied().filter(|&at| is_type(project, at)).collect();
            is_sure &= !own.is_empty() && known.len() < MAX_TYPES;
            if known.len() < MAX_TYPES {
                todo.extend(own.into_iter().filter(|&at| known.insert(at)));
            }
        }
    }
    is_sure.then_some(false)
}

/// Whether a method takes the value that it is called on, and does not only borrow it.
pub fn takes_self(project: &Project, function: Place) -> bool {
    let tree = &project.file(function.file).tree;
    let first = tree.inputs(function.node).first();
    let first = first.and_then(|&first| tree.input(first));
    first.is_some_and(|input| {
        let is_borrowed = matches!(input.lent, Lent::ToRead | Lent::ToWrite);
        tree.is_self_name(input.pattern) && !is_borrowed
    })
}

/// The last part of the name of a type. For `Self`, it is the one that the `impl` is for.
fn type_name(tree: &Tree, ty: NodeId) -> Option<&str> {
    let Kind::NamedType { segments, .. } = tree.kind(ty) else {
        return None;
    };
    match tree.text(*segments.last()?) {
        "Self" => own_type(tree, ty).or(Some("Self")),
        name => Some(name),
    }
}

/// The type of the `impl` around some code.
fn own_type(tree: &Tree, node: NodeId) -> Option<&str> {
    let target = tree.around(node).find_map(|id| match *tree.kind(id) {
        Kind::Impl { target, .. } => Some(target),
        _ => None,
    })?;
    tree.last_name(target)
}

fn is_type(project: &Project, at: Place) -> bool {
    let kind = project.file(at.file).tree.kind(at.node);
    matches!(kind, Kind::TypeDef { .. } | Kind::TypeAlias { .. })
}
