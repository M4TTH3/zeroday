//! Methods of the project that add a route, such as `app.post("/a", add)` with a
//! `fn post(self, path: &str, run: H) -> Self { self.route(path, routing::post(run)) }`.

use std::collections::HashSet;

use zeroday_ast::{File, FileId, Kind, Place, Project, VariableId};

use crate::library::{self, RouterMethod};

/// The method that the project adds to a type of a library, as `impl Verbs for Router` does.
/// `None` if it can also be one of the library.
pub fn added_method(project: &Project, call: Place) -> Option<Place> {
    let tree = &project.file(call.file).tree;
    let name = tree.kind(call.node).name()?;
    let name = tree.text(name);
    let calls = project.calls();
    if !calls.is_added(name) {
        return None;
    }
    if library::router_method(name).is_none() {
        return match calls.with_last_name(name) {
            [only] => Some(*only),
            _ => None,
        };
    }
    // `axum::Router::get`, if we know the type.
    let names = project.full_names(call);
    let mut types = names.iter().filter_map(|name| name.rsplit_once("::"));
    if !names.is_empty() && !types.any(|(ty, _)| calls.is_added_to(name, ty)) {
        return None;
    }
    match own_verbs(project, call)[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// The methods of the project that a call such as `app.get("/a", load)` can go to by its name. The
/// `get` of a library has no address and code. Not the method around the call, since
/// that calls another one in `fn get(self, ..) { self.0.get(..) }`.
pub fn own_verbs(project: &Project, call: Place) -> Vec<Place> {
    let tree = &project.file(call.file).tree;
    let Kind::MethodCall { method, args, .. } = tree.kind(call.node) else {
        return Vec::new();
    };
    let name = tree.text(*method);
    let is_verb =
        library::is_router(name) && library::router_method(name) == Some(RouterMethod::Adds);
    if args.len() < 2 || !is_verb || !project.calls().is_added(name) {
        return Vec::new();
    }
    let is_around = |at: &Place| {
        let mut around = tree.around(call.node);
        at.file == call.file && around.any(|node| node == at.node)
    };
    let has_as_many = |at: &&Place| {
        let tree = &project.file(at.file).tree;
        matches!(tree.kind(at.node), Kind::Function { params, .. }
            if tree.is_method(at.node) && params.len() == args.len() + 1 && !is_around(at))
    };
    let all = project.calls().with_last_name(name).iter();
    all.filter(has_as_many).copied().collect()
}

/// The function that has some code as an input, and the number of that input. Also for
/// `run.clone()` and the like.
pub fn input_of(project: &Project, at: Place) -> Option<(Place, usize)> {
    let File { tree, names, .. } = project.file(at.file);
    let mut node = at.node;
    while let Kind::MethodCall {
        receiver, method, ..
    } = *tree.kind(node)
    {
        if !matches!(tree.text(method), "clone" | "layer" | "with_state") {
            return None;
        }
        node = receiver;
    }
    let created = names.created_at(names.variable(node)?);
    let param = tree.node(created).parent?;
    let node = tree.node(param).parent?;
    let Kind::Function { params, .. } = tree.kind(node) else {
        return None;
    };
    let number = params.iter().position(|&one| one == param)?;
    Some((Place { node, ..at }, number))
}

/// Whether a function puts an input into a list, as in `self.all.push((path, Box::new(run)))`. A
/// router of your own does that with the code that answers, and a client that sends
/// something does not.
pub fn keeps(project: &Project, function: Place, number: usize) -> bool {
    /// How many variables to look at.
    const MAX: usize = 50;

    let mut todo = Vec::from_iter(variable_of(project, function, number));
    let mut seen = HashSet::new();
    for _ in 0..MAX {
        let Some((file, variable)) = todo.pop() else {
            return false;
        };
        if !seen.insert((file, variable)) {
            continue;
        }
        for &usage in project.file(file).names.uses_of(variable) {
            if is_kept(project, Place { file, node: usage }, &mut todo) {
                return true;
            }
        }
    }
    false
}

/// Whether this use of a variable puts it into a list. Adds the variables that get it to `todo`.
fn is_kept(project: &Project, usage: Place, todo: &mut Vec<(FileId, VariableId)>) -> bool {
    let File { tree, names, .. } = project.file(usage.file);
    let mut last = usage.node;
    for node in tree.around(usage.node) {
        let (args, name) = match tree.kind(node) {
            Kind::Call { args, .. } => (args, tree.kind(tree.name_node(node)).name()),
            Kind::MethodCall { args, method, .. } => (args, Some(*method)),
            Kind::Let {
                pattern,
                value: Some(value),
                ..
            } if *value == last => {
                todo.extend(names.variable(*pattern).map(|one| (usage.file, one)));
                return false;
            }
            Kind::Function { .. } => return false,
            _ => {
                last = node;
                continue;
            }
        };
        let name = name.map_or("", |name| tree.text(name));
        if args.contains(&last) {
            if matches!(name, "insert" | "push" | "push_back") {
                return true;
            }
            let call = Place { node, ..usage };
            for function in project.calls().named_targets(project, call) {
                let inputs = project.inputs_of_call(call, function).into_iter();
                let mut inputs = inputs.filter(|&(_, given)| given == last);
                let number = inputs.next().and_then(|(input, _)| {
                    let tree = &project.file(function.file).tree;
                    match tree.kind(function.node) {
                        Kind::Function { params, .. } => params.iter().position(|&p| p == input),
                        _ => None,
                    }
                });
                todo.extend(number.and_then(|number| variable_of(project, function, number)));
            }
            // `Box::new(run)` and `Route(path, run)`
            let is_a_value = name.starts_with(char::is_uppercase);
            if !is_a_value && !matches!(name, "from" | "new" | "pin") {
                return false;
            }
        }
        last = node;
    }
    false
}

/// The variable of an input such as `run: H`.
fn variable_of(project: &Project, function: Place, number: usize) -> Option<(FileId, VariableId)> {
    let File { tree, names, .. } = project.file(function.file);
    let Kind::Function { params, .. } = tree.kind(function.node) else {
        return None;
    };
    match *tree.kind(*params.get(number)?) {
        Kind::Param { pattern, .. } => Some((function.file, names.variable(pattern)?)),
        _ => None,
    }
}
