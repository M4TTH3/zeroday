//! What each call in a function means for one rule.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use rayon::prelude::*;
use zeroday_ast::{
    CallFact, Concept, Entry, File, FileId, Framework, Guess, InMap, Kind, LIST, NodeId, OfResult,
    Passes, Place, Project, READ_FILE, SEND_REQUEST, Span, Type, TypeFact, Visitors, WRITE_FILE,
    fits_end, is_common, macro_name,
};

use crate::clients::Clients;
use crate::fields::{Fields, Path, makes_a_value};
use crate::filled::Filled;
use crate::fixed;
use crate::foreign;
use crate::graph::{self, About, Action, Call, Change, Graph, Needed, StepId, Value, Var};
use crate::lent::is_lent_to_write;
use crate::letters::{Filter, Letters};
use crate::library;
use crate::origins::{MadeBy, MadeFrom, Origins, Through};
use crate::outgoing::{self, Outgoing};
use crate::route::Trail;
use crate::shared::SharedTypes;
use crate::taint::{Argument, Called, Clean, Function, NameFit, Origin, Speed, Taint, Which};
use crate::yours::{self, Gives, Said, Yours};

/// Finds what a rule named.
pub struct Matcher<'a> {
    pub taint: &'a Taint,
    /// Dangerous functions, by the last part of their name.
    sinks: HashMap<Cow<'a, str>, Vec<Danger>>,
    /// The dangerous code that the rule found by itself.
    picked_sinks: Vec<Argument>,
    /// The macros that a library file of the user calls dangerous.
    your_macros: Vec<Argument>,
    /// What the library files of the user say.
    yours: Yours,
    /// The code whose value a rule asks for. Its value needs a step of its own, and two if
    /// it is a source and also a sink.
    pub picked: HashMap<Place, bool>,
    /// Every `a == b` and `a != b` that a rule trusts.
    pub compared: HashSet<Place>,
    /// Where a function returns with an error, as with a `?`, if a sink is about all that it
    /// gives. `None` if the rule does not follow errors.
    pub errors: Option<HashSet<Place>>,
    /// Whether a sink is about where a request goes.
    is_about_urls: bool,
    /// The same, if not only a library file of the user says so. Only then, all that we know to
    /// escape a text counts. An entry of a user that says what a call does only adds issues.
    surely_about_urls: bool,
    /// Whether every sink is a path.
    is_about_paths: bool,
    /// Whether visitors can send files. See [`library::gets_uploads`].
    has_uploads: bool,
    /// Whether numbers are safe.
    pub numbers_are_clean: bool,
    /// The project's own macros that pass one of their arguments to a sink.
    dangerous_macros: HashSet<&'a str>,
    /// The project's own functions that share their name with a well known one,
    /// but can give back something else.
    lookalikes: HashSet<&'a str>,
    visitors: Visitors,
    /// What the project's own types get from a request. `None` until we know.
    made: Option<HashMap<Place, Made>>,
    /// What other functions put into the fields of an input.
    pub filled: Filled,
    pub shared_types: SharedTypes,
    pub fields: Fields,
    clients: Clients<'a>,
    /// Whether the project uses a database.
    has_database: bool,
    outgoing: Outgoing,
}

/// The parts of a value that come from a request, and how they got there.
pub type Made = Vec<(Path, Trail)>;

/// Which part of an input is untrusted.
pub enum Untrusted<'a> {
    All,
    Parts(&'a [(Path, Trail)]),
    /// The same if another function put it there.
    Fields(Vec<(Path, Trail)>),
}

/// A dangerous function.
#[derive(Clone)]
struct Danger {
    /// The type or module, for one that we know from a library.
    owner: Option<&'static str>,
    /// What it does, if a library file says so.
    concept: Option<Concept>,
    argument: Argument,
    /// Whether it can also be a method of a value. In `request.headers_ref().get(name)`, the
    /// `get` is of something else than in `http::Request::get(address)`.
    after_a_dot: bool,
    /// The packages in the project that use the type, if its methods are also
    /// dangerous on a value of an unknown type.
    used_by: Vec<&'static str>,
    /// Whether only a library file of the user says so.
    is_yours: bool,
}

/// A dangerous argument of a call.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found {
    which: Which,
    /// Whether only a library file of the user says so.
    is_yours: bool,
}

impl Danger {
    /// Whether only our own library files say so, and the user says that it is wrong.
    fn is_excluded(&self, said: Option<&Said>) -> bool {
        let without = said.map_or(&[][..], |said| &said.does_not);
        self.owner.is_some() && self.concept.is_some_and(|does| without.contains(&does))
    }

    /// Whether one of these names is for a method of its package, if a user wrote it.
    fn is_in_its_package(&self, last: &str, names: &[String]) -> bool {
        self.is_yours
            && names.iter().any(|name| {
                let owner = name.rsplit_once("::").filter(|(_, method)| *method == last);
                let owner = owner.map_or("", |(owner, _)| owner);
                let last = owner.rsplit("::").next().unwrap_or(owner);
                last.starts_with(char::is_uppercase)
                    && self
                        .used_by
                        .iter()
                        .any(|package| is_of_package(owner, package))
            })
    }

    fn found(&self) -> Found {
        Found {
            which: self.argument.which,
            is_yours: self.is_yours,
        }
    }
}

/// What a rule calls dangerous, with everything that does the same.
struct Sinks<'a> {
    /// Functions, by the last part of their name.
    by_name: HashMap<Cow<'a, str>, Vec<Danger>>,
    /// The code that the rule found by itself.
    picked: Vec<Argument>,
    /// The macros in the library files of the user.
    your_macros: Vec<Argument>,
    /// What they do.
    kinds: HashSet<Concept>,
    /// The same without what only a library file of the user says.
    known_to_us: HashSet<Concept>,
    /// Whether every one is a path that we know.
    is_about_paths: bool,
    /// What exactly these arguments of these calls do. `None` if nobody knows that for one of them.
    about: Option<HashSet<Concept>>,
}

impl<'a> Sinks<'a> {
    fn of(project: &'a Project, taint: &'a Taint) -> Self {
        let mut by_name: HashMap<Cow<'a, str>, Vec<Danger>> = HashMap::new();
        let mut kinds: HashSet<Concept> = taint.concepts.iter().copied().collect();
        let is_path = |concept: Concept| matches!(concept, READ_FILE | WRITE_FILE);
        let mut known_to_us = kinds.clone();
        let mut is_about_paths = kinds.iter().all(|&kind| is_path(kind));
        let mut about = Some(kinds.clone());
        let mut picked = Vec::new();
        let mut your_macros = Vec::new();
        for sink in &taint.sinks {
            let (name, is_method) = match sink.function.called {
                Called::Name(name) => (name, false),
                Called::Method(name) => (name, true),
                _ => {
                    picked.push(sink.clone());
                    (is_about_paths, about) = (false, None);
                    continue;
                }
            };
            let last = name.rsplit("::").next().unwrap_or(name);
            let mut lasts = BTreeSet::from([last]);
            if sink.function.own.is_some() {
                // After `pub use db::load as get`, it is called `load`.
                let own = project.named(name).into_iter();
                lasts.extend(own.filter_map(|at| project.name_of(at)));
            }
            for last in lasts {
                by_name.entry(last.into()).or_default().push(Danger {
                    owner: None,
                    concept: None,
                    argument: sink.clone(),
                    after_a_dot: true,
                    used_by: Vec::new(),
                    is_yours: false,
                });
            }
            let does = match is_method {
                true => yours::Known::default(),
                false => yours::known(project, name, sink.which, |known| {
                    let is_it = |owner| fits_end(&format!("{owner}::{last}"), name);
                    known.owner.is_some_and(is_it)
                }),
            };
            // That hides something, so what a user says is not enough.
            is_about_paths &= does.by_ours.iter().any(|&one| is_path(one));
            about = about.filter(|_| !does.surely.is_empty());
            about
                .iter_mut()
                .for_each(|about| about.extend(&does.surely));
            known_to_us.extend(&does.by_ours);
            kinds.extend(does.by_ours.into_iter().chain(does.by_yours));
        }
        // The rule names a concept, but only means those like a function.
        let wanted = match taint.no_library_sinks {
            true => taint.concepts.iter().copied().collect(),
            false => kinds.clone(),
        };
        add_dangers(project, &wanted, &mut by_name);
        for sink in yours::sinks(project, &wanted) {
            let yours::YourSink {
                concept,
                argument,
                package,
            } = sink;
            if argument.function.picked().is_some() {
                your_macros.push(argument);
                continue;
            }
            for last in yours::last_names(project, &argument.function.label()) {
                by_name.entry(last.into()).or_default().push(Danger {
                    owner: None,
                    concept: Some(concept),
                    argument: argument.clone(),
                    after_a_dot: true,
                    used_by: package.into_iter().collect(),
                    is_yours: true,
                });
            }
        }
        Sinks {
            by_name,
            picked,
            your_macros,
            kinds,
            known_to_us,
            is_about_paths,
            about,
        }
    }
}

impl<'a> Matcher<'a> {
    pub fn new(project: &'a Project, taint: &'a Taint) -> Self {
        let Sinks {
            by_name: sinks,
            picked: picked_sinks,
            your_macros,
            kinds,
            known_to_us,
            is_about_paths,
            about,
        } = Sinks::of(project, taint);
        let mut matcher = Matcher {
            taint,
            sinks,
            picked_sinks,
            your_macros,
            yours: Yours::of(project, about),
            picked: picked_values(project, taint),
            compared: compared(project, taint),
            errors: taint.through_errors.then(|| {
                let picked = taint.sinks.iter().filter_map(|sink| sink.function.picked());
                picked.flat_map(|picked| &picked.errors).copied().collect()
            }),
            is_about_urls: kinds.contains(&SEND_REQUEST),
            surely_about_urls: known_to_us.contains(&SEND_REQUEST),
            is_about_paths,
            has_uploads: gets_uploads(project),
            numbers_are_clean: taint.cleaners.iter().any(|c| c.0 == Clean::Numbers),
            dangerous_macros: HashSet::new(),
            has_database: {
                let mut databases = project.libraries().databases().iter();
                databases.any(|name| is_mentioned(project, name))
            },
            lookalikes: lookalikes(project),
            shared_types: SharedTypes::of(project),
            fields: Fields::of(project),
            clients: Clients::of(project, taint),
            outgoing: Outgoing::default(),
            visitors: match taint.sources.iter().any(|s| s.0 == Origin::WebRequest) {
                true => visitors_of(project, is_about_paths),
                false => Visitors::default(),
            },
            made: None,
            filled: Filled::default(),
        };
        matcher.dangerous_macros = matcher.find_macros(project);
        matcher
    }

    /// The methods that make one of the project's own types from a request.
    pub fn makers(&self) -> HashSet<Place> {
        self.visitors.makers().collect()
    }

    /// Says what comes out of each of [`Matcher::makers`]. Everything can come out of those
    /// that are not in there. Before this, their types are no source.
    pub fn set_made(&mut self, made: HashMap<Place, Made>) {
        self.made = Some(made);
    }

    /// Looks into each `macro_rules` for a sink that gets something like `$x` or a
    /// variable, and for other macros that lead to one.
    fn find_macros(&self, project: &'a Project) -> HashSet<&'a str> {
        let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut todo = Vec::new();
        for (name, places) in project.all_macros() {
            for &Place { file, node } in places {
                let code = project.file(file);
                let tree = &code.tree;
                let has_input = |&arg: &NodeId| {
                    tree.text(tree.node(arg).span).contains('$')
                        || tree.inside(arg).any(|id| code.names.variable(id).is_some())
                };
                for id in tree.inside(node) {
                    let at = Place { file, node: id };
                    let is_picked = || self.picked_dangers(at).next().is_some();
                    match tree.kind(id) {
                        Kind::Macro { path, args } if args.iter().any(has_input) => {
                            if is_picked() {
                                todo.push(name);
                            }
                            let used = tree.kind(*path).name().map(|name| tree.text(name));
                            users
                                .entry(used.unwrap_or_default())
                                .or_default()
                                .push(name);
                        }
                        Kind::Call { args, .. } | Kind::MethodCall { args, .. } => {
                            // Nobody followed the values here yet, so a method is only known by
                            // its type.
                            let said = self.yours.by_name(project, at);
                            let dangers = self.dangers_by_name(project, at, said.as_ref());
                            let dangers = dangers.into_iter().map(|found| found.which);
                            let picked = self.picked_dangers(at).map(|(_, found)| found.which);
                            let dangers = dangers.chain(picked);
                            let dangers = dangers.chain(self.guessed_dangers(project, at));
                            let mut dangers = dangers.map(|danger| match danger {
                                Which::Number(number) => args.get(number).is_some_and(has_input),
                                Which::All => args.iter().any(has_input),
                                Which::Receiver => has_input(&id),
                                Which::Position(number) => match tree.kind(id) {
                                    Kind::MethodCall { .. } if number == 0 => has_input(&id),
                                    Kind::MethodCall { .. } => {
                                        args.get(number - 1).is_some_and(has_input)
                                    }
                                    _ => args.get(number).is_some_and(has_input),
                                },
                            });
                            if dangers.any(|is_it| is_it) {
                                todo.push(name);
                            }
                        }
                        // `$page.html = $text`
                        Kind::Assign { value, .. } if has_input(value) && is_picked() => {
                            todo.push(name);
                        }
                        // The `$text` in `Page { html: $text }`
                        _ if has_input(&id) && is_picked() => todo.push(name),
                        _ => {}
                    }
                }
            }
        }
        let mut found = HashSet::new();
        while let Some(name) = todo.pop() {
            if found.insert(name) {
                todo.extend(users.get(name).into_iter().flatten());
            }
        }
        found
    }

    /// The dangerous arguments of `$db.run(..)` in a macro, if that can be a method of the
    /// project. Nobody knows the type of an input.
    fn guessed_dangers(&self, project: &Project, call: Place) -> Vec<Which> {
        let tree = &project.file(call.file).tree;
        let Kind::MethodCall { method, .. } = tree.kind(call.node) else {
            return Vec::new();
        };
        let sinks = self.sinks.get(tree.text(*method)).into_iter().flatten();
        let own = sinks.filter(|sink| sink.owner.is_none() && sink.argument.function.own.is_some());
        match foreign::can_be_own(project, call) {
            true => own.map(|sink| sink.argument.which).collect(),
            false => Vec::new(),
        }
    }

    /// The dangerous arguments of a function or a call, by its full name. `said` is what the library
    /// files of the user say about it.
    fn dangers_by_name(&self, project: &Project, call: Place, said: Option<&Said>) -> Vec<Found> {
        let file = project.file(call.file);
        // It can have another name here, as in `use sqlx::query as run`.
        let names = file.names.globals(file.tree.name_node(call.node));
        let lasts = names.iter().filter_map(|name| name.rsplit("::").next());
        let method = match file.tree.kind(call.node) {
            Kind::MethodCall { method, .. } => Some(file.tree.text(*method)),
            _ => None,
        };
        let lasts = lasts.chain(method);
        let mut found = Vec::new();
        for last in lasts.collect::<BTreeSet<_>>() {
            let dangers = self.sinks.get(last).into_iter().flatten();
            for danger in dangers.filter(|danger| !danger.is_excluded(said)) {
                let is_it = match danger.owner {
                    Some(owner) => {
                        let full = format!("{owner}::{last}");
                        // Without an import that we can see, `File::open` is all
                        // there is.
                        let is_part = |name: &str| name.contains("::") && fits_end(&full, name);
                        // Not your own `crate::trash::delete`. We can look into that one.
                        let is_own = |name: &str| name != full && !project.defined(name).is_empty();
                        names
                            .iter()
                            .any(|name| fits_end(name, &full) && !is_own(name) || is_part(name))
                    }
                    // `billing::Client::fetch` can be the `fetch` of a trait.
                    None if danger.is_in_its_package(last, names) => true,
                    // If another entry has exactly this name, an `acme::billing::pay` is no
                    // `billing::pay`.
                    None if danger.is_yours && said.is_some() => {
                        yours::has_this_name(project, call, &danger.argument.function)
                    }
                    None => may_be(project, call, &danger.argument.function),
                };
                if is_it {
                    found.push(danger.found());
                    // `Connection::execute(db, text)` has the connection first.
                    if danger.owner.is_some()
                        && danger.after_a_dot
                        && danger.argument.which == Which::Number(0)
                    {
                        found.push(Found {
                            which: Which::Number(1),
                            ..danger.found()
                        });
                    }
                }
            }
        }
        found
    }

    /// Whether a function or closure input holds untrusted data.
    pub fn is_source(&self, project: &Project, param: Place) -> bool {
        self.untrusted_by_itself(project, param).is_some()
            || self.filled.is_in(project, &self.fields, param)
    }

    /// Which part of a function or closure input is untrusted.
    pub fn untrusted(&self, project: &Project, param: Place) -> Option<Untrusted<'_>> {
        let by_itself = self.untrusted_by_itself(project, param);
        by_itself.or_else(|| {
            let fields = self.filled.of_input(project, &self.fields, param);
            fields.map(Untrusted::Fields)
        })
    }

    /// What is in the fields of the value that a server gives for a type, as in
    /// `depot.obtain::<App>()`.
    pub fn given_by_type(&self, project: &Project, call: Place) -> Option<Vec<(Path, Trail)>> {
        if self.filled.is_empty() {
            return None;
        }
        let tree = &project.file(call.file).tree;
        let Kind::MethodCall {
            method,
            args,
            types,
            ..
        } = tree.kind(call.node)
        else {
            return None;
        };
        let is_it = args.is_empty() && project.effect_of(tree.text(*method)).is(CallFact::ByType);
        match types[..] {
            [node] if is_it => {
                let ty = Place { node, ..call };
                self.filled.of_input(project, &self.fields, ty)
            }
            _ => None,
        }
    }

    fn untrusted_by_itself(&self, project: &Project, param: Place) -> Option<Untrusted<'_>> {
        let file = project.file(param.file);
        if self.visitors.inputs.contains(&param) || self.is_picked_source(param) {
            return Some(Untrusted::All);
        }
        let Kind::Param { ty: Some(ty), .. } = *file.tree.kind(param.node) else {
            return None;
        };
        // `is_other` is for what cannot be a request, whatever its name is.
        let is_source = |name: &String, is_other: bool| {
            self.taint.sources.iter().any(|source| match source.0 {
                Origin::WebRequest => {
                    !is_other && library::is_from_a_visitor(project.libraries(), name)
                }
                Origin::InputOfType(ty) => project.name_ends_with(name, ty),
                _ => false,
            })
        };
        // It can also be in another type, such as `Option<Query<Params>>` or
        // `impl Into<Query<Params>>`.
        let mut seen = HashSet::new();
        // Each with whether it is in something like `Extension<..>`, which the server fills in.
        // That is no request, but a rule can ask for the type in it.
        let mut todo = vec![(Place { node: ty, ..param }, false)];
        let name = file.tree.text(file.tree.node(ty).span);
        let Some(bounds) = file.tree.bounds(ty, name) else {
            return Some(Untrusted::All);
        };
        let bounds = bounds.into_iter();
        todo.extend(bounds.map(|node| (Place { node, ..param }, false)));
        let is_owned = file.tree.is_owned(param.node);
        while let Some((place, is_from_the_server)) = todo.pop() {
            if !seen.insert((place, is_from_the_server)) {
                continue;
            }
            let file = project.file(place.file);
            // A function that gets a request is no request.
            if let Kind::Other {
                name: "function_type",
                ..
            } = file.tree.kind(place.node)
            {
                continue;
            }
            let names = file.names.globals(place.node);
            if self.outgoing.has(project, place, param) {
                continue;
            }
            // After `use std::path::*`, nobody says which `Path` this is. The one of a
            // web framework always has a type in it.
            let is_bare = matches!(file.tree.kind(place.node), Kind::NamedType { types, .. } if types.is_empty());
            let is_file = |name: &String| is_bare && name == "Path";
            let is_other = |name: &String| is_from_the_server || is_file(name);
            if names.iter().any(|name| is_source(name, is_other(name))) {
                return Some(Untrusted::All);
            }
            let mut makers = names.iter().filter(|_| !is_from_the_server);
            if let Some(maker) = makers.find_map(|name| self.visitors.maker(name, is_owned)) {
                let made = self.made.as_ref();
                match (made, maker.and_then(|maker| made?.get(&maker))) {
                    // The callers of a helper know what they give it.
                    _ if self.outgoing.is_only_called(project, param) => {}
                    (_, Some(parts)) if !parts.is_empty() => {
                        return Some(Untrusted::Parts(parts));
                    }
                    (Some(_), None) => return Some(Untrusted::All),
                    _ => {}
                }
            }
            for &alias in names.iter().flat_map(|name| project.defined(name)) {
                if let Kind::TypeAlias { ty, .. } = project.file(alias.file).tree.kind(alias.node) {
                    todo.push((Place { node: *ty, ..alias }, is_from_the_server));
                }
            }
            let is_own = names.iter().any(|name| project.is_own(name));
            let last = file.tree.kind(place.node).name();
            let last = last.map_or("", |name| file.tree.text(name));
            if !is_own && project.type_is(last, TypeFact::NoRequest) {
                continue;
            }
            let is_from_the_server =
                is_from_the_server || !is_own && project.type_is(last, TypeFact::OfServer);
            file.tree.each_child(place.node, &mut |node| {
                todo.push((Place { node, ..place }, is_from_the_server));
            });
        }
        None
    }

    /// Whether a type cannot hold any text that does harm, such as a number.
    pub fn is_harmless(&self, project: &Project, ty: &Type) -> bool {
        library::is_harmless(project, ty, self.is_about_urls, self.taint.through_errors)
    }

    /// Whether a call gives untrusted data. Does not check where the value comes
    /// from that a method is called on.
    pub fn may_be_source(&self, project: &Project, call: Place) -> bool {
        let tree = &project.file(call.file).tree;
        self.source_functions()
            .any(|function| match (tree.kind(call.node), &function.called) {
                // The type can depend on how the value was made.
                (Kind::MethodCall { method, .. }, Called::Name(name)) => {
                    name.rsplit("::").next() == Some(tree.text(*method))
                        || may_be(project, call, function)
                }
                _ => may_be(project, call, function),
            })
    }

    /// What `T::fetch(..)` can be in the library files of the user, and that `T`.
    fn dangers_of_parameters<'m>(
        &'m self,
        project: &'m Project,
        call: Place,
    ) -> impl Iterator<Item = (&'m str, &'m Danger)> {
        let file = project.file(call.file);
        let names = file.names.globals(file.tree.name_node(call.node)).iter();
        let found = names.filter_map(|name| {
            let (parameter, method) = name.strip_prefix('<')?.split_once(">::")?;
            Some((parameter, self.sinks.get(method)?))
        });
        found.flat_map(|(parameter, dangers)| {
            let dangers = dangers.iter().filter(|danger| danger.is_yours);
            dangers.map(move |danger| (parameter, danger))
        })
    }

    /// Whether this can be a sink, or a function that is one. Does not check what a method
    /// is called on.
    pub fn may_be_sink(&self, project: &Project, code: Place) -> bool {
        let tree = &project.file(code.file).tree;
        let by_name = match tree.kind(code.node) {
            Kind::MethodCall { method, .. } => {
                let name = tree.text(*method);
                let mut sinks = self.sinks.get(name).into_iter().flatten();
                sinks.any(|sink| sink.after_a_dot)
            }
            Kind::Macro { .. } => {
                let name = tree.kind(tree.name_node(code.node)).name();
                name.is_some_and(|name| self.dangerous_macros.contains(tree.text(name)))
            }
            Kind::Call { .. } | Kind::Path { .. } => {
                !self.sinks.is_empty()
                    && (!self.dangers_by_name(project, code, None).is_empty()
                        || self.dangers_of_parameters(project, code).next().is_some())
            }
            _ => false,
        };
        let has_value = |sink: &Argument| {
            let picked = sink.function.picked();
            picked.is_some_and(|picked| picked.has_value(project, code))
        };
        by_name
            || self.picked_dangers(code).next().is_some()
            || self.picked.contains_key(&code) && self.taint.sinks.iter().any(has_value)
    }

    /// Whether the rule found this code by itself, and says that it is untrusted.
    pub fn is_picked_source(&self, code: Place) -> bool {
        let mut picked = self.source_functions().filter_map(Function::picked);
        picked.any(|picked| picked.has(code))
    }

    /// The sinks for a call that the rule found by itself. Does not check where the value
    /// comes from that a method is called on.
    fn picked_dangers(&self, code: Place) -> impl Iterator<Item = (&Argument, Found)> {
        let ours = self.picked_sinks.iter().map(|sink| (sink, false));
        let sinks = ours.chain(self.your_macros.iter().map(|sink| (sink, true)));
        let sinks = sinks.filter(move |(sink, _)| {
            let picked = sink.function.picked();
            picked.is_some_and(|picked| picked.has(code))
        });
        sinks.map(|(sink, is_yours)| {
            let which = sink.which;
            (sink, Found { which, is_yours })
        })
    }

    fn source_functions(&self) -> impl Iterator<Item = &Function> {
        let sources = self.taint.sources.iter();
        sources.filter_map(|source| match &source.0 {
            Origin::Function(function) => Some(function),
            _ => None,
        })
    }
}

/// What web frameworks fill in, without the types that hold no text from the visitor, such as a
/// connection to the database.
fn visitors_of(project: &Project, is_about_paths: bool) -> Visitors {
    let mut visitors = project.libraries().visitors(project, is_about_paths);
    for types in [&mut visitors.types, &mut visitors.lent_types] {
        types.retain(|name, _| {
            let ty = Type::new(name.as_str(), Vec::new());
            !library::is_harmless(project, &ty, true, false)
        });
    }
    visitors
}

/// The project's own functions that share their name with a well known one, if
/// that one does not give back all of its arguments and ours can give back text.
fn lookalikes(project: &Project) -> HashSet<&str> {
    let files: Vec<_> = project.files().collect();
    let found = files.par_iter().flat_map_iter(|&(id, file)| {
        let functions = file.names.definitions().iter();
        functions.filter_map(move |&node| {
            let Kind::Function { name, result, .. } = file.tree.kind(node) else {
                return None;
            };
            let name = file.tree.text(*name);
            let place = Place {
                file: id,
                node: (*result)?,
            };
            let is_known =
                library::passes(project.libraries(), name).is_some_and(|all| all != Passes::All);
            let gives_text = || {
                let ty = project.type_of(place);
                ty.is_none_or(|ty| !library::is_harmless(project, &ty, true, false))
            };
            (is_known && gives_text()).then_some(name)
        })
    });
    found.collect()
}

/// Whether a full name is for something in a package. After `use billing::*;`, a `Client` can be.
pub fn is_of_package(name: &str, package: &str) -> bool {
    name.strip_prefix(package)
        .is_some_and(|rest| rest.starts_with("::"))
}

/// Whether some file has this word in it.
fn is_mentioned(project: &Project, word: &str) -> bool {
    let files: Vec<_> = project.files().collect();
    let files = files.par_iter();
    files.any(|(_, file)| file.tree.source().contains(word))
}

/// Adds every call of a library that does one of these things.
fn add_dangers<'a>(
    project: &'a Project,
    kinds: &HashSet<Concept>,
    sinks: &mut HashMap<Cow<'a, str>, Vec<Danger>>,
) {
    // `Page::open` can be of any package, but not of one that nobody uses.
    let mut packages: HashMap<&str, bool> = HashMap::from([("std", true)]);
    let mut is_used = |owner: &'static str| {
        let package = owner.split("::").next().unwrap_or(owner);
        // Some libraries pass on others, as in `sea_orm::sqlx::query`.
        let is_there =
            || project.can_use(package) || is_mentioned(project, &format!("{package}::"));
        *packages.entry(package).or_insert_with(is_there)
    };
    let mut mentioned: HashMap<&str, bool> = HashMap::new();
    for known in project.libraries().entries() {
        let Entry {
            owner: Some(owner),
            name,
            is_method,
            effect,
            ..
        } = known
        else {
            continue;
        };
        let does = effect.does.iter();
        let does = does.filter(|(concept, _)| kinds.contains(concept));
        let mut does = does.peekable();
        if does.peek().is_none() {
            continue;
        }
        let used_by = effect.without_a_type.iter().copied();
        let used_by = used_by.filter(|name| {
            let is_it = || is_mentioned(project, name);
            *mentioned.entry(name).or_insert_with(is_it)
        });
        let used_by: Vec<&str> = used_by.collect();
        if used_by.is_empty() && !is_used(owner) {
            continue;
        }
        for &(concept, argument) in does {
            let call = crate::taint::call(name);
            sinks.entry(Cow::Borrowed(name)).or_default().push(Danger {
                owner: Some(owner),
                concept: Some(concept),
                // A rule does not count the value before the dot.
                argument: match argument.checked_sub(usize::from(*is_method)) {
                    Some(number) => call.arg(number),
                    None => call.receiver(),
                },
                after_a_dot: *is_method || effect.after_a_dot,
                used_by: used_by.clone(),
                is_yours: false,
            });
        }
    }
}

/// Whether some file that is no test gets files from visitors.
fn gets_uploads(project: &Project) -> bool {
    let files: Vec<_> = project.files().collect();
    files.par_iter().any(|(_, file)| {
        library::gets_uploads(file.tree.source()) && !file.is_only_a_test(file.tree.root())
    })
}

/// Whether this is `a == b` or `a != b`.
fn is_comparison(project: &Project, place: Place) -> bool {
    let tree = &project.file(place.file).tree;
    match tree.kind(place.node) {
        Kind::Binary { op, .. } => matches!(tree.text(*op), "==" | "!="),
        _ => false,
    }
}

/// See [`Outcome::no_checks`](crate::Outcome::no_checks).
pub fn no_checks(project: &Project, taint: &Taint) -> Vec<(&'static str, String, Vec<Place>)> {
    let settings = [
        ("trusted_check", &taint.checks),
        ("trusted_check_of_part", &taint.part_checks),
    ];
    let checks = settings.into_iter().flat_map(|(setting, checks)| {
        let functions = checks.iter().map(|check| &check.function);
        functions.map(move |function| (setting, function))
    });
    let found = checks.filter_map(|(setting, function)| {
        let picked = function.picked()?;
        let places = picked.sure.iter().chain(&picked.maybe).copied();
        let mut places: Vec<Place> = places
            .filter(|&place| is_plain_value(project, place) && !is_comparison(project, place))
            .collect();
        places.sort_unstable();
        (!places.is_empty()).then(|| (setting, function.label(), places))
    });
    found.collect()
}

/// Whether this code is only a value, and no function or call.
fn is_plain_value(project: &Project, place: Place) -> bool {
    let file = project.file(place.file);
    match file.tree.kind(place.node) {
        // `list.map(run)` calls it, and a constant is a value.
        Kind::Path { .. } => {
            file.names.variable(place.node).is_some()
                || project.calls().named_targets(project, place).is_empty()
        }
        Kind::Param { .. } => false,
        code => !graph::runs(code),
    }
}

/// See [`Matcher::compared`].
fn compared(project: &Project, taint: &Taint) -> HashSet<Place> {
    let checks = taint.checks.iter().chain(&taint.part_checks);
    let picked = checks.filter_map(|check| check.function.picked());
    let picked = picked.flat_map(|picked| picked.sure.iter().chain(&picked.maybe));
    let picked = picked.copied();
    picked
        .filter(|&place| is_comparison(project, place))
        .collect()
}

/// See [`Matcher::picked`].
fn picked_values(project: &Project, taint: &Taint) -> HashMap<Place, bool> {
    let mut roles: HashMap<Place, HashSet<&str>> = HashMap::new();
    for (setting, function) in taint.functions() {
        let Some(picked) = function.picked() else {
            continue;
        };
        let plain = picked.sure.iter().chain(&picked.maybe);
        let plain = plain.filter(|&&place| is_plain_value(project, place));
        for &place in plain.chain(&picked.results) {
            roles.entry(place).or_default().insert(setting);
        }
    }
    let is_both = |roles: HashSet<&str>| roles.contains("source") && roles.contains("sink");
    let all = roles.into_iter();
    all.map(|(place, roles)| (place, is_both(roles))).collect()
}

/// Whether a call can be one of a function, without looking at [`Function::after`].
pub fn may_be(project: &Project, call: Place, function: &Function) -> bool {
    has_name(project, call, function) || function.own.as_ref().is_some_and(|own| own.has(call))
}

/// Whether the name of a call fits.
fn has_name(project: &Project, call: Place, function: &Function) -> bool {
    let tree = &project.file(call.file).tree;
    match (tree.kind(call.node), &function.called) {
        (_, Called::Picked(picked)) => picked.has(call),
        (Kind::MethodCall { method, .. }, Called::Method(name)) => tree.text(*method) == *name,
        (Kind::MethodCall { .. } | Kind::Call { .. } | Kind::Path { .. }, Called::Name(name)) => {
            function.fit.is_named(project, call, name)
        }
        _ => false,
    }
}

/// What can come out of a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Untrusted data.
    Source,
    /// Data from some of its arguments, by number.
    Only(Vec<usize>),
    /// See the summaries of these functions, by number.
    Own(Vec<usize>),
    /// The same, but the result has every argument in any case. For
    /// `String::from(x)`, that is your own `impl From<Row> for String`, because it
    /// can also be the one of the standard library.
    Maybe(Vec<usize>),
    /// We know the library.
    Library(Passes),
    /// The same for a method of a map.
    InMap(InMap),
    /// Data from every argument, but that is a guess.
    Guess,
}

/// A function that is an argument, as in `list.map(run)`.
#[derive(Clone, Debug)]
pub struct PassedFunction {
    pub node: NodeId,
    /// Which argument it is, by number.
    pub number: usize,
    pub is_sink: bool,
    pub outputs: Vec<Output>,
    /// See [`Site::only_gives`].
    pub only_gives: Option<Gives>,
    /// The only inputs that get the other arguments, by number, as `State(app)` in
    /// `from_fn_with_state(app, guard)`. Each says whether it gets all of `app`, and not only a
    /// part of it. `None` if any input can get them.
    pub gets: Option<HashMap<usize, bool>>,
    /// For `Row` in `names.map(Row)`, the place of what it gets in the result.
    pub place: Option<Path>,
    /// Whether it only answers the requests of a server, as in `read(load)` with a
    /// `fn read<H>(run: H) -> MethodRouter { get(run) }`. Then nobody here gets what it gives.
    pub only_answers: bool,
}

/// What the first argument of a call is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    /// What a method belongs to, as in `x.save(a)`, or in `Store::save(x, a)` with your own
    /// `Store`.
    Receiver,
    /// One like the others.
    Normal,
    /// It can be both, because a `#[cfg]` chooses between two functions.
    Both,
}

/// An argument that is safe after some answer of a call.
#[derive(Clone, Copy, Debug)]
pub struct Checked {
    pub number: usize,
    /// The answer. That is a yes, but not for `a.ne(&b)`.
    pub answer: bool,
    /// Whether it is about all of the `file` in `file.owner`.
    pub is_part: bool,
}

impl Checked {
    fn all(number: usize) -> Self {
        Checked {
            number,
            answer: true,
            is_part: false,
        }
    }
}

/// One call in a function.
#[derive(Clone, Debug, Default)]
pub struct Site {
    pub outputs: Vec<Output>,
    /// What is in the result, if a user says so. Then `outputs` only says what else the call does,
    /// such as what gets into other arguments.
    pub only_gives: Option<Gives>,
    /// The dangerous arguments, by number.
    pub sinks: Vec<usize>,
    /// The arguments that it says are safe.
    pub checked: Vec<Checked>,
    /// The answer that says that all characters of its first argument are harmless.
    pub lets_through: Option<bool>,
    pub passed: Vec<PassedFunction>,
    /// Whether what comes out has the same fields as what goes in, as in
    /// `pair.clone()`.
    pub keeps_fields: bool,
    /// For `Pair(a, b)` of your own and `a.zip(b)`, the place of each argument in the result.
    pub places: Vec<Path>,
    /// Whether it is worth a stop on a route. `x.to_string()` is not.
    pub is_shown: bool,
    /// The arguments that come as `&mut x`, by number.
    pub borrowed: HashSet<usize>,
    /// Whether what reaches a sink here does not come out again. So
    /// `db.execute(db.prepare(text))` is one bug, and not two. The same goes for the files in
    /// `read_dir(path)`.
    pub keeps_commands: bool,
    /// The arguments that stay as they are, by number, such as the `db` in
    /// `db.execute(text)`.
    pub kept: Vec<usize>,
    /// Whether we only know the name of the function, and not whose it is.
    pub is_unsure: bool,
    /// The arguments that a library only uses for its answer, by number, such as the `client` in
    /// `lib::load(&client)`. Only if a rule goes
    /// [`through_fields`](crate::Taint::through_fields).
    pub asked: Vec<usize>,
    /// The arguments that lose what was in them, by number, such as the `text` in
    /// `text.clear()`.
    pub emptied: Vec<usize>,
    /// The arguments that end up in another one, and that one, if a user says so.
    pub adds: Vec<(usize, usize)>,
    /// Whether the user also says that no argument gets anything but those in `adds`.
    pub only_adds: bool,
}

impl Site {
    /// Whether nobody gets what the functions in `passed` give back, as in
    /// `Router::new().fallback(load)`.
    pub fn drops_answers(&self) -> bool {
        if let Some(gives) = &self.only_gives {
            return gives.from.is_empty();
        }
        let is_dropped = |output: &Output| {
            matches!(
                output,
                Output::Library(Passes::Nothing | Passes::First | Passes::FirstAndLast)
            )
        };
        !self.outputs.is_empty() && self.outputs.iter().all(is_dropped)
    }
}

/// Looks at the calls of one function.
pub struct Sites<'a> {
    pub project: &'a Project,
    pub matcher: &'a Matcher<'a>,
    pub graph: &'a Graph,
    pub file_id: FileId,
    /// The project's own functions that each call can go to, by number.
    pub targets: &'a HashMap<NodeId, Vec<usize>>,
    origins: Origins<'a>,
    /// See [`Sites::all_changed`].
    changed: OnceCell<HashSet<Var>>,
    /// See [`Sites::bounds_of`].
    bounds: RefCell<HashMap<String, Rc<Option<Vec<String>>>>>,
    /// See [`Sites::all`].
    all: OnceCell<HashMap<StepId, Site>>,
    /// See [`Sites::asks_for_a_key`].
    asks_for_a_key: OnceCell<bool>,
    /// See [`Graph::needed`].
    needed: OnceCell<Needed>,
}

impl<'a> Sites<'a> {
    pub fn new(
        project: &'a Project,
        matcher: &'a Matcher<'a>,
        graph: &'a Graph,
        file_id: FileId,
        targets: &'a HashMap<NodeId, Vec<usize>>,
    ) -> Self {
        Sites {
            project,
            matcher,
            graph,
            file_id,
            targets,
            origins: Origins::new(project, graph, file_id),
            changed: OnceCell::new(),
            bounds: RefCell::default(),
            all: OnceCell::new(),
            asks_for_a_key: OnceCell::new(),
            needed: OnceCell::new(),
        }
    }

    /// Whether something was left out, because there was too much.
    pub fn is_cut(&self) -> bool {
        self.graph.is_cut || self.origins.is_cut()
    }

    pub fn file(&self) -> &'a File {
        self.project.file(self.file_id)
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.file_id,
            node,
        }
    }

    /// The type of some code, if it is written down.
    pub fn type_of(&self, node: NodeId) -> Option<Rc<Type>> {
        self.origins.type_of(node)
    }

    /// The parts of an untrusted input that can hold text. In `Json<User>`, that can be the
    /// `name` of the user, but not the `age`. If we cannot tell, it is all of it.
    ///
    /// Without this, `page.age` is only a number while we know the type of `page`.
    pub fn untrusted_parts(&self, param: NodeId) -> Vec<Path> {
        let found = self.parts_with_text(param);
        found.unwrap_or_else(|| vec![Path::WHOLE])
    }

    fn parts_with_text(&self, param: NodeId) -> Option<Vec<Path>> {
        let project = self.project;
        let ty = self
            .type_of(param)
            .filter(|_| self.matcher.numbers_are_clean)?;
        // `Json<User>` and `Option<User>` have the same fields as a `User` for us.
        let mut ty = &*ty;
        while !project.is_own(&ty.name) {
            let [inner] = &ty.args[..] else {
                return None;
            };
            ty = inner;
        }
        let [place] = project.defined(&ty.name)[..] else {
            return None;
        };
        let tree = &project.file(place.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
            return None;
        };
        let mut all = Vec::new();
        for &node in parts {
            let Kind::FieldDef { name, .. } = *tree.kind(node) else {
                return None;
            };
            let at = self.matcher.fields.fixed_part(&ty.name, tree.text(name?))?;
            let ty = project.type_of(Place { node, ..place });
            let is_harmless = |ty: &Type| self.matcher.is_harmless(project, ty);
            if !ty.is_some_and(|ty| is_harmless(&ty)) {
                all.push(at);
            }
        }
        (all.len() < parts.len()).then_some(all)
    }

    /// Whether a value has one of the project's own types. Those can change what `*x` or
    /// `x.to_string()` is.
    pub fn is_of_own_type(&self, node: NodeId) -> bool {
        let ty = self.type_of(node);
        ty.is_some_and(|ty| {
            let mut all = ty.with_target();
            all.any(|ty| self.project.is_own(&ty.name))
        })
    }

    /// The characters that do no harm, if the rule says so.
    pub fn letters(&self) -> Option<Letters<'a>> {
        let others = self.matcher.taint.safe_letters.as_deref()?;
        Some(Letters {
            project: self.project,
            others,
        })
    }

    /// Whether a call gives the same value in another form, as `name.as_str()` does.
    pub fn is_a_view(&self, call: NodeId) -> bool {
        let name = self.name(call);
        let is_other = match *self.file().tree.kind(call) {
            Kind::MethodCall { receiver, .. } => name != "clone" && self.is_of_own_type(receiver),
            _ => false,
        };
        self.project.effect_of(name).is(CallFact::View)
            && !is_other
            && self.own_functions(call).is_empty()
            && !foreign::can_be_added(self.project, self.place(call))
    }

    /// The inputs of this function that can be functions, by number. That is
    /// something like `impl Fn(u8)`, `Box<dyn Fn(u8)>`, or a type parameter. Also says
    /// whether it is one function for sure, and not several, or one that gives another.
    pub fn inputs_to_call(&self) -> BTreeMap<u32, bool> {
        let tree = &self.file().tree;
        let steps = self.graph.steps().map(|(_, step)| step);
        let inputs = steps.filter_map(|step| match (&step.action, tree.kind(step.node)) {
            (&Action::Input(_, number), &Kind::Param { ty: Some(ty), .. }) => Some((number, ty)),
            _ => None,
        });
        let callable = inputs.filter(|&(_, ty)| {
            tree.inside(ty).any(|id| match tree.kind(id) {
                Kind::Other { name, .. } => *name == "function_type",
                _ => self.is_type_parameter(id),
            })
        });
        callable
            .map(|(number, ty)| (number as u32, self.is_one_function(ty)))
            .collect()
    }

    /// Whether a function with inputs has no result, as in `fn each(f: impl Fn(u8)) { .. }`.
    pub fn gives_nothing(&self) -> bool {
        let tree = &self.file().tree;
        let mut steps = self.graph.steps().map(|(_, step)| step);
        let input = steps.find(|step| matches!(step.action, Action::Input(..)));
        input.is_some_and(|input| {
            let mut around = tree.around(input.node).map(|id| tree.kind(id));
            let function = around.find(|kind| matches!(kind, Kind::Function { .. }));
            matches!(function, Some(Kind::Function { result: None, .. }))
        })
    }

    /// Whether a type is a `T` that whoever calls the function chooses.
    fn is_type_parameter(&self, ty: NodeId) -> bool {
        let tree = &self.file().tree;
        let Kind::NamedType { segments, .. } = tree.kind(ty) else {
            return false;
        };
        let [name] = segments[..] else {
            return false;
        };
        let mut around = tree.around(ty);
        around.any(|id| {
            let names = tree.generics(id).iter();
            names
                .into_iter()
                .any(|&own| tree.text(own) == tree.text(name))
        })
    }

    /// Whether a type is one function, such as `impl Fn(u8)`, `&mut F` with `F: FnMut(u8)`
    /// or `Box<dyn Fn(u8)>`, and that does not give another function.
    fn is_one_function(&self, ty: NodeId) -> bool {
        const FUNCTIONS: [&str; 4] = ["Fn(", "FnMut(", "FnOnce(", "fn("];

        let file = self.file();
        let text = |file: &'a File, id: NodeId| file.tree.text(file.tree.node(id).span);
        let mut name = text(file, ty);
        let before = ["&", "mut ", "Box<", "(", "impl ", "dyn "];
        while let Some(rest) = before.iter().find_map(|start| name.strip_prefix(start)) {
            name = rest.trim_start();
        }
        let parameter = name.trim_end_matches(['>', ')']);
        let is_alias_of_one = |full_name: &String| {
            let mut places = self.project.defined(full_name).iter();
            places.any(|at| {
                let file = self.project.file(at.file);
                let is_alias = matches!(file.tree.kind(at.node), Kind::TypeAlias { .. });
                is_alias && FUNCTIONS.iter().any(|f| text(file, at.node).contains(f))
            })
        };
        // If a function gives a `T`, nobody here can call that, unless it is a `T: Fn(u8)`.
        let is_function = |id: NodeId| {
            let bounds = file.tree.bounds(id, text(file, id));
            bounds.is_none_or(|all| {
                let mut all = all.into_iter().map(|id| text(file, id));
                all.any(|needed| FUNCTIONS.iter().any(|f| needed.contains(f)))
            })
        };
        // `node` has the function in it, which starts with `code`.
        let is_one = |node: NodeId, code: &str| {
            let count: usize = FUNCTIONS.iter().map(|f| code.matches(f).count()).sum();
            let can_give_another = file.tree.inside(node).any(|id| {
                self.is_type_parameter(id) && text(file, id) != parameter && is_function(id)
                    || file.names.globals(id).iter().any(is_alias_of_one)
            });
            count == 1 && FUNCTIONS.iter().any(|f| code.starts_with(f)) && !can_give_another
        };
        let needs = || file.tree.bounds(ty, parameter);
        is_one(ty, name)
            || needs().is_some_and(|all| {
                all.into_iter().any(|id| {
                    let needed = text(file, id).split_once(':');
                    needed.is_some_and(|(_, needed)| is_one(id, needed.trim_start()))
                })
            })
    }

    /// Whether a call of a function gives untrusted data.
    pub fn is_source(&self, call: NodeId) -> bool {
        let mut sources = self.matcher.source_functions();
        sources.any(|function| self.fits(call, None, function))
    }

    /// The project's own functions that a call can go to, by number.
    pub fn own_functions(&self, call: NodeId) -> &'a [usize] {
        match self.targets.get(&call) {
            Some(own) if self.matcher.taint.speed != Speed::Fast => own,
            _ => &[],
        }
    }

    /// Looks at every call. A function can be read many times, but this only happens once.
    pub fn all(&self) -> &HashMap<StepId, Site> {
        self.all.get_or_init(|| {
            let steps = self.graph.steps();
            let calls = steps.filter_map(|(id, step)| match &step.action {
                Action::Call(call) => Some((id, self.site(step.node, call))),
                _ => None,
            });
            calls.collect()
        })
    }

    /// See [`Graph::needed`].
    pub fn needed(&self) -> &Needed {
        self.needed.get_or_init(|| self.graph.needed())
    }

    /// The arguments of a call that do harm in there, by number, and those of them that only a
    /// library file of the user calls dangerous.
    fn sinks(&self, node: NodeId, call: &Call, said: Option<&Said>) -> (Vec<usize>, Vec<usize>) {
        let tree = &self.file().tree;
        let first = call.args.first().copied();
        let mut sinks = Vec::new();
        let mut yours = Vec::new();
        for danger in self.dangers(node, first, said) {
            let mut numbers = self.numbers(node, &call.args, danger.which);
            if danger.is_yours {
                yours.extend(self.with_names_in_text(node, &numbers));
                continue;
            }
            let has_receiver = self.first_argument(node) == First::Receiver;
            if danger.which == Which::All && !numbers.is_empty() && has_receiver {
                numbers.remove(0);
            }
            sinks.extend(numbers);
        }
        // `client.get(url).query(&[("name", name)])` is for a web page.
        let is_list = |number: usize| match call.args.get(number) {
            Some(&Value::In(_, node, _)) => {
                let node = match *tree.kind(node) {
                    Kind::Borrow { value, .. } => value,
                    _ => node,
                };
                matches!(tree.kind(node), Kind::List { .. } | Kind::Repeat { .. })
            }
            _ => false,
        };
        if self.name(node) == "query" {
            sinks.retain(|&number| !is_list(number));
        }
        if let Kind::Macro { .. } = tree.kind(node)
            && self.matcher.dangerous_macros.contains(self.name(node))
        {
            sinks.extend(0..call.args.len());
        }
        yours.retain(|number| !sinks.contains(number));
        sinks.extend(&yours);
        sinks.sort_unstable();
        sinks.dedup();
        (sinks, yours)
    }

    /// Some arguments of a macro, and all names in the texts of these. The `name` in
    /// `sql!(db, "select '{name}'")` is an argument of its own for us, but for the user it is a part
    /// of the text.
    fn with_names_in_text(&self, node: NodeId, numbers: &[usize]) -> Vec<usize> {
        let tree = &self.file().tree;
        let Kind::Macro { args, .. } = tree.kind(node) else {
            return numbers.to_vec();
        };
        let span = |&number: &usize| args.get(number).map(|&arg| tree.node(arg).span);
        let texts: Vec<Span> = numbers.iter().filter_map(span).collect();
        let is_in_text = |number: &usize| {
            let here = span(number);
            here.is_some_and(|here| texts.iter().any(|text| text.contains(here)))
        };
        let mut all: Vec<usize> = (0..args.len()).filter(is_in_text).collect();
        all.extend(numbers.iter().filter(|&&number| number >= args.len()));
        all
    }

    /// The arguments that a call looks at to say whether they are safe, by number.
    fn checked(&self, node: NodeId, call: &Call) -> Vec<Checked> {
        let first = call.args.first().copied();
        let taint = self.matcher.taint;
        let checked = |checks: &'a [Argument], is_part: bool| {
            let fits = |check: &&Argument| self.fits_for_sure(node, first, &check.function);
            let checks = checks.iter().filter(fits);
            checks.flat_map(move |check| {
                // A rule that finds `a.ne(&b)` means the same as with `a != b`.
                let is_ne = self.name(node) == "ne" && self.first_argument(node) != First::Normal;
                let answer = !is_ne || check.function.picked().is_none();
                let numbers = self.numbers(node, &call.args, check.which).into_iter();
                numbers.map(move |number| Checked {
                    number,
                    answer,
                    is_part,
                })
            })
        };
        let whole = checked(&taint.checks, false);
        let mut all: Vec<Checked> = whole.chain(checked(&taint.part_checks, true)).collect();
        if fixed::is_in_a_list(self.project, &self.matcher.fields, self.place(node)) {
            all.push(Checked::all(1));
        }
        all
    }

    /// The arguments of a call as they are written, without the value before the dot.
    fn written_args(&self, node: NodeId) -> &'a [NodeId] {
        match self.file().tree.kind(node) {
            Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args,
            _ => &[],
        }
    }

    /// The functions that a call gets, such as the `load` in `names.map(load)`.
    fn passed(&self, node: NodeId, call: &Call) -> Vec<PassedFunction> {
        let tree = &self.file().tree;
        let is_method = matches!(tree.kind(node), Kind::MethodCall { .. });
        let is_function = |&(_, arg): &(usize, NodeId)| {
            let names = self.file().names.globals(arg);
            matches!(tree.kind(arg), Kind::Path { .. })
                && self.file().names.variable(arg).is_none()
                && !names.is_empty()
                && !library::is_plain_value(self.project, self.name(arg), names)
        };
        // The receiver of a method is number 0.
        let numbered = (usize::from(is_method)..).zip(self.written_args(node).iter().copied());
        let passed = numbered.filter(is_function);
        let passed = passed.chain(call.functions.iter().copied());
        let passed = passed.map(|(number, function)| (number, function, self.said(function, None)));
        let passed = passed.map(|(number, function, said)| PassedFunction {
            node: function,
            number,
            is_sink: !self.dangers(function, None, said.as_ref()).is_empty(),
            outputs: self.outputs(function, &[]),
            only_gives: self.only_gives(function, &[], said.as_ref()),
            gets: self.inputs_with_state(node, function),
            place: self.place_in_result(function),
            only_answers: self.only_answers(node, number),
        });
        passed.collect()
    }

    fn site(&self, node: NodeId, call: &Call) -> Site {
        let tree = &self.file().tree;
        match call.about {
            About::Run => {}
            About::Compared => return self.compared(node, call),
            About::Value | About::Source => return self.picked(node, call.about),
            About::NewError | About::Error => return self.error(node, call.about),
        }
        let is_method = matches!(tree.kind(node), Kind::MethodCall { .. });
        let args = self.written_args(node);
        let first = call.args.first().copied();
        let said = self.said(node, first);
        let said = said.as_ref();
        let mut passed = self.passed(node, call);
        let (sinks, your_sinks) = self.sinks(node, call, said);
        let only_gives = self.only_gives(node, &call.args, said);
        let checked = self.checked(node, call);
        let borrowed = args.iter().enumerate();
        let borrowed = borrowed
            .filter(|(_, arg)| matches!(tree.kind(**arg), Kind::Borrow { mutable: true, .. }));
        let borrowed = borrowed.map(|(number, _)| number + usize::from(is_method));
        let borrowed: HashSet<usize> = borrowed.collect();
        // Your own function can give the text back.
        // If the folder is reported, its files do not have to be.
        let name = self.name(node);
        // A user who only says that it is dangerous does not say that nothing comes out.
        let keeps_commands = (library::takes_a_command(self.project.libraries(), name)
            || name == "read_dir")
            && self.targets.get(&node).is_none_or(Vec::is_empty)
            && your_sinks.is_empty()
            && only_gives.is_none();
        let mut outputs = self.outputs(node, &call.args);
        // After `let run = load`, all that `run(name)` gives is what `load` gives.
        let mut callees = passed
            .iter()
            .filter(|passed| self.is_callee(node, passed.number));
        let is_known = |callee: &PassedFunction| {
            let mut outputs = callee.outputs.iter();
            outputs.all(|output| matches!(output, Output::Own(_)))
        };
        if callees.clone().next().is_some() && callees.all(is_known) && !call.is_unclear {
            outputs.clear();
        }
        // A guess must not make anything safe, and your trait can add an `is_numeric` to `str`. Here
        // it does not matter for which type that is, as so few have a method like this.
        let can_be_own = self.is_own(node)
            || !self.own_functions(node).is_empty()
            || self.project.effect_of(name).is(CallFact::IsKindOfLetter)
                && self.project.calls().is_added(name);
        let filter = self.letters().filter(|_| !can_be_own);
        let filter = filter.and_then(|letters| letters.filter(self.place(node)));
        if filter == Some(Filter::Result) {
            outputs = vec![Output::Library(Passes::Nothing)];
        }
        if self.matcher.is_about_urls && outputs == [Output::Library(Passes::All)] {
            let numbers = self.unescaped(node, &call.args);
            outputs = numbers.map_or(outputs, |numbers| vec![Output::Only(numbers)]);
        }
        // The values in `Statement::from_sql_and_values(db, text, values)` do no
        // harm there. For `x.query(name)` we do not know what `x` is.
        if keeps_commands && !is_method && !sinks.is_empty() {
            outputs.retain(|output| matches!(output, Output::Source));
            passed.clear();
        }
        Site {
            asked: match only_gives {
                Some(_) => Vec::new(),
                None => self.asked(node, call, &outputs, &passed),
            },
            only_gives,
            keeps_fields: self.graph.keeps_fields.contains(&node),
            places: self.places(node, call.args.len()),
            outputs,
            keeps_commands,
            sinks,
            checked,
            lets_through: match filter {
                Some(Filter::Answer(is_fine)) => Some(is_fine),
                _ => None,
            },
            passed,
            is_shown: matches!(tree.kind(node), Kind::Macro { .. }),
            kept: self.kept(node, call, &borrowed, said),
            adds: self.adds(node, said),
            only_adds: said.is_some_and(|said| said.only_adds),
            emptied: self.emptied(node, call, said),
            is_unsure: !self.own_functions(node).is_empty()
                && !self.is_own(node)
                && !self.has_a_rare_name(node),
            borrowed,
        }
    }

    /// Whether somebody still builds something with a method, as with the `with` in
    /// `lib::Retry::new(client).with(3).build()`.
    fn is_built(&self, call: NodeId) -> bool {
        /// Real chains are shorter.
        const MAX_STEPS: usize = 50;

        let tree = &self.file().tree;
        let mut chain = std::iter::successors(Some(call), |&call| {
            let above = tree.node(call).parent?;
            matches!(*tree.kind(above), Kind::MethodCall { receiver, .. } if receiver == call)
                .then_some(above)
        });
        let mut chain = chain.by_ref().take(MAX_STEPS);
        foreign::is_a_builder(self.project, self.place(call))
            || chain.any(|call| self.name(call) == "build")
    }

    /// See [`Site::adds`].
    fn adds(&self, node: NodeId, said: Option<&Said>) -> Vec<(usize, usize)> {
        let adds = said.into_iter().flat_map(|said| &said.adds);
        let adds = adds.flat_map(|&(from, to)| {
            let from = self.with_names_in_text(node, &[from]);
            from.into_iter().map(move |from| (from, to))
        });
        adds.collect()
    }

    /// See [`Site::asked`].
    fn asked(
        &self,
        node: NodeId,
        call: &Call,
        outputs: &[Output],
        passed: &[PassedFunction],
    ) -> Vec<usize> {
        if !self.matcher.taint.through_fields {
            return Vec::new();
        }
        let tree = &self.file().tree;
        // For `client.get("a")`, we know the method, but not from a client.
        let is_guess = outputs.contains(&Output::Guess);
        let is_known = outputs.iter().any(|out| matches!(out, Output::Library(_)))
            && (library::asks_for_an_item(self.project.libraries(), self.name(node))
                || !self.graph.keeps_fields.contains(&node));
        if !is_guess && !is_known {
            return Vec::new();
        }
        let receiver = match tree.kind(node) {
            Kind::MethodCall { receiver, .. } => Some(*receiver),
            Kind::Call { callee, .. } => {
                let names = self.file().names.globals(*callee);
                if names.iter().any(|name| library::makes_one_with(name)) {
                    return Vec::new();
                }
                None
            }
            _ => None,
        };
        let clients = &self.matcher.clients;
        let only_gets_values = passed.is_empty() && call.closures.is_empty();
        let is_asked = |&(_, value): &(usize, &Value)| match *value {
            Value::In(_, code, _) if receiver == Some(code) => {
                let gives_one = |ty: &Type| {
                    library::gives_one_like_it(ty, self.name(node), only_gets_values)
                        || self.is_built(node)
                };
                self.type_of(code)
                    .is_some_and(|ty| clients.has(self.project, &ty) && !gives_one(&ty))
            }
            Value::In(_, code, _) => clients.is_lent(self.project, self.place(code)),
            _ => false,
        };
        let all = call.args.iter().enumerate().filter(is_asked);
        all.map(|(number, _)| number).collect()
    }

    /// See [`PassedFunction::only_answers`].
    fn only_answers(&self, call: NodeId, number: usize) -> bool {
        let own = self.project.calls();
        let own = own.named_targets(self.project, self.place(call));
        let mut functions = own.iter();
        let libraries = self.project.libraries();
        !own.is_empty() && functions.all(|&at| libraries.only_answers(self.project, at, number))
    }

    /// The value of code that a rule found by itself.
    fn picked(&self, node: NodeId, about: About) -> Site {
        let place = self.place(node);
        let has_it = |function: &Function| match function.picked() {
            Some(picked) => picked.has_value(self.project, place),
            None => false,
        };
        let taint = self.matcher.taint;
        let is_value = about == About::Value;
        let is_checked = is_value && taint.checks.iter().any(|check| has_it(&check.function));
        // What comes out of a call is already decided.
        let runs = graph::runs(self.file().tree.kind(node));
        let outcome = self.outcome_by_rule(node, &[]).filter(|_| !runs);
        // The `n` in `d[n]` can be a sink, and also be safe because somebody limited it.
        let is_clean = outcome == Some(Output::Library(Passes::Nothing));
        let is_sink = is_value && taint.sinks.iter().any(|sink| has_it(&sink.function));
        let is_sink = is_sink && !is_clean;
        let is_known = |output: &Output| {
            // The step before this one was the source.
            let is_source = self.matcher.picked.get(&place) == Some(&true);
            is_value && is_source && *output == Output::Source
        };
        let outcome = outcome.filter(|output| !is_known(output));
        let checked = is_checked.then_some(Checked::all(0));
        Site {
            outputs: vec![outcome.unwrap_or(Output::Library(Passes::All))],
            sinks: is_sink.then_some(0).into_iter().collect(),
            checked: checked.into_iter().collect(),
            keeps_fields: true,
            ..Site::default()
        }
    }

    /// See [`About::NewError`] and [`About::Error`].
    fn error(&self, node: NodeId, about: About) -> Site {
        let is_new = about == About::NewError;
        Site {
            outputs: vec![match self.own_functions(node) {
                own if is_new && !own.is_empty() => Output::Own(own.to_vec()),
                // Without an own `impl From`, it can be the same error, or one with `#[from]`.
                _ => Output::Library(Passes::All),
            }],
            places: self
                .place_after_from(node)
                .filter(|_| is_new)
                .into_iter()
                .collect(),
            sinks: (!is_new).then_some(0).into_iter().collect(),
            keeps_fields: true,
            ..Site::default()
        }
    }

    /// See [`About::Compared`].
    fn compared(&self, node: NodeId, call: &Call) -> Site {
        let taint = self.matcher.taint;
        let place = self.place(node);
        let checked = |checks: &[Argument], is_part: bool| {
            let has_it = |check: &&Argument| {
                let picked = check.function.picked();
                picked.is_some_and(|picked| picked.has(place))
            };
            let checks = checks.iter().filter(has_it);
            let numbers = checks.flat_map(|check| self.numbers(node, &call.args, check.which));
            let checked = numbers.map(|number| Checked {
                is_part,
                ..Checked::all(number)
            });
            checked.collect::<Vec<_>>()
        };
        Site {
            outputs: vec![Output::Library(Passes::Nothing)],
            checked: [
                checked(&taint.checks, false),
                checked(&taint.part_checks, true),
            ]
            .concat(),
            ..Site::default()
        }
    }

    /// Whether this number stands for `run` in `run(name)`, and not for an argument.
    pub fn is_callee(&self, call: NodeId, number: usize) -> bool {
        let kind = self.file().tree.kind(call);
        matches!(kind, Kind::Call { args, .. } if args.len() == number)
    }

    /// See [`PassedFunction::place`].
    fn place_in_result(&self, function: NodeId) -> Option<Path> {
        if self.name(function) == "from" {
            return self.place_after_from(function);
        }
        let names = self.project.full_names(self.place(function));
        let fields = &self.matcher.fields;
        makes_a_value(self.project, &names).then(|| fields.place_in_new(&names, 0, 1))
    }

    /// The place of the old value in the new one, if a macro wrote the `from` for it.
    fn place_after_from(&self, node: NodeId) -> Option<Path> {
        let (owner, field) = self.project.field_of_derived_from(self.place(node))?;
        Some(self.matcher.fields.part_of(std::iter::once(&owner), &field))
    }

    /// See [`Site::places`].
    fn places(&self, node: NodeId, count: usize) -> Vec<Path> {
        let fields = &self.matcher.fields;
        let name = self.name(node);
        if matches!(name, "from" | "into") && count == 1 {
            return self.place_after_from(node).into_iter().collect();
        }
        let names = self.project.full_names(self.place(node));
        let is_call = matches!(self.file().tree.kind(node), Kind::Call { .. });
        let is_it = is_call && makes_a_value(self.project, &names);
        let is_method = matches!(self.file().tree.kind(node), Kind::MethodCall { .. });
        if is_method {
            let effect = self.project.libraries().named_with(name, count);
            let places = match () {
                // The other one is a number.
                () if effect.is(CallFact::Numbered) => 1..2,
                () if effect.is(CallFact::SideBySide) => 0..2,
                () => 0..0,
            };
            if !places.is_empty() && !self.is_own(node) {
                return places.map(|place| fields.in_tuple(place, 2)).collect();
            }
        }
        let is_it = is_it || self.joins(node);
        let numbers = 0..if is_it { count } else { 0 };
        let places = numbers.map(|number| fields.place_in_new(&names, number, count));
        places.collect()
    }

    /// Whether this is `join!(load(), save())` or the function with that name, which gives a
    /// tuple.
    fn joins(&self, node: NodeId) -> bool {
        match *self.file().tree.kind(node) {
            Kind::Macro { path, .. } => {
                macro_name(self.project, self.file(), path).is_some_and(library::joins)
            }
            Kind::Call { callee, ref args } if args.len() > 1 => {
                let names = self.file().names.globals(callee);
                !names.is_empty()
                    && names
                        .iter()
                        .all(|name| self.project.call_is(name, CallFact::SideBySide))
            }
            _ => false,
        }
    }

    /// The arguments of a `format!` that can change where an address leads. An escaped
    /// one after the `?` cannot. `None` if that is all of them.
    fn unescaped(&self, node: NodeId, args: &[Value]) -> Option<Vec<usize>> {
        let tree = &self.file().tree;
        let Kind::Macro { args: code, .. } = tree.kind(node) else {
            return None;
        };
        let mut safe = outgoing::parameters(tree, code);
        safe.retain(|&number| args.get(number).is_some_and(|&arg| self.is_escaped(arg)));
        let others = (0..args.len()).filter(|number| !safe.contains(number));
        (!safe.is_empty()).then(|| others.collect())
    }

    /// Whether a value is what an encoder gave, as in `encode(name).into_owned()`, and
    /// nobody added something to it.
    fn is_escaped(&self, value: Value) -> bool {
        /// Real code needs about three.
        const MAX_STEPS: usize = 100;

        let changed = self.changed.get_or_init(|| self.all_changed());
        let mut seen = HashSet::new();
        let mut todo = vec![value];
        while let Some(value) = todo.pop() {
            let Value::In(var, ..) = value else {
                continue;
            };
            if !seen.insert(var) {
                continue;
            }
            if seen.len() > MAX_STEPS || changed.contains(&var) {
                return false;
            }
            let Some(step) = self.graph.var(var).call else {
                let values = self.origins.set_to(var);
                if values.is_empty() {
                    return false;
                }
                todo.extend(values);
                continue;
            };
            let step = self.graph.step(step);
            let Action::Call(call) = &step.action else {
                return false;
            };
            let names = self
                .file()
                .names
                .globals(self.file().tree.name_node(step.node));
            let said = self.said(step.node, call.args.first().copied());
            match self.file().tree.kind(step.node) {
                _ if call.about != About::Run => todo.extend(call.args.first()),
                _ if said.is_some_and(|said| said.escapes) => {}
                Kind::MethodCall { .. }
                    if self
                        .project
                        .effect_of(self.name(step.node))
                        .is(CallFact::OnlyShows) =>
                {
                    todo.extend(call.args.first());
                }
                Kind::Call { .. }
                    if self.matcher.surely_about_urls
                        && !names.is_empty()
                        && names
                            .iter()
                            .all(|name| self.project.call_is(name, CallFact::Escapes)) => {}
                _ => return false,
            }
        }
        true
    }

    /// The variables that change after they are made. A method can change what it
    /// belongs to, unless we know that it does not.
    fn all_changed(&self) -> HashSet<Var> {
        let mut all = HashSet::new();
        for (_, step) in self.graph.steps() {
            match &step.action {
                Action::Add(var, ..) | Action::Replace(var, ..) => {
                    all.insert(*var);
                }
                Action::Call(call)
                    if !self
                        .project
                        .effect_of(self.name(step.node))
                        .is(CallFact::OnlyShows) =>
                {
                    all.extend(call.changes.iter().map(|change| change.var));
                }
                _ => {}
            }
        }
        all
    }

    /// Whether a method such as `map` surely is the one of a `Result` or an `Option`. Others can
    /// have such a name too, as in `keys.map(1, name)`.
    fn is_of_a_result(&self, node: NodeId) -> bool {
        let Kind::MethodCall { receiver, args, .. } = self.file().tree.kind(node) else {
            return false;
        };
        let name = self.name(node);
        if self.project.effect_of(name).of_result.is_none()
            || args.len() > library::most_inputs(self.project.libraries(), name)
        {
            return false;
        }
        // A variable can be anything that has a method with this name.
        let has_a_name = matches!(
            self.file().tree.kind(*receiver),
            Kind::Path { .. } | Kind::Field { .. } | Kind::Index { .. }
        );
        !has_a_name || self.is_a_result(*receiver)
    }

    /// Whether a value is known to be a `Result` or an `Option`.
    fn is_a_result(&self, value: NodeId) -> bool {
        self.type_of(value)
            .is_some_and(|ty| library::is_a_result(&ty.name) && !self.project.is_own(&ty.name))
    }

    /// Whether an argument has its own fields, so that nothing else changes with a plain one, such
    /// as a `String`. That is so for a struct, but not for a `&mut Row`, for the `app.row` of a
    /// `&mut App`, or for an `Arc<Mutex<Row>>`. `is_shared` says that the call only gets to the
    /// other one through something like a `Mutex`.
    pub fn has_own_fields(&self, call: &Call, change: &Change, is_shared: bool) -> bool {
        let Some(&Value::In(var, node, _)) = call.args.get(change.argument) else {
            return false;
        };
        let project = self.project;
        let tree = &self.file().tree;
        let of = match *tree.kind(node) {
            Kind::Borrow { value, .. } => value,
            _ => node,
        };
        let is_struct_or_list = |at: NodeId| {
            project.type_of(self.place(at)).is_some_and(|ty| {
                let is_list = || {
                    let last = ty.name.rsplit("::").next();
                    last.is_some_and(|name| self.project.type_is(name, TypeFact::OnlyItsOwn))
                };
                let is_it = project.is_own(&ty.name) || is_list();
                is_it && ty.is_borrowed() == Some(false)
            })
        };
        let is_struct = || {
            let mut owners = std::iter::successors(Some(of), |&at| match *tree.kind(at) {
                Kind::Field { of, .. } | Kind::Index { of, .. } => Some(of),
                _ => None,
            });
            owners.all(is_struct_or_list)
        };
        let shared_types = &self.matcher.shared_types;
        (is_shared || change.var != var && is_struct())
            && shared_types.is_one(project, self.place(of)) == Some(false)
    }

    /// The arguments that stay as they are, unless one of your own functions says that it
    /// changes them.
    fn kept(
        &self,
        node: NodeId,
        call: &Call,
        borrowed: &HashSet<usize>,
        said: Option<&Said>,
    ) -> Vec<usize> {
        if self.makes_a_hash(node, &call.args)
            || self.runs_a_query(node)
            || self.runs_a_query_of_diesel(node)
            || self.only_runs_blocks(node)
            || said.is_some_and(|said| said.only_adds)
        {
            return (0..call.args.len()).collect();
        }
        let mut kept = self.kept_by_a_method(node, &call.args, borrowed);
        // In `run(&mut db).map_err(|e| text(e))`, the `Result` can have something of `db` in it, but
        // the new error does not get into there.
        if self.is_of_a_result(node) {
            kept.push(0);
        }
        let changed: BTreeSet<usize> = call.changes.iter().map(|change| change.argument).collect();
        let changed = changed
            .into_iter()
            .filter(|number| !borrowed.contains(number));
        let only_itself = changed.filter(|&number| match call.args.get(number) {
            Some(&Value::In(_, value, _)) => {
                let shared_types = &self.matcher.shared_types;
                shared_types.only_changes_itself(self.project, self.place(value))
            }
            _ => false,
        });
        kept.extend(only_itself);
        kept
    }

    /// Whether this is `diesel::insert_into(t).values(x).execute(conn)` or
    /// `users::table.first(conn)`. The `conn` can have a type of your own, but it is still the
    /// same connection after it.
    fn runs_a_query_of_diesel(&self, node: NodeId) -> bool {
        let File { tree, names, .. } = self.file();
        if !matches!(tree.kind(node), Kind::MethodCall { args, .. } if args.len() == 1)
            || !self.project.effect_of(self.name(node)).is(CallFact::RunsOn)
        {
            return false;
        }
        let mut start = node;
        while let &Kind::MethodCall { receiver, .. } = tree.kind(start) {
            start = receiver;
        }
        match tree.kind(start) {
            Kind::Call { callee, .. } => {
                let mut names = names.globals(*callee).iter();
                names.any(|name| name.starts_with("diesel::"))
            }
            Kind::Path { segments, .. } => {
                segments.len() > 1
                    && segments
                        .last()
                        .is_some_and(|&last| tree.text(last) == "table")
            }
            _ => false,
        }
    }

    /// Whether this is something like `with_db! { conn: { conn.load(id) } }`, a macro that gets
    /// one variable and blocks. We read the blocks right where they are, so we see how they
    /// change the variable. What they give is not for it, unless the macro says so.
    fn only_runs_blocks(&self, node: NodeId) -> bool {
        let File { tree, names, .. } = self.file();
        let Kind::Macro { args, .. } = tree.kind(node) else {
            return false;
        };
        let is_block = |&&arg: &&NodeId| matches!(tree.kind(arg), Kind::Block { .. });
        let (blocks, others): (Vec<&NodeId>, Vec<&NodeId>) = args.iter().partition(is_block);
        // `sqlite` in `with_db! { conn: sqlite { .. } }` is only a word.
        let is_word = |arg: NodeId| {
            matches!(tree.kind(arg), Kind::Path { .. }) && names.variable(arg).is_none()
        };
        let mut others = others.into_iter().filter(|&&arg| !is_word(arg));
        let first = others.next();
        let is_variable = first.is_none_or(|&arg| names.variable(arg).is_some());
        let is_this = !blocks.is_empty() && is_variable && others.next().is_none();
        is_this && !self.project.macro_inputs(self.place(node)).are_mixed
    }

    /// See [`Site::emptied`].
    fn emptied(&self, node: NodeId, call: &Call, said: Option<&Said>) -> Vec<usize> {
        let mut emptied = Vec::new();
        if let Some(said) = said.filter(|said| said.is_about_data()) {
            emptied.extend(&said.empties);
        } else {
            if self
                .project
                .effect_of(self.name(node))
                .is(CallFact::Empties)
                && self.first_argument(node) == First::Receiver
                && !self.is_own(node)
                && self.own_functions(node).is_empty()
            {
                emptied.push(0);
            }
            if self.puts_a_new_one(node) {
                emptied.push(0);
            }
            emptied.extend(self.written_over(node));
        }
        let first = call.args.first().copied();
        for cleaner in &self.matcher.taint.cleaners {
            if let Clean::Argument(argument) = &cleaner.0
                && self.fits_for_sure(node, first, &argument.function)
            {
                emptied.extend(self.numbers(node, &call.args, argument.which));
            }
        }
        emptied
    }

    /// The arguments that a method leaves as they are, if it is one that fills a list, one that
    /// picks a part of its value, or one of a database connection.
    fn kept_by_a_method(
        &self,
        call: NodeId,
        args: &[Value],
        borrowed: &HashSet<usize>,
    ) -> Vec<usize> {
        let name = self.name(call);
        let is_method = matches!(self.file().tree.kind(call), Kind::MethodCall { .. });
        if is_method
            && self
                .project
                .libraries()
                .named_with(name, args.len())
                .is_any(&[CallFact::Fills, CallFact::Sends])
        {
            // What was in the list does not get into a new item.
            let items = 1..args.len();
            return items.filter(|number| !borrowed.contains(number)).collect();
        }
        if is_method && library::passes(self.project.libraries(), name) == Some(Passes::First) {
            // `id.strip_prefix(&run.token)` only reads the token. But the `buf` in
            // `reader.get(buf)` can be a `&mut Vec<u8>`, also from the caller.
            let tree = &self.file().tree;
            let is_a_place = |number: usize| {
                matches!(args[number], Value::In(var, node, Path::WHOLE)
                    if self.graph.var(var).is_seen_by_caller
                        && matches!(tree.kind(node), Kind::Path { .. }))
            };
            let is_lent = |number: usize| {
                matches!(tree.kind(call), Kind::MethodCall { args, .. }
                    if is_lent_to_write(self.project, self.file(), args[number - 1]))
            };
            let others = 1..args.len();
            let is_kept = |&number: &usize| !is_a_place(number) && !is_lent(number);
            return others.filter(is_kept).collect();
        }
        if !self.matcher.has_database || !is_method {
            return Vec::new();
        }
        let databases = self.project.libraries().databases();
        let is_a_connection = |number: usize| {
            let arg = args.get(number);
            arg.is_some_and(|&arg| self.may_be_lent(call, arg, databases))
        };
        if args.len() == 2
            && self.project.effect_of(name).is(CallFact::RunsOn)
            && is_a_connection(1)
        {
            return vec![0, 1];
        }
        if !library::runs_a_statement(name) || !is_a_connection(0) {
            return Vec::new();
        }
        // `db.fetch_into(&mut list)` still changes the list.
        let can_change = |number: usize| {
            borrowed.contains(&number)
                || matches!(args[number], Value::In(var, ..) if self.graph.var(var).is_seen_by_caller)
        };
        let numbers = 0..args.len();
        numbers
            .filter(|&number| number == 0 || !can_change(number))
            .collect()
    }

    /// The arguments that a rule means. For `x.f(a)`, `x` is number 0 for us, and
    /// `a` is number 0 for a rule.
    fn numbers(&self, call: NodeId, args: &[Value], which: Which) -> Vec<usize> {
        match which {
            Which::All => (0..args.len()).collect(),
            Which::Receiver => vec![0],
            Which::Position(number) => vec![number],
            Which::Number(number) => match self.first_argument(call) {
                First::Normal => vec![number],
                First::Receiver => vec![number + 1],
                First::Both => vec![number, number + 1],
            },
        }
    }

    /// What the first argument of a call is.
    fn first_argument(&self, call: NodeId) -> First {
        match self.file().tree.kind(call) {
            Kind::MethodCall { .. } => First::Receiver,
            Kind::Call { .. } => {
                let names = self.project.full_names(self.place(call));
                let places = names.iter().flat_map(|name| self.project.defined(name));
                let kinds: Vec<bool> = places.map(|&at| self.project.is_method(at)).collect();
                match (kinds.contains(&true), kinds.contains(&false)) {
                    (true, true) => First::Both,
                    (true, false) => First::Receiver,
                    (false, _) => First::Normal,
                }
            }
            _ => First::Normal,
        }
    }

    /// The last name of a function, method or macro.
    pub fn name(&self, node: NodeId) -> &'a str {
        self.origins.name(node)
    }

    /// What comes out of some code, if the rule says so.
    fn outcome_by_rule(&self, node: NodeId, args: &[Value]) -> Option<Output> {
        let taint = self.matcher.taint;
        let first = args.first().copied();
        let is_cleaner = |clean: &Clean| match clean {
            Clean::Function(function) => self.fits_for_sure(node, first, function),
            Clean::Argument(_) | Clean::Numbers => false,
        };
        if taint.cleaners.iter().any(|c| is_cleaner(&c.0)) {
            return Some(Output::Library(Passes::Nothing));
        }
        let mut sources = self.matcher.source_functions();
        if sources.any(|function| self.fits(node, first, function)) {
            return Some(Output::Source);
        }
        let passes = taint.passes.iter();
        let passes = passes.filter(|passes| self.fits_for_sure(node, first, &passes.function));
        let mut passes = passes.peekable();
        if passes.peek().is_some() {
            let numbers = passes.flat_map(|passes| self.numbers(node, args, passes.which));
            return Some(Output::Only(numbers.collect()));
        }
        None
    }

    /// What the library files of the user say about a call, if it is surely one of theirs. `first`
    /// is its first argument.
    fn said(&self, node: NodeId, first: Option<Value>) -> Option<Said> {
        let yours = &self.matcher.yours;
        yours.about(&self.origins, self.place(node), first)
    }

    /// See [`Site::only_gives`]. `args` is empty if it is passed on.
    fn only_gives(&self, node: NodeId, args: &[Value], said: Option<&Said>) -> Option<Gives> {
        let result = said?.result.as_ref()?;
        // What the rule says counts first.
        let is_in_rule = self.outcome_by_rule(node, args).is_some();
        (!is_in_rule).then(|| Gives {
            from: self.with_names_in_text(node, &result.from),
            is_safe: result.is_safe,
        })
    }

    /// What can come out of a function. `args` is empty if it is passed on.
    fn outputs(&self, node: NodeId, args: &[Value]) -> Vec<Output> {
        if let Some(output) = self.outcome_by_rule(node, args) {
            return vec![output];
        }
        let libraries = self.project.libraries();
        if self.makes_a_hash(node, args)
            || libraries.takes_a_handler(self.project, self.place(node))
        {
            return vec![Output::Library(Passes::Nothing)];
        }
        match self.own_functions(node) {
            [] if self.encodes(node) => vec![Output::Library(Passes::Nothing)],
            [] if self.sets_up_a_server(node, args) => {
                let effect = match self.puts_in_a_router(node, args) {
                    true => Passes::FirstAndLast,
                    false => Passes::First,
                };
                vec![Output::Library(effect)]
            }
            [] => vec![self.library(node)],
            // We do not see all that these do, so what they get can come out too.
            own if self.goes_to_unread_code(node) => {
                vec![Output::Guess, Output::Maybe(own.to_vec())]
            }
            own if self.is_own(node)
                || self.has_a_rare_name(node)
                || self.asks_for_a_type(node)
                || self.surely_goes_to_own(node) =>
            {
                vec![Output::Own(own.to_vec())]
            }
            own => match self.library(node) {
                library @ (Output::Library(Passes::All) | Output::Guess) => {
                    vec![library, Output::Maybe(own.to_vec())]
                }
                library => vec![library, Output::Own(own.to_vec())],
            },
        }
    }

    /// Whether a call surely goes to a function of the project, although the type is of a library.
    /// An example is `inner.server()` with an own `impl Serve for Arc<Inner>`.
    fn surely_goes_to_own(&self, node: NodeId) -> bool {
        let calls = self.project.calls();
        !calls
            .sure_targets(self.project, self.place(node))
            .is_empty()
    }

    /// Whether this is `request.guard::<User>()` of rocket. That gives what the `from_request` of
    /// your `User` gives, and nothing else of the request.
    fn asks_for_a_type(&self, node: NodeId) -> bool {
        self.name(node) == "guard"
            && matches!(self.file().tree.kind(node), Kind::MethodCall { types, args, .. }
                if types.len() == 1 && args.is_empty())
    }

    /// Whether a call goes to a function in a `macro_rules` that we could not fully read.
    fn goes_to_unread_code(&self, node: NodeId) -> bool {
        let targets = self
            .project
            .calls()
            .named_targets(self.project, self.place(node));
        let mut targets = targets.into_iter();
        targets.any(|function| self.project.is_in_unread_macro(function))
    }

    /// Whether this is a method of something like `Sha256::new()`. A visitor cannot choose what
    /// comes out of that.
    fn makes_a_hash(&self, node: NodeId, args: &[Value]) -> bool {
        let is_method = matches!(self.file().tree.kind(node), Kind::MethodCall { .. });
        // `hash.to_hex().chars()` is a text like others, and `push_str` can add anything to it.
        let name = self.name(node);
        let is_of_a_text = self.project.effect_of(name).is(CallFact::Fills)
            || matches!(library::passes(self.project.libraries(), name), Some(effect) if effect != Passes::Nothing);
        // With a trait, `hash.with(name)` can be your own, and give the name.
        let is_added = foreign::can_be_added(self.project, self.place(node));
        let is_it = is_method && !is_of_a_text && !is_added && !self.is_own(node);
        let Some(&first) = args.first().filter(|_| is_it) else {
            return false;
        };
        let origins = self.origins.of(first, Through::AnyMethod);
        !origins.is_empty()
            && origins.iter().all(|origin| match origin {
                MadeFrom::Type(ty) => library::is_of_a_hash(self.project.libraries(), &ty.name),
                MadeFrom::Call(call) => {
                    let tree = &self.file().tree;
                    let names = self.file().names.globals(tree.name_node(*call));
                    !names.is_empty() && names.iter().all(|name| self.is_of_a_hash(name))
                }
                MadeFrom::Method(_) | MadeFrom::Builder(_) => false,
            })
    }

    /// Whether a call writes a text with only letters and digits, such as `hex::encode(name)`
    /// or `BASE64_STANDARD.encode(name)`.
    fn encodes(&self, node: NodeId) -> bool {
        let file = self.file();
        // After `use base64::prelude::*`, a name can also be one of the same module.
        let is_one = |name: NodeId, is_known: &dyn Fn(&str) -> bool| {
            let names = file.names.globals(name);
            names.iter().any(|name| is_known(name))
                && !names.iter().any(|name| self.project.is_own(name))
        };
        match file.tree.kind(node) {
            Kind::Call { callee, .. } => is_one(*callee, &|name| {
                self.project.call_is(name, CallFact::OnlyLetters)
            }),
            Kind::MethodCall { receiver, .. } if self.name(node) == "encode" => {
                let mut engine = *receiver;
                while let &Kind::Borrow { value, .. } = file.tree.kind(engine) {
                    engine = value;
                }
                matches!(file.tree.kind(engine), Kind::Path { .. })
                    && is_one(engine, &|name| {
                        library::is_an_encoding(self.project.libraries(), name)
                    })
            }
            _ => false,
        }
    }

    /// Whether a function by its full name is for hashes, also with a
    /// `type Mac = Hmac<Sha256>`.
    fn is_of_a_hash(&self, function: &str) -> bool {
        let owner = function.rsplit_once("::").map_or("", |(owner, _)| owner);
        let is_alias = |at: &Place| {
            let file = self.project.file(at.file);
            let Kind::TypeAlias { ty, .. } = file.tree.kind(at.node) else {
                return false;
            };
            let names = file.names.globals(*ty);
            !names.is_empty()
                && names
                    .iter()
                    .all(|name| library::is_of_a_hash(self.project.libraries(), name))
        };
        let own = self.project.defined(owner);
        library::is_of_a_hash(self.project.libraries(), function)
            || !own.is_empty() && own.iter().all(is_alias)
    }

    /// Whether a function is for later, as in `Router::new().route("/", get(load))`. What it
    /// answers to a visitor does not come out of the router.
    fn sets_up_a_server(&self, node: NodeId, args: &[Value]) -> bool {
        // Without another argument, nothing goes in.
        matches!(self.file().tree.kind(node), Kind::MethodCall { args, .. } if !args.is_empty())
            && args
                .first()
                .is_some_and(|&first| self.is_of_a_server(first))
    }

    /// Whether a value is a router or another part of a server.
    fn is_of_a_server(&self, value: Value) -> bool {
        let mut types = self.project.libraries().types_that(TypeFact::HoldsHandlers);
        types.any(|ty| {
            let from = MadeBy {
                call: None,
                ty,
                through: Through::AnyMethod,
                fit: NameFit::Sure,
            };
            self.origins.is_from(value, from)
        })
    }

    /// Whether a method puts its last argument into a router, as in
    /// `app.merge(other)`. Then what is in the other one is in this one too.
    fn puts_in_a_router(&self, node: NodeId, args: &[Value]) -> bool {
        let name = self.name(node);
        let last = args.last();
        self.project.effect_of(name).is(CallFact::TakesRouter)
            || name == "service" && last.is_some_and(|&last| self.is_of_a_server(last))
    }

    /// See [`PassedFunction::gets`].
    fn inputs_with_state(&self, call: NodeId, function: NodeId) -> Option<HashMap<usize, bool>> {
        let tree = &self.file().tree;
        if !library::gives_state(
            self.project.libraries(),
            self.file().names.globals(tree.name_node(call)),
        ) {
            return None;
        }
        let state = match tree.kind(call) {
            Kind::Call { args, .. } => self.place(*args.first()?),
            _ => return None,
        };
        let calls = self.project.calls();
        let functions = calls.named_targets(self.project, self.place(function));
        let mut found = HashMap::new();
        for function in &functions {
            let tree = &self.project.file(function.file).tree;
            let Kind::Function { params, .. } = tree.kind(function.node) else {
                continue;
            };
            for (number, &node) in params.iter().enumerate() {
                let param = Place { node, ..*function };
                if library::is_state(self.project, param) {
                    let is_all = library::gets_all_of_state(self.project, state, param);
                    *found.entry(number).or_insert(true) &= is_all;
                }
            }
        }
        (!functions.is_empty()).then_some(found)
    }

    /// Whether this is `RunQueryDsl::execute(query, connection)` of diesel.
    fn runs_a_query(&self, node: NodeId) -> bool {
        let file = self.file();
        let Kind::Call { callee, .. } = *file.tree.kind(node) else {
            return false;
        };
        let names = file.names.globals(callee);
        !names.is_empty()
            && names
                .iter()
                .all(|name| library::runs_a_query(self.project.libraries(), name))
    }

    /// Whether a function or macro is one of the project's, by its full name.
    pub fn is_own(&self, node: NodeId) -> bool {
        let names = self.project.full_names(self.place(node));
        names.iter().any(|name| self.project.is_own(name))
            || self
                .project
                .known_method(self.place(node))
                .is_some_and(|functions| !functions.is_empty())
    }

    /// Whether a method of an unknown type has a name that only the project uses, such as
    /// `load_page_by_id`. No library is likely to have the same.
    fn has_a_rare_name(&self, node: NodeId) -> bool {
        let name = self.name(node);
        name.matches('_').count() >= 2
            && library::passes(self.project.libraries(), name).is_none()
            && !library::can_be_of_others(name)
            && matches!(self.file().tree.kind(node), Kind::MethodCall { .. })
            && self.project.calls().has_only_own(name)
            && foreign::guess(self.project, self.place(node)) == Guess::Any
    }

    /// What comes out of a function that we cannot read.
    fn library(&self, node: NodeId) -> Output {
        let name = self.name(node);
        let known = match *self.file().tree.kind(node) {
            Kind::Macro { path, .. } => self.library_macro(path),
            Kind::MethodCall {
                receiver, ref args, ..
            } => {
                let known = self.with_an_error(name);
                let known = known.or_else(|| library::passes(self.project.libraries(), name));
                let has_many = self.project.effect_of(name).is(CallFact::ManyMeanings);
                let ty = self.type_of(receiver);
                if let Some(known) = self.known_method(node, ty.as_deref()) {
                    return known;
                }
                let is_other = match ty {
                    // Also if only an index knows whose method it is.
                    _ if self.is_own(node) => has_many || known != Some(Passes::All),
                    // `cache.get(name)` of any library gives what is in the cache.
                    Some(ty)
                        if self.project.effect_of(name).is(CallFact::LooksUp)
                            && !self.project.is_own(&ty.name) =>
                    {
                        false
                    }
                    Some(ty) => {
                        let is_another =
                            library::is_another(self.project.libraries(), name, self.file(), args);
                        (has_many || is_another) && !self.is_well_known(&ty)
                    }
                    None => {
                        self.can_be_a_lookalike(node)
                            || library::is_another(
                                self.project.libraries(),
                                name,
                                self.file(),
                                args,
                            )
                    }
                };
                match name {
                    // Its path is safe, but not what the visitor put in it.
                    "into_temp_path" if self.gives_an_upload() => None,
                    "call" | "oneshot"
                        if foreign::sends_a_request(self.project, self.place(node)) =>
                    {
                        Some(Passes::Nothing)
                    }
                    // The answer of a server, as in `client.post(url).send()`. For a channel
                    // there is always something to send.
                    "send" if args.is_empty() => Some(Passes::Nothing),
                    "upgrade" if args.is_empty() => Some(Passes::First),
                    _ => known.filter(|_| !is_other),
                }
            }
            // `Part::Err(x)` of your own can be anything that has an `x`. For other
            // names we only believe that everything comes out, which hides nothing.
            _ if self.is_own(node) => name
                .starts_with(char::is_uppercase)
                .then_some(Passes::All)
                .or_else(|| {
                    library::passes(self.project.libraries(), name)
                        .filter(|&effect| effect == Passes::All)
                }),
            // Nobody knows what is in the field of `(self.call)(x)`.
            Kind::Call { callee, .. }
                if !matches!(self.file().tree.kind(callee), Kind::Path { .. }) =>
            {
                None
            }
            _ if self.joins(node) => Some(Passes::All),
            // The number says how much room there is, and not what is in it.
            _ if name == "with_capacity" => Some(Passes::Nothing),
            _ => self.library_function(node, name),
        };
        match known {
            Some(Passes::All) if self.gives_the_old_one(node) => Output::Library(Passes::Old),
            Some(effect) => Output::Library(effect),
            None if self.matcher.taint.unknown_is_clean => Output::Library(Passes::Nothing),
            None => Output::Guess,
        }
    }

    /// What comes out of a method if its name and the type of its value say so by themselves.
    fn known_method(&self, node: NodeId, ty: Option<&Type>) -> Option<Output> {
        let tree = &self.file().tree;
        let Kind::MethodCall { receiver, args, .. } = tree.kind(node) else {
            return None;
        };
        let name = self.name(node);
        let is_own = self.is_own(node);
        let field = tree.kind(tree.name_node(*receiver)).name();
        // The server puts something in `request.extensions`, and gets it by its type.
        let is_from_the_server = args.is_empty()
            && self.project.effect_of(name).is(CallFact::ManyMeanings)
            && field.is_some_and(|field| tree.text(field) == "extensions");
        let is_a_state = args.is_empty() && !is_own && self.says(ty, name, CallFact::OfServer);
        let is_an_answer = !is_own && self.says(ty, name, CallFact::Asks) && !self.gives_back(node);
        let is_a_number = self.matcher.numbers_are_clean
            && library::gives_a_number(self.project.libraries(), name);
        if is_from_the_server || is_a_state || is_an_answer || is_a_number {
            return Some(Output::Library(Passes::Nothing));
        }
        if let Some(ty) = ty.filter(|_| !is_own) {
            let mut known = self.project.libraries().of_method(&ty.name, name);
            if let Some(passes) = known.find_map(|effect| effect.passes) {
                return Some(Output::Library(passes));
            }
        }
        // The item of a `DashMap` also has all methods of its value, so `is_own` says nothing here.
        let of_an_item = || library::of_an_item(self.project.libraries(), name, args.len());
        if let Some(does) = self.in_map(node).or_else(of_an_item) {
            return Some(Output::InMap(does));
        }
        if self.gets_params(args) && !self.gives_back(node) {
            return Some(Output::Library(Passes::First));
        }
        let has_a_length = self.project.effect_of(name).is(CallFact::LengthSecond) && !is_own;
        has_a_length.then(|| Output::Only((0..=args.len()).filter(|&number| number != 1).collect()))
    }

    /// Whether this is so for a method of some type, or for every method with this name.
    fn says(&self, ty: Option<&Type>, name: &str, fact: CallFact) -> bool {
        let libraries = self.project.libraries();
        let mut of_type = ty
            .into_iter()
            .flat_map(|ty| libraries.of_method(&ty.name, name));
        libraries.named(name).is(fact) || of_type.any(|effect| effect.is(fact))
    }

    fn library_macro(&self, path: NodeId) -> Option<Passes> {
        let name = macro_name(self.project, self.file(), path)?;
        match self.matcher.taint.through_errors && library::makes_an_error(name) {
            true => Some(Passes::All),
            false => library::macro_(name),
        }
    }

    /// What a method does if the rule follows errors, and only if that is something else.
    fn with_an_error(&self, name: &str) -> Option<Passes> {
        let way = self
            .project
            .effect_of(name)
            .of_result
            .filter(|_| self.matcher.taint.through_errors)?;
        // What the function in it leaves as it is comes back in a step of its own.
        matches!(way, OfResult::InsteadOfError | OfResult::OtherError).then_some(Passes::Closure)
    }

    /// What a method does with the keys and values of a map, if this surely is one.
    fn in_map(&self, node: NodeId) -> Option<InMap> {
        let tree = &self.file().tree;
        let Kind::MethodCall { receiver, args, .. } = tree.kind(node) else {
            return None;
        };
        let (does, map) = library::in_map_at(
            self.project,
            self.place(*receiver),
            self.name(node),
            args.len(),
        )?;
        let has_the_key = matches!(does, InMap::Values | InMap::Entry)
            && self.project.type_is(&map, TypeFact::KeepsKeys)
            && self.asks_for_a_key(node);
        if has_the_key || self.is_own(node) {
            return None;
        }
        // Nobody can ask for the key in `map.entry(key).or_default()`.
        let is_value = |parent: NodeId| {
            let is_next = matches!(*tree.kind(parent),
                Kind::MethodCall { receiver, .. } if receiver == node);
            is_next
                && self
                    .project
                    .effect_of(self.name(parent))
                    .is(CallFact::OnlyValue)
        };
        match does {
            InMap::Entry if tree.node(node).parent.is_some_and(is_value) => Some(InMap::Puts),
            _ => Some(does),
        }
    }

    /// Whether the function around some code asks for the key of something that it found, as in
    /// `found.key()`. What `map.get(name)` gives there cannot leave the function in most code.
    fn asks_for_a_key(&self, node: NodeId) -> bool {
        *self.asks_for_a_key.get_or_init(|| {
            let tree = &self.file().tree;
            let words = tree.tokens(tree.node(tree.item_around(node)).span);
            words.windows(2).any(|pair| {
                tree.text(pair[0]) == "."
                    && self
                        .project
                        .effect_of(tree.text(pair[1]))
                        .is(CallFact::KeyToo)
            })
        })
    }

    /// Whether the last argument is a `params![id]` of a library for databases. The rows that
    /// it finds do not have the `id`.
    fn gets_params(&self, args: &[NodeId]) -> bool {
        let last = args.last().map(|&arg| self.file().tree.kind(arg));
        let Some(&Kind::Macro { path, .. }) = last else {
            return false;
        };
        let name = macro_name(self.project, self.file(), path);
        matches!(name, Some("named_params" | "params"))
    }

    /// Whether a call to a database can give what it has just written there, as after
    /// `INSERT INTO files (name) VALUES ($1) RETURNING name`.
    pub fn gives_back(&self, node: NodeId) -> bool {
        fixed::mentions(self.project, self.place(node), "RETURNING")
    }

    /// Whether a method can be one of the project that we do not follow, but that has a
    /// well known name. We look into those that we do follow anyway.
    fn can_be_a_lookalike(&self, node: NodeId) -> bool {
        let name = self.name(node);
        // `row.get(0)` gets no data that can come out again.
        let is_a_plain_lookup = self.project.effect_of(name).is(CallFact::LooksUp)
            && matches!(self.file().tree.kind(node), Kind::MethodCall { args, .. }
                if !library::is_likely_own(self.project.libraries(), name, self.file(), args));
        self.matcher.lookalikes.contains(name)
            && !is_a_plain_lookup
            && self.own_functions(node).is_empty()
            && self.project.known_method(self.place(node)).is_none()
            && !foreign::is_of_others(self.project, self.place(node))
    }

    /// The list that a library writes over completely, as in `random.fill_bytes(&mut key)`.
    fn written_over(&self, node: NodeId) -> Option<usize> {
        let File { tree, names, .. } = self.file();
        let is_a_list = |value: NodeId| {
            let ty = self.type_of(value);
            let is_one = |ty: &Type| matches!(ty.name.as_str(), LIST | "Vec" | "std::vec::Vec");
            ty.is_some_and(|ty| ty.with_target().any(is_one))
        };
        let mut can_fail = false;
        let number = match tree.kind(node) {
            Kind::MethodCall { receiver, args, .. } => {
                let name = self.name(node);
                can_fail = self.project.effect_of(name).is(CallFact::CanLeaveOld);
                let first = args.first().copied();
                let lends =
                    first.is_some_and(|arg| is_lent_to_write(self.project, self.file(), arg));
                let number =
                    library::writes_over(self.project.libraries(), name, args.len(), lends);
                number.filter(|&number| {
                    let list = if number == 0 { Some(*receiver) } else { first };
                    !self.project.effect_of(name).is(CallFact::NeedsList)
                        || list.is_some_and(is_a_list)
                })
            }
            Kind::Call { callee, args } if args.len() == 1 => {
                let names = names.globals(*callee);
                can_fail = names
                    .iter()
                    .any(|name| self.project.call_is(name, CallFact::CanLeaveOld));
                let is_this = names
                    .iter()
                    .all(|name| self.project.call_is(name, CallFact::WritesOverInput));
                (is_this && !names.is_empty()).then_some(0)
            }
            _ => None,
        };
        let number = number.filter(|_| !self.is_own(node) && self.own_functions(node).is_empty());
        number.filter(|_| !can_fail || self.stops_without(node))
    }

    /// Whether nothing after a call runs if it fails, as in `file.read_exact(&mut key).await?` or
    /// `fill(&mut key).unwrap()`.
    fn stops_without(&self, call: NodeId) -> bool {
        let tree = &self.file().tree;
        let mut before = call;
        for node in tree.around(call) {
            match tree.kind(node) {
                Kind::OrReturn { .. } => return true,
                Kind::Await { .. } => {}
                Kind::MethodCall { receiver, .. } if *receiver == before => {
                    match self.project.effect_of(self.name(node)).of_result {
                        Some(OfResult::Data) => {
                            return matches!(self.name(node), "expect" | "unwrap");
                        }
                        // It is still an error, only with another text.
                        Some(OfResult::AddsError | OfResult::OtherError | OfResult::SeesError) => {}
                        _ => return false,
                    }
                }
                _ => return false,
            }
            before = node;
        }
        false
    }

    /// Whether nothing of the first argument is left where it was, as after
    /// `mem::take(&mut name)` or `name.take()`. But `name.as_mut().take()` only takes the
    /// reference, and the name is still there.
    fn puts_a_new_one(&self, node: NodeId) -> bool {
        let tree = &self.file().tree;
        let has_a_name = |value: NodeId| {
            let mut value = value;
            while let Kind::Borrow { value: inner, .. } | Kind::Unary { value: inner, .. } =
                *tree.kind(value)
            {
                value = inner;
            }
            matches!(tree.kind(value), Kind::Path { .. })
        };
        match *tree.kind(node) {
            Kind::MethodCall {
                receiver, ref args, ..
            } => {
                let is_option = |ty: Rc<Type>| {
                    let ty = ty.with_target().last();
                    ty.is_some_and(|ty| ty.name == "Option")
                };
                self.project
                    .libraries()
                    .named_with(self.name(node), args.len() + 1)
                    .is(CallFact::PutsNew)
                    && has_a_name(receiver)
                    && self.type_of(receiver).is_some_and(is_option)
            }
            Kind::Call { callee, ref args } => {
                let names = self.file().names.globals(callee);
                !names.is_empty()
                    && names
                        .iter()
                        .all(|name| self.project.call_is(name, CallFact::PutsNew))
                    && args.first().is_some_and(|&first| has_a_name(first))
            }
            _ => false,
        }
    }

    /// Whether a call of a function we know surely gives back what was there before.
    fn gives_the_old_one(&self, node: NodeId) -> bool {
        let is_sure = |count| {
            self.project
                .libraries()
                .named_with(self.name(node), count)
                .is(CallFact::OldOne)
        };
        match *self.file().tree.kind(node) {
            Kind::MethodCall {
                receiver, ref args, ..
            } => {
                // Others can have a `replace` that gives anything. The old item of a set is
                // equal to the new one.
                let is_known = |ty: Rc<Type>| {
                    let ty = ty.with_target().last();
                    ty.is_some_and(|ty| ty.is_known() && !ty.name.ends_with("Set"))
                };
                is_sure(args.len() + 1) && self.type_of(receiver).is_some_and(is_known)
            }
            Kind::Call { callee, ref args } => {
                is_sure(args.len()) && !self.file().names.globals(callee).is_empty()
            }
            _ => false,
        }
    }

    /// Whether the path of a temporary file can lead to what a visitor sent. For a rule about
    /// paths, only the path itself matters.
    fn gives_an_upload(&self) -> bool {
        self.matcher.has_uploads && !self.matcher.is_about_paths
    }

    /// The effect of a function that is not a method and not the project's own.
    fn library_function(&self, node: NodeId, name: &str) -> Option<Passes> {
        let tree = &self.file().tree;
        let known = library::passes(self.project.libraries(), name);
        let names = self.file().names.globals(tree.name_node(node));
        let owners = names.iter().filter_map(|name| name.rsplit_once("::"));
        let owners: Vec<&str> = owners.map(|(owner, _)| owner).collect();
        let is_clean = |owner: &&str| {
            library::cannot_hold_text(self.project.libraries(), owner)
                && !(self.matcher.is_about_urls && self.project.type_is(owner, TypeFact::Address))
        };
        // What is in a file does not come from its path, but a visitor can send a file.
        let only_uses_a_path =
            |name: &str| !self.matcher.has_uploads && self.project.call_is(name, CallFact::AtPath);
        let is_clean_by_name = |name: &String| {
            only_uses_a_path(name) || library::is_middleware(self.project.libraries(), name)
        };
        if !names.is_empty() && names.iter().all(is_clean_by_name) {
            return Some(Passes::Nothing);
        }
        if self.runs_a_query(node) {
            return Some(Passes::First);
        }
        // `Uuid::parse_str(text)` gives a `Uuid`.
        if self.matcher.numbers_are_clean && !owners.is_empty() && owners.iter().all(is_clean) {
            return Some(Passes::Nothing);
        }
        let is_plain = known == Some(Passes::Closure) || name.starts_with(char::is_uppercase);
        known.filter(|_| {
            is_plain
                || owners
                    .iter()
                    .all(|owner| library::is_well_known(self.project.libraries(), owner))
        })
    }

    /// Whether we know the methods of a type. Also if we do not know what is in
    /// it.
    fn is_well_known(&self, ty: &Type) -> bool {
        let target = ty.with_target().last();
        target.is_none_or(|ty| {
            !ty.is_known()
                || !self.project.is_own(&ty.name)
                    && library::is_well_known(self.project.libraries(), &ty.name)
        })
    }

    /// The dangerous arguments of a function. `said` is what the library files of the user say about
    /// it.
    fn dangers(&self, node: NodeId, first: Option<Value>, said: Option<&Said>) -> Vec<Found> {
        let mut found = self.dangers_by_type(node, first, said);
        let picked = self.matcher.picked_dangers(self.place(node));
        let picked = picked.filter(|(sink, _)| self.is_after(first, &sink.function));
        found.extend(picked.map(|(_, danger)| danger));
        found
    }

    /// The same for the sinks with a name. For a method, the type counts too.
    fn dangers_by_type(
        &self,
        node: NodeId,
        first: Option<Value>,
        said: Option<&Said>,
    ) -> Vec<Found> {
        if self.matcher.sinks.is_empty() {
            return Vec::new();
        }
        let tree = &self.file().tree;
        if matches!(tree.kind(node), Kind::Macro { .. }) {
            return Vec::new();
        }
        let Kind::MethodCall { receiver, .. } = tree.kind(node) else {
            let call = self.place(node);
            let mut found = self.matcher.dangers_by_name(self.project, call, said);
            found.extend(self.dangers_of_parameters(node));
            return found;
        };
        // A `static` has no variable, but somebody wrote down its type.
        let has_type = |owner: &str| {
            let ty = self.type_of(*receiver);
            ty.is_some_and(|ty| {
                ty.with_target()
                    .any(|ty| self.origins.is_type(&ty.name, owner, NameFit::Possible))
            })
        };
        let name = self.name(node);
        let dangers = self.matcher.sinks.get(name).into_iter().flatten();
        let dangers = dangers.filter(|danger| !danger.is_excluded(said));
        let is_lent = |packages: &[&str]| {
            !packages.is_empty()
                && first.is_some_and(|first| self.may_be_lent(node, first, packages))
        };
        let dangers = dangers.filter(|danger| match danger.owner {
            Some(_) if !danger.after_a_dot => false,
            Some(owner) => {
                has_type(owner)
                    || first.is_some_and(|first| self.origins.is_a(first, owner, NameFit::Possible))
                    || is_lent(&danger.used_by)
            }
            None if danger.is_yours => {
                self.fits(node, first, &danger.argument.function)
                    || danger.used_by.iter().any(|package| {
                        first.is_some_and(|first| self.may_be_from(node, first, package))
                    })
            }
            None => self.fits(node, first, &danger.argument.function) || is_lent(&danger.used_by),
        });
        dangers.map(Danger::found).collect()
    }

    /// The dangers of `T::fetch(&client, url)` for a `T: billing::Fetch`, in the library files of the
    /// user.
    fn dangers_of_parameters(&self, node: NodeId) -> Vec<Found> {
        let call = self.place(node);
        let dangers = self.matcher.dangers_of_parameters(self.project, call);
        let dangers = dangers.filter(|(parameter, danger)| {
            let mut packages = danger.used_by.iter();
            packages.any(|package| self.is_bound_by(node, parameter, package))
        });
        dangers.map(|(_, danger)| danger.found()).collect()
    }

    /// Whether the code asks for a trait of this package. Also if nobody knows.
    fn is_bound_by(&self, call: NodeId, parameter: &str, package: &str) -> bool {
        let bounds = self.bounds_of(call, parameter);
        let bounds = bounds.as_ref().as_ref();
        bounds.is_none_or(|names| names.iter().any(|name| is_of_package(name, package)))
    }

    /// Whether a value that a method is called on can be from this package. A library file often has
    /// the name of a trait, or nobody wrote down the type.
    fn may_be_from(&self, call: NodeId, value: Value, package: &str) -> bool {
        let node = match (value, self.file().tree.kind(call)) {
            (Value::In(_, node, _), _) => Some(node),
            // A `static` has no variable.
            (_, Kind::MethodCall { receiver, .. }) => Some(*receiver),
            _ => None,
        };
        if let Some(ty) = node.and_then(|node| self.type_of(node)) {
            return ty.with_target().any(|ty| match ty.parameter() {
                Some(name) => self.is_bound_by(call, name, package),
                None if self.project.is_own(&ty.name) => {
                    let calls = self.project.calls();
                    !calls.has_method(self.project, &ty.name, self.name(call))
                }
                None => is_of_package(&ty.name, package),
            });
        }
        let origins = self.origins.of(value, Through::SameValue);
        let is_from_there = |node: NodeId| {
            let names = self.file().names.globals(self.file().tree.name_node(node));
            names.iter().any(|name| is_of_package(name, package))
        };
        // Too many values have a `get`, so this one has to come from there.
        let is_common = is_common(self.name(call));
        origins.is_empty() && !is_common
            || origins.iter().any(|origin| match *origin {
                MadeFrom::Type(_) => !is_common,
                MadeFrom::Method(_) | MadeFrom::Builder(_) if is_common => false,
                MadeFrom::Method(_) | MadeFrom::Builder(_) => true,
                MadeFrom::Call(node) => {
                    let names = self.file().names.globals(self.file().tree.name_node(node));
                    let is_unknown = |name: &String| {
                        !name.contains("::")
                            || self.project.is_own(name)
                            || self.project.call_is(name, CallFact::Wraps)
                    };
                    is_from_there(node) || !is_common && names.iter().any(is_unknown)
                }
            })
    }

    /// Whether a value can be a database connection of one of these packages.
    /// Those often come out of a pool, and then nobody writes down their type.
    /// `call` is the call of its method.
    fn may_be_lent(&self, call: NodeId, value: Value, packages: &[&str]) -> bool {
        let tree = &self.file().tree;
        let node = match (value, tree.kind(call)) {
            (Value::In(_, node, _), _) => Some(node),
            // A `static` has no variable.
            (_, Kind::MethodCall { receiver, .. }) => Some(*receiver),
            _ => None,
        };
        if let Some(ty) = node.and_then(|node| self.type_of(node)) {
            return self.may_be_connection(call, &ty, packages);
        }
        let libraries = self.project.libraries();
        let is_from_there = |name: &str| library::is_from(libraries, name, packages);
        let names = |node: NodeId| self.file().names.globals(tree.name_node(node)).iter();
        let is_other_type = |ty: &Type| {
            let mut types = ty.with_target();
            types.any(|ty| library::is_other_client(libraries, &ty.name))
        };
        // For `client.get(url).query(a)`, what `client` is.
        let mut start = node;
        while let Some(Kind::MethodCall { receiver, .. }) = start.map(|node| tree.kind(node)) {
            start = Some(*receiver);
        }
        let starts = self.origins.of(value, Through::AnyMethod);
        let is_other = starts.iter().any(|origin| match origin {
            MadeFrom::Type(ty) => is_other_type(ty),
            MadeFrom::Call(node) | MadeFrom::Method(node) => names(*node).any(|name| {
                let owner = name.rsplit_once("::").map_or("", |(owner, _)| owner);
                library::is_other_client(libraries, name)
                    || !self.project.is_own(name)
                        && (library::is_statement_type(owner)
                            || self.project.call_is(name, CallFact::StartsQuery))
            }),
            MadeFrom::Builder(_) => false,
        });
        let start = start.and_then(|start| self.type_of(start));
        if is_other || start.is_some_and(|ty| is_other_type(&ty)) {
            return false;
        }
        self.origins
            .of(value, Through::SameValue)
            .iter()
            .all(|origin| match origin {
                MadeFrom::Type(_) => true,
                // `statement.query(name)` is what everyone should do.
                &(MadeFrom::Call(node) | MadeFrom::Method(node))
                    if library::makes_a_statement(self.name(node)) =>
                {
                    false
                }
                MadeFrom::Method(_) | MadeFrom::Builder(_) => true,
                MadeFrom::Call(node) => names(*node).all(|name| {
                    !name.contains("::")
                        || self.project.is_own(name)
                        || self.project.call_is(name, CallFact::Wraps)
                        || is_from_there(name)
                }),
            })
    }

    /// Whether a type can be a database connection of one of these packages. That
    /// is also so for `T: GenericClient`, and for your own type if `call` is a
    /// method that it does not have.
    fn may_be_connection(&self, call: NodeId, ty: &Type, packages: &[&str]) -> bool {
        ty.with_target().any(|ty| {
            if self.project.is_own(&ty.name) {
                let calls = self.project.calls();
                return !calls.has_method(self.project, &ty.name, self.name(call));
            }
            let is_from =
                |name: &String| library::is_from(self.project.libraries(), name, packages);
            if is_from(&ty.name) {
                return !library::is_statement_type(&ty.name);
            }
            let Some(name) = ty.parameter() else {
                return false;
            };
            let bounds = self.bounds_of(call, name);
            let bounds = bounds.as_ref().as_ref();
            bounds.is_none_or(|names| names.iter().any(is_from))
        })
    }

    /// The full names in what the code asks of a type parameter, or `None` if
    /// there are too many.
    fn bounds_of(&self, call: NodeId, parameter: &str) -> Rc<Option<Vec<String>>> {
        if let Some(known) = self.bounds.borrow().get(parameter) {
            return known.clone();
        }
        let file = self.file();
        let found = file.tree.bounds(call, parameter).map(|nodes| {
            let nodes = nodes.into_iter().flat_map(|id| file.tree.inside(id));
            nodes
                .flat_map(|id| file.names.globals(id))
                .cloned()
                .collect()
        });
        let found = Rc::new(found);
        let mut all = self.bounds.borrow_mut();
        all.insert(parameter.to_owned(), found.clone());
        found
    }

    /// Like [`Sites::fits`], for a setting that hides bugs. One of your own
    /// functions has to have its full name there, so nobody can add another one
    /// that fits by accident.
    fn fits_for_sure(&self, node: NodeId, first: Option<Value>, function: &Function) -> bool {
        let place = self.place(node);
        let is_sure = match &function.called {
            // `impl Entry for ZipFile` can have a `file_name` of its own.
            Called::Method(_) => {
                self.fits_by_type(node, first, function)
                    && self.own_functions(node).is_empty()
                    && !self.is_own(node)
                    && !foreign::can_be_added(self.project, place)
            }
            Called::Name(name) => {
                let names = self.project.full_names(place);
                let is_sure_call = function.own.as_ref().map(|own| own.sure.contains(&place));
                is_sure_call == Some(true)
                    || self.fits_by_type(node, first, function)
                        && (name.starts_with("crate::")
                            || !self.is_own(node)
                            || names.iter().any(|own| own == name))
            }
            Called::Picked(picked) => picked.sure.contains(&place),
            Called::Field(_) | Called::AnyOf(..) | Called::ValueOf(..) => false,
        };
        is_sure && self.is_after(first, function)
    }

    /// Whether a call can be what a rule named. `first` is its first argument.
    fn fits(&self, node: NodeId, first: Option<Value>, function: &Function) -> bool {
        let own = function.own.as_ref();
        (own.is_some_and(|own| own.has(self.place(node)))
            || self.fits_by_type(node, first, function))
            && self.is_after(first, function)
    }

    /// The same, but not if that is only a guess because we do not know a type.
    fn fits_by_type(&self, node: NodeId, first: Option<Value>, function: &Function) -> bool {
        let is_of_type = |name: &str| {
            let (owner, name) = name.rsplit_once("::")?;
            Some(self.name(node) == name && self.origins.is_a(first?, owner, function.fit))
        };
        has_name(self.project, self.place(node), function)
            || match (self.file().tree.kind(node), &function.called) {
                (Kind::MethodCall { .. }, Called::Name(name)) => is_of_type(name) == Some(true),
                _ => false,
            }
    }

    /// See [`Function::after`].
    fn is_after(&self, first: Option<Value>, function: &Function) -> bool {
        function.after.is_none_or(|after| {
            // After `Command::new`, a variable with the type `Command` is fine too.
            let wanted = MadeBy {
                call: Some(after),
                ty: after.rsplit_once("::").map_or(after, |(ty, _)| ty),
                through: Through::AnyMethod,
                fit: function.fit,
            };
            first.is_some_and(|first| self.origins.is_from(first, wanted))
        })
    }
}
