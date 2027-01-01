//! What the library files of the user say about a call. That counts after the rule, and before the
//! code of the project and our own library files.
//!
//! Most of it can hide a bug, and in every rule. So it only counts for a call that surely is the
//! one in the file. What a call does with an argument only adds issues, so there it is enough that it
//! can be that one.

use std::collections::{BTreeSet, HashMap, HashSet};

use zeroday_ast::{
    CallCode, CallFact, Concept, Effect, Entry, File, NodeId, Passes, Place, Project,
};

use crate::foreign;
use crate::graph::Value;
use crate::origins::Origins;
use crate::picked;
use crate::taint::{Argument, Called, Function, NameFit, Which};

/// What a user described, for one rule.
#[derive(Debug, Default)]
pub struct Yours {
    calls: Vec<YourCall>,
    /// Which of them can have each last name.
    by_name: HashMap<String, Vec<usize>>,
    /// What all sinks of the rule do. `None` if nobody knows that for one of them.
    about: Option<HashSet<Concept>>,
}

/// One call in a library file of the user.
#[derive(Debug)]
pub struct YourCall {
    pub name: &'static str,
    pub effect: Effect,
    function: Function,
    /// Whether another method of the project can come first, see [`picked::has_a_rival`].
    has_a_rival: bool,
}

impl YourCall {
    pub fn of(project: &Project, call: &zeroday_ast::Described) -> Self {
        YourCall {
            name: call.name,
            effect: call.effect.clone(),
            function: picked::trusted(project, call.name),
            has_a_rival: picked::has_a_rival(project, call.name),
        }
    }

    /// Whether a call surely is this one, and no other one. `first` is its first argument.
    pub fn is_surely(&self, origins: &Origins, call: Place, first: Option<Value>) -> bool {
        let project = origins.project();
        self.is_named(project, call) || {
            let code = project.file(call.file).tree.call(call.node);
            let Some(CallCode { name, .. }) = code.filter(CallCode::is_method) else {
                return false;
            };
            let (owner, last) = self.name.rsplit_once("::").unwrap_or(("", self.name));
            name == last
                && !self.can_be_another(project, call)
                && project.full_names(call).is_empty()
                && first.is_some_and(|first| origins.is_surely_a(first, owner, last))
        }
    }

    /// The same, if the code says so without following any value.
    pub fn is_named(&self, project: &Project, call: Place) -> bool {
        if let Some(picked) = self.function.picked() {
            return picked.sure.contains(&call);
        }
        let code = project.file(call.file).tree.call(call.node);
        // `billing::quote!(name)` is something else than `billing::quote(name)`.
        if code.is_some_and(|code| code.is_macro()) {
            return false;
        }
        let is_named = project.is_exactly_named(call, self.name);
        if !code.is_some_and(|code| code.is_method()) {
            return is_named;
        }
        let own = self.function.own.as_ref();
        let is_sure_call = || {
            own.is_some_and(|own| own.sure.contains(&call)) && project.full_names(call).is_empty()
        };
        (is_named || is_sure_call()) && !self.can_be_another(project, call)
            || project.is_surely_of_trait(call, self.name)
    }

    /// Whether a method can be one that a trait of the project adds. Rust takes that one first if it
    /// has a `self`, and the one of the type a `&self`.
    fn can_be_another(&self, project: &Project, call: Place) -> bool {
        match self.function.own {
            Some(_) => self.has_a_rival,
            None => foreign::can_be_added(project, call),
        }
    }
}

/// What a user says about the result of a call.
#[derive(Clone, Debug, PartialEq)]
pub struct Gives {
    /// The only arguments in it, by number.
    pub from: Vec<usize>,
    /// Whether it is safe for the rule, also if the call gets the data by itself.
    pub is_safe: bool,
}

/// What the files of the user say about one call. If it is in there under two names, only what both
/// say can hide something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    /// `None` if nobody says what is in the result.
    pub result: Option<Gives>,
    /// What our own files say that it does, but that is not so.
    pub does_not: Vec<Concept>,
    /// The arguments that lose what was in them.
    pub empties: Vec<usize>,
    /// The arguments that end up in another one, and that one.
    pub adds: Vec<(usize, usize)>,
    /// Whether nothing but `adds` gets into any argument.
    pub only_adds: bool,
    /// Whether the result is safe after the `?` of an address.
    pub escapes: bool,
}

impl Said {
    fn of(effect: &Effect, about: Option<&HashSet<Concept>>) -> Self {
        let is_safe = about.is_some_and(|about| {
            !about.is_empty() && about.iter().all(|one| effect.safe_for.contains(one))
        });
        let from = match effect.passes {
            _ if is_safe => Some(Vec::new()),
            Some(Passes::Nothing) => Some(Vec::new()),
            Some(Passes::Only(inputs)) => Some(inputs.numbers().collect()),
            // Users cannot say anything else.
            _ => None,
        };
        Said {
            result: from.map(|from| Gives { from, is_safe }),
            does_not: effect.does_not.clone(),
            empties: effect.empties.clone(),
            adds: effect.adds.clone(),
            only_adds: !effect.adds.is_empty(),
            escapes: effect.is(CallFact::Escapes),
        }
    }

    /// What is so if nobody knows which of the two is right.
    fn or(mut self, other: Said) -> Self {
        let Said {
            result,
            does_not,
            empties,
            adds,
            only_adds,
            escapes,
        } = other;
        self.result = self.result.zip(result).map(|(mut one, other)| {
            one.from.extend(other.from);
            one.from.sort_unstable();
            one.from.dedup();
            one.is_safe &= other.is_safe;
            one
        });
        self.does_not.retain(|one| does_not.contains(one));
        self.empties.retain(|one| empties.contains(one));
        self.adds.extend(adds);
        self.adds.sort_unstable();
        self.adds.dedup();
        self.only_adds &= only_adds;
        self.escapes &= escapes;
        self
    }

    /// Whether it says what is in the result or in the arguments after the call. Then it does not
    /// matter what we think of calls with this last name.
    pub fn is_about_data(&self) -> bool {
        self.result.is_some() || !self.adds.is_empty() || !self.empties.is_empty()
    }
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
            yours.calls.push(YourCall::of(project, call));
        }
        yours
    }

    /// What can be said about a call, if it is surely one of these. `first` is its first argument.
    pub fn about(&self, origins: &Origins, call: Place, first: Option<Value>) -> Option<Said> {
        let is_it = |one: &YourCall| one.is_surely(origins, call, first);
        self.about_each(origins.project(), call, is_it)
    }

    /// The same for code that nobody followed, where the name in the code has to be enough.
    pub fn by_name(&self, project: &Project, call: Place) -> Option<Said> {
        self.about_each(project, call, |one| one.is_named(project, call))
    }

    fn about_each(
        &self,
        project: &Project,
        call: Place,
        is_it: impl Fn(&YourCall) -> bool,
    ) -> Option<Said> {
        if self.calls.is_empty() {
            return None;
        }
        let lasts = names_here(project.file(call.file), call.node);
        let numbers = lasts.iter().filter_map(|&name| self.by_name.get(name));
        let numbers: BTreeSet<usize> = numbers.flatten().copied().collect();
        let calls = numbers.iter().map(|&number| &self.calls[number]);
        let calls = calls.filter(|described| is_it(described));
        let said = calls.map(|described| Said::of(&described.effect, self.about.as_ref()));
        let said = said.reduce(Said::or)?;
        // Another name of this macro can stand for some code, and that says nothing about data.
        Some(match project.has_your_meaning(call) {
            true => said.or(Said::default()),
            false => said,
        })
    }
}

/// The last names of a call, in the code and where it is defined. After `use billing::charge as
/// pay`, it is called `pay` and `charge`.
pub fn names_here(file: &File, call: NodeId) -> BTreeSet<&str> {
    let name = file.tree.name_node(call);
    let names = file.names.with_written(name);
    let lasts = names.filter_map(|name| name.rsplit("::").next());
    lasts.chain(file.tree.last_name(call)).collect()
}

/// An argument that one of these calls does something dangerous with.
pub struct YourSink {
    pub concept: Concept,
    pub argument: Argument,
    /// For a method, its package. Its value often comes out of something else, and then nobody
    /// wrote down the type.
    pub package: Option<&'static str>,
}

/// Every argument that one of these calls does something dangerous with.
pub fn sinks(project: &Project, kinds: &HashSet<Concept>) -> Vec<YourSink> {
    let files = project.libraries().yours().iter();
    let calls = files.flat_map(|file| file.described());
    let does = calls.flat_map(|call| call.effect.does.iter().map(move |does| (call, does)));
    let does = does.filter(|(_, (concept, _))| kinds.contains(concept));
    let sinks = does.map(|(call, &(concept, number))| {
        let package = call.name.split("::").next();
        let package = package.filter(|&name| call.is_method && name != "crate");
        YourSink {
            concept,
            argument: Argument {
                function: picked::possible(project, call.name),
                which: Which::Position(number),
            },
            package: package.filter(|&name| !project.is_own(call.name) && project.can_use(name)),
        }
    });
    sinks.collect()
}

/// What a call does with an argument of it that a rule names as a sink.
#[derive(Debug, Default)]
pub struct Known {
    /// By our own library files. This only needs the end of the name, and any argument.
    pub by_ours: Vec<Concept>,
    /// By those of the user, for this argument.
    pub by_yours: Vec<Concept>,
    /// What surely is so for this argument, and for this call and no other one.
    pub surely: Vec<Concept>,
}

/// What a library file says about a sink that a rule names, such as `reqwest::Client::get`.
pub fn known(
    project: &Project,
    name: &str,
    which: Which,
    is_ours: impl Fn(&Entry) -> bool,
) -> Known {
    let last = name.rsplit("::").next().unwrap_or(name);
    let does_with = |effect: &Effect, is_method: bool| -> Vec<Concept> {
        let position = match which {
            // Nobody knows if this is about all of its arguments.
            Which::All => return Vec::new(),
            Which::Receiver => 0,
            Which::Position(number) => number,
            Which::Number(number) => number + usize::from(is_method),
        };
        let does = effect.does.iter().filter(|(_, number)| *number == position);
        does.map(|&(concept, _)| concept).collect()
    };
    let mut known = Known::default();
    for entry in project
        .libraries()
        .entries_with(last)
        .filter(|one| is_ours(one))
    {
        let does = entry.effect.does.iter();
        known.by_ours.extend(does.map(|&(concept, _)| concept));
        let full = entry.owner.map(|owner| format!("{owner}::{last}"));
        if full.is_some_and(|full| full == name) {
            known
                .surely
                .extend(does_with(&entry.effect, entry.is_method));
        }
    }
    // What a user says about a call that we know only counts for this call. Otherwise the rule would
    // also look for everything else that does this.
    if known.by_ours.is_empty() {
        let files = project.libraries().yours().iter();
        let calls = files.flat_map(|file| file.described());
        for call in calls.filter(|call| call.name == name) {
            let places = project.exactly_named(name);
            let is_method = call.is_method || places.iter().any(|&at| project.is_method(at));
            let does = call.effect.does.iter();
            match which {
                Which::All => known.by_yours.extend(does.map(|&(concept, _)| concept)),
                _ => known.by_yours.extend(does_with(&call.effect, is_method)),
            }
            known.surely.extend(does_with(&call.effect, is_method));
        }
    }
    known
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

/// Whether a call has the whole name of this function.
pub fn has_this_name(project: &Project, call: Place, function: &Function) -> bool {
    match function.called {
        Called::Name(name) => NameFit::Exact.is_named(project, call, name),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use zeroday_ast::{
        Concept, Effect, READ_FILE, RUN_SQL, SEND_REQUEST, adds, does, does_not, empties,
        passes_nothing_on, passes_on, safe_for, safe_in_url_query,
    };

    use super::{Gives, Said};

    fn said(effect: &Effect) -> Said {
        Said::of(effect, Some(&HashSet::from([RUN_SQL])))
    }

    fn gives(from: &[usize], is_safe: bool) -> Option<Gives> {
        let from = from.to_vec();
        Some(Gives { from, is_safe })
    }

    #[test]
    fn a_text_is_safe_if_it_is_for_all_that_the_rule_is_about() {
        let both = safe_for(RUN_SQL).and(safe_for(READ_FILE));
        let about = |concepts: &[Concept], effect: &Effect| {
            let about: HashSet<Concept> = concepts.iter().copied().collect();
            Said::of(effect, Some(&about)).result
        };
        assert_eq!(about(&[RUN_SQL], &safe_for(RUN_SQL)), gives(&[], true));
        assert_eq!(about(&[RUN_SQL, READ_FILE], &safe_for(RUN_SQL)), None);
        assert_eq!(about(&[RUN_SQL, READ_FILE], &both), gives(&[], true));
        // Nobody knows what the rule is about.
        assert_eq!(about(&[], &both), None);
        assert_eq!(Said::of(&both, None).result, None);
        let other = passes_on(1).and(safe_for(READ_FILE));
        assert_eq!(about(&[RUN_SQL], &other), gives(&[1], false));
    }

    #[test]
    fn only_what_both_say_hides_something() {
        let or = |one: Effect, other: Effect| {
            let both = said(&one).or(said(&other));
            assert_eq!(both, said(&other).or(said(&one)));
            both
        };
        let result = |one, other| or(one, other).result;
        assert_eq!(result(passes_on(2), passes_on(0)), gives(&[0, 2], false));
        assert_eq!(
            result(passes_nothing_on(), passes_on(1)),
            gives(&[1], false)
        );
        assert_eq!(
            result(safe_for(RUN_SQL), passes_nothing_on()),
            gives(&[], false)
        );
        assert_eq!(result(passes_nothing_on(), empties(0)), None);
        let both = or(
            does_not(READ_FILE).and(does_not(SEND_REQUEST)),
            does_not(READ_FILE),
        );
        assert_eq!(both.does_not, [READ_FILE]);
        assert_eq!(or(empties(0).and(empties(1)), empties(1)).empties, [1]);
        assert!(!or(safe_in_url_query(), passes_on(0)).escapes);
        // Something may be added if only one of them says so.
        let both = or(adds(1).to(0), adds(2).to(0));
        assert_eq!((both.adds, both.only_adds), (vec![(1, 0), (2, 0)], true));
        let both = or(adds(1).to(0), passes_on(0));
        assert_eq!((both.adds, both.only_adds), (vec![(1, 0)], false));
    }

    #[test]
    fn what_a_call_does_says_nothing_about_the_data() {
        assert!(!said(&does(RUN_SQL, 0)).is_about_data());
        assert!(!said(&does_not(RUN_SQL).and(safe_for(READ_FILE))).is_about_data());
        for effect in [passes_on(0), empties(0), adds(1).to(0), safe_for(RUN_SQL)] {
            assert!(said(&effect).is_about_data(), "{effect:?}");
        }
    }
}
