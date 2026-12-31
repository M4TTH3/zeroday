//! Methods of the project that add a route, such as `app.post("/a", add)` with a
//! `fn post(self, path: &str, run: H) -> Self { self.route(path, routing::post(run)) }`.

use std::collections::HashSet;

use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project, VariableId};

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

/// Whether a call is something like `get(load)`, or a method of it.
pub fn takes_a_handler(project: &Project, call: Place) -> bool {
    /// No real chain is longer.
    const MAX_STEPS: usize = 100;

    let file = project.file(call.file);
    let is_own = || {
        let names = project.full_names(call);
        let known = project.known_method(call);
        names.iter().any(|name| project.is_own(name)) || known.is_some_and(|all| !all.is_empty())
    };
    let mut start = call.node;
    for _ in 0..MAX_STEPS {
        match *file.tree.kind(start) {
            Kind::MethodCall { receiver, .. } => start = receiver,
            Kind::Call { callee, .. } => {
                let names = file.names.globals(callee);
                let mut all = names.iter();
                return !names.is_empty()
                    && all.all(|name| library::takes_a_handler(name))
                    && !is_own();
            }
            _ => return false,
        }
    }
    false
}

/// Whether all that a function does with an input is to give it to a server, as in
/// `fn read<H>(run: H) -> MethodRouter { get(run) }`. Then only a visitor gets what `run` answers.
pub fn only_answers(project: &Project, function: Place, number: usize) -> bool {
    /// How many functions to look at.
    const MAX: usize = 20;

    let mut todo = vec![(function, number)];
    let mut seen = HashSet::new();
    for _ in 0..MAX {
        let Some((function, number)) = todo.pop() else {
            return true;
        };
        if !seen.insert((function, number)) {
            continue;
        }
        let Some((file, variable)) = variable_of(project, function, number) else {
            return false;
        };
        let names = &project.file(file).names;
        let created = names.created_at(variable);
        let uses = names.uses_of(variable).iter();
        let mut uses = uses.filter(|&&node| node != created).peekable();
        let mut goes = |&node: &NodeId| goes_to_a_server(project, Place { file, node }, &mut todo);
        // Without any, the code that uses it can be in a macro.
        if uses.peek().is_none() || !uses.all(&mut goes) {
            return false;
        }
    }
    false
}

/// Whether a function goes to a server here. If a function of the project gets it, that is added to
/// `todo`.
fn goes_to_a_server(project: &Project, usage: Place, todo: &mut Vec<(Place, usize)>) -> bool {
    let tree = &project.file(usage.file).tree;
    let mut last = usage.node;
    for node in tree.around(usage.node) {
        let (args, before) = match tree.kind(node) {
            Kind::MethodCall {
                receiver, method, ..
            } if *receiver == last => match tree.text(*method) {
                "clone" | "layer" | "with_state" => {
                    last = node;
                    continue;
                }
                _ => return false,
            },
            Kind::MethodCall { args, .. } => (args, 1),
            Kind::Call { args, .. } => (args, 0),
            _ => return false,
        };
        let Some(number) = args.iter().position(|&arg| arg == last) else {
            return false;
        };
        let call = Place { node, ..usage };
        if takes_a_handler(project, call) {
            return true;
        }
        let own = project.calls().named_targets(project, call);
        todo.extend(own.iter().map(|&function| (function, number + before)));
        return !own.is_empty();
    }
    false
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
