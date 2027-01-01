//! Finds lists that always have the same values, such as `["name", "date"]`. A value
//! that is in one is as safe as if it was written in the code.

use std::collections::HashSet;

use zeroday_ast::{
    CallCode, CallFact, Gives, Kind, NodeId, Place, Project, Through, gives, macro_name,
};

use crate::fields::Fields;
use crate::foreign;

/// How much code to look at. Real lists are far shorter.
const MAX_NODES: usize = 2_000;

/// Whether a method such as `contains` looks for a value in a fixed list. `call` is the
/// call of the method.
pub fn is_in_a_list(project: &Project, fields: &Fields, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let Some(CallCode {
        receiver: Some(receiver),
        name,
        args,
        ..
    }) = tree.call(call.node)
    else {
        return false;
    };
    let is_map = match name {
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
        && items(project, place(receiver)).is_some_and(|items| {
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
        let tree = &file.tree;
        let place = |&node: &NodeId| Place { node, ..code };
        let all = |items: &[NodeId]| -> Option<Vec<Place>> {
            // Checking a longer one each time would take too long.
            (items.len() <= MAX_NODES).then(|| items.iter().map(place).collect())
        };
        let value = match (tree.kind(code.node), tree.behind(code.node)) {
            (Kind::List { items }, _) => return all(items),
            (Kind::Repeat { item, .. }, _) => return Some(vec![place(item)]),
            (Kind::Path { .. }, _) => {
                code = set_to(project, code)?;
                continue;
            }
            (Kind::Closure { params, body, .. }, _) if params.is_empty() => *body,
            (_, Some((value, Through::Ref { is_mutable: false }))) => value,
            // In more code than that, there can be a `return` with something else.
            (_, Some((value, Through::Block { is_alone: true }))) => value,
            _ => {
                let call = tree.call(code.node)?;
                let names = tree.name_node(code.node);
                if call.is_macro() {
                    let name = macro_name(project, file, names);
                    let effect = project.libraries().of_macro(name?);
                    return all(call.args).filter(|_| effect.is(CallFact::ListsInputs));
                }
                list_in(project, call, file.names.globals(names))?
            }
        };
        code = place(&value);
    }
    None
}

/// The list that has the same items as what a call gives, such as the one in `list.iter()` and
/// `HashSet::from(list)`. `names` are the full names of a function.
fn list_in(project: &Project, call: CallCode, names: &[String]) -> Option<NodeId> {
    if let Some(receiver) = call.receiver {
        let is_same = matches!(
            call.name,
            "clone" | "cloned" | "collect" | "copied" | "into_iter" | "iter" | "keys" | "to_vec"
        );
        return (is_same && call.args.is_empty()).then_some(receiver);
    }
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
    match *call.args {
        [only] if !names.is_empty() && names.iter().all(is_wrapper) => Some(only),
        _ => None,
    }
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
        let paths = tree.inside(code.node).filter(|&id| tree.is_name(id));
        let values = paths.flat_map(|node| first_values(project, Place { node, ..code }));
        todo.extend(values.map(|value| (value, steps + 1)));
    }
    false
}

/// What a constant is, or a variable at the start. That can be another one for each build.
fn first_values(project: &Project, name: Place) -> Vec<Place> {
    let file = project.file(name.file);
    if file.names.variable(name.node).is_none() {
        return set_to(project, name).into_iter().collect();
    }
    let values = file.creations(name.node).filter_map(|one| one.value());
    values.map(|node| Place { node, ..name }).collect()
}

/// What a constant or a variable is, if that can never change.
fn set_to(project: &Project, name: Place) -> Option<Place> {
    let file = project.file(name.file);
    if file.names.variable(name.node).is_some() {
        let creation = file.only_creation(name.node)?;
        let node = creation.value().filter(|_| !creation.can_change)?;
        return Some(Place { node, ..name });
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
        let tree = &file.tree;
        let place = |&node: &NodeId| Place { node, ..code };
        let names = file.names.globals(tree.name_node(code.node));
        let is_case = |name: &String| {
            let last = name.rsplit("::").next().unwrap_or(name);
            let is_own = project.is_own(name) && project.cases(name).is_empty();
            last.starts_with(char::is_uppercase) && !is_own
        };
        match (tree.kind(code.node), tree.behind(code.node)) {
            (Kind::Literal(_), _) => {}
            (Kind::List { items }, _) => todo.extend(items.iter().map(place)),
            (Kind::Repeat { item, .. }, _) => todo.push(place(item)),
            (_, Some((value, Through::Ref { .. } | Through::Sign(_)))) => todo.push(place(&value)),
            (Kind::Path { .. }, _) => match set_to(project, code) {
                Some(value) => todo.push(value),
                // Something like `Method::GET`.
                None if !names.is_empty() && names.iter().all(is_case) => {}
                None => return false,
            },
            _ => {
                let is_text =
                    |name: &String| name.ends_with("String::from") && !project.is_own(name);
                let is_harmless = |name: &String| is_case(name) || is_text(name);
                match tree.call(code.node) {
                    // `Some("a")` and `String::from("a")`
                    Some(call)
                        if call.is_function()
                            && !names.is_empty()
                            && names.iter().all(is_harmless) =>
                    {
                        todo.extend(call.args.iter().map(place));
                    }
                    Some(CallCode {
                        receiver: Some(receiver),
                        name,
                        args: [],
                        ..
                    }) if gives(name) == Some(Gives::Same) => todo.push(place(&receiver)),
                    _ => return false,
                }
            }
        }
    }
    false
}
