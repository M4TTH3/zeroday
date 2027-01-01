//! Tells the requests that the program sends apart from those that it gets.
//!
//! Both have a `HeaderMap` and a `Uri`, because the `http` package is for servers and
//! clients.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use zeroday_ast::{CallFact, FormatPart, Kind, NodeId, Passes, Place, Project, TUPLE, Tree, Type};

use crate::library::{self, HeldBy};

/// What the program sends.
#[derive(Default)]
pub struct Outgoing {
    /// The functions that only the project calls itself, apart from tests, and where.
    called: OnceLock<HashMap<Place, Vec<Place>>>,
}

impl Outgoing {
    /// Whether a type in an input belongs to a request that the program sends, or to
    /// the answer it gets.
    pub fn has(&self, project: &Project, ty: Place, param: Place) -> bool {
        let file = project.file(ty.file);
        let names = file.names.globals(ty.node);
        let body = match file.tree.kind(ty.node) {
            Kind::NamedType { types, .. } => types.first(),
            _ => None,
        };
        let body = body.and_then(|&node| project.written_type(Place { node, ..ty }));
        // The body of a `Request<()>` is empty, but that of a `Request<(Parts, Bytes)>` is not.
        let body = body.filter(|body| body.name != TUPLE || body.args.is_empty());
        let body = body.as_ref().map(|body| &*body.name);
        // Your own `Full` can be anything.
        let body = body.filter(|body| !project.is_own(body));
        let mut held_by = names
            .iter()
            .filter_map(|name| library::held_by(project.libraries(), name, body));
        let Some(held_by) = held_by.next() else {
            return false;
        };
        match held_by {
            HeldBy::Client => true,
            _ if is_filled_in(project, param) => true,
            HeldBy::Server => false,
            HeldBy::Both => {
                self.is_made_by_callers(project, param, |arg| !is_received(project, arg))
            }
            HeldBy::Anybody => {
                self.is_made_by_callers(project, param, |arg| is_built(project, arg))
            }
            // Such as `call(&mut self, to: Uri)` of a client that opens a connection.
            HeldBy::Function => {
                let is_ours = cannot_answer(project, param) && !is_passed_on(project, param);
                is_ours || self.is_made_by_callers(project, param, |arg| !is_received(project, arg))
            }
        }
    }

    /// The calls of a function that only the project calls itself.
    fn calls_of(&self, project: &Project, function: Place) -> Option<&Vec<Place>> {
        let called = self.called.get_or_init(|| {
            let is_real = |from: Place| !project.file(from.file).is_only_a_test(from.node);
            project.calls().called_directly(project, is_real)
        });
        called.get(&function)
    }

    /// Whether only the project itself calls the function with this input, so that no
    /// framework can fill it in.
    pub fn is_only_called(&self, project: &Project, param: Place) -> bool {
        let tree = &project.file(param.file).tree;
        let function = tree.around(param.node).next();
        function.is_some_and(|node| {
            matches!(tree.kind(node), Kind::Function { .. })
                && !has_route(tree, node)
                && self.calls_of(project, Place { node, ..param }).is_some()
        })
    }

    /// Whether only the project itself calls the function with this input, and with
    /// something that it made, which `is_made` answers. A server can call the `call` of a
    /// `Service`, and whatever has a route.
    fn is_made_by_callers(
        &self,
        project: &Project,
        param: Place,
        is_made: impl Fn(Place) -> bool,
    ) -> bool {
        let tree = &project.file(param.file).tree;
        let Some(node) = tree.around(param.node).next() else {
            return false;
        };
        if interface_of(tree, node) == Some("Service") || has_route(tree, node) {
            return false;
        }
        let Some(calls) = self.calls_of(project, Place { node, ..param }) else {
            return false;
        };
        let mut args = calls.iter().filter_map(|&call| given(project, param, call));
        args.all(is_made)
    }
}

/// What a call gives to an input of the function that it calls.
fn given(project: &Project, param: Place, call: Place) -> Option<Place> {
    let tree = &project.file(param.file).tree;
    let Kind::Function { params, .. } = tree.kind(tree.around(param.node).next()?) else {
        return None;
    };
    // Counted from the end, the `self` of a method makes no difference.
    let from_end = params.iter().rev().position(|&id| id == param.node)?;
    let args = match project.file(call.file).tree.kind(call.node) {
        Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args,
        _ => return None,
    };
    let node = *args.iter().rev().nth(from_end)?;
    Some(Place { node, ..call })
}

/// The name of the trait that a method is for, as in `impl Service<R> for App`, or that it is in.
fn interface_of(tree: &Tree, method: NodeId) -> Option<&str> {
    let name = match tree.kind(tree.around(method).next()?) {
        Kind::Impl { interface, .. } => tree.kind((*interface)?).name()?,
        Kind::Interface { name, .. } => *name,
        _ => return None,
    };
    Some(tree.text(name))
}

/// Whether an input is what a function changes for its caller, as in
/// `fn sign(&self, headers: &mut HeaderMap)`. If a caller has it from a visitor, we find it there.
/// We only do not if nobody wrote down its type, so then it is not filled in. Somebody else can
/// call the method of a trait.
fn is_filled_in(project: &Project, param: Place) -> bool {
    let file = project.file(param.file);
    let tree = &file.tree;
    let Kind::Param { mutable: true, .. } = tree.kind(param.node) else {
        return false;
    };
    let Some(node) = tree.around(param.node).next() else {
        return false;
    };
    let around = std::iter::once(node).chain(tree.around(node));
    let attributes = around.flat_map(|id| tree.attributes(id));
    let mut attributes =
        attributes.filter_map(|id| Some(tree.text(tree.kind(tree.name_node(id)).name()?)));
    let callers = project.calls().callers(Place { node, ..param });
    let mut args = callers
        .iter()
        .filter_map(|one| given(project, param, one.call));
    interface_of(tree, node).is_none()
        && attributes.all(library::is_only_a_note)
        && cannot_answer(project, param)
        && !is_passed_on(project, param)
        && !args.any(|arg| is_received(project, arg))
}

/// Whether a value surely starts with a request that the program makes, as in
/// `Request::builder().uri(to).body(text)?`.
fn is_built(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let tree = &file.tree;
    let mut node = value.node;
    // A value that is made of itself has no start.
    let mut seen = BTreeSet::new();
    while seen.insert(node) {
        node = match tree.kind(node) {
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => *value,
            Kind::MethodCall { receiver, .. } => *receiver,
            Kind::Call { callee, args } => {
                let names = file.names.globals(*callee);
                let mut made = names.iter().map(|name| {
                    let mut effects = project.libraries().of_call(name);
                    let made = effects.find(|effect| effect.is(CallFact::NewRequest));
                    made.map(|effect| effect.passes)
                });
                let first = made.next().flatten();
                match (first, args.first()) {
                    // The names of different builds have to agree.
                    _ if made.any(|other| other != first) => return false,
                    (Some(None), _) => return true,
                    // As in `Request::from_parts(parts, body)`.
                    (Some(Some(Passes::First)), Some(&arg)) => arg,
                    _ => return false,
                }
            }
            Kind::Path { .. } => {
                let mut versions = file.names.versions_of(node);
                let made = versions
                    .next()
                    .and_then(|one| made_from(tree, file.names.created_at(one)));
                match (made, versions.next()) {
                    (Some(made), None) => made,
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

/// Whether an attribute such as `#[get("/")]` says that a function answers requests.
fn has_route(tree: &Tree, function: NodeId) -> bool {
    let mut extra = tree.extra(function).iter();
    extra.any(|&extra| match tree.kind(extra) {
        Kind::Attribute { path, .. } => {
            let name = tree.kind(*path).name();
            name.is_some_and(|name| library::answers_requests(tree.text(name)))
        }
        _ => false,
    })
}

/// Whether an input is one of a function that axum cannot call for a request. Such a function
/// has no `self`, and has to be `async`.
fn cannot_answer(project: &Project, param: Place) -> bool {
    let tree = &project.file(param.file).tree;
    let at = |node| Place { node, ..param };
    let function = tree.around(param.node).next();
    function.is_some_and(|node| {
        let Kind::Function { result, .. } = *tree.kind(node) else {
            return false;
        };
        let is_async =
            tree.marks(node).asynchronous || result.is_some_and(|ty| is_a_future(project, at(ty)));
        (project.is_method(at(node)) || !is_async) && !has_route(tree, node)
    })
}

/// Whether a type is a future, such as `impl Future<Output = Page>`, or your own name for one.
fn is_a_future(project: &Project, ty: Place) -> bool {
    let file = project.file(ty.file);
    let says_so = |place: Place| {
        let tree = &project.file(place.file).tree;
        tree.text(tree.node(place.node).span).contains("Future")
    };
    let mut names = file.names.globals(ty.node).iter();
    says_so(ty)
        || names.any(|name| {
            let mut aliases = project.defined(name).iter();
            aliases.any(|&at| {
                let kind = project.file(at.file).tree.kind(at.node);
                matches!(kind, Kind::TypeAlias { .. }) && says_so(at)
            })
        })
}

/// Whether the function with this input is given to another one, as in `router.add("/", page)`.
/// Your own router can call it for a request. `list.map(page)` gets no request.
fn is_passed_on(project: &Project, param: Place) -> bool {
    let tree = &project.file(param.file).tree;
    let Some(node) = tree.around(param.node).next() else {
        return false;
    };
    let mut callers = project.calls().callers(Place { node, ..param }).iter();
    callers.any(|caller| {
        let at = caller.call;
        let tree = &project.file(at.file).tree;
        let runs_it = |id: NodeId| {
            let name = tree.kind(tree.name_node(id)).name();
            matches!(tree.kind(id), Kind::MethodCall { args, .. } if args.contains(&at.node))
                && name
                    .is_some_and(|name| library::runs_it_here(project.libraries(), tree.text(name)))
        };
        matches!(tree.kind(at.node), Kind::Path { .. })
            && !tree.around(at.node).next().is_some_and(runs_it)
    })
}

/// Whether a value looks like somebody else sent it, as in
/// `let (request, reply) = connection.accept().await?`. Without a sign of that, the
/// program made it. A request from a server that we know is found without this.
fn is_received(project: &Project, value: Place) -> bool {
    /// Real code needs far fewer.
    const MAX_STEPS: usize = 100;

    let is_of_a_server = |place| {
        let is_it = |ty: &Type| {
            !project.is_own(&ty.name) && library::is_of_a_server(project.libraries(), &ty.name)
        };
        let ty = project.type_of(place);
        ty.is_some_and(|ty| ty.with_target().any(is_it))
    };
    let mut seen = HashSet::from([value]);
    let mut todo = vec![value];
    for _ in 0..MAX_STEPS {
        let Some(place) = todo.pop() else {
            return false;
        };
        if is_of_a_server(place) {
            return true;
        }
        let file = project.file(place.file);
        let (tree, node) = (&file.tree, place.node);
        let last_name = |node| {
            let name = tree.kind(tree.name_node(node)).name();
            name.map_or("", |name| tree.text(name))
        };
        let at = |node| Place { node, ..place };
        let from = match tree.kind(node) {
            Kind::Borrow { value, .. }
            | Kind::Field { of: value, .. }
            | Kind::Await { value }
            | Kind::OrReturn { value }
            | Kind::Unary { value, .. }
            | Kind::Cast { value, .. } => *value,
            Kind::MethodCall { receiver, .. } if !library::receives(last_name(node)) => *receiver,
            Kind::MethodCall { .. } => return true,
            Kind::Call { .. } if library::receives(last_name(node)) => return true,
            Kind::Path { .. } => {
                // It can be from somewhere else in each build.
                for one in file.names.versions_of(node) {
                    let binding = file.names.created_at(one);
                    match (made_from(tree, binding), run_by(tree, binding)) {
                        (Some(value), _) => todo.push(at(value)),
                        // In `headers.iter().for_each(|header| ..)`, it is a part of `headers`.
                        (None, Some((call, receiver))) if gives_parts(project, last_name(call)) => {
                            todo.push(at(receiver));
                        }
                        // In `serve(|request| log(request.headers()))`, nobody wrote down
                        // what `request` is.
                        (None, Some(_)) if project.type_of(place).is_none() => return true,
                        // In `fn answer(mut conn: Conn)`, all callers have one.
                        (None, _) => {
                            let given = given_by_callers(project, at(binding));
                            todo.extend(given.into_iter().filter(|&value| seen.insert(value)));
                        }
                    }
                }
                continue;
            }
            _ => continue,
        };
        todo.push(at(from));
    }
    false
}

/// What each caller gives for the input of a function that has this name.
fn given_by_callers(project: &Project, name: Place) -> Vec<Place> {
    let tree = &project.file(name.file).tree;
    let mut around = tree.around(name.node);
    let param = around.find(|&id| matches!(tree.kind(id), Kind::Param { .. }));
    let (Some(param), Some(function)) = (param, around.next()) else {
        return Vec::new();
    };
    let at = |node| Place { node, ..name };
    let calls = project.calls().callers(at(function)).iter();
    calls
        .filter_map(|one| given(project, at(param), one.call))
        .collect()
}

/// The code that a variable gets its value from. `None` for an input.
pub fn made_from(tree: &Tree, binding: NodeId) -> Option<NodeId> {
    let from = tree.around(binding).find_map(|id| match tree.kind(id) {
        Kind::Let { value, .. } => Some(*value),
        Kind::LetCondition { value, .. } | Kind::For { over: value, .. } => Some(Some(*value)),
        Kind::Match { on, .. } => Some(Some(*on)),
        Kind::Param { .. } => Some(None),
        _ => None,
    });
    from.flatten()
}

/// Whether a method such as `map` gives a part of its value to a closure.
fn gives_parts(project: &Project, method: &str) -> bool {
    let known = library::passes(project.libraries(), method);
    method == "for_each" || known.is_some_and(|effect| effect != Passes::Nothing)
}

/// The call that gets the closure with this input, and the value that it is a method
/// of. For a function, that is the function.
fn run_by(tree: &Tree, input: NodeId) -> Option<(NodeId, NodeId)> {
    let mut around = tree.around(input);
    around.find(|&id| matches!(tree.kind(id), Kind::Param { .. }))?;
    let closure = around.next()?;
    let call = around.next()?;
    match (tree.kind(closure), tree.kind(call)) {
        (Kind::Closure { .. }, Kind::MethodCall { receiver, .. }) => Some((call, *receiver)),
        (Kind::Closure { .. }, Kind::Call { callee, .. }) => Some((call, *callee)),
        _ => None,
    }
}

/// The arguments of `format!` that are only written after a `?`, by number. In
/// `"https://{host}/a?name={}"`, that is the one for the last `{}`. A text such as `"&page={}"`
/// goes after the `?` of another one.
pub fn parameters(tree: &Tree, args: &[NodeId]) -> BTreeSet<usize> {
    let mut is_after = false;
    let mut found: BTreeMap<usize, bool> = BTreeMap::new();
    for (number, part) in tree.format_parts(args, 0).into_iter().enumerate() {
        match part {
            FormatPart::Text(text) => {
                is_after |= text.contains('?');
                is_after |= number == 0 && text.starts_with('&') && text.contains('=');
            }
            FormatPart::Value { arg: None, .. } => return BTreeSet::new(),
            FormatPart::Value { arg: Some(arg), .. } => {
                *found.entry(arg).or_insert(true) &= is_after;
            }
        }
    }
    let found = found.into_iter().filter(|(_, is_after)| *is_after);
    found.map(|(number, _)| number).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_come_after_the_question_mark() {
        for (code, expected) in [
            ("\"{}/a?b={}&c={}\", x, y, z", &[2, 3][..]),
            ("\"{0}?b={1}\", x, y", &[2]),
            ("\"{1}?b={1}{0}\", x, y", &[1]),
            ("\"{host}?b={name}\"", &[2]),
            ("\"{host}?b={name}\", name = x, host = y", &[1]),
            // That is not a question mark in the text.
            ("\"{:?}{}\", x, y", &[]),
            ("\"{{?}}{}\", x", &[1]),
            // A number is all that `.*` and `w$` can get.
            ("\"a?{:.*}{}\", 2, x, y", &[2, 3]),
            ("\"a?{:w$}\", x", &[1]),
            ("\"a?$b={}\", x", &[1]),
            ("\"a?{}{}\", x", &[]),
            ("\"&page={}\", x", &[1]),
            ("\"& {}\", x", &[]),
            ("\"{}&page={}\", x, y", &[]),
            ("TEXT, x", &[]),
        ] {
            let tree = zeroday_rust::read(format!("fn f() {{ format!({code}); }}"));
            let args = tree.nodes().find_map(|id| match tree.kind(id) {
                Kind::Macro { args, .. } => Some(args),
                _ => None,
            });
            let found = parameters(&tree, args.expect("a macro"));
            assert_eq!(found, expected.iter().copied().collect(), "{code}");
        }
    }
}
