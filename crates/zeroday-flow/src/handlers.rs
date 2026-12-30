//! Finds the code that answers the requests of a web server.
//!
//! It is given to a router, as in `get(load)`, or it has an attribute such as `#[get("/a")]`.
//! `visitors` needs it for the inputs of that code, and `endpoints` for its address.

use std::collections::{HashMap, HashSet};
use std::fmt;

use zeroday_ast::{File, FileId, Kind, Literal, NodeId, Place, Project, Tree};

use crate::library;
use crate::values::{last_value, value_of};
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

/// The functions that a `macro_rules` of the project makes. We only see them where the macro
/// is written, and not in the modules that use it.
#[derive(Default)]
pub struct Made<'a> {
    /// The functions with a name, each with the macro that it is in.
    functions: HashMap<&'a str, Vec<(&'a str, Place)>>,
    /// Where each of those macros is used, once for each module.
    uses: HashMap<&'a str, Vec<Place>>,
    /// The names that these get, as in `save!(user)`, each with the macro and where that is. The
    /// macro can have a `fn $name() {}`.
    given: HashMap<&'a str, Vec<(&'a str, Place)>>,
}

impl<'a> Made<'a> {
    /// Reads all macros.
    pub fn of(project: &'a Project) -> Self {
        let mut made = Made::default();
        for (name, places) in project.all_macros() {
            for &place in places {
                let tree = &project.file(place.file).tree;
                for node in tree.inside(place.node) {
                    if let Kind::Function { name: function, .. } = tree.kind(node) {
                        let functions = made.functions.entry(tree.text(*function)).or_default();
                        functions.push((name, Place { node, ..place }));
                        made.uses.entry(name).or_default();
                    }
                }
            }
        }
        if made.uses.is_empty() {
            return made;
        }
        for (id, file) in project.files() {
            let mut modules = HashSet::new();
            for node in file.tree.nodes() {
                let Kind::Macro { path, args } = file.tree.kind(node) else {
                    continue;
                };
                let name = file.tree.kind(*path).name();
                let name = name.map_or("", |name| file.tree.text(name));
                let Some(uses) = made.uses.get_mut(name) else {
                    continue;
                };
                let at = Place { file: id, node };
                if modules.insert((name, file.names.module_at(&file.tree, node))) {
                    uses.push(at);
                }
                for &arg in args {
                    if matches!(file.tree.kind(arg), Kind::Path { .. }) {
                        let given = file.tree.text(file.tree.node(arg).span);
                        made.given.entry(given).or_default().push((name, at));
                    }
                }
            }
        }
        made
    }

    /// The functions that a name such as `generated::load` can be. If we do not find a macro
    /// in that module, these are all with its last name.
    fn with_name(&self, project: &Project, file: &File, path: NodeId) -> Vec<Place> {
        let name = file.tree.kind(path).name();
        let name = name.map_or("", |name| file.tree.text(name));
        let all = self.functions.get(name).into_iter().flatten().copied();
        let given = self.given.get(name).into_iter().flatten();
        let with_input = given.flat_map(|&(from, _)| {
            let functions = self.functions.iter();
            let functions = functions.filter(|(name, _)| name.starts_with('$'));
            let functions = functions.flat_map(|(_, all)| all).copied();
            functions.filter(move |&(other, _)| other == from)
        });
        let mut all: Vec<(&str, Place)> = all.chain(with_input).collect();
        all.sort_unstable();
        all.dedup();
        let names = file.names.globals(path);
        if !names.is_empty() && !names.iter().any(|name| project.can_be_own(name)) {
            return Vec::new();
        }
        let modules = names.iter().filter_map(|name| name.rsplit_once("::"));
        let modules: Vec<&str> = modules.map(|(module, _)| module).collect();
        let is_used_there = |(name, _): &&(&str, Place)| {
            let uses = self.uses.get(name);
            uses.into_iter()
                .flatten()
                .any(|&at| modules.iter().any(|module| project.is_in(at, module)))
        };
        let here: Vec<Place> = all
            .iter()
            .filter(is_used_there)
            .map(|&(_, at)| at)
            .collect();
        match here.is_empty() {
            true => all.iter().map(|&(_, at)| at).collect(),
            false => here,
        }
    }
}

/// The functions and closures that a call gives to a server, such as `post(save)` or
/// `warp::path("a").map(|name| name)`.
pub fn in_call(project: &Project, made: &Made, id: FileId, call: NodeId) -> Vec<Handler> {
    let file = project.file(id);
    let tree = &file.tree;
    let (args, is_method): (&[NodeId], bool) = match tree.kind(call) {
        Kind::Call { args, .. } => (args, false),
        Kind::MethodCall { args, .. } => (args, true),
        _ => return Vec::new(),
    };
    let name = tree.kind(tree.name_node(call)).name();
    let name = name.map_or("", |name| tree.text(name));
    let warp = match name {
        "and_then" | "map" | "then" => warp::inputs(project, id, call),
        _ => None,
    };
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
        let mut handler = read(project, made, Place { file: id, node: at })?;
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
pub fn read(project: &Project, made: &Made, at: Place) -> Option<Handler> {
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
            Kind::Path { .. } => match value_of(file, at.node) {
                Some(value) => value,
                None => {
                    handler.code = functions(project, made, at);
                    break;
                }
            },
            // `get(load(settings))`, where `load` gives a closure.
            Kind::Call { .. } => {
                let functions = project.calls().sure_targets(project, at);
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

/// The project's own functions that a path such as `users::load` stands for.
fn functions(project: &Project, made: &Made, path: Place) -> Vec<Place> {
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
        .chain(project.calls().sure_targets(project, path))
        .filter(is_function)
        .collect();
    found.sort_unstable();
    found.dedup();
    match found.is_empty() {
        true => made.with_name(project, file, path.node),
        false => found,
    }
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
