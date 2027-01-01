//! What the library files of the user say about a call. That counts after the rule, and before the
//! code of the project and our own library files.

use std::collections::{BTreeSet, HashMap, HashSet};

use zeroday_ast::{CallFact, Concept, Effect, Kind, Passes, Place, Project};

use crate::picked;
use crate::taint::{Argument, Function, Which};

/// What a user described, for one rule.
#[derive(Debug, Default)]
pub struct Yours {
    calls: Vec<Described>,
    /// Which of them can have each last name.
    by_name: HashMap<String, Vec<usize>>,
    /// What all sinks of the rule do. `None` if nobody knows that for one of them.
    about: Option<HashSet<Concept>>,
}

#[derive(Debug)]
struct Described {
    /// Nothing else has this name, because most of what an effect says can hide a bug.
    function: Function,
    effect: Effect,
}

impl Yours {
    pub fn of(project: &Project, about: Option<HashSet<Concept>>) -> Self {
        let mut yours = Yours {
            about,
            ..Yours::default()
        };
        let files = project.libraries().yours().iter();
        for call in files.flat_map(|file| file.described()) {
            let number = yours.calls.len();
            for name in last_names(project, call.name) {
                yours.by_name.entry(name).or_default().push(number);
            }
            yours.calls.push(Described {
                function: picked::trusted(project, call.name),
                effect: call.effect.clone(),
            });
        }
        yours
    }

    /// What can be said about a call, if it is one of those that `fits`.
    pub fn effect(
        &self,
        project: &Project,
        call: Place,
        fits: impl Fn(&Function) -> bool,
    ) -> Option<&Effect> {
        if self.calls.is_empty() {
            return None;
        }
        let file = project.file(call.file);
        let name = file.tree.name_node(call.node);
        // It can have another name here, as in `use billing::charge as pay`.
        let names = file.names.globals(name).iter();
        let lasts = names.filter_map(|name| name.rsplit("::").next());
        let here = file.tree.kind(name).name().map(|name| file.tree.text(name));
        let method = match file.tree.kind(call.node) {
            Kind::MethodCall { method, .. } => Some(file.tree.text(*method)),
            _ => None,
        };
        let lasts: BTreeSet<&str> = lasts.chain(here).chain(method).collect();
        let numbers = lasts.iter().filter_map(|&name| self.by_name.get(name));
        let mut calls = numbers.flatten().map(|&number| &self.calls[number]);
        let call = calls.find(|call| fits(&call.function));
        call.map(|call| &call.effect)
    }

    /// What comes out of a call. `None` if that is not in there.
    pub fn outcome(&self, effect: &Effect) -> Option<Passes> {
        let is_safe = self.about.as_ref().is_some_and(|about| {
            !about.is_empty() && about.iter().all(|one| effect.safe_for.contains(one))
        });
        match is_safe {
            true => Some(Passes::Nothing),
            false => effect.passes,
        }
    }
}

/// Whether the result of a call is safe after the `?` of an address.
pub fn escapes(effect: &Effect) -> bool {
    effect.is(CallFact::Escapes)
}

/// Every argument that one of these calls does something dangerous with, with the concept and the
/// packages whose connections it also can be a method of.
pub fn sinks(
    project: &Project,
    kinds: &HashSet<Concept>,
) -> Vec<(Concept, Argument, &'static [&'static str])> {
    let files = project.libraries().yours().iter();
    let calls = files.flat_map(|file| file.described());
    let does = calls.flat_map(|call| call.effect.does.iter().map(move |does| (call, does)));
    let does = does.filter(|(_, (concept, _))| kinds.contains(concept));
    let sinks = does.map(|(call, &(concept, number))| {
        let argument = Argument {
            function: picked::possible(project, call.name),
            which: Which::Position(number),
        };
        (concept, argument, call.effect.without_a_type)
    });
    sinks.collect()
}

/// What a user says about a call, by the name that it has in there.
pub fn named<'a>(project: &'a Project, name: &str) -> impl Iterator<Item = &'a Effect> {
    let files = project.libraries().yours().iter();
    let calls = files.flat_map(|file| file.described());
    let calls = calls.filter(move |call| call.name == name);
    calls.map(|call| &call.effect)
}

/// Every last name that a call of this function or macro can have. After `pub use db::load as get`,
/// it is called `load` and `get`.
pub fn last_names(project: &Project, name: &str) -> BTreeSet<String> {
    let name = name.strip_suffix('!').unwrap_or(name);
    let last = name.rsplit("::").next().unwrap_or(name);
    let own = project.named(name).into_iter();
    let own = own.filter_map(|at| project.name_of(at));
    own.chain([last]).map(str::to_owned).collect()
}
