//! All library files of a scan, put together so that a question about a name is fast. The engine
//! asks thousands of them for each file.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::pattern::{Pattern, last_of};
use super::results::{Results, types_in};
use super::{Described, Effect, Entry, Language, Library, MacroMeaning, RUN_SQL};
use crate::facts::{CallFact, PackageFact, TypeFact};
use crate::framework::{Endpoint, Framework, Visitors};
use crate::project::{Place, Project};
use crate::steps::Difference;

/// All library files of a scan. A name such as `get` means something else in each language, so each
/// one has an index of its own.
#[derive(Debug, Default)]
pub struct Libraries {
    pub(super) rust: Index,
    /// See [`Libraries::with_yours`].
    yours: Vec<Library>,
    /// See [`Library::harmless_types`].
    your_harmless_types: HashSet<&'static str>,
    /// The types that come out of calls, which count before ours.
    pub(super) your_results: Results,
    /// The same by the last name of the call, for `--strict`.
    your_guesses: HashMap<&'static str, Vec<Guess>>,
    /// The methods of the user that say what type comes out, by their last name.
    your_methods: HashMap<&'static str, Vec<YourMethod>>,
}

/// A method of a library that says what type comes out.
#[derive(Debug)]
pub struct YourMethod {
    /// Its type or trait.
    pub owner: &'static str,
    /// See [`gives_itself`](super::gives_itself).
    pub gives_itself: bool,
}

/// The types that may come out of a call, because a user says so.
#[derive(Debug)]
pub struct Guess {
    /// The full name of the call, with a `!` for a macro.
    pub call: &'static str,
    pub types: Vec<String>,
}

/// What our own library files say about one language.
#[derive(Debug, Default)]
pub(super) struct Index {
    entries: Vec<Entry>,
    /// The entries with each last name.
    by_name: HashMap<&'static str, Vec<usize>>,
    /// The names that mean the same everywhere.
    named: HashMap<&'static str, Named>,
    /// What macros do, whatever library they are from. The names have no `!`.
    macros: HashMap<&'static str, Effect>,
    /// The same for what they stand for, see [`Facts::macro_anywhere`](super::Facts).
    meanings: HashMap<&'static str, (Arc<MacroMeaning>, Option<Difference>)>,
    /// By the owner, and then by the last name.
    calls: HashMap<&'static str, HashMap<&'static str, Effect>>,
    /// The same for owners such as `diesel::..`, by the last name.
    calls_in: HashMap<&'static str, Vec<(Pattern, Effect)>>,
    types: Types,
    /// The types that each field or method opens, by their last names.
    insides: HashMap<&'static str, Vec<&'static str>>,
    packages: HashMap<&'static str, Vec<PackageFact>>,
    /// Those with a `*` at the end, without it.
    package_starts: Vec<(&'static str, PackageFact)>,
    databases: Vec<&'static str>,
    frameworks: Vec<&'static dyn Framework>,
    /// The types that come out of calls.
    pub(super) results: Results,
    /// For every name that nobody knows.
    unknown: Effect,
}

/// What everything with one name does.
#[derive(Debug, Default)]
struct Named {
    always: Effect,
    /// With so many arguments. This also has all that is always so.
    with: Vec<(usize, Effect)>,
}

/// What we know about types, by each way to write their names. See [`Library`].
#[derive(Debug, Default)]
struct Types {
    by_last: HashMap<&'static str, Vec<TypeFact>>,
    by_full: HashMap<&'static str, Vec<TypeFact>>,
    /// Names such as `kube::..::Api`, by the last part.
    by_pattern: HashMap<&'static str, Vec<(Pattern, TypeFact)>>,
    /// Names such as `*HashMap`, without the `*`.
    by_end: Vec<(&'static str, TypeFact)>,
}

impl Types {
    fn add(&mut self, name: &'static str, fact: TypeFact) {
        if let Some(end) = name.strip_prefix('*') {
            self.by_end.push((end, fact));
        } else if let Some(pattern) = Pattern::new(name) {
            let others = self.by_pattern.entry(last_of(name)).or_default();
            others.push((pattern, fact));
        } else if name.contains("::") {
            self.by_full.entry(name).or_default().push(fact);
        } else {
            self.by_last.entry(name).or_default().push(fact);
        }
    }

    /// Whether we know something about this type.
    fn has(&self, name: &str) -> bool {
        let last = last_of(name);
        let patterns = [last, ".."].into_iter();
        let mut patterns = patterns
            .filter_map(|last| self.by_pattern.get(last))
            .flatten();
        self.by_last.contains_key(last)
            || self.by_full.contains_key(name)
            || patterns.any(|(pattern, _)| pattern.fits(name))
            || self.by_end.iter().any(|&(end, _)| last.ends_with(end))
    }

    fn is(&self, name: &str, fact: TypeFact) -> bool {
        let has = |facts: Option<&Vec<TypeFact>>| facts.is_some_and(|all| all.contains(&fact));
        let last = last_of(name);
        // With a `..` at its end, it is for everything in there.
        let patterns = [last, ".."].into_iter();
        let mut patterns = patterns
            .filter_map(|last| self.by_pattern.get(last))
            .flatten();
        has(self.by_last.get(last))
            || has(self.by_full.get(name))
            || patterns.any(|(pattern, other)| *other == fact && pattern.fits(name))
            || self
                .by_end
                .iter()
                .any(|&(end, other)| other == fact && last.ends_with(end))
    }
}

/// The `hash::sha` in `hash::sha::Sha256`, for a module that is not like the rest of its package.
fn module_of(name: &str) -> Option<&str> {
    let (package, rest) = name.split_once("::")?;
    let module = rest.split("::").next()?;
    name.get(..package.len() + 2 + module.len())
}

impl Index {
    fn of(files: Vec<Library>) -> Self {
        let mut all = Index::default();
        for file in files {
            if let Some(problem) = file.wrong_name() {
                panic!("{problem}");
            }
            all.results.add_names(&file);
            all.entries.extend(file.entries);
            for (meaning, seen) in file.macros_anywhere {
                let name = meaning.name.trim_end_matches('!');
                all.meanings.insert(name, (meaning, seen));
            }
            all.entries.extend(file.calls.iter().map(Described::entry));
            for (name, fact) in file.types {
                all.types.add(name, fact);
            }
            for (ty, way) in file.insides {
                all.insides.entry(way).or_default().push(ty);
            }
            all.frameworks.extend(file.frameworks);
            for (name, about) in file.packages {
                match name.strip_suffix('*') {
                    Some(start) => all.package_starts.push((start, about)),
                    None => all.packages.entry(name).or_default().push(about),
                }
            }
        }
        let entries = std::mem::take(&mut all.entries);
        // Whoever asks with a number also wants to know what is so for every number, so that has to
        // be there first.
        let (always, with): (Vec<_>, Vec<_>) = entries.iter().partition(|one| one.inputs.is_none());
        for entry in always.into_iter().chain(with) {
            let owner = entry.owner.unwrap_or("..");
            if let Some(what) = entry.effect.unread_in_ours(entry.is_method) {
                panic!(
                    "zeroday does not read {what} in its own library files yet, so {owner}::{} \
                     would do nothing",
                    entry.name
                );
            }
            all.effect_for(entry).join(&entry.effect);
        }
        for (number, entry) in entries.iter().enumerate() {
            all.by_name.entry(entry.name).or_default().push(number);
            all.results.add(entry);
            if entry.effect.does.iter().any(|(does, _)| *does == RUN_SQL) {
                all.databases.extend(&entry.effect.without_a_type);
            }
        }
        all.entries = entries;
        all.databases.sort_unstable();
        all.databases.dedup();
        all
    }

    /// Whether something in here is about this type, by its full name.
    pub(super) fn has_type(&self, name: &str) -> bool {
        let mut patterns = self.calls_in.values().flatten();
        self.calls.contains_key(name)
            || self.types.has(name)
            || patterns.any(|(pattern, _)| pattern.fits(name))
    }

    /// The place for what an entry says.
    fn effect_for(&mut self, entry: &Entry) -> &mut Effect {
        let name = entry.name;
        match (entry.owner, entry.inputs) {
            (None, None) if let Some(name) = name.strip_suffix('!') => {
                self.macros.entry(name).or_default()
            }
            (None, None) => &mut self.named.entry(name).or_default().always,
            (None, Some(inputs)) => {
                let Named { always, with } = self.named.entry(name).or_default();
                let known = with.iter().position(|(other, _)| *other == inputs);
                let at = known.unwrap_or_else(|| {
                    with.push((inputs, always.clone()));
                    with.len() - 1
                });
                &mut with[at].1
            }
            (Some(owner), _) => match Pattern::new(owner) {
                Some(pattern) => {
                    let own = self.calls_in.entry(name).or_default();
                    own.push((pattern, Effect::default()));
                    let last = own.len() - 1;
                    &mut own[last].1
                }
                None => {
                    let owner = self.calls.entry(owner).or_default();
                    owner.entry(name).or_default()
                }
            },
        }
    }
}

impl Libraries {
    /// Puts library files of our own together.
    ///
    /// # Panics
    ///
    /// If one says something that the engine only reads in the files of a user.
    pub fn new(files: impl IntoIterator<Item = Library>) -> Self {
        let mut rust = Vec::new();
        for file in files {
            match file.language {
                Language::Rust => rust.push(file),
            }
        }
        Libraries {
            rust: Index::of(rust),
            ..Libraries::default()
        }
    }

    /// Nothing but Rust itself.
    pub fn none() -> Self {
        Self::default()
    }

    /// Adds the files of a user. They are a layer of their own, which counts before all that we know.
    ///
    /// Fails if two of them describe the same call, because nobody knows which one counts, if one has
    /// a name that nothing can have, or if nobody can read the type that a call gives.
    pub fn with_yours(mut self, files: Vec<Library>) -> Result<Self, String> {
        if let Some(problem) = files.iter().find_map(Library::wrong_name) {
            return Err(problem);
        }
        let mut known = HashMap::new();
        for file in &files {
            file.calls
                .iter()
                .for_each(|call| self.your_results.add(&call.entry()));
            let calls = file.calls.iter().map(|call| (call.name, false));
            let macros = file.macros.iter().map(|meaning| (meaning.name, true));
            for (name, is_meaning) in calls.chain(macros) {
                let Some((other, had_meaning)) = known.insert(name, (file.name, is_meaning)) else {
                    continue;
                };
                let what = match other == file.name {
                    true => format!("the library file {other} describes {name} twice"),
                    false => format!(
                        "the library files {other} and {} both describe {name}",
                        file.name
                    ),
                };
                return Err(match is_meaning || had_meaning {
                    // The code says everything about it.
                    true => format!("{what}. Only one of them can count, so remove the other"),
                    false => format!(
                        "{what}. Write all of it in one place, and connect the parts with `and`"
                    ),
                });
            }
        }
        if let Some(problem) = self.your_results.problems().first() {
            return Err(problem.clone());
        }
        for call in files.iter().flat_map(|file| &file.calls) {
            let entry = call.entry();
            let gives_itself = entry.effect.is(CallFact::GivesItself);
            if let (true, Some(owner)) = (entry.is_method, entry.owner)
                && (gives_itself || entry.effect.returns.is_some())
            {
                let methods = self.your_methods.entry(entry.name).or_default();
                methods.push(YourMethod {
                    owner,
                    gives_itself,
                });
            }
            let Some(text) = entry.effect.may_return else {
                continue;
            };
            let guesses = self.your_guesses.entry(entry.name).or_default();
            guesses.push(Guess {
                call: call.name,
                types: types_in(text, entry.owner),
            });
        }
        let harmless = files.iter().flat_map(Library::harmless);
        self.your_harmless_types = harmless.collect();
        self.yours = files;
        Ok(self)
    }

    /// The files of the user.
    pub fn yours(&self) -> &[Library] {
        &self.yours
    }

    /// Whether the user says that a type of a library is harmless, by its full name.
    pub fn is_harmless_for_you(&self, name: &str) -> bool {
        self.your_harmless_types.contains(name)
    }

    /// The methods with this name for which the user says what type comes out.
    pub fn your_methods(&self, name: &str) -> &[YourMethod] {
        self.your_methods.get(name).map_or(&[], Vec::as_slice)
    }

    /// What may come out of the calls with this last name, in a scan with `--strict`. This must not
    /// hide anything.
    pub fn guesses(&self, name: &str) -> &[Guess] {
        self.your_guesses.get(name).map_or(&[], Vec::as_slice)
    }

    /// Every call that somebody described.
    pub fn entries(&self) -> &[Entry] {
        &self.rust.entries
    }

    /// Those with this last name.
    pub fn entries_with(&self, name: &str) -> impl Iterator<Item = &Entry> {
        let numbers = self.rust.by_name.get(name).into_iter().flatten();
        numbers.map(|&number| &self.rust.entries[number])
    }

    /// What a call does by its last name, whatever type or module has it.
    pub fn named(&self, name: &str) -> &Effect {
        let known = self.rust.named.get(name);
        known.map_or(&self.rust.unknown, |named| &named.always)
    }

    /// The same for a call with so many arguments. The value before the dot is one of them.
    pub fn named_with(&self, name: &str, inputs: usize) -> &Effect {
        let Some(named) = self.rust.named.get(name) else {
            return &self.rust.unknown;
        };
        let with = named.with.iter().find(|(other, _)| *other == inputs);
        with.map_or(&named.always, |(_, effect)| effect)
    }

    /// What a macro does by its last name, whatever library it is from. The name has no `!`.
    pub fn of_macro(&self, name: &str) -> &Effect {
        self.rust.macros.get(name).unwrap_or(&self.rust.unknown)
    }

    /// The code that a macro with this last name stands for. Only whoever sees the [`Difference`]
    /// reads it like that, if there is one. For all others, the macro is a call.
    pub fn meaning_of(&self, name: &str) -> Option<(&MacroMeaning, Option<Difference>)> {
        let (meaning, seen) = self.rust.meanings.get(name)?;
        Some((meaning, *seen))
    }

    /// Everything that somebody said about one function or method, by its full name.
    pub fn of_call(&self, name: &str) -> impl Iterator<Item = &Effect> {
        let (owner, name) = name.rsplit_once("::").unwrap_or(("", name));
        self.of_method(owner, name)
    }

    /// The same, by the full name of its type or module and its own name.
    pub fn of_method(&self, owner: &str, name: &str) -> impl Iterator<Item = &Effect> {
        // `std` also gives out everything of these.
        let rest = ["core::", "alloc::"]
            .iter()
            .find_map(|one| owner.strip_prefix(one));
        let of_std = rest.map(|rest| format!("std::{rest}"));
        let exact = self.rust.calls.get(of_std.as_deref().unwrap_or(owner));
        let exact = exact.and_then(|owner| owner.get(name));
        let others = self.rust.calls_in.get(name).into_iter().flatten();
        let others = others.filter(move |(pattern, _)| pattern.fits(owner));
        exact.into_iter().chain(others.map(|(_, effect)| effect))
    }

    /// Whether this is so for one function or method, by its full name.
    pub fn call_is(&self, name: &str, fact: CallFact) -> bool {
        self.of_call(name).any(|effect| effect.is(fact))
    }

    /// Whether this is so for a type or module, by its full name or only the last part of it.
    pub fn type_is(&self, name: &str, fact: TypeFact) -> bool {
        self.rust.types.is(name, fact)
    }

    /// The full names of the types for which this is so.
    pub fn types_that(&self, fact: TypeFact) -> impl Iterator<Item = &'static str> {
        let all = self.rust.types.by_full.iter();
        let all = all.filter(move |(_, facts)| facts.contains(&fact));
        all.map(|(&name, _)| name)
    }

    /// The types that a field or method opens, such as `load` for an `ArcSwap`, by their last
    /// names. `None` if there are none.
    pub fn opened_by(&self, way: &str) -> Option<&[&'static str]> {
        self.rust.insides.get(way).map(Vec::as_slice)
    }

    /// Whether this is so for the package that something is from, by its full name.
    pub fn package_is(&self, name: &str, about: PackageFact) -> bool {
        let has = |name: &str| {
            let all = self.rust.packages.get(name);
            all.is_some_and(|all| all.contains(&about))
        };
        let package = name.split("::").next().unwrap_or(name);
        let mut starts = self.rust.package_starts.iter();
        has(package)
            || module_of(name).is_some_and(has)
            || starts.any(|&(start, other)| other == about && package.starts_with(start))
    }

    /// What the names of packages for databases have in them, see
    /// [`Effect::also_without_a_type`].
    pub fn databases(&self) -> &[&'static str] {
        &self.rust.databases
    }
}

/// What all web frameworks say together.
impl Framework for Libraries {
    fn visitors(&self, project: &Project, is_about_paths: bool) -> Visitors {
        let mut all = Visitors::default();
        for framework in &self.rust.frameworks {
            let more = framework.visitors(project, is_about_paths);
            all.inputs.extend(more.inputs);
            all.types.extend(more.types);
            all.lent_types.extend(more.lent_types);
        }
        all
    }

    fn answers_requests(&self, project: &Project, function: Place) -> bool {
        let mut all = self.rust.frameworks.iter();
        all.any(|one| one.answers_requests(project, function))
    }

    fn takes_a_handler(&self, project: &Project, call: Place) -> bool {
        let mut all = self.rust.frameworks.iter();
        all.any(|one| one.takes_a_handler(project, call))
    }

    fn only_answers(&self, project: &Project, function: Place, number: usize) -> bool {
        let mut all = self.rust.frameworks.iter();
        all.any(|one| one.only_answers(project, function, number))
    }

    fn endpoints(&self, project: &Project) -> Vec<Endpoint> {
        let all = self.rust.frameworks.iter();
        let mut all: Vec<Endpoint> = all.flat_map(|one| one.endpoints(project)).collect();
        // Each of them only sorts its own.
        all.sort_by_key(|endpoint| endpoint.at);
        all
    }

    fn is_behind(&self, project: &Project, layer: Place, wanted: &str) -> bool {
        let mut all = self.rust.frameworks.iter();
        all.any(|one| one.is_behind(project, layer, wanted))
    }

    fn has_input(&self, project: &Project, function: Place, wanted: &str) -> bool {
        let mut all = self.rust.frameworks.iter();
        all.any(|one| one.has_input(project, function, wanted))
    }
}
