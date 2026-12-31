//! Finds lists that always have the same values, such as `["name", "date"]`. A value
//! that is in one is as safe as if it was written in the code.

use std::collections::HashSet;

use zeroday_ast::{Gives, Kind, NodeId, Place, Project, gives, macro_name};

use crate::fields::Fields;
use crate::foreign;

/// How much code to look at. Real lists are far shorter.
const MAX_NODES: usize = 2_000;

/// Whether a method such as `contains` looks for a value in a fixed list. `call` is the
/// call of the method.
pub fn is_in_a_list(project: &Project, fields: &Fields, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let Kind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = tree.kind(call.node)
    else {
        return false;
    };
    let is_map = match tree.text(*method) {
        "contains" => false,
        "contains_key" => true,
        _ => return false,
    };
    let place = |node| Place { node, ..call };
    // A trait of your own can have a `contains` that does something else.
    let is_own = foreign::can_be_added(project, call)
        || !project.calls().named_targets(project, call).is_empty();
    // Two different ones can be equal.
    let has_own_equality = |&at: &Place| fields.has_own_equality(project, at);
    // The value has the same type as those in the list, so mostly these are enough.
    args.len() == 1
        && !is_own
        && fields.known_equality(project, place(args[0])) != Some(true)
        && items(project, place(*receiver)).is_some_and(|items| {
            let keys = items.into_iter().map(|item| match is_map {
                true => first(project, item),
                false => Some(item),
            });
            let keys = keys.collect::<Option<Vec<_>>>();
            keys.is_some_and(|keys| !keys.iter().any(has_own_equality) && is_fixed(project, keys))
        })
}

/// Whether some code always gives the same value, such as `"a"` or `Some(NAME)`.
pub fn is_a_constant(project: &Project, code: Place) -> bool {
    is_fixed(project, vec![code])
}

/// Whether a pattern only fits a few values, as in `Some("name" | "date")`.
pub fn is_a_fixed_pattern(project: &Project, pattern: Place) -> bool {
    let tree = &project.file(pattern.file).tree;
    let mut todo = vec![pattern.node];
    let mut has_text = false;
    while let Some(node) = todo.pop() {
        match tree.kind(node) {
            Kind::Literal(_) => has_text = true,
            Kind::AnyOf { options } => todo.extend(options),
            Kind::Binding {
                inner: Some(inner), ..
            } => todo.push(*inner),
            Kind::Pattern { parts, .. } if !parts.is_empty() => todo.extend(parts),
            _ => return false,
        }
    }
    has_text
}

/// The key in `("a", x)`.
fn first(project: &Project, pair: Place) -> Option<Place> {
    match project.file(pair.file).tree.kind(pair.node) {
        Kind::List { items } => items.first().map(|&node| Place { node, ..pair }),
        _ => None,
    }
}

/// What is in a list, wherever that was written down.
fn items(project: &Project, list: Place) -> Option<Vec<Place>> {
    /// Real code needs about five, as in `LazyLock::new(|| HashSet::from([..]))`.
    const MAX_STEPS: usize = 20;

    let mut code = list;
    for _ in 0..MAX_STEPS {
        let file = project.file(code.file);
        let place = |&node: &NodeId| Place { node, ..code };
        let name = |node| {
            let name = file.tree.kind(file.tree.name_node(node)).name();
            name.map_or("", |name| file.tree.text(name))
        };
        code = match file.tree.kind(code.node) {
            // Checking a longer one each time would take too long.
            Kind::List { items } | Kind::Macro { args: items, .. } if items.len() > MAX_NODES => {
                return None;
            }
            Kind::List { items } => return Some(items.iter().map(place).collect()),
            Kind::Repeat { item, .. } => return Some(vec![place(item)]),
            Kind::Macro { path, args } => {
                let name = macro_name(project, file, *path);
                let is_list = matches!(name, Some("vec" | "phf_set" | "hashset"));
                return is_list.then(|| args.iter().map(place).collect());
            }
            Kind::Path { .. } => set_to(project, code)?,
            Kind::Borrow {
                mutable: false,
                value,
            } => place(value),
            // In more code than that, there can be a `return` with something else.
            Kind::Block {
                label: None,
                body,
                value: Some(value),
            } if body.is_empty() => place(value),
            Kind::Closure { params, body, .. } if params.is_empty() => place(body),
            Kind::MethodCall { receiver, args, .. } if args.is_empty() => {
                let is_same = matches!(
                    name(code.node),
                    "clone"
                        | "cloned"
                        | "collect"
                        | "copied"
                        | "into_iter"
                        | "iter"
                        | "keys"
                        | "to_vec"
                );
                is_same.then(|| place(receiver))?
            }
            Kind::Call { args, .. } => {
                let names = file.names.globals(file.tree.name_node(code.node));
                let is_wrapper = |name: &String| {
                    let mut parts = name.rsplit("::");
                    let (function, ty) = (parts.next(), parts.next());
                    matches!(function, Some("from" | "from_iter" | "new"))
                        && matches!(
                            ty,
                            Some(
                                "BTreeMap"
                                    | "BTreeSet"
                                    | "HashMap"
                                    | "HashSet"
                                    | "IndexMap"
                                    | "IndexSet"
                                    | "Lazy"
                                    | "LazyLock"
                                    | "Vec"
                            )
                        )
                        && !project.is_own(name)
                };
                let is_wrapper = !names.is_empty() && names.iter().all(is_wrapper);
                match args[..] {
                    [ref only] if is_wrapper => place(only),
                    _ => return None,
                }
            }
            _ => return None,
        };
    }
    None
}

/// Whether a word is in some code, in any case, or in the constants and variables that it uses.
pub fn mentions(project: &Project, code: Place, word: &str) -> bool {
    /// How often a name can be for another one, as in `query(&statement)` after
    /// `let statement = db.prepare(SQL)`.
    const MAX_STEPS: usize = 3;

    let mut todo = vec![(code, 0)];
    let mut seen = HashSet::new();
    while let Some((code, steps)) = todo.pop() {
        let tree = &project.file(code.file).tree;
        let text = tree.text(tree.node(code.node).span).as_bytes();
        let mut parts = text.windows(word.len());
        if parts.any(|part| part.eq_ignore_ascii_case(word.as_bytes())) {
            return true;
        }
        if steps == MAX_STEPS || seen.len() > MAX_NODES || !seen.insert(code) {
            continue;
        }
        let paths = tree
            .inside(code.node)
            .filter(|&id| matches!(tree.kind(id), Kind::Path { .. }));
        let values = paths.flat_map(|node| first_values(project, Place { node, ..code }));
        todo.extend(values.map(|value| (value, steps + 1)));
    }
    false
}

/// What a constant is, or a variable at the start. That can be another one for each build.
fn first_values(project: &Project, name: Place) -> Vec<Place> {
    let file = project.file(name.file);
    let Some(variable) = file.names.variable(name.node) else {
        return set_to(project, name).into_iter().collect();
    };
    let values = file.names.each_version(variable).filter_map(|one| {
        let parent = file.tree.node(file.names.created_at(one)).parent?;
        match *file.tree.kind(parent) {
            Kind::Let { value, .. } => value,
            _ => None,
        }
    });
    values.map(|node| Place { node, ..name }).collect()
}

/// What a constant or a variable is, if that can never change.
fn set_to(project: &Project, name: Place) -> Option<Place> {
    let file = project.file(name.file);
    if let Some(variable) = file.names.variable(name.node) {
        let binding = file.names.created_at(variable);
        let Kind::Binding { mutable: false, .. } = file.tree.kind(binding) else {
            return None;
        };
        let parent = file.tree.node(binding).parent?;
        return match *file.tree.kind(parent) {
            Kind::Let {
                pattern,
                value: Some(node),
                ..
            } if pattern == binding && file.names.otherwise(variable).is_none() => {
                Some(Place { node, ..name })
            }
            _ => None,
        };
    }
    let names = file.names.globals(name.node).iter();
    let mut defined = names.flat_map(|name| project.defined(name));
    // With `#[cfg]` there can be several.
    let (Some(&global), None) = (defined.next(), defined.next()) else {
        return None;
    };
    match *project.file(global.file).tree.kind(global.node) {
        Kind::Global {
            mutable: false,
            value: Some(node),
            ..
        } => Some(Place { node, ..global }),
        _ => None,
    }
}

/// Whether all of this is written in the code, and not worked out later.
fn is_fixed(project: &Project, mut todo: Vec<Place>) -> bool {
    for _ in 0..MAX_NODES {
        let Some(code) = todo.pop() else {
            return true;
        };
        let file = project.file(code.file);
        let place = |&node: &NodeId| Place { node, ..code };
        let names = file.names.globals(file.tree.name_node(code.node));
        let is_case = |name: &String| {
            let last = name.rsplit("::").next().unwrap_or(name);
            let is_own = project.is_own(name) && project.cases(name).is_empty();
            last.starts_with(char::is_uppercase) && !is_own
        };
        match file.tree.kind(code.node) {
            Kind::Literal(_) => {}
            Kind::List { items } => todo.extend(items.iter().map(place)),
            Kind::Repeat { item, .. } => todo.push(place(item)),
            Kind::Borrow { value, .. } | Kind::Unary { value, .. } => todo.push(place(value)),
            Kind::Path { .. } => match set_to(project, code) {
                Some(value) => todo.push(value),
                // Something like `Method::GET`.
                None if !names.is_empty() && names.iter().all(is_case) => {}
                None => return false,
            },
            // `Some("a")` and `String::from("a")`
            Kind::Call { args, .. } => {
                let is_text =
                    |name: &String| name.ends_with("String::from") && !project.is_own(name);
                if names.is_empty() || !names.iter().all(|name| is_case(name) || is_text(name)) {
                    return false;
                }
                todo.extend(args.iter().map(place));
            }
            Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } if args.is_empty() => match file.tree.text(*method) {
                name if gives(name) == Some(Gives::Same) => todo.push(place(receiver)),
                _ => return false,
            },
            _ => return false,
        }
    }
    false
}
