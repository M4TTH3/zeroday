//! Finds what an entry in a library file of the user says for nothing, although the project has the
//! call.

use std::collections::HashSet;

use zeroday_ast::{CallFact, Concept, Described, Project};

use crate::library::sounds_like_a_client;
use crate::mistakes::Wrong;

/// What everybody says together, to see what is missing there.
pub struct ForNothing<'a> {
    project: &'a Project,
    /// Everything that some call does.
    done: HashSet<Concept>,
    /// The types with a call that the user describes.
    owners: HashSet<&'static str>,
}

impl<'a> ForNothing<'a> {
    pub fn of(project: &'a Project) -> Self {
        let libraries = project.libraries();
        let yours = || libraries.yours().iter().flat_map(|file| file.described());
        let ours = libraries.entries().iter().map(|entry| &entry.effect);
        let done = ours.chain(yours().map(|call| &call.effect));
        let done = done.flat_map(|effect| effect.does.iter().map(|&(concept, _)| concept));
        let owners = yours().filter_map(|call| call.name.rsplit_once("::"));
        ForNothing {
            project,
            done: done.collect(),
            owners: owners.map(|(owner, _)| owner).collect(),
        }
    }

    /// What is wrong with one entry. `has_arguments` is for a call with something in its brackets,
    /// and `in_code` has the types that the code names.
    pub fn in_entry(
        &self,
        call: &Described,
        has_arguments: bool,
        in_code: &HashSet<String>,
    ) -> Vec<Wrong> {
        let (owner, last) = call.name.rsplit_once("::").unwrap_or(("", call.name));
        let libraries = self.project.libraries();
        let effect = &call.effect;
        let mut wrong = Vec::new();
        // Nobody has the text of a visitor as a client.
        let is_about_itself = effect.does.iter().any(|&(_, number)| number == 0);
        if call.is_method && is_about_itself && has_arguments && sounds_like_a_client(owner) {
            wrong.push(Wrong::ClientItself);
        }
        let is_known = |concept: &Concept| {
            let mut ours = libraries.entries_with(last.trim_end_matches('!'));
            ours.any(|entry| entry.effect.does.iter().any(|(does, _)| does == concept))
        };
        let unknown = effect.does_not.iter().filter(|concept| !is_known(concept));
        wrong.extend(unknown.map(|&concept| Wrong::NotDone(concept)));
        let unknown = effect.safe_for.iter();
        let unknown = unknown.filter(|concept| !self.done.contains(concept));
        wrong.extend(unknown.map(|&concept| Wrong::NobodyDoes(concept)));
        // Nobody reads what a macro gives.
        let is_read = self.project.is_own(call.name) && !call.name.ends_with('!');
        let says_a_type = effect.returns.is_some() || effect.is(CallFact::GivesItself);
        if says_a_type && is_read {
            wrong.push(Wrong::OwnType);
            return wrong;
        }
        let types = call.types_that_matter().into_iter().filter(|ty| {
            !in_code.contains(ty)
                && !self.owners.contains(ty.as_str())
                && !libraries.knows_type(ty)
                && self.project.exactly_named(ty).is_empty()
        });
        wrong.extend(types.map(Wrong::UnknownType));
        wrong
    }
}
