//! Finds the inputs that a web framework fills in, if their types do not say so.
//!
//! In axum that is `body: String` in a function that is passed to `post`. In
//! Rocket it is every name in `#[get("/users/<name>")]`.

use std::collections::HashSet;

use rayon::prelude::*;
use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project};

use crate::library;

/// What a visitor can choose, for one rule.
pub struct Visitors {
    /// The function and closure inputs with it.
    inputs: HashSet<Place>,
    /// The project's own types that are made from a request, by full name.
    types: HashSet<String>,
}

impl Visitors {
    /// Finds them. With `is_about_paths`, only what can lead out of a folder
    /// counts.
    pub fn of(project: &Project, is_about_paths: bool) -> Self {
        let files: Vec<_> = project.files().collect();
        let inputs = files.par_iter().flat_map_iter(|&(id, file)| {
            let look = move |node: NodeId| match file.tree.kind(node) {
                Kind::Function { params, .. } => in_attributes(file, node, params, is_about_paths)
                    .map(|node| Place { file: id, node })
                    .collect(),
                Kind::Call { .. } | Kind::MethodCall { .. } => in_call(project, id, node),
                _ => Vec::new(),
            };
            file.tree.nodes().flat_map(look)
        });
        let types = files.par_iter().flat_map_iter(|&(_, file)| {
            let impls = file.names.impls().iter();
            impls.flat_map(move |&node| made_from_request(project, file, node))
        });
        Visitors {
            inputs: inputs.collect(),
            types: types.cloned().collect(),
        }
    }

    /// For a rule that is not about web requests.
    pub fn none() -> Self {
        Visitors {
            inputs: HashSet::new(),
            types: HashSet::new(),
        }
    }

    pub fn has_input(&self, param: Place) -> bool {
        self.inputs.contains(&param)
    }

    /// Whether an input is one of the project's own types that are made from a
    /// request. A framework gives those away for good, so `&Page` is no such
    /// input.
    pub fn has_type_of(&self, file: &File, param: NodeId) -> bool {
        let Kind::Param { ty: Some(ty), .. } = file.tree.kind(param) else {
            return false;
        };
        let mut names = file.names.globals(*ty).iter();
        names.any(|name| self.types.contains(name)) && is_owned(file, param)
    }
}

/// For `impl FromRequest for Page`, the full name of `Page`. Not for one that
/// only gives a database connection.
fn made_from_request<'a>(project: &Project, file: &'a File, node: NodeId) -> &'a [String] {
    let Kind::Impl {
        target,
        interface: Some(interface),
        ..
    } = file.tree.kind(node)
    else {
        return &[];
    };
    let name = file.tree.kind(*interface).name();
    let name = name.map_or("", |name| file.tree.text(name));
    let targets = file.names.globals(*target);
    let mut places = targets.iter().flat_map(|name| project.defined(name));
    match library::reads_a_request(name) && !places.any(|&place| holds_a_connection(project, place))
    {
        true => targets,
        false => &[],
    }
}

/// Whether a type has a field for a database connection.
fn holds_a_connection(project: &Project, place: Place) -> bool {
    let file = project.file(place.file);
    let is_type = |id: &NodeId| matches!(file.tree.kind(*id), Kind::NamedType { .. });
    let types = file.tree.inside(place.node).filter(is_type);
    let mut names = types.flat_map(|id| file.names.globals(id));
    let databases: Vec<&str> = library::databases().collect();
    names.any(|name| library::is_from(name, &databases))
}

/// The inputs that are named in an attribute, such as `#[get("/<name>")]` or
/// `#[post("/", data = "<form>")]`. In actix it is `body: String`.
fn in_attributes(
    file: &File,
    function: NodeId,
    params: &[NodeId],
    is_about_paths: bool,
) -> impl Iterator<Item = NodeId> {
    let tree = &file.tree;
    let routes: Vec<&str> = tree
        .extra(function)
        .iter()
        .filter(|&&extra| {
            let name = tree.kind(tree.name_node(extra)).name();
            matches!(tree.kind(extra), Kind::Attribute { .. })
                && name.is_some_and(|name| library::is_route(tree.text(name)))
        })
        .map(|&extra| tree.text(tree.node(extra).span))
        .collect();
    params.iter().copied().filter(move |&param| {
        let Kind::Param { pattern, .. } = tree.kind(param) else {
            return false;
        };
        let name = tree.kind(*pattern).name().map(|name| tree.text(name));
        let has = |text: String| routes.iter().any(|route| route.contains(&text));
        if name.is_some_and(|name| has(format!("<{name}..>"))) {
            // Rocket never puts a `..` in this `PathBuf`.
            return !is_about_paths || type_name(file, param) != "PathBuf";
        }
        name.is_some_and(|name| has(format!("<{name}>")))
            || !routes.is_empty() && is_a_body(file, param)
    })
}

/// The inputs of functions and closures that a call makes the answer to a
/// request, such as `post(save)` or `warp::path("a").map(|name| name)`.
fn in_call(project: &Project, id: FileId, call: NodeId) -> Vec<Place> {
    let file = project.file(id);
    let tree = &file.tree;
    let name = tree.kind(tree.name_node(call)).name();
    let name = name.map_or("", |name| tree.text(name));
    let (args, is_method): (&[NodeId], bool) = match tree.kind(call) {
        Kind::Call { args, .. } => (args, false),
        Kind::MethodCall { args, .. } => (args, true),
        _ => return Vec::new(),
    };
    let warp = match name {
        "and_then" | "map" | "then" => warp_inputs(project, id, call),
        _ => None,
    };
    // `list.any(f)` is about a list.
    let is_router = library::is_router(name) && !(is_method && name == "any");
    if warp.is_none() && !is_router {
        return Vec::new();
    }
    let choose = |function: Place, params: &[NodeId]| -> Vec<Place> {
        let file = project.file(function.file);
        let params = match &warp {
            Some(which) => {
                let end = params.len().saturating_sub(which.end);
                let start = which
                    .start
                    .map_or(0, |start| params.len().saturating_sub(start));
                &params[start.min(end)..end]
            }
            None => params,
        };
        let params = params.iter().filter(|&&param| match warp {
            // Nobody sends an `Arc`.
            Some(_) => {
                let ty = type_name(file, param);
                ty != "Arc" && !library::is_from_the_server(ty)
            }
            None => is_a_body(file, param),
        });
        params.map(|&node| Place { node, ..function }).collect()
    };
    let mut found = Vec::new();
    for &arg in args {
        if let Kind::Closure { params, .. } = tree.kind(arg) {
            found.extend(choose(
                Place {
                    file: id,
                    node: arg,
                },
                params,
            ));
            continue;
        }
        if !matches!(tree.kind(arg), Kind::Path { .. }) || file.names.variable(arg).is_some() {
            continue;
        }
        for name in file.names.globals(arg) {
            for &function in project.defined(name) {
                let tree = &project.file(function.file).tree;
                if let Kind::Function { params, .. } = tree.kind(function.node) {
                    found.extend(choose(function, params));
                }
            }
        }
    }
    found
}

/// Whether an input is what is in a request, if its function answers one.
fn is_a_body(file: &File, param: NodeId) -> bool {
    library::is_a_body(type_name(file, param)) && is_owned(file, param)
}

/// Whether the type of an input is not a reference.
fn is_owned(file: &File, param: NodeId) -> bool {
    let Kind::Param {
        pattern,
        ty: Some(ty),
        ..
    } = file.tree.kind(param)
    else {
        return false;
    };
    let end = |id: NodeId| file.tree.node(id).span.end as usize;
    let ty = &file.tree.source()[end(*pattern)..end(*ty)];
    !ty.trim_start_matches([':', ' ']).starts_with('&')
}

/// The last name of the type of an input.
fn type_name(file: &File, param: NodeId) -> &str {
    let Kind::Param { ty: Some(ty), .. } = file.tree.kind(param) else {
        return "";
    };
    let name = file.tree.kind(*ty).name();
    name.map_or("", |name| file.tree.text(name))
}

/// Which inputs of a function that answers requests in warp come from a visitor.
/// Both numbers count from the last input.
struct WarpInputs {
    /// Where they start. `None` for the first input.
    start: Option<usize>,
    /// How many at the end come from the server.
    end: usize,
}

/// Looks at what is before the `map` in `warp::path("a").and(body).map(save)`.
/// `None` if that is not warp.
fn warp_inputs(project: &Project, id: FileId, call: NodeId) -> Option<WarpInputs> {
    /// No real chain is longer.
    const MAX: usize = 100;

    let file = project.file(id);
    let is_warp = |node| starts_with(project, Place { file: id, node }, "warp::", 3);
    let mut added = Vec::new();
    // What comes out of an earlier `map` is followed from there.
    let mut has_earlier = false;
    let mut is_it = is_warp(call);
    let mut node = call;
    while let Kind::MethodCall { receiver, .. } = file.tree.kind(node)
        && added.len() < MAX
    {
        node = *receiver;
        let Kind::MethodCall { method, args, .. } = file.tree.kind(node) else {
            break;
        };
        match (file.tree.text(*method), &args[..]) {
            ("and", &[arg]) => {
                is_it = is_it || is_warp(arg);
                if !has_earlier {
                    added.push(arg);
                }
            }
            ("and_then" | "map" | "then", _) => has_earlier = true,
            _ => {}
        }
    }
    let is_own = |&&node: &&NodeId| starts_with(project, Place { file: id, node }, "warp::any", 3);
    is_it.then(|| WarpInputs {
        start: has_earlier.then_some(added.len()),
        end: added.iter().take_while(is_own).count(),
    })
}

/// Whether a chain of methods starts with `wanted`, such as `warp::path("a")`.
/// Looks into variables and the project's own functions, up to `depth` times.
fn starts_with(project: &Project, chain: Place, wanted: &str, depth: usize) -> bool {
    let file = project.file(chain.file);
    let tree = &file.tree;
    let mut start = chain.node;
    while let Kind::MethodCall { receiver, .. } = tree.kind(start) {
        start = *receiver;
    }
    let names = file.names.globals(tree.name_node(start));
    if names.iter().any(|name| name.starts_with(wanted)) {
        return true;
    }
    if depth == 0 {
        return false;
    }
    let goes_on = |place: Place| starts_with(project, place, wanted, depth - 1);
    if let Some(variable) = file.names.variable(start) {
        let around = tree.around(file.names.created_at(variable)).next();
        return match around.map(|id| tree.kind(id)) {
            Some(&Kind::Let {
                value: Some(node), ..
            }) => goes_on(Place { node, ..chain }),
            _ => false,
        };
    }
    let mut functions = names.iter().flat_map(|name| project.defined(name));
    functions.any(|&place| {
        let tree = &project.file(place.file).tree;
        let Kind::Function {
            body: Some(body), ..
        } = tree.kind(place.node)
        else {
            return false;
        };
        match *tree.kind(*body) {
            Kind::Block {
                value: Some(node), ..
            } => goes_on(Place { node, ..place }),
            _ => false,
        }
    })
}
