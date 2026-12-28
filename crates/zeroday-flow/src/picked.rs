//! Finds the code that a rule means without the name of a function, such as a field.

use std::collections::HashSet;
use std::sync::Arc;

use zeroday_ast::{Kind, NodeId, Place, Project, Tree};

use crate::foreign;
use crate::library;
use crate::taint::{Argument, Called, Clean, Function, Origin, Picked, Taint};

/// Looks up the code for everything in a rule that is not the name of a function.
pub fn find(project: &Project, mut taint: Taint) -> Taint {
    let look = |function: &mut Function, role: Role| {
        let picked = match &function.called {
            Called::Name(_) | Called::Method(_) | Called::Picked(_) => return,
            Called::Field(name) => field(project, name, role),
            Called::AnyOf(places) => any_of(project, places),
            Called::InputsOf(functions) => {
                let mut picked = Picked::new("inputs_of");
                let inputs = functions.iter().flat_map(|&place| inputs(project, place));
                picked.sure.extend(inputs);
                picked
            }
        };
        function.called = Called::Picked(Arc::new(picked));
    };
    for source in &mut taint.sources {
        if source.0 == Origin::PublicInputs {
            source.0 = Origin::Function(public_inputs(project));
        }
        if let Origin::Function(function) = &mut source.0 {
            look(function, Role::Source);
        }
    }
    let each = |arguments: &mut Vec<Argument>, role: Role| {
        for argument in arguments {
            look(&mut argument.function, role);
        }
    };
    each(&mut taint.sinks, Role::Sink);
    each(&mut taint.checks, Role::Other);
    each(&mut taint.passes, Role::Other);
    for cleaner in &mut taint.cleaners {
        if let Clean::Function(function) = &mut cleaner.0 {
            look(function, Role::Other);
        }
    }
    taint
}

fn any_of(project: &Project, places: &[Place]) -> Picked {
    let mut picked = Picked::new("any_of");
    let mut functions = HashSet::new();
    for &place in places {
        match project.file(place.file).tree.kind(place.node) {
            Kind::Function { .. } => functions.insert(place),
            _ => picked.sure.insert(place),
        };
    }
    if !functions.is_empty() {
        let can_guess = |call| foreign::can_be_own(project, call);
        for (call, is_sure) in project.calls().callers_of(&functions, can_guess) {
            match is_sure {
                true => picked.sure.insert(call),
                false => picked.maybe.insert(call),
            };
        }
    }
    picked
}

fn inputs(project: &Project, function: Place) -> impl Iterator<Item = Place> {
    let params: &[NodeId] = match project.file(function.file).tree.kind(function.node) {
        Kind::Function { params, .. } | Kind::Closure { params, .. } => params,
        _ => &[],
    };
    let tree = &project.file(function.file).tree;
    let inputs = params.iter().filter(|&&param| match tree.kind(param) {
        Kind::Param { pattern, .. } => {
            let name = tree.kind(*pattern).name();
            name.is_none_or(|name| tree.text(name) != "self")
        }
        _ => false,
    });
    inputs.map(move |&node| Place { node, ..function })
}

/// What a rule wants to know about a field.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Where it is read, also as a part of the whole.
    Source,
    /// Where it is written.
    Sink,
    /// Where it is read by itself.
    Other,
}

/// The places with a field such as `crate::User::email`.
fn field(project: &Project, full_name: &'static str, role: Role) -> Picked {
    let mut picked = Picked::new(full_name);
    let (owner, name) = full_name.rsplit_once("::").unwrap_or(("", full_name));
    let is_owner = |name: &str| project.name_ends_with(name, owner);
    for (id, file) in project.files() {
        let tree = &file.tree;
        if !tree.source().contains(name) && role != Role::Source {
            continue;
        }
        let place = |node| Place { file: id, node };
        // `None` if nobody wrote down the type.
        let has_owner = |node: NodeId| {
            let ty = project.type_of(place(node))?;
            Some(ty.with_target().any(|ty| is_owner(&ty.name)))
        };
        // Whether the names after a type, as in `User { email }`, are its fields.
        let is_named_owner = |ty: NodeId| {
            let names = file.names.globals(ty);
            names.iter().any(|name| is_owner(name))
        };
        let is_written = |node: NodeId| {
            let parent = tree.node(node).parent.map(|id| tree.kind(id));
            matches!(parent, Some(Kind::Assign { target, .. }) if *target == node)
        };
        for node in tree.nodes() {
            match tree.kind(node) {
                Kind::Field { of, name: own } if tree.text(*own) == name => {
                    if is_written(node) != (role == Role::Sink) {
                        continue;
                    }
                    match has_owner(*of) {
                        Some(true) => picked.sure.insert(place(node)),
                        Some(false) => false,
                        None => picked.maybe.insert(place(node)),
                    };
                }
                Kind::Pattern {
                    path: Some(ty),
                    parts,
                } if role != Role::Sink => {
                    let parts = named(tree, parts, name);
                    if is_named_owner(*ty) {
                        picked.sure.extend(parts.map(place));
                    }
                }
                Kind::New { ty, fields, .. } if role == Role::Sink => {
                    let parts = named(tree, fields, name);
                    if is_named_owner(*ty) {
                        picked.sure.extend(parts.map(place));
                    }
                }
                Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Macro { .. }
                    if role == Role::Source && leaves(project, place(node)) =>
                {
                    let (receiver, args) = match tree.kind(node) {
                        Kind::MethodCall { receiver, args, .. } => (Some(*receiver), args),
                        Kind::Call { args, .. } | Kind::Macro { args, .. } => (None, args),
                        _ => continue,
                    };
                    let all = receiver.into_iter().chain(args.iter().copied());
                    let whole = all.filter(|&arg| {
                        let ty = project.type_of(place(arg));
                        ty.is_some_and(|ty| ty.with_parts().any(|ty| is_owner(&ty.name)))
                    });
                    picked.sure.extend(whole.map(place));
                }
                _ => {}
            }
        }
    }
    picked
}

/// Those of the parts of a struct that have this name.
fn named<'a>(tree: &'a Tree, parts: &'a [NodeId], wanted: &'a str) -> impl Iterator<Item = NodeId> {
    let parts = parts.iter().copied();
    parts.filter(move |&part| {
        matches!(tree.kind(part), Kind::Named { name, .. } if tree.text(*name) == wanted)
    })
}

/// Whether a call gives a whole value to code that we cannot read, as in
/// `log(&user)`. For `user.clone()` it stays the same value.
fn leaves(project: &Project, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let name = tree.kind(tree.name_node(call.node)).name();
    let name = name.map_or("", |name| tree.text(name));
    let names = project.full_names(call);
    !library::keeps_fields(name)
        && !names.iter().any(|name| project.is_own(name))
        && project.calls().definitions(project, call).is_empty()
}

/// The inputs of everything that other packages can call.
fn public_inputs(project: &Project) -> Function {
    let mut picked = Picked::new("public_inputs");
    for function in project.public_functions() {
        picked.sure.extend(inputs(project, function));
    }
    Function {
        called: Called::Picked(Arc::new(picked)),
        after: None,
    }
}
