//! Finds the inputs that a web framework fills in, if their types do not say so.
//!
//! In axum that is `body: String` in a function that is passed to `post`. In
//! Rocket it is every name in `#[get("/users/<name>")]`, and in GraphQL every input of
//! a method in `#[Object] impl Query { .. }`.

use std::collections::HashSet;

use rayon::prelude::*;
use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project, TypeFact, Visitors};

use crate::handlers::{self, attributes};
use crate::library;
use crate::warp::WarpInputs;

/// Finds them, and the types that are made from a request. With `is_about_paths`, only what can
/// lead out of a folder counts.
pub fn find(project: &Project, is_about_paths: bool) -> Visitors {
    let files: Vec<_> = project.files().collect();
    let named = files.par_iter().flat_map_iter(|&(id, file)| {
        let look = move |node: NodeId| match file.tree.kind(node) {
            Kind::Function { params, .. } => {
                in_attributes(project, file, node, params, is_about_paths)
                    .chain(all_inputs(file, node, params))
                    .map(|node| Place { file: id, node })
                    .collect()
            }
            _ => Vec::new(),
        };
        file.tree.nodes().flat_map(look)
    });
    let handlers = files.par_iter().flat_map_iter(|&(id, file)| {
        let nodes = file.tree.nodes();
        let handlers = nodes.flat_map(move |node| handlers::in_call(project, id, node));
        handlers.flat_map(|handler| {
            let code = handler.code.into_iter();
            code.map(move |code| (code, handler.warp))
        })
    });
    // Many calls can name the same function, so look at each only once.
    let handlers: HashSet<(Place, Option<WarpInputs>)> = handlers.collect();
    let handlers = handlers.into_par_iter();
    let inputs = handlers.flat_map_iter(|(code, warp)| inputs_of(project, code, warp));
    let mut visitors = Visitors {
        inputs: named.chain(inputs).collect(),
        ..Visitors::default()
    };
    for (id, file) in files {
        add_types(&mut visitors, id, file);
    }
    visitors
}

/// Finds `impl FromRequest for Page` and `#[derive(FromRequest)] struct Page`.
fn add_types(visitors: &mut Visitors, id: FileId, file: &File) {
    let tree = &file.tree;
    let reads = |node| {
        let name = tree.kind(node).name();
        name.is_some_and(|name| library::reads_a_request(tree.text(name)))
    };
    for &node in file.names.impls() {
        let Kind::Impl {
            target,
            interface: Some(interface),
            ref items,
            ..
        } = *tree.kind(node)
        else {
            continue;
        };
        if reads(interface) {
            let end = tree.node(interface).span.end as usize;
            let between = tree
                .source()
                .get(end..tree.node(target).span.start as usize);
            let types = match between.is_some_and(|text| text.contains('&')) {
                true => &mut visitors.lent_types,
                false => &mut visitors.types,
            };
            let is_maker = |&&item: &&NodeId| {
                let name = tree.kind(tree.name_node(item)).name();
                let has_body = matches!(tree.kind(item), Kind::Function { body: Some(_), .. });
                has_body && name.is_some_and(|name| library::makes_a_value(tree.text(name)))
            };
            let maker = items.iter().find(is_maker);
            let maker = maker.map(|&node| Place { file: id, node });
            for name in file.names.globals(target) {
                types.entry(name.clone()).or_insert(maker);
            }
        }
    }
    for &node in file.names.definitions() {
        if tree.derives(node, library::reads_a_request) {
            let names = file.names.globals(tree.name_node(node)).iter();
            let types = names.map(|name| (name.clone(), None));
            visitors.types.extend(types);
        }
    }
}

/// The inputs that are named in an attribute, such as `#[get("/<name>")]` or
/// `#[post("/", data = "<form>")]`. In actix it is `body: String`.
fn in_attributes(
    project: &Project,
    file: &File,
    function: NodeId,
    params: &[NodeId],
    is_about_paths: bool,
) -> impl Iterator<Item = NodeId> {
    let tree = &file.tree;
    let routes: Vec<&str> = attributes(file, function)
        .filter(|&(_, name)| library::answers_requests(name))
        .map(|(node, _)| tree.text(tree.node(node).span))
        .collect();
    params.iter().copied().filter(move |&param| {
        let Kind::Param { pattern, .. } = tree.kind(param) else {
            return false;
        };
        let name = tree.kind(*pattern).name().map(|name| tree.text(name));
        let has = |text: String| routes.iter().any(|route| route.contains(&text));
        if name.is_some_and(|name| has(format!("<{name}..>"))) {
            // Rocket never puts a `..` in this `PathBuf`.
            return !is_about_paths || library_type(project, file, param) != "PathBuf";
        }
        name.is_some_and(|name| has(format!("<{name}>")))
            || !routes.is_empty() && is_a_body(file, param)
    })
}

/// The inputs of a function that gets all of them from a visitor. That is one with
/// `#[server]`, as in leptos, or a method in `#[Object] impl Query { .. }` for GraphQL.
fn all_inputs(file: &File, function: NodeId, params: &[NodeId]) -> impl Iterator<Item = NodeId> {
    let has = |node, is_it: fn(&str) -> bool| attributes(file, node).any(|(_, name)| is_it(name));
    let around = file.tree.around(function).next();
    // `#[graphql(skip)]` is for a method that is not part of the API.
    let is_skipped = attributes(file, function).any(|(node, name)| {
        let says_so =
            |&arg: &NodeId| matches!(file.tree.text(file.tree.node(arg).span), "ignore" | "skip");
        matches!(file.tree.kind(node), Kind::Attribute { args, .. } if args.iter().any(says_so))
            && name == "graphql"
    });
    let is_open = has(function, |name| name == "server")
        || around.is_some_and(|around| has(around, library::is_for_graphql)) && !is_skipped;
    let params = params.iter().copied().filter(move |_| is_open);
    // All references but `&str` lead to something of the server, such as `&Context`.
    params.filter(|&param| file.tree.is_owned(param) || type_name(file, param) == "str")
}

/// The inputs of a function or closure that a visitor chooses.
fn inputs_of(project: &Project, place: Place, warp: Option<WarpInputs>) -> Vec<Place> {
    let file = project.file(place.file);
    let (Kind::Function { params, .. } | Kind::Closure { params, .. }) = file.tree.kind(place.node)
    else {
        return Vec::new();
    };
    let end = warp.map_or(0, |warp| warp.end);
    let start = usize::from(warp.is_some_and(|warp| warp.has_start));
    let params = params.iter().take(params.len().saturating_sub(end));
    let params = params.skip(start).filter(|&&param| match warp {
        Some(warp) => {
            let ty = library_type(project, file, param);
            let is_made = ty == "Arc" && !warp.can_be_arc;
            !is_made && !project.type_is(ty, TypeFact::OfServer)
        }
        None => is_a_body(file, param),
    });
    params.map(|&node| Place { node, ..place }).collect()
}

/// Whether an input is what is in a request, if its function answers one.
fn is_a_body(file: &File, param: NodeId) -> bool {
    let Kind::Param { ty: Some(ty), .. } = *file.tree.kind(param) else {
        return false;
    };
    let name = |ty: NodeId| {
        let name = file.tree.kind(ty).name();
        name.map_or("", |name| file.tree.text(name))
    };
    let inside = match file.tree.kind(ty) {
        Kind::NamedType { types, .. } if matches!(name(ty), "Option" | "Result") => types.first(),
        _ => None,
    };
    library::is_a_body(name(*inside.unwrap_or(&ty))) && file.tree.is_owned(param)
}

/// The last name of the type of an input.
fn type_name(file: &File, param: NodeId) -> &str {
    let Kind::Param { ty: Some(ty), .. } = file.tree.kind(param) else {
        return "";
    };
    let name = file.tree.kind(*ty).name();
    name.map_or("", |name| file.tree.text(name))
}

/// Like [`type_name`], but empty for one of the project's own types.
fn library_type<'a>(project: &Project, file: &'a File, param: NodeId) -> &'a str {
    let is_own = match file.tree.kind(param) {
        Kind::Param { ty: Some(ty), .. } => {
            let mut names = file.names.globals(*ty).iter();
            names.any(|name| project.is_own(name))
        }
        _ => false,
    };
    if is_own { "" } else { type_name(file, param) }
}
