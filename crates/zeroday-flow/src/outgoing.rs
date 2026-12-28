//! Tells the requests that the program sends apart from those that it gets.
//!
//! Both have a `HeaderMap` and a `Uri`, because the `http` package is for servers and
//! clients.

use std::collections::HashMap;
use std::sync::OnceLock;

use zeroday_ast::{Kind, Place, Project, Type};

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
        let body = body.and_then(|&node| project.type_of(Place { node, ..ty }));
        let body = body.as_ref().map(|body| &*body.name);
        // Your own `Full` can be anything.
        let body = body.filter(|body| !project.is_own(body));
        let mut held_by = names.iter().filter_map(|name| library::held_by(name, body));
        match held_by.next() {
            Some(HeldBy::Client) => true,
            Some(HeldBy::Both) => self.is_made_by_callers(project, param),
            None => false,
        }
    }

    /// Whether only the project itself calls the function with this input, and with
    /// something that it made. A server can call the `call` of a `Service`, and
    /// whatever has a route.
    fn is_made_by_callers(&self, project: &Project, param: Place) -> bool {
        let tree = &project.file(param.file).tree;
        let Some(node) = tree.around(param.node).next() else {
            return false;
        };
        let Kind::Function { params, .. } = tree.kind(node) else {
            return false;
        };
        let is_service = tree.around(node).next().is_some_and(|around| {
            let interface = match tree.kind(around) {
                Kind::Impl { interface, .. } => *interface,
                _ => None,
            };
            let name = interface.and_then(|interface| tree.kind(interface).name());
            name.is_some_and(|name| tree.text(name) == "Service")
        });
        let has_route = tree
            .extra(node)
            .iter()
            .any(|&extra| match tree.kind(extra) {
                Kind::Attribute { path, .. } => {
                    let name = tree.kind(*path).name();
                    name.is_some_and(|name| library::answers_requests(tree.text(name)))
                }
                _ => false,
            });
        if is_service || has_route {
            return false;
        }
        let called = self.called.get_or_init(|| {
            let is_real = |from: Place| !project.file(from.file).is_only_a_test(from.node);
            project.calls().called_directly(project, is_real)
        });
        let Some(calls) = called.get(&Place { node, ..param }) else {
            return false;
        };
        // Counted from the end, the `self` of a method makes no difference.
        let from_end = params.iter().rev().position(|&id| id == param.node);
        let from_end = from_end.unwrap_or_default();
        !calls.iter().any(|&call| {
            let args = match project.file(call.file).tree.kind(call.node) {
                Kind::Call { args, .. } | Kind::MethodCall { args, .. } => &args[..],
                _ => &[],
            };
            let arg = args.iter().rev().nth(from_end);
            arg.is_some_and(|&node| is_received(project, Place { node, ..call }))
        })
    }
}

/// Whether a value looks like somebody else sent it, as in
/// `let (request, reply) = connection.accept().await?`. Without a sign of that, the
/// program made it. A request from a server that we know is found without this.
fn is_received(project: &Project, value: Place) -> bool {
    /// Real code needs far fewer.
    const MAX_STEPS: usize = 100;

    let file = project.file(value.file);
    let tree = &file.tree;
    let last_name = |node| {
        let name = tree.kind(tree.name_node(node)).name();
        name.map_or("", |name| tree.text(name))
    };
    let is_of_a_server = |node| {
        let ty = project.type_of(Place { node, ..value });
        let is_it = |ty: &Type| !project.is_own(&ty.name) && library::is_of_a_server(&ty.name);
        ty.is_some_and(|ty| ty.with_target().any(is_it))
    };
    let mut node = value.node;
    for _ in 0..MAX_STEPS {
        if is_of_a_server(node) {
            return true;
        }
        node = match tree.kind(node) {
            Kind::Borrow { value, .. }
            | Kind::Field { of: value, .. }
            | Kind::Await { value }
            | Kind::OrReturn { value }
            | Kind::Unary { value, .. }
            | Kind::Cast { value, .. } => *value,
            Kind::MethodCall { receiver, .. } if !library::receives(last_name(node)) => *receiver,
            Kind::MethodCall { .. } => return true,
            Kind::Call { .. } => return library::receives(last_name(node)),
            Kind::Path { .. } => {
                let Some(variable) = file.names.variable(node) else {
                    return false;
                };
                let binding = file.names.created_at(variable);
                let from = tree.around(binding).find_map(|id| match tree.kind(id) {
                    Kind::Let { value, .. } => Some(*value),
                    Kind::LetCondition { value, .. } | Kind::For { over: value, .. } => {
                        Some(Some(*value))
                    }
                    Kind::Match { on, .. } => Some(Some(*on)),
                    Kind::Param { .. } => Some(None),
                    _ => None,
                });
                match from.flatten() {
                    Some(value) => value,
                    None => return false,
                }
            }
            _ => return false,
        };
    }
    false
}
