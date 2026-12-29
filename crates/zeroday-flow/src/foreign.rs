//! Tells which values are made by another package, so that their methods are not
//! the project's own.

use zeroday_ast::{Kind, NodeId, Place, Project};

use crate::library;

/// Whether to follow a method of an unknown type into every one of the project
/// that has its name.
pub fn can_be_own(project: &Project, call: Place) -> bool {
    let file = project.file(call.file);
    let Kind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = file.tree.kind(call.node)
    else {
        return false;
    };
    let name = file.tree.text(*method);
    let value = Place {
        node: *receiver,
        ..call
    };
    library::is_likely_own(name, file, args)
        // Your trait can add a method to any type.
        && (project.calls().is_added(name) || !is_foreign(project, value))
}

/// Whether a value is made by another package, as in
/// `Client::new().post(url).json(&form)`.
fn is_foreign(project: &Project, value: Place) -> bool {
    /// No real chain is longer.
    const MAX_STEPS: usize = 100;

    let file = project.file(value.file);
    let mut node = value.node;
    let mut is_direct = true;
    for _ in 0..MAX_STEPS {
        node = match file.tree.kind(node) {
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => *value,
            // What comes out of a request can be anything.
            Kind::Await { value } if matches!(file.tree.kind(*value), Kind::Call { .. }) => *value,
            Kind::MethodCall {
                receiver,
                method,
                args,
                types,
            } => {
                let name = file.tree.text(*method);
                let is_same = matches!(name, "build" | "expect" | "unwrap");
                // `x.json(&form)` adds something, and `x.json()` gives something.
                if !is_same && (args.is_empty() || !types.is_empty()) {
                    return false;
                }
                is_direct = false;
                *receiver
            }
            Kind::Call { callee, args } => {
                let at = |node: NodeId| Place { node, ..value };
                // What comes out of a list can be yours, but a list itself is not.
                if is_direct && is_a_container(project, at(*callee)) {
                    return true;
                }
                // `Data::new(Store::new())` has the methods of your `Store`.
                return is_made_elsewhere(project, at(*callee))
                    && !args.iter().any(|&arg| is_ours(project, at(arg)));
            }
            Kind::Path { .. } => {
                let Some(variable) = file.names.variable(node) else {
                    return false;
                };
                let created = file.names.created_at(variable);
                let mut around = file.tree.around(created);
                match around.next().map(|id| file.tree.kind(id)) {
                    Some(&Kind::Let {
                        value: Some(value), ..
                    }) => value,
                    // After `let (tx, rx) = channel()`, a `tx` has its own methods.
                    Some(Kind::Pattern { path: None, .. }) => {
                        return around.next().is_some_and(|id| match file.tree.kind(id) {
                            Kind::Let {
                                value: Some(node), ..
                            } => is_channel(
                                project,
                                Place {
                                    node: *node,
                                    ..value
                                },
                            ),
                            _ => false,
                        });
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

fn is_channel(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let Kind::Call { callee, .. } = file.tree.kind(value.node) else {
        return false;
    };
    let mut names = file.names.globals(*callee).iter();
    names.any(|name| {
        let last = name.rsplit("::").next().unwrap_or(name);
        !project.is_own(name) && library::is_shared(last)
    })
}

/// Whether a function makes a standard list, map or text, as `HashMap::new()` does.
fn is_a_container(project: &Project, callee: Place) -> bool {
    let mut names = project.file(callee.file).names.globals(callee.node).iter();
    let mut is_one = names.len() > 0;
    is_one &= names.all(|name| {
        let ty = name.rsplit("::").nth(1).unwrap_or("");
        !project.is_own(name) && library::is_a_plain_container(ty)
    });
    is_one
}

/// Whether a function is one of a type in another package. Not for a type that
/// holds others, such as a `Mutex` or a list.
fn is_made_elsewhere(project: &Project, callee: Place) -> bool {
    /// Those in the standard library.
    const MODULES: &[&str] = &["env", "fs", "io", "net", "path", "process", "time"];

    let file = project.file(callee.file);
    let Kind::Path { types, .. } = file.tree.kind(callee.node) else {
        return false;
    };
    let names = file.names.globals(callee.node);
    types.is_empty()
        && !names.is_empty()
        && names.iter().all(|name| {
            let ty = name.rsplit("::").nth(1).unwrap_or("");
            let mut from_start = name.split("::");
            // A macro may have made a `Store` that nobody imports.
            let is_from_nowhere = name.matches("::").count() < 2;
            let is_ours = project.is_own(name) || is_from_nowhere || name.starts_with('<');
            let is_plain = match from_start.next() {
                Some("std" | "core" | "alloc") => from_start
                    .next()
                    .is_some_and(|name| MODULES.contains(&name)),
                _ => true,
            };
            ty.starts_with(char::is_uppercase) && !is_ours && is_plain && !library::holds_others(ty)
        })
}

/// Whether a value is of one of the project's own types.
fn is_ours(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    if let Some(ty) = project.type_of(value) {
        return ty.with_target().any(|ty| project.is_own(&ty.name));
    }
    let is_own_type = |name: &str| {
        let last = name.rsplit("::").next().unwrap_or(name);
        project.is_own(name) && last.starts_with(char::is_uppercase)
    };
    match file.tree.kind(value.node) {
        Kind::Borrow { value: node, .. } => is_ours(
            project,
            Place {
                node: *node,
                ..value
            },
        ),
        // `Store::open()`
        Kind::Call { callee, .. } => {
            let mut names = file.names.globals(*callee).iter();
            names.any(|name| {
                name.rsplit_once("::")
                    .is_some_and(|(ty, _)| is_own_type(ty))
            })
        }
        _ => false,
    }
}
