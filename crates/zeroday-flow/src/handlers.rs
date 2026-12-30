//! Finds the code that answers the requests of a web server.
//!
//! It is given to a router, as in `get(load)`, or it has an attribute such as `#[get("/a")]`.
//! `visitors` needs it for the inputs of that code, and `endpoints` for its address.

use std::fmt;

use zeroday_ast::{File, FileId, Kind, Literal, NodeId, Place, Project, Tree};

use crate::library;
use crate::values::{last_value, values_of};
use crate::warp::{self, WarpInputs};

/// A function or closure that is given to a server.
pub struct Handler {
    /// The code in the call, such as `save` in `post(save)`.
    pub at: NodeId,
    /// The functions and closures that this can be. Empty if we do not know.
    pub code: Vec<Place>,
    /// What is only around this one, such as `save.layer(auth)` in `post(save.layer(auth))`.
    pub layers: Vec<Place>,
    /// Which inputs come from a visitor in warp. In other frameworks their types say so.
    pub warp: Option<WarpInputs>,
}

/// The method of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
#[allow(missing_docs, reason = "the names say it all")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Trace,
    Connect,
    /// It answers every method.
    Any,
    /// We do not know which one, or it is one like `PROPFIND`.
    Unknown,
}

impl HttpMethod {
    const NAMED: [(HttpMethod, &'static str); 9] = [
        (HttpMethod::Get, "get"),
        (HttpMethod::Post, "post"),
        (HttpMethod::Put, "put"),
        (HttpMethod::Patch, "patch"),
        (HttpMethod::Delete, "delete"),
        (HttpMethod::Head, "head"),
        (HttpMethod::Options, "options"),
        (HttpMethod::Trace, "trace"),
        (HttpMethod::Connect, "connect"),
    ];

    /// Whether a request with it should only read, by the rules of HTTP. That is so for
    /// `GET`, `HEAD`, `OPTIONS` and `TRACE`. Not for [`HttpMethod::Any`], and not if we do not
    /// know it.
    pub fn only_reads(self) -> bool {
        matches!(
            self,
            HttpMethod::Get | HttpMethod::Head | HttpMethod::Options | HttpMethod::Trace
        )
    }

    /// The method with this name, such as `get` or `GET`.
    pub fn named(name: &str) -> Option<Self> {
        let mut all = Self::NAMED.iter();
        let found = all.find(|(_, known)| known.eq_ignore_ascii_case(name));
        found.map(|&(method, _)| method)
    }

    /// Every method that some code names, as in `MethodFilter::GET.or(MethodFilter::POST)`.
    /// We do not know it if there is none.
    pub fn all_in(tree: &Tree, code: NodeId) -> Vec<Self> {
        let mut found = Vec::new();
        for id in tree.inside(code) {
            let kind = tree.kind(id);
            let name = match kind {
                Kind::Path { .. } => kind.name().map(|name| tree.text(name)),
                Kind::Literal(Literal::Text) => {
                    Some(tree.text(tree.node(id).span).trim_matches('"'))
                }
                _ => None,
            };
            match name {
                // `Not(Get())` is everything else.
                Some("Not" | "not") => return vec![Self::Unknown],
                Some(name) => found.extend(Self::named(name)),
                None => {}
            }
        }
        found.sort_unstable();
        found.dedup();
        match found.is_empty() {
            true => vec![Self::Unknown],
            false => found,
        }
    }
}

/// Such as `POST`. It is `ANY` or `?` if there is no such name.
impl fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = Self::NAMED.iter().find(|(method, _)| method == self);
        match (name, self) {
            (Some((_, name)), _) => f.pad(&name.to_uppercase()),
            (None, HttpMethod::Any) => f.pad("ANY"),
            (None, _) => f.pad("?"),
        }
    }
}

/// The functions and closures that a call gives to a server, such as `post(save)` or
/// `warp::path("a").map(|name| name)`.
pub fn in_call(project: &Project, id: FileId, call: NodeId) -> Vec<Handler> {
    let file = project.file(id);
    let tree = &file.tree;
    let (args, is_method): (&[NodeId], bool) = match tree.kind(call) {
        Kind::Call { args, .. } => (args, false),
        Kind::MethodCall { args, .. } => (args, true),
        _ => return Vec::new(),
    };
    let name = tree.kind(tree.name_node(call)).name();
    let name = name.map_or("", |name| tree.text(name));
    let warp = library::maps_a_filter(name)
        .then(|| warp::inputs(project, id, call))
        .flatten();
    // `list.any(f)` is about a list.
    let is_router = library::is_router(name) && !(is_method && name == "any");
    let needs_mark = library::can_get_a_handler(name);
    if warp.is_none() && !is_router && !needs_mark {
        return Vec::new();
    }
    // In `get_with(load, |docs| ..)` of aide, the second one only describes the first.
    let count = if name.ends_with("_with") {
        1
    } else {
        args.len()
    };
    let handlers = args.iter().take(count).filter_map(|&at| {
        let mut handler = read(project, Place { file: id, node: at })?;
        if needs_mark && !is_router {
            handler.code.retain(|&code| is_marked(project, code));
        }
        handler.warp = warp;
        (!handler.code.is_empty()).then_some(handler)
    });
    handlers.collect()
}

/// Whether a function has `#[handler]` or the like, as in salvo and poem.
fn is_marked(project: &Project, function: Place) -> bool {
    let file = project.file(function.file);
    let mut attributes = attributes(file, function.node);
    attributes.any(|(_, name)| matches!(name, "endpoint" | "handler"))
}

/// Finds the function or closure behind an argument. `None` if it cannot be one, such as a
/// text.
pub fn read(project: &Project, at: Place) -> Option<Handler> {
    /// How many variables and functions to go through.
    const MAX: usize = 10;

    let mut handler = Handler {
        at: at.node,
        code: Vec::new(),
        layers: Vec::new(),
        warp: None,
    };
    let mut at = at;
    for _ in 0..MAX {
        let file = project.file(at.file);
        let tree = &file.tree;
        at.node = match *tree.kind(at.node) {
            Kind::Literal(_) => return None,
            Kind::Closure { .. } => {
                handler.code.push(at);
                break;
            }
            Kind::Borrow { value, .. } => value,
            Kind::Block {
                value: Some(value), ..
            } => value,
            Kind::MethodCall {
                receiver,
                method,
                ref args,
                ..
            } => match tree.text(method) {
                "clone" => receiver,
                "layer" | "with_state" => {
                    let args = args.iter().map(|&node| Place { node, ..at });
                    handler.layers.extend(args);
                    receiver
                }
                _ => break,
            },
            Kind::Path { .. } => match values_of(file, at.node)[..] {
                [value] => value,
                [] => {
                    handler.code = functions(project, at);
                    break;
                }
                // One for each build. Without one of them, we do not know the code.
                ref values => {
                    let places = values.iter().map(|&node| Place { node, ..at });
                    let all: Vec<_> = places.map(|at| code_of(project, at)).collect();
                    if all.iter().all(|code| !code.is_empty()) {
                        handler.code = all.concat();
                    }
                    break;
                }
            },
            // `get(load(settings))`, where `load` gives a closure.
            Kind::Call { .. } => {
                let functions = project.calls().named_targets(project, at);
                let [function] = functions[..] else { break };
                let Some(value) = last_value(project, function) else {
                    break;
                };
                at.file = function.file;
                value
            }
            _ => break,
        };
    }
    Some(handler)
}

/// The functions that some code names, or the closure that it is.
fn code_of(project: &Project, at: Place) -> Vec<Place> {
    match project.file(at.file).tree.kind(at.node) {
        Kind::Closure { .. } => vec![at],
        Kind::Path { .. } => functions(project, at),
        _ => Vec::new(),
    }
}

/// The project's own functions that a path such as `users::load` stands for.
fn functions(project: &Project, path: Place) -> Vec<Place> {
    let file = project.file(path.file);
    if file.names.variable(path.node).is_some() {
        return Vec::new();
    }
    let is_function = |place: &Place| {
        let kind = project.file(place.file).tree.kind(place.node);
        matches!(kind, Kind::Function { .. })
    };
    let names = file.names.globals(path.node).iter();
    let mut found: Vec<Place> = names
        .flat_map(|name| project.defined(name))
        .copied()
        .chain(project.calls().named_targets(project, path))
        .filter(is_function)
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// The attributes of some code, and their last names.
pub fn attributes(file: &File, node: NodeId) -> impl Iterator<Item = (NodeId, &str)> {
    let tree = &file.tree;
    let extra = tree.extra(node).iter().copied();
    extra.filter_map(|extra| {
        let name = tree.kind(tree.name_node(extra)).name()?;
        matches!(tree.kind(extra), Kind::Attribute { .. }).then(|| (extra, tree.text(name)))
    })
}

/// What an attribute such as `#[get("/a")]` says about the requests that a function answers.
pub struct Mark {
    /// The methods.
    pub methods: Vec<HttpMethod>,
    /// The code with the address.
    pub address: Option<NodeId>,
    /// What it puts around the function, as in `wrap = "Auth"`.
    pub layers: Vec<NodeId>,
    /// Whether it only describes the function, as `#[utoipa::path(get, path = "/a")]` does.
    /// Then somebody else gives it to the server.
    pub only_describes: bool,
}

/// Reads the attributes of a function that say which requests it answers.
pub fn marks(file: &File, function: NodeId) -> Vec<Mark> {
    let tree = &file.tree;
    let mark = |(attribute, name): (NodeId, &str)| {
        let Kind::Attribute { path, args } = tree.kind(attribute) else {
            return None;
        };
        let only_describes = match name {
            "path" => tree.text(tree.node(*path).span).contains("utoipa"),
            "oai" => false,
            _ if library::is_route(name) => false,
            _ => return None,
        };
        if name == "path" && !only_describes {
            return None;
        }
        let mut mark = Mark {
            methods: HttpMethod::named(name).into_iter().collect(),
            address: None,
            layers: Vec::new(),
            only_describes,
        };
        for &arg in args {
            let named = match tree.kind(arg) {
                Kind::Named { name, value } => Some((tree.text(*name), *value)),
                _ => None,
            };
            match (named, tree.kind(arg)) {
                (Some(("path" | "uri", value)), _) => mark.address = Some(value),
                (Some(("method", value)), _) => {
                    mark.methods.extend(HttpMethod::all_in(tree, value));
                }
                (Some(("wrap" | "guard", _)), _) => mark.layers.push(arg),
                (None, Kind::Literal(Literal::Text)) if mark.address.is_none() => {
                    mark.address = Some(arg);
                }
                // `#[route(GET, uri = "/a")]` and `#[utoipa::path(method(get, head))]`.
                (None, Kind::Path { .. }) => {
                    let name = tree.text(tree.node(arg).span);
                    mark.methods.extend(HttpMethod::named(name));
                }
                (None, Kind::Call { callee, args })
                    if tree.text(tree.node(*callee).span) == "method" =>
                {
                    let methods = args.iter().flat_map(|&arg| HttpMethod::all_in(tree, arg));
                    mark.methods.extend(methods);
                }
                _ => {}
            }
        }
        if mark.methods.is_empty() {
            mark.methods.push(HttpMethod::Unknown);
        }
        // `#[delete]` alone can be anything.
        (mark.address.is_some() || only_describes).then_some(mark)
    };
    attributes(file, function).filter_map(mark).collect()
}
