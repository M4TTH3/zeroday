//! What a variable or function gives, if there is only one answer.

use zeroday_ast::{File, Kind, NodeId, Order, Place, Project};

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

/// The only code that gives the result of a function, but for errors. `None` if there can be
/// several.
pub fn last_value(project: &Project, function: Place) -> Option<NodeId> {
    /// Then the function is too long to look for a `return` in it.
    const MAX: usize = 10_000;

    let tree = &project.file(function.file).tree;
    let Kind::Function {
        body: Some(body), ..
    } = *tree.kind(function.node)
    else {
        return None;
    };
    let value = match tree.last_values(body)[..] {
        [value] if value != body => value,
        _ => return None,
    };
    let is_error = |value: NodeId| {
        let name = tree.kind(tree.name_node(value)).name();
        name.is_some_and(|name| tree.text(name) == "Err")
    };
    let mut nodes = tree.inside(body);
    let has_other = nodes.by_ref().take(MAX).any(|id| match *tree.kind(id) {
        Kind::Return { value: Some(value) } => {
            !is_error(value) && Order::root_of(tree, id) == Some(function.node)
        }
        _ => false,
    });
    (!has_other && nodes.next().is_none()).then_some(value)
}
