//! Finds out what the filters of `warp` do, as in `warp::path("a").and(body).map(save)`.

use std::cell::Cell;

use zeroday_ast::{FileId, Kind, NodeId, Place, Project};

use crate::library;
use crate::values::last_value;

/// Which inputs of a function that answers requests in warp come from a visitor.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct WarpInputs {
    /// Whether the first one is what another function made. The data is followed
    /// from there.
    pub has_start: bool,
    /// How many at the end come from the server.
    pub end: usize,
    /// Whether `.map(Arc::new)` was used. Otherwise nobody sends an `Arc`.
    pub can_be_arc: bool,
}

/// Looks at what is before the `map` in `warp::path("a").and(body).map(save)`.
/// `None` if that is not warp.
pub fn inputs(project: &Project, id: FileId, call: NodeId) -> Option<WarpInputs> {
    /// No real chain is longer.
    const MAX: usize = 100;

    let file = project.file(id);
    let left = Cell::new(MAX_STARTS);
    let start_of = |node| start_of(project, Place { file: id, node }, 3, &left);
    let has_code = |arg: NodeId| {
        let names = file.names.globals(arg).iter();
        let mut places = names.flat_map(|name| project.defined(name));
        // `map(Form)` only puts it into a `Form`.
        let is_function = |place: &Place| {
            let kind = project.file(place.file).tree.kind(place.node);
            matches!(kind, Kind::Function { .. })
        };
        matches!(file.tree.kind(arg), Kind::Closure { .. }) || places.any(is_function)
    };
    let mut added = Vec::new();
    let mut found = WarpInputs {
        has_start: false,
        end: 0,
        can_be_arc: false,
    };
    let mut node = call;
    while let Kind::MethodCall { receiver, .. } = file.tree.kind(node)
        && added.len() < MAX
    {
        node = *receiver;
        let Kind::MethodCall { method, args, .. } = file.tree.kind(node) else {
            break;
        };
        match (file.tree.text(*method), &args[..]) {
            ("and", &[arg]) if !found.has_start => added.push(start_of(arg)),
            (name, &[arg]) if library::maps_a_filter(name) && has_code(arg) => {
                found.has_start = true;
            }
            (name, _) if library::maps_a_filter(name) => found.can_be_arc = true,
            _ => {}
        }
    }
    // `with_db().and(body)` gives the database first.
    found.has_start |= start_of(node) == Start::Server;
    let gives_something = added.iter().filter(|&&start| start != Start::Nothing);
    let is_server = |start: &&Start| **start == Start::Server;
    found.end = gives_something.take_while(is_server).count();
    let is_warp =
        added.iter().any(|&start| start != Start::Other) || start_of(call) != Start::Other;
    is_warp.then_some(found)
}

/// How many functions to look into for one call.
const MAX_STARTS: usize = 1_000;

/// What a chain of methods starts with. If there are several, the last one of
/// these counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Start {
    Other,
    /// `warp::any()`, which has no value.
    Nothing,
    /// `warp::any().map(|| db)`, which gives what the server has.
    Server,
    /// Another filter of warp, such as `warp::path("a")`.
    Visitor,
}

/// Looks into variables and the project's own functions, up to `depth` times.
/// `left` is how many more to look into.
fn start_of(project: &Project, chain: Place, depth: usize, left: &Cell<usize>) -> Start {
    let Some(fewer) = left.get().checked_sub(1) else {
        return Start::Visitor;
    };
    left.set(fewer);
    let file = project.file(chain.file);
    let tree = &file.tree;
    let mut node = chain.node;
    let mut has_more = false;
    let mut has_value = false;
    while let Kind::MethodCall {
        receiver, method, ..
    } = tree.kind(node)
    {
        let method = tree.text(*method);
        has_more |= matches!(method, "and" | "or");
        has_value |= library::maps_a_filter(method);
        node = *receiver;
    }
    let names = file.names.globals(tree.name_node(node));
    let is_warp = |name: &String| name.starts_with("warp::");
    let mut start = Start::Other;
    if names.iter().any(is_warp) {
        let is_any = names.iter().all(|name| name == "warp::any");
        start = if is_any {
            Start::Nothing
        } else {
            Start::Visitor
        };
    } else if depth > 0 {
        let goes_on = |place: Place| start_of(project, place, depth - 1, left);
        if let Some(variable) = file.names.variable(node) {
            for one in file.names.each_version(variable) {
                let around = tree.around(file.names.created_at(one)).next();
                if let Some(&Kind::Let {
                    value: Some(node), ..
                }) = around.map(|id| tree.kind(id))
                {
                    start = start.max(goes_on(Place { node, ..chain }));
                }
            }
        } else {
            for &place in names.iter().flat_map(|name| project.defined(name)) {
                if let Some(node) = last_value(project, place) {
                    start = start.max(goes_on(Place { node, ..place }));
                }
                if start == Start::Visitor {
                    break;
                }
            }
        }
    }
    match start {
        // Something from the visitor can be added to it.
        Start::Nothing | Start::Server if has_more => Start::Visitor,
        Start::Nothing if has_value => Start::Server,
        start => start,
    }
}
