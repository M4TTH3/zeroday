//! Reads the addresses of a web server, such as `"/users/{id}"`, also if a constant or a
//! `format!` has a part of it.

use zeroday_ast::{FormatPart, Gives, Kind, Literal, NodeId, Place, Project, gives, macro_name};

use crate::own_routes::added_method;
use crate::values::{last_value, value_of, values_of};

/// Stands for a part of an address, or of another text, that we do not know.
pub const UNKNOWN: &str = "{?}";

/// Every address that some code can give. In rocket and actix, `["/a", "/b"]` are two.
pub fn read(project: &Project, at: Place) -> Vec<String> {
    read_in(project, at, None)
}

/// The same in a function that was called by `call`, which can give a part of the address to it.
pub fn read_in(project: &Project, at: Place, call: Option<Place>) -> Vec<String> {
    /// Nobody writes more for one function.
    const MAX: usize = 20;

    let file = project.file(at.file);
    let mut starts = values_of(file, at.node);
    if starts.is_empty() {
        starts.push(at.node);
    }
    let mut all = Vec::new();
    for start in starts {
        let node = match *file.tree.kind(start) {
            Kind::Borrow { value, .. } => value,
            _ => start,
        };
        match file.tree.kind(node) {
            Kind::List { items } if !items.is_empty() => all.extend(items),
            Kind::Macro { args, .. } if macro_is(project, Place { node, ..at }, "vec") => {
                all.extend(args);
            }
            _ => all.extend(file.tree.branch_values(node)),
        }
    }
    let is_cut = all.len() > MAX;
    all.truncate(MAX);
    let mut found: Vec<String> = Vec::new();
    for node in all {
        let text = text_of(project, Place { node, ..at }, call);
        if !found.contains(&text) {
            found.push(text);
        }
    }
    if is_cut && !found.iter().any(|text| text == UNKNOWN) {
        found.push(UNKNOWN.to_owned());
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
            (name, []) if gives(name) == Some(Gives::Same) => Some(vec![code(*receiver)]),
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
                    let [function] = project.calls().named_targets(project, at)[..] else {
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
    if !params.contains(&param) {
        return None;
    }
    let function = Place { node, ..at };
    let calls = project.calls();
    let is_it = |call: &Place| {
        calls.named_targets(project, *call).contains(&function)
            || added_method(project, *call) == Some(function)
    };
    let call = call.filter(is_it).or_else(|| {
        let callers = calls.callers(function).iter();
        let callers = callers.map(|caller| &caller.call);
        let mut callers = callers.filter(|call| !project.file(call.file).is_test(call.node));
        let only = callers.next().filter(|_| callers.next().is_none());
        only.copied()
    })?;
    let inputs = project.inputs_of_call(call, function);
    let given = inputs.into_iter().find(|&(input, _)| input == param);
    given.map(|(_, node)| Place { node, ..call })
}

/// Puts an address behind the one of the router around it. In `nest("/a", ..)` of axum, a
/// route `/` has the address `/a`. In a `scope("/a")` of actix, it is `/a/`.
pub fn join(outer: Option<&str>, inner: Option<&str>, drops_slash: bool) -> Option<String> {
    let (outer, inner) = match (outer, inner) {
        (Some(outer), Some(inner)) => (outer, inner),
        (one, other) => return one.or(other).map(str::to_owned),
    };
    // A router in `fallback_service(..)` still looks at the whole address.
    let outer = match inner {
        "" => outer,
        _ => outer.trim_end_matches("/*"),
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
