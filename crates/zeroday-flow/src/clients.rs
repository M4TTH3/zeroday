//! Values that do a job, such as a client, a pool or a connection. What somebody gets from one is
//! an answer, and not a part of it.

use std::collections::HashSet;

use rayon::prelude::*;
use zeroday_ast::{CallCode, NodeId, Place, Project, Through, Type};

use crate::library;
use crate::taint::Taint;

/// Knows the types that do a job. A type of your own never does, because a `Client` can be a person.
#[derive(Default)]
pub struct Clients<'a> {
    /// The full names of types of a library that only have a client that somebody lent them, as in
    /// `lib::Users::new(&client)`.
    made_with_one: HashSet<&'a str>,
}

impl<'a> Clients<'a> {
    /// Looks for all types in the project that are made with a client, if the rule asks about them.
    pub fn of(project: &'a Project, taint: &Taint) -> Self {
        if !taint.through_fields {
            return Self::default();
        }
        let files: Vec<_> = project.files().collect();
        let made = files.par_iter().flat_map_iter(|&(id, file)| {
            file.tree.nodes().flat_map(move |node| {
                let place = Place { file: id, node };
                let made = made_by(project, place).into_iter();
                made.map(move |ty| (ty, is_made_with_one(project, place)))
            })
        });
        let made: Vec<(&str, bool)> = made.collect();
        // A type that also has something else can be data.
        let (with_one, others): (Vec<_>, Vec<_>) = made.into_iter().partition(|&(_, is_it)| is_it);
        let others: HashSet<&str> = others.into_iter().map(|(ty, _)| ty).collect();
        let with_one = with_one.into_iter().map(|(ty, _)| ty);
        Self {
            made_with_one: with_one.filter(|ty| !others.contains(ty)).collect(),
        }
    }

    /// Whether a value of some type does a job.
    pub fn has(&self, project: &Project, ty: &Type) -> bool {
        let is_made_with_one = || {
            let inner = ty.with_target().last();
            inner.is_some_and(|ty| self.made_with_one.contains(ty.name.as_str()))
        };
        (library::does_a_job(project.libraries(), ty) || is_made_with_one())
            && !ty.with_target().any(|ty| project.is_own(&ty.name))
    }

    /// The same for some code that also only lends it out.
    pub fn is_lent(&self, project: &Project, code: Place) -> bool {
        let tree = &project.file(code.file).tree;
        let is_borrow = matches!(tree.behind(code.node), Some((_, Through::Ref { .. })));
        project.type_of(code).is_some_and(|ty| {
            (is_borrow || ty.is_borrowed() == Some(true)) && self.has(project, &ty)
        })
    }
}

/// The `lib::Users` that `lib::Users::new(..)` makes. For something that is not from a library, there
/// is none.
fn made_by(project: &Project, call: Place) -> Vec<&str> {
    let file = project.file(call.file);
    let code = file.tree.call(call.node);
    if !code.is_some_and(|code| code.is_function()) {
        return Vec::new();
    }
    let names = file.names.globals(file.tree.name_node(call.node)).iter();
    let names = names.filter(|name| library::makes_one_with(name));
    let types = names.filter_map(|name| Some(name.rsplit_once("::")?.0));
    let is_of_a_library =
        |ty: &&str| ty.contains("::") && !ty.starts_with("std::") && !project.is_own(ty);
    types.filter(is_of_a_library).collect()
}

/// Whether somebody only lends clients to a call. A `Mutex::new(&client)` is still the client.
fn is_made_with_one(project: &Project, call: Place) -> bool {
    let code = project.file(call.file).tree.call(call.node);
    let Some(CallCode { args, .. }) = code.filter(CallCode::is_function) else {
        return false;
    };
    let known = Clients::default();
    let mut all = args.iter();
    let has_only_clients =
        !args.is_empty() && all.all(|&node| known.is_lent(project, Place { node, ..call }));
    let holds_one = |ty: Type| {
        let mut inside = ty.args.iter().flat_map(Type::with_parts);
        inside.any(|ty| library::does_a_job(project.libraries(), ty))
    };
    has_only_clients
        && !gets_more_later(project, call)
        && !project.type_of(call).is_some_and(holds_one)
}

/// Whether a new value goes into a variable that is `mut`, so that it can get data after that, as in
/// `let mut mail = lib::Mail::new(&client); mail.set_body(text);`.
fn gets_more_later(project: &Project, value: Place) -> bool {
    let tree = &project.file(value.file).tree;
    let goes_on = |&node: &NodeId| {
        let way = tree.behind(node).map(|(_, way)| way);
        let is_method = || tree.call(node).is_some_and(|call| call.is_method());
        matches!(way, Some(Through::Await | Through::OrLeave)) || is_method()
    };
    let last = tree.around(value.node).take_while(goes_on).last();
    let variable = tree.created_with(last.unwrap_or(value.node));
    variable.is_some_and(|variable| variable.can_change)
}
