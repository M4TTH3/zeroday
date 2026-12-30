//! Reads the addresses of a web server, such as `"/users/{id}"`, also if a constant or a
//! `format!` has a part of it.

use zeroday_ast::{FormatPart, Kind, Literal, NodeId, Place, Project, macro_name};

use crate::values::{last_value, value_of};

/// Stands for a part of an address that we do not know.
pub const UNKNOWN: &str = "{?}";

/// Every address that some code can give. In rocket and actix, `["/a", "/b"]` are two.
pub fn read(project: &Project, code: Place) -> Vec<String> {
    read_in(project, code, None)
}

/// The same in a function that was called by `call`, which can give a part of the address to it.
pub fn read_in(project: &Project, code: Place, call: Option<Place>) -> Vec<String> {
    /// Nobody writes more for one function.
    const MAX: usize = 20;

    let mut at = code;
    let file = project.file(at.file);
    if let Some(value) = value_of(file, at.node) {
        at.node = value;
    }
    if let Kind::Borrow { value, .. } = *file.tree.kind(at.node) {
        at.node = value;
    }
    let mut all = match file.tree.kind(at.node) {
        Kind::List { items } if !items.is_empty() => items.clone(),
        Kind::Macro { args, .. } if macro_is(project, at, "vec") => args.clone(),
        _ => file.tree.last_values(at.node),
    };
    if all.len() > MAX {
        all.truncate(MAX);
        all.push(at.node);
    }
    let mut found: Vec<String> = Vec::new();
    for node in all {
        let text = text_of(project, Place { node, ..at }, call);
        if !found.contains(&text) {
            found.push(text);
        }
    }
    found
}

fn macro_is(project: &Project, at: Place, wanted: &str) -> bool {
    let file = project.file(at.file);
    let name = file.tree.name_node(at.node);
    macro_name(project, file, name) == Some(wanted)
}

/// A piece of a text that is still to be read.
enum Piece {
    Code(Place),
    Text(String),
}

/// The text that some code gives, with [`UNKNOWN`] for each part that we do not know.
fn text_of(project: &Project, code: Place, call: Option<Place>) -> String {
    /// How many pieces to look at.
    const MAX: usize = 200;

    let mut text = String::new();
    let mut todo = vec![Piece::Code(code)];
    for _ in 0..MAX {
        match todo.pop() {
            None => return text,
            Some(Piece::Text(piece)) => text.push_str(&piece),
            Some(Piece::Code(at)) => match pieces(project, at, call) {
                Some(pieces) => todo.extend(pieces.into_iter().rev()),
                None if text.ends_with(UNKNOWN) => {}
                None => text.push_str(UNKNOWN),
            },
        }
    }
    text + UNKNOWN
}

/// What a text is put together from. `None` if we do not know.
fn pieces(project: &Project, at: Place, call: Option<Place>) -> Option<Vec<Piece>> {
    let file = project.file(at.file);
    let tree = &file.tree;
    let code = |node: NodeId| Piece::Code(Place { node, ..at });
    let all = |nodes: &[NodeId]| nodes.iter().map(|&node| code(node)).collect();
    match tree.kind(at.node) {
        Kind::Literal(Literal::Text | Literal::Char) => {
            let text = tree.text(tree.node(at.node).span);
            let quotes = ['"', '\''];
            let inside = text.get(text.find(quotes)? + 1..text.rfind(quotes)?)?;
            Some(vec![Piece::Text(inside.to_owned())])
        }
        Kind::Literal(_) => {
            let text = tree.text(tree.node(at.node).span);
            Some(vec![Piece::Text(text.to_owned())])
        }
        Kind::Borrow { value, .. }
        | Kind::Unary { value, .. }
        | Kind::Block {
            value: Some(value), ..
        } => Some(vec![code(*value)]),
        Kind::Binary { op, left, right } if tree.text(*op) == "+" => {
            Some(vec![code(*left), code(*right)])
        }
        Kind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => match (tree.text(*method), &args[..]) {
            ("as_ref" | "as_str" | "clone" | "into" | "to_owned" | "to_string" | "to_str", []) => {
                Some(vec![code(*receiver)])
            }
            ("concat", []) => match tree.kind(*receiver) {
                Kind::List { items } => Some(all(items)),
                _ => None,
            },
            _ => None,
        },
        Kind::Macro { args, .. } => {
            let name = macro_name(project, file, tree.name_node(at.node))?;
            match (name, &args[..]) {
                ("concat", _) => Some(all(args)),
                ("format" | "format_args" | "formatcp" | "concatcp", [_, ..]) => {
                    let parts = tree.format_parts(args, 0);
                    if parts.is_empty() {
                        return Some(all(args));
                    }
                    let piece = |part| match part {
                        FormatPart::Text(text) => Some(Piece::Text(text.to_owned())),
                        FormatPart::Value { arg, .. } => args.get(arg?).map(|&node| code(node)),
                    };
                    parts.into_iter().map(piece).collect()
                }
                // From rocket.
                ("uri", &[address]) => Some(vec![code(address)]),
                _ => None,
            }
        }
        Kind::Call { args, .. } => {
            let name = tree.kind(tree.name_node(at.node)).name();
            match (name.map_or("", |name| tree.text(name)), &args[..]) {
                ("from" | "new", &[value]) => Some(vec![code(value)]),
                _ => {
                    let [function] = project.calls().sure_targets(project, at)[..] else {
                        return None;
                    };
                    let node = last_value(project, function)?;
                    Some(vec![Piece::Code(Place { node, ..function })])
                }
            }
        }
        Kind::Path { .. } => {
            if let Some(value) = value_of(file, at.node) {
                return Some(vec![code(value)]);
            }
            if let Some(variable) = file.names.variable(at.node) {
                let given = given_by_caller(project, at, file.names.created_at(variable), call);
                return given.map(|given| vec![Piece::Code(given)]);
            }
            let names = file.names.globals(at.node);
            let [place] = names
                .iter()
                .flat_map(|name| project.defined(name))
                .collect::<Vec<_>>()[..]
            else {
                return None;
            };
            match *project.file(place.file).tree.kind(place.node) {
                Kind::Global {
                    value: Some(node),
                    mutable: false,
                    ..
                } => Some(vec![Piece::Code(Place { node, ..*place })]),
                _ => None,
            }
        }
        _ => None,
    }
}

/// What `call`, or the only caller of a function, gives to an input.
fn given_by_caller(
    project: &Project,
    at: Place,
    created: NodeId,
    call: Option<Place>,
) -> Option<Place> {
    let tree = &project.file(at.file).tree;
    let param = tree.node(created).parent?;
    let node = tree.node(param).parent?;
    let Kind::Function { params, .. } = tree.kind(node) else {
        return None;
    };
    let number = params.iter().position(|&one| one == param)?;
    let function = Place { node, ..at };
    let calls = project.calls();
    let is_it = |call: &Place| calls.sure_targets(project, *call).contains(&function);
    let call = call.filter(is_it).or_else(|| {
        let callers = calls.callers(function).iter();
        let callers = callers.map(|caller| &caller.call);
        let mut callers = callers.filter(|call| !project.file(call.file).is_test(call.node));
        let only = callers.next().filter(|_| callers.next().is_none());
        only.copied()
    })?;
    let node = match project.file(call.file).tree.kind(call.node) {
        Kind::Call { args, .. } => *args.get(number)?,
        Kind::MethodCall { args, .. } => *args.get(number.checked_sub(1)?)?,
        _ => return None,
    };
    Some(Place { node, ..call })
}

/// Puts each of the inner addresses behind each of the outer ones.
pub fn add_addresses(outer: &mut Vec<String>, inner: &[String]) {
    /// Nobody writes more for one function.
    const MAX: usize = 100;

    if outer.is_empty() {
        *outer = inner.to_vec();
    } else if !inner.is_empty() {
        let both = outer.iter().flat_map(|outer| {
            let inner = inner.iter();
            inner.filter_map(|inner| join(Some(outer), Some(inner), false))
        });
        *outer = both.take(MAX).collect();
    }
}

/// Puts an address behind the one of the router around it. In `nest("/a", ..)` of axum, a
/// route `/` has the address `/a`. In a `scope("/a")` of actix, it is `/a/`.
pub fn join(outer: Option<&str>, inner: Option<&str>, drops_slash: bool) -> Option<String> {
    let (outer, inner) = match (outer, inner) {
        (Some(outer), Some(inner)) => (outer, inner),
        (one, other) => return one.or(other).map(str::to_owned),
    };
    // Everything below `/a` is the most that something in there can answer.
    let outer = match inner {
        "/*" => outer.trim_end_matches("/*"),
        _ => outer,
    };
    let start = outer.trim_end_matches('/');
    if start.ends_with(UNKNOWN) && inner.trim_start_matches('/') == UNKNOWN {
        return Some(start.to_owned());
    }
    Some(match inner {
        "" => outer.to_owned(),
        "/" if drops_slash && !start.is_empty() => start.to_owned(),
        _ if inner.starts_with('/') => format!("{start}{inner}"),
        _ => format!("{start}/{inner}"),
    })
}
