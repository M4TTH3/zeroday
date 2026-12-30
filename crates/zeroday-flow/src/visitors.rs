//! Finds the inputs that a web framework fills in, if their types do not say so.
//!
//! In axum that is `body: String` in a function that is passed to `post`. In
//! Rocket it is every name in `#[get("/users/<name>")]`, and in GraphQL every input of
//! a method in `#[Object] impl Query { .. }`.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project, Type};

use crate::library;

/// What a visitor can choose, for one rule.
#[derive(Default)]
pub struct Visitors {
    /// The function and closure inputs with it.
    inputs: HashSet<Place>,
    /// The project's own types that are made from a request, by full name.
    types: HashMap<String, Maker>,
    /// Those that a function gets as `&Page`.
    lent_types: HashMap<String, Maker>,
}

/// The method that makes a value from a request, such as `from_request_parts`. `None` if we
/// do not see it.
type Maker = Option<Place>;

impl Visitors {
    /// Finds them. With `is_about_paths`, only what can lead out of a folder
    /// counts.
    pub fn of(project: &Project, is_about_paths: bool) -> Self {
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
            nodes.flat_map(move |node| handlers_in(project, id, node))
        });
        // Many calls can name the same function, so look at each only once.
        let handlers: HashSet<Handler> = handlers.collect();
        let handlers = handlers.par_iter();
        let inputs = handlers.flat_map_iter(|handler| inputs_of(project, handler));
        let mut visitors = Visitors {
            inputs: named.chain(inputs).collect(),
            ..Visitors::default()
        };
        for (id, file) in files {
            visitors.add_types(project, id, file);
        }
        visitors
    }

    /// Whether an input is what a visitor chose, no matter its type.
    pub fn has_input(&self, param: Place) -> bool {
        self.inputs.contains(&param)
    }

    /// What makes a type, if it is one of the project's own that are made from a request. A
    /// framework gives those away for good, so `&Page` is mostly no such input.
    pub fn maker(&self, ty: &str, is_owned: bool) -> Option<Maker> {
        let owned = self.types.get(ty).filter(|_| is_owned);
        owned.or_else(|| self.lent_types.get(ty)).copied()
    }

    /// Everything that makes a type.
    pub fn makers(&self) -> impl Iterator<Item = Place> {
        let all = self.types.values().chain(self.lent_types.values());
        all.copied().flatten()
    }

    /// Finds `impl FromRequest for Page` and `#[derive(FromRequest)] struct Page`.
    fn add_types(&mut self, project: &Project, id: FileId, file: &File) {
        let tree = &file.tree;
        let reads = |node| {
            let name = tree.kind(node).name();
            name.is_some_and(|name| library::reads_a_request(tree.text(name)))
        };
        // A database connection holds nothing from the visitor.
        let holds_text = |name: &&String| {
            let ty = Type {
                name: (*name).clone(),
                args: Vec::new(),
            };
            !library::is_harmless(project, &ty, true)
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
                    true => &mut self.lent_types,
                    false => &mut self.types,
                };
                let names = file.names.globals(target).iter();
                let is_new = names.filter(|name| !types.contains_key(*name));
                let is_new: Vec<_> = is_new.filter(holds_text).cloned().collect();
                let is_maker = |&&item: &&NodeId| {
                    let name = tree.kind(tree.name_node(item)).name();
                    let has_body = matches!(tree.kind(item), Kind::Function { body: Some(_), .. });
                    has_body && name.is_some_and(|name| library::makes_a_value(tree.text(name)))
                };
                let maker = items.iter().find(is_maker);
                let maker = maker.map(|&node| Place { file: id, node });
                types.extend(is_new.into_iter().map(|name| (name, maker)));
            }
        }
        for &node in file.names.definitions() {
            let is_derived = |&&extra: &&NodeId| {
                matches!(tree.kind(extra), Kind::Attribute { .. })
                    && tree.text(tree.node(extra).span).contains("derive")
                    && tree.inside(extra).any(reads)
            };
            if matches!(tree.kind(node), Kind::TypeDef { .. })
                && tree.extra(node).iter().any(|extra| is_derived(&extra))
            {
                let names = file.names.globals(tree.name_node(node)).iter();
                let names = names.filter(holds_text);
                self.types.extend(names.map(|name| (name.clone(), None)));
            }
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

/// The attributes of some code, and their last names.
fn attributes(file: &File, node: NodeId) -> impl Iterator<Item = (NodeId, &str)> {
    let tree = &file.tree;
    let extra = tree.extra(node).iter().copied();
    extra.filter_map(|extra| {
        let name = tree.kind(tree.name_node(extra)).name()?;
        matches!(tree.kind(extra), Kind::Attribute { .. }).then(|| (extra, tree.text(name)))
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
    params.filter(|&param| is_owned(file, param) || type_name(file, param) == "str")
}

/// A function or closure that answers requests.
#[derive(PartialEq, Eq, Hash)]
struct Handler<'a> {
    code: Code<'a>,
    /// Which inputs come from a visitor in warp. In other frameworks their types
    /// say so.
    warp: Option<WarpInputs>,
}

#[derive(PartialEq, Eq, Hash)]
enum Code<'a> {
    Closure(Place),
    /// By its full name.
    Function(&'a str),
}

/// The functions and closures that a call makes the answer to a request, such as
/// `post(save)` or `warp::path("a").map(|name| name)`.
fn handlers_in(project: &Project, id: FileId, call: NodeId) -> Vec<Handler<'_>> {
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
        "and_then" | "map" | "then" => warp_inputs(project, id, call),
        _ => None,
    };
    // `list.any(f)` is about a list.
    let is_router = library::is_router(name) && !(is_method && name == "any");
    if warp.is_none() && !is_router {
        return Vec::new();
    }
    let mut found = Vec::new();
    for &arg in args {
        if let Kind::Closure { .. } = tree.kind(arg) {
            let code = Code::Closure(Place {
                file: id,
                node: arg,
            });
            found.push(Handler { code, warp });
        } else if matches!(tree.kind(arg), Kind::Path { .. }) && file.names.variable(arg).is_none()
        {
            let names = file.names.globals(arg).iter();
            found.extend(names.map(|name| Handler {
                code: Code::Function(name),
                warp,
            }));
        }
    }
    found
}

/// The inputs of a handler that a visitor chooses.
fn inputs_of(project: &Project, handler: &Handler) -> Vec<Place> {
    let places = match &handler.code {
        Code::Closure(place) => std::slice::from_ref(place),
        Code::Function(name) => project.defined(name),
    };
    let mut found = Vec::new();
    for &place in places {
        let file = project.file(place.file);
        let (Kind::Function { params, .. } | Kind::Closure { params, .. }) =
            file.tree.kind(place.node)
        else {
            continue;
        };
        let end = handler.warp.map_or(0, |warp| warp.end);
        let start = usize::from(handler.warp.is_some_and(|warp| warp.has_start));
        let params = params.iter().take(params.len().saturating_sub(end));
        let params = params.skip(start).filter(|&&param| match handler.warp {
            Some(warp) => {
                let ty = library_type(project, file, param);
                let is_made = ty == "Arc" && !warp.can_be_arc;
                !is_made && !library::is_from_the_server(ty)
            }
            None => is_a_body(file, param),
        });
        found.extend(params.map(|&node| Place { node, ..place }));
    }
    found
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
    library::is_a_body(name(*inside.unwrap_or(&ty))) && is_owned(file, param)
}

/// Whether the type of an input is not a reference.
pub fn is_owned(file: &File, param: NodeId) -> bool {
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

/// Which inputs of a function that answers requests in warp come from a visitor.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WarpInputs {
    /// Whether the first one is what another function made. The data is followed
    /// from there.
    has_start: bool,
    /// How many at the end come from the server.
    end: usize,
    /// Whether `.map(Arc::new)` was used. Otherwise nobody sends an `Arc`.
    can_be_arc: bool,
}

/// Looks at what is before the `map` in `warp::path("a").and(body).map(save)`.
/// `None` if that is not warp.
fn warp_inputs(project: &Project, id: FileId, call: NodeId) -> Option<WarpInputs> {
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
            ("and_then" | "map" | "then", &[arg]) if has_code(arg) => found.has_start = true,
            ("and_then" | "map" | "then", _) => found.can_be_arc = true,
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
        has_value |= matches!(method, "and_then" | "map" | "then");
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
            let around = tree.around(file.names.created_at(variable)).next();
            if let Some(&Kind::Let {
                value: Some(node), ..
            }) = around.map(|id| tree.kind(id))
            {
                start = goes_on(Place { node, ..chain });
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

/// The code at the end of a function that gives its result.
fn last_value(project: &Project, function: Place) -> Option<NodeId> {
    let tree = &project.file(function.file).tree;
    match *tree.kind(function.node) {
        Kind::Function {
            body: Some(body), ..
        } => match *tree.kind(body) {
            Kind::Block { value, .. } => value,
            _ => None,
        },
        _ => None,
    }
}
