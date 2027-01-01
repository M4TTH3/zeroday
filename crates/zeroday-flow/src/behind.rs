//! Tells whether something around an endpoint is a certain function or type, such as
//! `require_login` in `layer(from_fn(require_login))`, or an input such as `user: User`.
//!
//! A wrong yes hides an open address, so what we do not know is a no. That is so for a method
//! or function of a library that can leave the login out, as in `auth.unless("/open")`.

use zeroday_ast::{Kind, NodeId, Place, Project, Tree};

use crate::library::{self, PassesOn, RouterMethod};
use crate::values::{last_value, value_of};

/// Whether a layer surely uses something with this name, such as `require_login` in
/// `from_fn(require_login)`. Also looks into variables and the project's own functions.
pub fn is_behind(project: &Project, layer: Place, wanted: &str) -> bool {
    /// How much code to look at.
    const MAX: usize = 200;

    if is_only_data(&project.file(layer.file).tree, layer.node) {
        return false;
    }
    let mut todo = vec![layer];
    for _ in 0..MAX {
        let Some(at) = todo.pop() else {
            return false;
        };
        if is_it(project, at, wanted) {
            return true;
        }
        inside(project, at, &mut todo);
    }
    false
}

/// Whether a function has an input with this type, such as `User`, so that nobody gets in without
/// it. Also behind a reference, in a tuple and in an `Extension<User>`.
pub fn has_input(project: &Project, function: Place, wanted: &str) -> bool {
    let tree = &project.file(function.file).tree;
    let (Kind::Function { params, .. } | Kind::Closure { params, .. }) = tree.kind(function.node)
    else {
        return false;
    };
    // With `#[cfg(feature = "auth")] user: User`, one build does not have it.
    let params = params.iter().filter(|&&param| !tree.is_conditional(param));
    let types = params.filter_map(|&param| match *tree.kind(param) {
        Kind::Param { ty, .. } => ty,
        _ => None,
    });
    let mut todo: Vec<NodeId> = types.collect();
    while let Some(node) = todo.pop() {
        let place = Place { node, ..function };
        if project.is_surely_named(place, wanted) {
            return true;
        }
        let kind = tree.kind(node);
        let name = kind.name().map_or("", |name| tree.text(name));
        match kind {
            Kind::NamedType { types, .. } if library::only_holds_an_input(name) => {
                todo.extend(types);
            }
            Kind::Other {
                name: "tuple_type",
                children,
            } => todo.extend(children),
            _ => {}
        }
    }
    false
}

/// Whether a router gets this only for the code that answers, as in `with_state(auth)`.
fn is_only_data(tree: &Tree, layer: NodeId) -> bool {
    let parent = tree.node(layer).parent.map(|parent| tree.kind(parent));
    matches!(parent, Some(Kind::MethodCall { method, .. })
        if library::router_gets_data(tree.text(*method)))
}

/// Whether this code itself is the wanted one, or makes it.
fn is_it(project: &Project, at: Place, wanted: &str) -> bool {
    let tree = &project.file(at.file).tree;
    match *tree.kind(at.node) {
        Kind::Path { .. } | Kind::New { .. } => is_or_makes(project, at, wanted),
        Kind::Call { callee, .. } => {
            let callee = Place { node: callee, ..at };
            is_or_makes(project, at, wanted) || types_are(project, callee, wanted)
        }
        Kind::MethodCall { .. } | Kind::Macro { .. } => project.is_surely_named(at, wanted),
        // `#[get("/a", wrap = "Auth")]`
        Kind::Named { value, .. } => {
            let text = tree.text(tree.node(value).span).trim_matches('"');
            let last = |name: &str| name.rsplit("::").next().map(str::to_owned);
            last(text) == last(wanted)
        }
        _ => false,
    }
}

/// Adds the parts of a layer that every request goes through.
fn inside(project: &Project, at: Place, todo: &mut Vec<Place>) {
    let file = project.file(at.file);
    let tree = &file.tree;
    let place = |node: NodeId| Place { node, ..at };
    let name = tree.kind(tree.name_node(at.node)).name();
    let name = name.map_or("", |name| tree.text(name));
    match tree.kind(at.node) {
        Kind::Path { .. } => todo.extend(value_of(file, at.node).map(place)),
        _ if library::can_leave_out(name) => {}
        Kind::Call { callee, args } => match project.calls().named_targets(project, at)[..] {
            [] => {
                let function = tree.text(tree.node(*callee).span);
                let args = match library::passes_on(function, args.len()) {
                    PassesOn::All => &args[..],
                    PassesOn::AllButTheFirst => args.get(1..).unwrap_or_default(),
                    PassesOn::Nothing => &[],
                };
                todo.extend(args.iter().map(|&node| place(node)));
            }
            [function] => {
                let value = last_value(project, function);
                todo.extend(value.map(|node| Place { node, ..function }));
            }
            _ => {}
        },
        Kind::MethodCall { receiver, args, .. } => {
            let method = library::router_method(name);
            if matches!(method, Some(RouterMethod::Layer(_))) && !library::router_gets_data(name) {
                todo.push(place(*receiver));
                todo.extend(args.iter().map(|&node| place(node)));
            } else if library::gives_the_same_layer(name) || starts_a_list(tree, *receiver) {
                todo.push(place(*receiver));
            }
        }
        Kind::List { items } => todo.extend(items.iter().map(|&node| place(node))),
        Kind::Borrow { value, .. }
        | Kind::Await { value }
        | Kind::OrReturn { value }
        | Kind::Block {
            label: None,
            value: Some(value),
            ..
        } => todo.push(place(*value)),
        // `from_fn(|request, next| require_login(request, next))`, but only if there is no
        // `return next.run(request).await` in it.
        Kind::Closure { .. } | Kind::Async { .. } => {
            todo.extend(last_value(project, at).map(place));
        }
        _ => {}
    }
}

/// Whether some methods start with `ServiceBuilder::new()`, where each of them adds one more
/// layer.
fn starts_a_list(tree: &Tree, code: NodeId) -> bool {
    let mut node = code;
    while let Kind::MethodCall { receiver, .. } = *tree.kind(node) {
        node = receiver;
    }
    let text = tree.text(tree.node(tree.name_node(node)).span);
    text.ends_with("ServiceBuilder::new")
}

/// Whether a name is the wanted one, or belongs to it, as `Auth::new` does to `Auth`.
fn is_or_makes(project: &Project, at: Place, wanted: &str) -> bool {
    if project.is_surely_named(at, wanted) {
        return true;
    }
    let owners = project.full_names(at);
    let mut owners = owners.iter().filter_map(|name| name.rsplit_once("::"));
    owners.any(|(owner, name)| project.is_surely(owner, wanted) && !library::can_leave_out(name))
}

/// Whether `from_extractor::<RequireLogin>()` has the wanted type.
fn types_are(project: &Project, path: Place, wanted: &str) -> bool {
    match project.file(path.file).tree.kind(path.node) {
        Kind::Path { types, .. } => types
            .iter()
            .any(|&node| project.is_surely_named(Place { node, ..path }, wanted)),
        _ => false,
    }
}
