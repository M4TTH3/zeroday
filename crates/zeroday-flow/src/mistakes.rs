//! Finds what does nothing in the library files of the user, or something else than they think.
//! Such an entry looks like good news, because there are fewer results.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{
    CallCode, Concept, Described, Effect, File, FileId, Kind, MacroMeaning, NodeId, Passes, Place,
    Project, is_common, passes_nothing_on,
};

use crate::build::Setting;
use crate::fields::Fields;
use crate::for_nothing::ForNothing;
use crate::graph::{Action, Graph, Value};
use crate::origins::Origins;
use crate::picked;
use crate::shared::SharedTypes;
use crate::site::{is_of_package, may_be};
use crate::taint::{Function, NameFit};
use crate::yours::{YourCall, last_names, names_here};

/// Something in a library file of the user that does not fit to the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Mistake {
    /// The name of the library file.
    pub file: &'static str,
    /// The call or type that it is about.
    pub name: &'static str,
    /// What is wrong with it.
    pub what: Wrong,
}

/// See [`Mistake`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wrong {
    /// Nothing in the project can be this call.
    NoCall,
    /// Nothing in the project has this harmless type.
    NoType,
    /// So many calls may be this one, and none of them is for sure.
    NeverSure(usize),
    /// Several packages have something with this name, and it starts with `crate`.
    SeveralPackages,
    /// No call has an argument with this number.
    NoArgument(usize),
    /// It is described as a method, and only called as a function.
    OnlyFunction,
    /// The other way round.
    OnlyMethod,
    /// It is a macro, and there is no `!` at the end of its name.
    OnlyMacro,
    /// It says that the client itself is dangerous, as with a 0 for the 1 in `client.fetch(url)`.
    ClientItself,
    /// It takes away a danger that zeroday does not see there.
    NotDone(Concept),
    /// It makes something safe for this, and no call in any library file does it.
    NobodyDoes(Concept),
    /// It gives this type, which neither the code nor a library file knows.
    UnknownType(String),
    /// It says the type of something in the project, and zeroday reads that in the code.
    OwnType,
    /// So many uses of this macro have other inputs than the entry says.
    OtherInputs(usize),
    /// This other entry says something else about the same call.
    SaidTwice(&'static str),
}

impl Wrong {
    /// Whether the name already is wrong, so nobody knows if the rest is right.
    fn is_about_the_name(&self) -> bool {
        matches!(
            self,
            Wrong::NoCall | Wrong::SeveralPackages | Wrong::OnlyMacro
        )
    }
}

/// Looks for mistakes in all library files of the user.
pub fn mistakes(project: &Project) -> Vec<Mistake> {
    let files = project.libraries().yours();
    let calls = files.iter().flat_map(|file| {
        let calls = file.described().iter().map(Says::Effect);
        calls.map(|says| Checked::of(project, file.name, says))
    });
    let macros = files.iter().flat_map(|file| {
        let macros = file.macros().iter().map(|one| Says::Code(one));
        macros.map(|says| Checked::of(project, file.name, says))
    });
    let entries: Vec<Checked> = calls.chain(macros).collect();
    let types = files
        .iter()
        .flat_map(|file| file.harmless().map(|ty| (file.name, ty)));
    let types: Vec<_> = types.collect();
    if entries.is_empty() && types.is_empty() {
        return Vec::new();
    }
    let calls = || files.iter().flat_map(|file| file.described());
    let given = calls().flat_map(|call| call.types_that_matter());
    let look = Look {
        project,
        fields: Fields::of(project),
        by_name: by_name(project, &entries),
        entries: &entries,
        types: types
            .iter()
            .map(|&(_, ty)| ty.to_owned())
            .chain(given)
            .collect(),
    };
    let all: Vec<_> = project.files().collect();
    let found = all.par_iter().map(|&(id, file)| look.in_file(id, file));
    let found = found.reduce(Found::default, Found::and);
    let for_nothing = ForNothing::of(project);
    let calls = entries.iter().enumerate().flat_map(|(number, entry)| {
        let nothing = Uses::default();
        let uses = found.uses.get(&number).unwrap_or(&nothing);
        let mut what = entry.mistakes(project, uses);
        match entry.says {
            Says::Effect(call) if !what.iter().any(Wrong::is_about_the_name) => {
                let has_arguments = uses.most_args > Some(1);
                what.extend(for_nothing.in_entry(call, has_arguments, &found.types));
            }
            Says::Effect(_) => {}
            Says::Code(meaning) => what.extend(other_inputs(project, meaning)),
        }
        what.into_iter()
            .map(|what| (entry.file, entry.described.name, what))
    });
    let twice = found.twice.iter().map(|&(one, other)| {
        let (one, other) = (&entries[one], &entries[other]);
        let what = Wrong::SaidTwice(other.described.name);
        (one.file, one.described.name, what)
    });
    let unknown = types
        .iter()
        .filter(|&&(_, ty)| !found.types.contains(ty) && project.exactly_named(ty).is_empty());
    let unknown = unknown.map(|&(file, ty)| {
        let what = match project.is_in_several_packages(ty) {
            true => Wrong::SeveralPackages,
            false => Wrong::NoType,
        };
        (file, ty, what)
    });
    let all = calls.chain(twice).chain(unknown);
    all.map(|(file, name, what)| Mistake { file, name, what })
        .collect()
}

fn other_inputs(project: &Project, meaning: &MacroMeaning) -> Option<Wrong> {
    let uses = project.uses_of_macro(meaning.name.trim_end_matches('!'));
    let others = uses
        .iter()
        .filter(|&&call| !project.has_inputs_of(meaning, call));
    let count = others.count();
    (count > 0).then_some(Wrong::OtherInputs(count))
}

/// Which entries a call with a last name can be.
fn by_name(project: &Project, entries: &[Checked<'_>]) -> HashMap<String, Vec<usize>> {
    let mut all: HashMap<String, Vec<usize>> = HashMap::new();
    for (number, entry) in entries.iter().enumerate() {
        for name in last_names(project, entry.described.name) {
            all.entry(name).or_default().push(number);
        }
    }
    all
}

/// What one entry says.
#[derive(Clone, Copy)]
enum Says<'a> {
    Effect(&'a Described),
    Code(&'a MacroMeaning),
}

impl Says<'_> {
    fn is_same(self, other: Says) -> bool {
        match (self, other) {
            (Says::Effect(one), Says::Effect(other)) => one.effect == other.effect,
            (Says::Code(one), Says::Code(other)) => one.says_the_same(other),
            _ => false,
        }
    }
}

/// One entry, and what it takes to look for its calls.
struct Checked<'a> {
    file: &'static str,
    says: Says<'a>,
    described: YourCall,
    is_method: bool,
    /// Every call that can be this one, also by the end of its name.
    possible: Function,
    /// The package of a library that it is in, if the project can use that.
    package: Option<&'static str>,
}

/// What the project does with one entry.
#[derive(Clone, Debug, Default)]
struct Uses {
    /// How many calls surely are this one.
    sure: usize,
    /// How many may be, and nobody knows that.
    maybe: usize,
    /// How many of these have a type of the package, or at least can have one. What a call does
    /// with an argument also counts for them.
    good: usize,
    /// How many of the sure and good ones are on a value, as in `client.fetch(url)`.
    with_a_dot: usize,
    /// How many of them are not.
    without_a_dot: usize,
    /// The most arguments that one of these has. `None` if somebody passes the function on, because
    /// then nobody counts them.
    most_args: Option<usize>,
    is_passed_on: bool,
    /// How many macros have the name of this function.
    macros: usize,
}

#[derive(Default)]
struct Found {
    uses: HashMap<usize, Uses>,
    /// Two entries that say something else about one call.
    twice: BTreeSet<(usize, usize)>,
    /// The types that the code has, of those that the user names.
    types: HashSet<String>,
}

impl Found {
    fn and(mut self, other: Found) -> Found {
        for (number, more) in other.uses {
            let uses = self.uses.entry(number).or_default();
            uses.sure += more.sure;
            uses.maybe += more.maybe;
            uses.good += more.good;
            uses.with_a_dot += more.with_a_dot;
            uses.without_a_dot += more.without_a_dot;
            uses.most_args = uses.most_args.max(more.most_args);
            uses.is_passed_on |= more.is_passed_on;
            uses.macros += more.macros;
        }
        self.twice.extend(other.twice);
        self.types.extend(other.types);
        self
    }
}

/// How well a call fits to an entry.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    Sure,
    /// It can be this one, and what it does counts.
    Good,
    /// Only the last name is the same.
    OnlyName,
    /// It is a macro with the name of a function.
    Macro,
    No,
}

impl<'a> Checked<'a> {
    fn of(project: &Project, file: &'static str, says: Says<'a>) -> Self {
        let call = &match says {
            Says::Effect(call) => call.clone(),
            // It is looked up like any other call, and it can hide something.
            Says::Code(meaning) => Described {
                name: meaning.name,
                is_method: false,
                effect: passes_nothing_on(),
            },
        };
        let package = call.name.split("::").next();
        let package = package.filter(|&name| name != "crate" && project.can_use(name));
        Checked {
            file,
            says,
            described: YourCall::of(project, call),
            is_method: call.is_method,
            possible: picked::possible(project, call.name),
            package: package.filter(|_| !project.is_own(call.name)),
        }
    }

    fn mistakes(&self, project: &Project, uses: &Uses) -> Vec<Wrong> {
        let effect = &self.described.effect;
        let name = self.described.name;
        // What a call does counts for the good ones too. Everything else has to be sure.
        let counted = match effect.can_hide() {
            true => uses.sure,
            false => uses.sure + uses.good,
        };
        if counted == 0 {
            if project.is_in_several_packages(name) {
                return vec![Wrong::SeveralPackages];
            }
            let is_there = || !project.exactly_named(name).is_empty();
            return match uses.maybe {
                0 if uses.macros > 0 => vec![Wrong::OnlyMacro],
                // A server can call it, for example.
                0 if is_there() => Vec::new(),
                0 => vec![Wrong::NoCall],
                maybe => vec![Wrong::NeverSure(maybe)],
            };
        }
        let mut wrong = Vec::new();
        match (self.is_method, uses.with_a_dot, uses.without_a_dot) {
            (true, 0, 1..) => wrong.push(Wrong::OnlyFunction),
            (false, 1.., 0) => wrong.push(Wrong::OnlyMethod),
            _ => {}
        }
        let most = uses.most_args.filter(|_| !uses.is_passed_on);
        let numbers = arguments(effect).into_iter();
        wrong.extend(
            numbers
                .filter(|&number| most.is_some_and(|most| number >= most))
                .map(Wrong::NoArgument),
        );
        wrong
    }
}

/// Every argument that an effect is about, by number.
fn arguments(effect: &Effect) -> BTreeSet<usize> {
    let mut all: BTreeSet<usize> = effect.does.iter().map(|&(_, number)| number).collect();
    all.extend(&effect.empties);
    all.extend(effect.adds.iter().flat_map(|&(from, to)| [from, to]));
    if let Some(Passes::Only(inputs)) = effect.passes {
        all.extend(inputs.numbers());
    }
    all
}

struct Look<'a> {
    project: &'a Project,
    fields: Fields,
    entries: &'a [Checked<'a>],
    /// Which of them can have each last name.
    by_name: HashMap<String, Vec<usize>>,
    /// All types that the user names.
    types: Vec<String>,
}

/// A call that an entry can be about, by its number.
struct Candidate {
    call: NodeId,
    entry: usize,
    fit: Fit,
}

impl Look<'_> {
    fn in_file(&self, id: FileId, file: &File) -> Found {
        let mut found = Found::default();
        let mut all: Vec<Candidate> = Vec::new();
        for node in file.tree.nodes() {
            match file.tree.kind(node) {
                Kind::NamedType { .. } => self.add_types(file, node, &mut found),
                Kind::Path { .. } => {
                    self.add_types(file, node, &mut found);
                    if is_a_value(file, node) {
                        self.add_calls(id, file, node, &mut all);
                    }
                }
                _ if file.tree.call(node).is_some() => self.add_calls(id, file, node, &mut all),
                _ => {}
            }
        }
        self.follow_values(id, file, &mut all);
        let mut sure: BTreeMap<NodeId, Vec<usize>> = BTreeMap::new();
        for candidate in &all {
            if candidate.fit == Fit::Sure {
                sure.entry(candidate.call)
                    .or_default()
                    .push(candidate.entry);
            }
            let uses = found.uses.entry(candidate.entry).or_default();
            uses.add(file, candidate);
        }
        for entries in sure.values() {
            let says = |number: usize| self.entries[number].says;
            let pairs = entries.iter().zip(entries.iter().skip(1));
            let pairs = pairs.filter(|(one, other)| !says(**one).is_same(says(**other)));
            found.twice.extend(pairs.map(|(one, other)| (*one, *other)));
        }
        found
    }

    fn add_types(&self, file: &File, node: NodeId, found: &mut Found) {
        let names = file.names.with_written(node);
        for name in names.filter(|_| !self.types.is_empty()) {
            let is_it = |ty: &&String| {
                let rest = name.strip_prefix(ty.as_str());
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
            };
            found.types.extend(self.types.iter().filter(is_it).cloned());
        }
    }

    fn add_calls(&self, id: FileId, file: &File, call: NodeId, all: &mut Vec<Candidate>) {
        let place = Place {
            file: id,
            node: call,
        };
        let names = names_here(file, call).into_iter();
        let entries = names.filter_map(|name| self.by_name.get(name)).flatten();
        for &entry in entries.collect::<BTreeSet<_>>() {
            let fit = self.fit(file, place, &self.entries[entry]);
            if fit != Fit::No {
                all.push(Candidate { call, entry, fit });
            }
        }
    }

    /// How well a call fits, without following the value that it is called on.
    fn fit(&self, file: &File, call: Place, entry: &Checked) -> Fit {
        if entry.described.is_named(self.project, call) {
            return Fit::Sure;
        }
        if let Some(picked) = entry.possible.picked() {
            return match picked.has(call) {
                true => Fit::Good,
                false => Fit::No,
            };
        }
        let code = file.tree.call(call.node);
        if code.as_ref().is_some_and(CallCode::is_macro) {
            return match self.project.is_exactly_named(call, entry.described.name) {
                true => Fit::Macro,
                false => Fit::No,
            };
        }
        let can_be = || {
            may_be(self.project, call, &entry.possible)
                || self.project.can_be_of_trait(call, entry.described.name)
        };
        // A module has no methods.
        let owner = entry.described.name.rsplit("::").nth(1);
        let has_methods = owner.is_some_and(|owner| owner.starts_with(char::is_uppercase));
        let Some(CallCode {
            receiver: Some(node),
            name,
            ..
        }) = code
        else {
            return match can_be() {
                true => Fit::Good,
                false => Fit::No,
            };
        };
        let value = Place { node, ..call };
        let is_from_there = |name: &str| {
            let package = entry.package;
            package.is_some_and(|package| is_of_package(name, package))
        };
        match self.project.type_of(value) {
            _ if can_be() => Fit::Good,
            // This is one of the project, or from a package that it does not use.
            _ if entry.package.is_none() || !has_methods => Fit::No,
            Some(ty) => {
                let mut types = ty.with_target();
                match types.any(|ty| ty.parameter().is_some() || is_from_there(&ty.name)) {
                    true => Fit::Good,
                    false => Fit::No,
                }
            }
            None if is_common(name) => Fit::OnlyName,
            None => Fit::Good,
        }
    }

    /// In `let client = billing::Client::new();`, nobody wrote down the type. So this looks where
    /// the values of these calls come from, as the scan does.
    fn follow_values(&self, id: FileId, file: &File, all: &mut [Candidate]) {
        let mut by_function: BTreeMap<NodeId, Vec<&mut Candidate>> = BTreeMap::new();
        let is_unclear = |one: &&mut Candidate| {
            let call = file.tree.call(one.call);
            call.is_some_and(|call| call.is_method()) && one.fit != Fit::Sure
        };
        for candidate in all.iter_mut().filter(is_unclear) {
            let mut around = file.tree.around(candidate.call);
            let function = around.find(|&node| {
                matches!(
                    file.tree.kind(node),
                    Kind::Function { .. } | Kind::Global { .. }
                )
            });
            if let Some(function) = function {
                by_function.entry(function).or_default().push(candidate);
            }
        }
        for (function, candidates) in by_function {
            let place = Place {
                file: id,
                node: function,
            };
            let Some(graph) = self.graph(place) else {
                continue;
            };
            let origins = Origins::new(self.project, &graph, id);
            let first: HashMap<NodeId, Value> = graph.steps().filter_map(first_value).collect();
            for candidate in candidates {
                let call = Place {
                    file: id,
                    node: candidate.call,
                };
                let first = first.get(&candidate.call).copied();
                let described = &self.entries[candidate.entry].described;
                let (owner, _) = described.name.rsplit_once("::").unwrap_or_default();
                let can_be = |first| origins.is_a(first, owner, NameFit::Possible);
                if described.is_surely(&origins, call, first) {
                    candidate.fit = Fit::Sure;
                } else if candidate.fit == Fit::OnlyName && first.is_some_and(can_be) {
                    candidate.fit = Fit::Good;
                }
            }
        }
    }

    fn graph(&self, function: Place) -> Option<Graph> {
        let about = Setting {
            project: self.project,
            fields: &self.fields,
            shared_types: &SharedTypes::default(),
            errors: None,
            through_fields: false,
            given: &HashMap::new(),
            picked: &HashMap::new(),
            compared: &HashSet::new(),
            may_be_source: &|_| false,
        };
        Graph::of(about, &HashSet::new(), function)
    }
}

/// The value before the dot of a call.
fn first_value((_, step): (crate::graph::StepId, &crate::graph::Step)) -> Option<(NodeId, Value)> {
    match &step.action {
        Action::Call(call) => Some((step.node, *call.args.first()?)),
        _ => None,
    }
}

/// Whether a path is the name of a function that somebody passes on, as in `names.map(quote)`.
fn is_a_value(file: &File, path: NodeId) -> bool {
    let around = file.tree.node(path).parent;
    around.is_none_or(|around| file.tree.name_node(around) != path)
}

impl Uses {
    fn add(&mut self, file: &File, candidate: &Candidate) {
        match candidate.fit {
            Fit::Sure => self.sure += 1,
            Fit::Good => {
                self.maybe += 1;
                self.good += 1;
            }
            Fit::OnlyName => self.maybe += 1,
            Fit::Macro => self.macros += 1,
            Fit::No => {}
        }
        if matches!(candidate.fit, Fit::OnlyName | Fit::Macro | Fit::No) {
            return;
        }
        let Some(call) = file.tree.call(candidate.call) else {
            self.is_passed_on = true;
            return;
        };
        match call.receiver {
            Some(_) => self.with_a_dot += 1,
            None => self.without_a_dot += 1,
        }
        let args = call.receiver.iter().chain(call.args).count();
        self.most_args = self.most_args.max(Some(args));
    }
}
