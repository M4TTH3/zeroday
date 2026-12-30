//! What a variable or function gives, if there is only one answer.

use zeroday_ast::{ExitKind, File, Kind, NodeId, Order, Place, Project, Tree, ends};

/// What a variable got with `let`, if it never gets something else.
pub fn value_of(file: &File, path: NodeId) -> Option<NodeId> {
    let variable = file.names.variable(path)?;
    let tree = &file.tree;
    let created = file.names.created_at(variable);
    let Kind::Let { pattern, value, .. } = *tree.kind(tree.node(created).parent?) else {
        return None;
    };
    let changes = |&node: &NodeId| {
        let parent = tree.node(node).parent.map(|parent| tree.kind(parent));
        matches!(parent, Some(Kind::Assign { target, .. }) if *target == node)
    };
    let is_simple = pattern == created && !file.names.uses_of(variable).iter().any(changes);
    value.filter(|_| is_simple)
}

/// The only code that gives the result of a function, closure or `async` block, but for errors.
/// `None` if there can be several.
pub fn last_value(project: &Project, code: Place) -> Option<NodeId> {
    match all_values(project, code)[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// Everything that a function, closure or `async` block can give, but for errors. Empty if that
/// is too much or if we do not know.
pub fn all_values(project: &Project, code: Place) -> Vec<NodeId> {
    /// Then the function is too long to look for a `return` in it.
    const MAX_CODE: usize = 10_000;
    /// More are not about one router.
    const MAX: usize = 10;

    let tree = &project.file(code.file).tree;
    let body = match *tree.kind(code.node) {
        Kind::Function {
            body: Some(body), ..
        }
        | Kind::Closure { body, .. }
        | Kind::Async { body } => body,
        _ => return Vec::new(),
    };
    let mut found = tree.last_values(body);
    let mut nodes = tree.inside(body);
    let mut has_own_macro = false;
    for id in nodes.by_ref().take(MAX_CODE) {
        match *tree.kind(id) {
            Kind::Return { value: Some(value) } if Order::root_of(tree, id) == Some(code.node) => {
                found.extend(tree.last_values(value));
            }
            Kind::Macro { .. } => {
                let name = tree.kind(tree.name_node(id)).name();
                has_own_macro |=
                    name.is_some_and(|name| !project.macros(tree.text(name)).is_empty());
            }
            _ => {}
        }
    }
    if has_own_macro && returns_in_a_macro(project, code) {
        return Vec::new();
    }
    // A block without a value at the end is the value itself.
    let is_empty = |value: NodeId| value == body && matches!(tree.kind(body), Kind::Block { .. });
    let place = |node: NodeId| Place { node, ..code };
    found.retain(|&value| !is_empty(value) && !is_nothing(project, place(value)));
    match found.len() <= MAX && nodes.next().is_none() {
        true => found,
        false => Vec::new(),
    }
}

/// Whether a function can end in a macro that has a `return` of its own. Then we do not know
/// what it gives there.
fn returns_in_a_macro(project: &Project, code: Place) -> bool {
    let tree = &project.file(code.file).tree;
    let order = project.order_of(code);
    let after = order.after(tree, code.node, &|_| false);
    let mut exits = after.into_iter().flat_map(|after| after.exits);
    exits.any(|(node, kind)| {
        kind == ExitKind::Return && matches!(tree.kind(node), Kind::Macro { .. })
    })
}

/// Whether some code gives no value, because it leaves the function, or gives an error.
pub fn is_nothing(project: &Project, at: Place) -> bool {
    let tree = &project.file(at.file).tree;
    match tree.kind(at.node) {
        Kind::Return { .. } | Kind::Break { .. } | Kind::Continue { .. } => true,
        Kind::Call { .. } if is_named(tree, at.node, "Err") => true,
        _ => matches!(ends(project, at), Some((_, true))),
    }
}

/// Whether some code is a `None`.
pub fn is_none(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), Kind::Path { .. }) && is_named(tree, node, "None")
}

fn is_named(tree: &Tree, node: NodeId, wanted: &str) -> bool {
    let name = tree.kind(tree.name_node(node)).name();
    name.is_some_and(|name| tree.text(name) == wanted)
}
