//! Follows data through the whole project.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;
use zeroday_ast::{Concept, Inner, Kind, NodeId, Place, Project, Targets, Tree};

use crate::build::{Given, Setting, given_back};
use crate::constants::{FixedInputs, InputFinder};
use crate::fields::Fields;
use crate::filled::{self, Filled};
use crate::follow::{Hits, Summary, arriving, follow};
use crate::foreign;
use crate::graph::Graph;
use crate::inner_text::Writer;
use crate::library;
use crate::marks::Label;
use crate::picked;
use crate::route::Route;
use crate::site::{Made, Matcher, Sites, may_be, no_checks};
use crate::taint::{Called, Function, NameFit, Origin, Speed, Taint, call, label_of};
use crate::walk::walk;
use crate::ways::Ways;

/// What was found.
#[derive(Debug, Default)]
pub struct Outcome {
    /// The ways from a source to a sink, by where they end. The shortest between any two
    /// places comes before all second ones.
    pub routes: Vec<Route>,
    /// Whether there were far too many routes, so that some are left out.
    pub is_cut: bool,
    /// Functions with too much in them. Some routes through them can be missing.
    pub skipped: Vec<Place>,
    /// Names that so many functions have that data is not followed into each.
    pub common_names: BTreeSet<String>,
    /// Settings that can hide a bug if they are wrong, as text.
    pub settings: Vec<String>,
    /// Settings that make data safe with a short name or with `method`, which one of the
    /// project's own functions has too. That one is not trusted. Each with its setting.
    pub short_names: Vec<(&'static str, String)>,
    /// Settings with a `method` that makes data safe, and the first call where that does not
    /// count, because it can be one of the project's own methods.
    pub not_trusted: Vec<(&'static str, String, Place)>,
    /// Names in settings that the project does not have, and searches of a rule that
    /// found nothing. Each with its setting.
    pub unused: Vec<(&'static str, String)>,
    /// Code in `trusted_check` that is no check, such as `n > 0`. It makes nothing safe. Each with
    /// its setting, and what the rule calls it.
    pub no_checks: Vec<(&'static str, String, Vec<Place>)>,
    /// What [`Options::inner`] asks for, by function.
    pub inner: Vec<(Place, String)>,
}

/// How many different sets of `true` and `false` a function is read for. If
/// there are more, it is read once for all of them.
const MAX_INPUTS: usize = 16;

/// How many routes to keep. A rule cannot report more than half of that.
const MAX_ROUTES: usize = 20_000;

/// How often functions that call each other are read. Real ones need three or
/// four rounds. The scan says where this is not enough.
const MAX_ROUNDS: usize = 50;

/// How many parts of summaries to look at for functions that call each other.
/// If hundreds of them do, each round takes seconds.
const MAX_LOOKUPS: usize = 50_000_000;

/// How to look for routes.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Ignore settings that can hide something.
    pub is_strict: bool,
    /// Also go through code that is only compiled for tests. Nobody outside can
    /// get data into that.
    pub with_tests: bool,
    /// If there are thousands of ways, give all of them, and not only the shortest.
    pub every_way: bool,
    /// How long a route can be. The middle of a longer one is left out.
    pub max_steps: usize,
    /// What to write down about each function, to compare two versions of zeroday.
    pub inner: Inner,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            is_strict: false,
            with_tests: false,
            every_way: false,
            max_steps: 50,
            inner: Inner::Nothing,
        }
    }
}

/// Finds the ways from a source to a sink.
///
/// # Panics
///
/// If there is no source or no sink. Such a rule could never find anything.
pub fn find_routes(project: &Project, taint: &Taint, options: Options) -> Outcome {
    assert!(!taint.sources.is_empty(), "a Taint needs a source");
    let has_sink = !taint.sinks.is_empty() || !taint.concepts.is_empty();
    assert!(has_sink, "a Taint needs a sink");
    let used = match options.is_strict {
        true => &taint.clone().strict(),
        false => taint,
    };
    let used = &picked::find(project, used.clone());
    let mut matcher = Matcher::new(project, used);
    let mut outcome = Outcome {
        settings: taint.risky_settings(),
        short_names: short_names(project, used),
        unused: unused(project, used),
        no_checks: no_checks(project, used),
        ..Outcome::default()
    };
    let is_wanted = |function: &Place| {
        let file = project.file(function.file);
        options.with_tests || !file.is_only_a_test(function.node)
    };
    matcher.set_made(made_from_requests(project, &matcher, is_wanted));
    if used.through_fields {
        fill_fields(project, &mut matcher, is_wanted);
    }
    let mut sources = functions_with_a_source(project, &matcher);
    sources.retain(is_wanted);
    if sources.is_empty() {
        return outcome;
    }
    let ends = functions_with_a_sink(project, &matcher);
    let mut work = Work::new(project, &matcher, &sources, Some(&ends), is_wanted);
    let mut ways = Ways::new(options.every_way, MAX_ROUTES);
    outcome.not_trusted = work.not_trusted();
    work.wanted = options.inner;
    work.read_all(&mut ways, &HashSet::new());
    let mut ways = ways.sorted();
    outcome.is_cut = ways.len() > MAX_ROUTES;
    ways.truncate(MAX_ROUTES);
    outcome.skipped = work.skipped;
    outcome.skipped.sort();
    outcome.common_names = work.common_names;
    outcome.inner = work.inner;
    let routes = ways.par_iter().map(|way| Route {
        more_ways: way.more,
        is_extra: way.is_extra,
        ..way.trail.route(project, options.max_steps)
    });
    outcome.routes = routes.collect();
    outcome.routes.sort_by_key(|route| {
        let ends = [route.stops.last(), route.stops.first()];
        // A rule can only report so many, so the ones to show come first.
        let ends = ends.map(|stop| stop.map(|stop| stop.place));
        (route.is_extra, ends)
    });
    outcome
}

/// Reads the methods that make one of the project's own types from a request, such as
/// `from_request_parts`. Often most of a `User` comes from the database, and not from the
/// visitor.
fn made_from_requests(
    project: &Project,
    matcher: &Matcher,
    is_wanted: impl Fn(&Place) -> bool,
) -> HashMap<Place, Made> {
    let mut makers = matcher.makers();
    makers.retain(&is_wanted);
    let mut used = makers.clone();
    let mut todo: Vec<Place> = makers.iter().copied().collect();
    while let Some(function) = todo.pop() {
        for call in targets_of(project, matcher, function) {
            let new = call.functions.into_iter();
            todo.extend(new.filter(|&to| is_wanted(&to) && used.insert(to)));
        }
    }
    if makers.is_empty() {
        return HashMap::new();
    }
    let mut work = Work::new(project, matcher, &makers, None, |place| {
        used.contains(place)
    });
    work.read_all(&mut Ways::new(false, 0), &makers);
    let made = work.functions.iter().zip(&work.summaries);
    let made = made.filter(|(function, _)| makers.contains(&function.place));
    let made = made.filter_map(|(function, summaries)| {
        let summary = summaries.get(&FixedInputs::new())?;
        // The first input is the request, whatever its type is. The second one is what the
        // server has.
        let marks = summary
            .result
            .iter()
            .filter(|(_, mark, _)| matches!(mark.label, Label::Source(_) | Label::Input(0)));
        let parts = marks.map(|(_, mark, trail)| (mark.at, trail.clone()));
        (!summary.is_cut).then(|| (function.place, parts.collect()))
    });
    made.collect()
}

/// Reads all functions to find out what they put into the fields of the project's own types.
/// Another function can take that out again, and put it into another type.
fn fill_fields(project: &Project, matcher: &mut Matcher, is_wanted: impl Fn(&Place) -> bool) {
    /// How many types the data can go through, one after the other.
    const MAX_TYPES: usize = 3;

    let holders = filled::holders(project, &matcher.fields);
    for _ in 0..MAX_TYPES {
        let mut sources = functions_with_a_source(project, matcher);
        sources.retain(&is_wanted);
        let mut work = Work::new(project, matcher, &sources, None, &is_wanted);
        let all = work.functions.iter().map(|function| function.place);
        let all: HashSet<Place> = all.collect();
        work.read_all(&mut Ways::new(false, 0), &all);
        let mut filled = Filled::default();
        for (function, summaries) in work.functions.iter().zip(&work.summaries) {
            if let Some(summary) = summaries.get(&FixedInputs::new()) {
                let known = &matcher.filled;
                filled.add(project, &matcher.fields, function.place, summary, known);
            }
        }
        filled.spread(&holders, &matcher.fields);
        if !matcher.filled.add_new(filled) {
            break;
        }
    }
}

/// The functions with something that a rule calls a source.
fn functions_with_a_source(project: &Project, matcher: &Matcher) -> HashSet<Place> {
    let files: Vec<_> = project.files().collect();
    let found = files.par_iter().flat_map_iter(|&(id, file)| {
        let place = move |node| Place { file: id, node };
        let is_source = move |node: &NodeId| match file.tree.kind(*node) {
            Kind::Param { .. } => matcher.is_source(project, place(*node)),
            Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Path { .. } => {
                matcher.may_be_source(project, place(*node))
                    || matcher.given_by_type(project, place(*node)).is_some()
            }
            _ => matcher.is_picked_source(place(*node)),
        };
        let functions = file.tree.nodes().filter(is_source);
        let functions = functions.filter_map(move |node| function_around(&file.tree, node));
        functions.map(place)
    });
    found.collect()
}

/// The functions with something that can be a sink.
fn functions_with_a_sink(project: &Project, matcher: &Matcher) -> HashSet<Place> {
    let files: Vec<_> = project.files().collect();
    let found = files.par_iter().flat_map_iter(|&(id, file)| {
        let place = move |node| Place { file: id, node };
        let nodes = file.tree.nodes();
        let sinks = nodes.filter(move |&node| matcher.may_be_sink(project, place(node)));
        let functions = sinks.filter_map(move |node| function_around(&file.tree, node));
        functions.map(place)
    });
    found.collect()
}

/// The function that some code is in, or the constant.
fn function_around(tree: &Tree, node: NodeId) -> Option<NodeId> {
    let mut around = tree.around(node);
    around.find(|&id| matches!(tree.kind(id), Kind::Function { .. } | Kind::Global { .. }))
}

/// The calls in a function, each with the functions of the project that it can go to. The `from`
/// that a `row.into()` runs is one too.
fn targets_of(
    project: &Project,
    matcher: &Matcher,
    function: Place,
) -> impl Iterator<Item = Targets> {
    let calls = project.calls();
    let unnamed = calls.unnamed_targets_of(function).filter(move |call| {
        let node = call.node;
        let unnamed = Unnamed::of(project, Place { node, ..function });
        call.is_sure() && unnamed.is_some_and(|unnamed| unnamed.is_followed(matcher))
    });
    let guess = |call: Place| foreign::guess(project, call);
    calls.targets_of(function, guess).chain(unnamed)
}

/// A function that runs without a name for it, and that data can go into.
#[derive(Clone, Copy, PartialEq)]
enum Unnamed {
    /// The `from` for the error of `load()?`.
    ForError,
    /// The `from` in `row.into()`.
    Conversion,
}

impl Unnamed {
    fn of(project: &Project, code: Place) -> Option<Self> {
        let tree = &project.file(code.file).tree;
        match tree.kind(code.node) {
            Kind::OrReturn { .. } => Some(Unnamed::ForError),
            Kind::MethodCall { method, .. } => {
                let is_one = library::turns_into_another(tree.text(*method));
                is_one.then_some(Unnamed::Conversion)
            }
            _ => None,
        }
    }

    /// Whether the rule wants to know what happens there.
    fn is_followed(self, matcher: &Matcher) -> bool {
        self == Unnamed::Conversion || matcher.taint.through_errors
    }
}

/// See [`Outcome::short_names`].
fn short_names(project: &Project, taint: &Taint) -> Vec<(&'static str, String)> {
    // `Safe` can also be the function that makes a `struct Safe(String)`.
    let is_function = |at: &Place| {
        let file = project.file(at.file);
        let code = file.tree.kind(at.node);
        matches!(code, Kind::Function { .. } | Kind::TypeDef { .. }) && !file.is_test(at.node)
    };
    let is_method = |at: &Place| project.file(at.file).tree.is_method(at.node);
    let is_short = |name: &str| !name.starts_with("crate::") && !project.is_own(name);
    let is_from_rule = |name: &str| !taint.library_names.contains(name);
    let safe = taint
        .functions()
        .filter(|(_, function)| function.fit == NameFit::Sure && is_from_rule(&function.label()));
    let short = safe.filter(|(_, function)| match &function.called {
        Called::Name(name) => is_short(name) && project.named(name).iter().any(is_function),
        Called::Method(name) => {
            let mut own = project.named(name).into_iter();
            own.any(|at| is_function(&at) && is_method(&at))
        }
        // A macro, which nobody trusts either if it can be one of the project's own.
        Called::Picked(picked) => {
            picked.label.ends_with('!') && is_short(&picked.label) && !picked.maybe.is_empty()
        }
        _ => false,
    });
    short
        .map(|(setting, function)| (setting, function.label()))
        .collect()
}

/// The calls that a library file of the user describes and that nothing in the project can be, with
/// the name of the file.
pub fn unused_calls(project: &Project) -> Vec<(&'static str, &'static str)> {
    let described = project.libraries().yours().iter();
    let described =
        described.flat_map(|file| file.described().iter().map(move |call| (file, call)));
    let files: Vec<_> = project.files().collect();
    let is_used = |name: &'static str| {
        let function = picked::possible(project, name);
        if let Some(picked) = function.picked() {
            return !picked.is_empty();
        }
        let last = name.rsplit("::").next().unwrap_or(name);
        files.par_iter().any(|&(id, file)| {
            file.tree.nodes().any(|node| match file.tree.kind(node) {
                // Nobody may know the type of `client`, so that can be it.
                Kind::MethodCall { method, .. } if file.tree.text(*method) == last => true,
                _ => may_be(project, Place { file: id, node }, &function),
            })
        })
    };
    let unused = described.filter(|(_, call)| !is_used(call.name));
    unused.map(|(file, call)| (file.name, call.name)).collect()
}

/// Whether a library file describes a call that does this.
fn is_known(project: &Project, concept: Concept) -> bool {
    let libraries = project.libraries();
    let yours = libraries.yours().iter();
    let yours = yours.flat_map(|file| file.described().iter().map(|call| &call.effect));
    let ours = libraries.entries().iter().map(|entry| &entry.effect);
    let mut does = yours.chain(ours).flat_map(|effect| &effect.does);
    does.any(|&(other, _)| other == concept)
}

/// The same as [`Outcome::unused`], for a [`Taint`] that nobody follows.
pub fn unused_names(project: &Project, taint: &Taint) -> Vec<(&'static str, String)> {
    unused(project, &picked::find(project, taint.clone()))
}

/// The names in settings that do not exist, and what a rule looked for without finding
/// anything. Only names of the project, because not everyone uses every library.
fn unused(project: &Project, taint: &Taint) -> Vec<(&'static str, String)> {
    let functions = taint.functions().flat_map(|(setting, function)| {
        let after = function.after.map(call);
        let all = [Some(function.clone()), after].into_iter().flatten();
        all.map(move |function| (setting, function.label(), Named::Function(function)))
    });
    let is_own_name = |name: &str| {
        let is_own = name.starts_with("crate::") || name.contains('/');
        is_own || project.is_own(name) && !taint.library_names.contains(name)
    };
    let types = taint.sources.iter().filter_map(|source| match source.0 {
        Origin::InputOfType(ty) => Some(("source", ty.to_owned(), Named::Type(ty))),
        _ => None,
    });
    let own = functions
        .chain(types)
        .filter(|(_, name, named)| match named {
            Named::Function(function) => match function.picked() {
                Some(picked) => picked.is_own,
                None => is_own_name(name),
            },
            Named::Type(_) => is_own_name(name),
        });
    let files: Vec<_> = project.files().collect();
    let is_used = |named: &Named| {
        if let Named::Function(function) = named
            && let Some(picked) = function.picked()
        {
            return !picked.is_empty();
        }
        files.par_iter().any(|&(id, file)| {
            file.tree.nodes().any(|node| match named {
                Named::Function(function) => may_be(project, Place { file: id, node }, function),
                Named::Type(ty) => {
                    let is_type = matches!(file.tree.kind(node), Kind::NamedType { .. });
                    let mut names = file.names.globals(node).iter();
                    is_type && names.any(|name| project.name_ends_with(name, ty))
                }
            })
        })
    };
    let unused = own.filter(|(_, name, named)| !is_used(named) && !exists(project, name));
    let unused = unused.map(|(setting, name, _)| (setting, name));
    // Nothing does it in any library file, so this can be a typo.
    let unknown = taint
        .concepts
        .iter()
        .filter(|&&concept| !is_known(project, concept));
    let unknown = unknown.map(|&concept| ("sink", label_of(concept)));
    unused.chain(unknown).collect()
}

/// Whether the project defines this function, macro, type or field.
fn exists(project: &Project, name: &str) -> bool {
    let is_field = || {
        let (owner, field) = name.rsplit_once("::")?;
        let number: Option<usize> = field.parse().ok();
        let types = project.named(owner).into_iter();
        let mut types = types.filter_map(|at| {
            let tree = &project.file(at.file).tree;
            match tree.kind(at.node) {
                Kind::TypeDef { parts, .. } => Some((tree, parts)),
                _ => None,
            }
        });
        Some(types.any(|(tree, parts)| {
            let mut names = parts.iter().filter_map(|&part| tree.kind(part).name());
            number.is_some_and(|number| number < parts.len())
                || names.any(|name| tree.text(name) == field)
        }))
    };
    project.has(name) || is_field() == Some(true)
}

/// Something of the project that a setting names.
enum Named {
    Function(Function),
    Type(&'static str),
}

/// One function that has to be read.
struct Job {
    place: Place,
    /// Functions that call each other have the same group. A function comes
    /// after all groups it calls.
    group: usize,
    /// The project's own functions that each call can go to, by number.
    targets: HashMap<NodeId, Vec<usize>>,
}

struct Work<'a> {
    project: &'a Project,
    matcher: &'a Matcher<'a>,
    functions: Vec<Job>,
    /// Lists of groups, and a group is a list of function numbers. Each list only
    /// calls those before it, so all groups in a list can be read at the same
    /// time.
    levels: Vec<Vec<Vec<usize>>>,
    /// What each function gives back, for those that we know.
    given: HashMap<Place, Vec<Given>>,
    /// For each function, the known inputs it is read for. The first set is
    /// always empty.
    inputs: Vec<BTreeSet<FixedInputs>>,
    summaries: Vec<BTreeMap<FixedInputs, Summary>>,
    /// See [`Outcome`].
    skipped: Vec<Place>,
    common_names: BTreeSet<String>,
    /// See [`Options::inner`].
    wanted: Inner,
    inner: Vec<(Place, String)>,
}

/// What we know about one function.
#[derive(Clone, Default)]
struct Known {
    /// For each set of known inputs.
    summaries: BTreeMap<FixedInputs, Summary>,
    hits: Hits,
}

/// The summary of a function for some known inputs. If nobody looked at it with these, the one that
/// knows nothing about them is also right.
fn summary_for<'a>(
    summaries: &'a BTreeMap<FixedInputs, Summary>,
    inputs: &FixedInputs,
) -> Option<&'a Summary> {
    let found = summaries.get(inputs);
    found.or_else(|| summaries.get(&FixedInputs::new()))
}

impl Known {
    /// Whether something was left out. Only the first set of inputs has the hits,
    /// so that one has to be there.
    fn is_cut(&self) -> bool {
        !self.summaries.contains_key(&FixedInputs::new())
            || self.summaries.values().any(|summary| summary.is_cut)
    }

    /// See [`Summary::add_earlier`].
    fn add_earlier(&mut self, earlier: Known, fields: &Fields) {
        for (inputs, summary) in earlier.summaries {
            if let Some(ours) = self.summaries.get_mut(&inputs) {
                ours.add_earlier(summary, fields);
            }
        }
    }

    fn is_like(&self, other: &Self) -> bool {
        let (ours, theirs) = (self.summaries.values(), other.summaries.values());
        self.summaries.len() == other.summaries.len() && ours.zip(theirs).all(|(a, b)| a.is_like(b))
    }
}

/// The functions that matter, in groups that call each other. A group comes after
/// those it calls.
///
/// A function matters if a source and a sink are in it, or in something it calls. So does
/// everything that those functions call. The ones that are not wanted are left out. Constants
/// are functions without inputs here.
fn functions_that_matter(
    project: &Project,
    matcher: &Matcher,
    sources: &HashSet<Place>,
    sinks: Option<&HashSet<Place>>,
    is_wanted: impl Fn(&Place) -> bool,
) -> Vec<Vec<Place>> {
    let mut order = project.calls().in_order_with(
        |call| foreign::guess(project, call),
        |code| Unnamed::of(project, code).is_some_and(|one| one.is_followed(matcher)),
    );
    let targets_of = |&place: &Place| targets_of(project, matcher, place);
    order.iter_mut().for_each(|group| group.retain(&is_wanted));
    order.retain(|group| !group.is_empty());
    // Those that lead to one of `ends`.
    let leads_to = |ends: &HashSet<Place>, with_unknown: bool| {
        let mut found = ends.clone();
        for group in &order {
            let mut targets = group.iter().flat_map(targets_of);
            let is_it = group.iter().any(|place| ends.contains(place))
                || targets.any(|call| {
                    let is_known = call.functions.iter().any(|to| found.contains(to));
                    is_known || with_unknown && call.is_cut
                });
            if is_it {
                found.extend(group);
            }
        }
        found
    };
    let with_source = leads_to(sources, false);
    let mut needed = with_source.clone();
    // Without a sink in it or below it, a function only matters to those that call it. If too
    // many functions share a name, nobody knows what is below it.
    if let Some(sinks) = sinks {
        let harmful = leads_to(sinks, true);
        needed.retain(|place| harmful.contains(place));
    }
    for group in order.iter().rev() {
        if group.iter().any(|place| needed.contains(place)) {
            needed.extend(group);
            let targets = group.iter().flat_map(targets_of);
            let targets = targets.flat_map(|call| call.functions);
            // Nothing can come out of the other constants.
            let matters = |to: &Place| with_source.contains(to) || !project.is_constant(*to);
            needed.extend(targets.filter(matters));
        }
    }
    let groups = order.into_iter().filter(|group| needed.contains(&group[0]));
    groups.collect()
}

impl<'a> Work<'a> {
    fn new(
        project: &'a Project,
        matcher: &'a Matcher<'a>,
        sources: &HashSet<Place>,
        sinks: Option<&HashSet<Place>>,
        is_wanted: impl Fn(&Place) -> bool,
    ) -> Self {
        let groups = functions_that_matter(project, matcher, sources, sinks, is_wanted);
        let places = groups.iter().flatten();
        let numbers: HashMap<Place, usize> = places.zip(0..).map(|(&p, n)| (p, n)).collect();
        let mut functions: Vec<Job> = Vec::new();
        let mut common_names = BTreeSet::new();
        let mut levels: Vec<Vec<Vec<usize>>> = Vec::new();
        let mut level_of: Vec<usize> = Vec::new();
        for (number, group) in groups.iter().enumerate() {
            let mut level = 0;
            for &place in group {
                let targets = targets_of(project, matcher, place).map(|call| {
                    if call.is_cut {
                        let tree = &project.file(place.file).tree;
                        let name = tree.kind(tree.name_node(call.node)).name();
                        common_names.extend(name.map(|name| tree.text(name).to_owned()));
                    }
                    let at = Place {
                        node: call.node,
                        ..place
                    };
                    // Without the type of `x` in `x.save(y)`, that of `y` can still say more.
                    let fits =
                        |to: &&Place| call.is_sure() || matcher.fields.fits(project, at, **to);
                    let to = call.functions.iter().filter(fits);
                    let to = to.filter_map(|to| numbers.get(to).copied());
                    (call.node, to.collect::<Vec<usize>>())
                });
                let targets: HashMap<NodeId, Vec<usize>> = targets.collect();
                for to in targets.values().flatten() {
                    if let Some(below) = functions.get(*to).map(|f| f.group)
                        && below != number
                    {
                        level = level.max(level_of[below] + 1);
                    }
                }
                functions.push(Job {
                    place,
                    group: number,
                    targets,
                });
            }
            level_of.push(level);
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(group.iter().map(|place| numbers[place]).collect());
        }
        let count = functions.len();
        Work {
            project,
            matcher,
            functions,
            levels,
            given: HashMap::new(),
            inputs: vec![BTreeSet::from([FixedInputs::new()]); count],
            summaries: vec![BTreeMap::new(); count],
            skipped: Vec::new(),
            common_names,
            wanted: Inner::Nothing,
            inner: Vec::new(),
        }
    }

    /// See [`Outcome::not_trusted`].
    fn not_trusted(&self) -> Vec<(&'static str, String, Place)> {
        let safe = self.matcher.taint.functions();
        let safe = safe.filter(|(_, function)| function.fit == NameFit::Sure);
        let mut settings: BTreeMap<&str, Vec<&'static str>> = BTreeMap::new();
        for (setting, function) in safe {
            if let Called::Method(name) = function.called {
                settings.entry(name).or_default().push(setting);
            }
        }
        if settings.is_empty() {
            return Vec::new();
        }
        let mut first: BTreeMap<(&'static str, &str), Place> = BTreeMap::new();
        for Job { place, targets, .. } in &self.functions {
            let tree = &self.project.file(place.file).tree;
            for (&node, to) in targets {
                let Kind::MethodCall { method, .. } = *tree.kind(node) else {
                    continue;
                };
                let name = tree.text(method);
                let Some(settings) = settings.get(name) else {
                    continue;
                };
                let call = Place { node, ..*place };
                if to.is_empty() && !foreign::can_be_added(self.project, call) {
                    continue;
                }
                for &setting in settings {
                    let first = first.entry((setting, name)).or_insert(call);
                    *first = call.min(*first);
                }
            }
        }
        let first = first.into_iter();
        first
            .map(|((setting, name), call)| (setting, name.to_owned(), call))
            .collect()
    }

    fn graph(&self, number: usize) -> Option<Graph> {
        self.with_setting(number, Graph::of)
    }

    /// Runs something with what the graph of a function depends on.
    fn with_setting<T>(
        &self,
        number: usize,
        run: impl Fn(Setting, &HashSet<NodeId>, Place) -> Option<T>,
    ) -> Option<T> {
        let Job { place, targets, .. } = &self.functions[number];
        let tree = &self.project.file(place.file).tree;
        let is_constant = |to: &usize| self.project.is_constant(self.functions[*to].place);
        let constants = targets.iter().filter(|(node, to)| {
            matches!(tree.kind(**node), Kind::Path { .. }) && to.iter().any(is_constant)
        });
        let constants = constants.map(|(&node, _)| node).collect();
        let setting = Setting {
            project: self.project,
            fields: &self.matcher.fields,
            shared_types: &self.matcher.shared_types,
            picked: &self.matcher.picked,
            compared: &self.matcher.compared,
            may_be_source: &|call| self.matcher.may_be_source(self.project, call),
            errors: self.matcher.errors.as_ref(),
            through_fields: self.matcher.taint.through_fields,
            given: &self.given,
        };
        run(setting, &constants, *place)
    }

    /// Finds out what each function gives back of its inputs, from the bottom up. See [`Given`].
    fn find_given(&mut self) {
        for level in &self.levels {
            let functions = level.par_iter().flatten().filter_map(|&number| {
                let place = self.functions[number].place;
                let tree = &self.project.file(place.file).tree;
                // One that gives a new value has nothing of its inputs, so that would only take time.
                let can_give = matches!(
                    tree.kind(place.node),
                    Kind::Function {
                        result: Some(_),
                        body: Some(_),
                        ..
                    }
                ) && !self
                    .matcher
                    .shared_types
                    .gives_a_new_one(self.project, place);
                let given = || self.with_setting(number, given_back);
                Some((place, can_give.then(given)??))
            });
            let found: Vec<_> = functions.collect();
            self.given.extend(found);
        }
    }

    /// The calls in a function.
    fn sites<'b>(&'b self, number: usize, graph: &'b Graph) -> Sites<'b> {
        let function = &self.functions[number];
        let file = function.place.file;
        Sites::new(self.project, self.matcher, graph, file, &function.targets)
    }

    /// Finds the sets of `true` and `false` each function is called with. A
    /// function comes after all that call it, because they can pass on what they
    /// got.
    fn find_known_inputs(&mut self) {
        for level in (0..self.levels.len()).rev() {
            let functions: Vec<usize> = self.levels[level].iter().flatten().copied().collect();
            // All callers were looked at, so these are complete now.
            for &number in &functions {
                if self.inputs[number].len() > MAX_INPUTS {
                    self.inputs[number] = BTreeSet::from([FixedInputs::new()]);
                }
            }
            let found = functions.par_iter().flat_map_iter(|&number| {
                let graph = self.graph(number);
                let mut found = HashMap::new();
                for graph in graph.iter() {
                    let sites = self.sites(number, graph);
                    for inputs in &self.inputs[number] {
                        let mut finder = InputFinder {
                            sites: &sites,
                            inputs,
                            found: &mut found,
                            max: MAX_INPUTS + 1,
                        };
                        walk(graph, &mut finder);
                    }
                }
                let group = self.functions[number].group;
                found.retain(|&to, _| self.functions[to].group != group);
                found
            });
            for (to, inputs) in found.collect::<Vec<_>>() {
                self.inputs[to].extend(inputs);
            }
        }
    }

    /// Reads every function, from the bottom up. Only the summaries of `kept` are still there
    /// after it.
    fn read_all(&mut self, ways: &mut Ways, kept: &HashSet<Place>) {
        /// Each function can have a thousand hits, so not all are kept at once.
        const AT_ONCE: usize = 1_000;

        self.find_given();
        if self.matcher.taint.speed == Speed::Precise {
            self.find_known_inputs();
        }
        let levels = std::mem::take(&mut self.levels);
        let mut not_needed = self.not_needed_after(&levels);
        for (number, level) in levels.iter().enumerate() {
            for groups in level.chunks(AT_ONCE) {
                let read = groups.par_iter().map(|group| self.read_group(group));
                let read: Vec<Vec<Known>> = read.collect();
                for (&number, read) in groups.iter().flatten().zip(read.into_iter().flatten()) {
                    if read.is_cut() {
                        self.skipped.push(self.functions[number].place);
                    }
                    self.summaries[number] = read.summaries;
                    read.hits.into_values().for_each(|trail| ways.add(trail));
                }
                self.write_inner(groups);
            }
            for function in std::mem::take(&mut not_needed[number]) {
                if !kept.contains(&self.functions[function].place) {
                    self.summaries[function].clear();
                }
            }
        }
    }

    /// Writes down what is known about functions that were just read, if somebody asked. This reads
    /// them again, so that nothing is slower if nobody did.
    fn write_inner(&mut self, groups: &[Vec<usize>]) {
        if self.wanted == Inner::Nothing {
            return;
        }
        let function = |number: usize| self.functions[number].place;
        let writer = Writer::new(self.project, &self.matcher.fields, &function);
        let numbers: Vec<usize> = groups.iter().flatten().copied().collect();
        let inner = numbers.into_par_iter().filter_map(|number| {
            let place = function(number);
            let text = || self.inner_of(number, &writer);
            Some((place, self.wanted.of(self.project, place, text)?))
        });
        let inner: Vec<(Place, String)> = inner.collect();
        self.inner.extend(inner);
    }

    fn inner_of(&self, number: usize, writer: &Writer) -> String {
        let Some(graph) = self.graph(number) else {
            return "too long".to_owned();
        };
        let sites = self.sites(number, &graph);
        let lookup =
            |number: usize, inputs: &FixedInputs| summary_for(&self.summaries[number], inputs);
        let mut text = writer.calls(&sites);
        for (inputs, summary) in &self.summaries[number] {
            text += &format!("\nfor {inputs:?}\n{}", writer.summary(summary));
            let arriving = arriving(&sites, inputs, &lookup);
            text += &writer.arriving(sites.file_id, &arriving);
        }
        text
    }

    /// For each level, the functions that nobody calls after it.
    fn not_needed_after(&self, levels: &[Vec<Vec<usize>>]) -> Vec<Vec<usize>> {
        let mut last = vec![0; self.functions.len()];
        for (number, level) in levels.iter().enumerate() {
            for &function in level.iter().flatten() {
                last[function] = number;
                for &to in self.functions[function].targets.values().flatten() {
                    last[to] = number;
                }
            }
        }
        let mut found = vec![Vec::new(); levels.len()];
        for (function, last) in last.into_iter().enumerate() {
            found[last].push(function);
        }
        found
    }

    /// Reads functions that call each other, until nothing new turns up.
    fn read_group(&self, group: &[usize]) -> Vec<Known> {
        let graphs: Vec<Option<Graph>> = group.iter().map(|&number| self.graph(number)).collect();
        let members: HashMap<usize, usize> = group.iter().copied().zip(0..).collect();
        // Who has to be read again if a member changes.
        let mut callers: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); group.len()];
        for (index, number) in group.iter().enumerate() {
            for to in self.functions[*number].targets.values().flatten() {
                if let Some(&to) = members.get(to) {
                    callers[to].insert(index);
                }
            }
        }
        // At first, nothing comes out of a function that calls itself. One that is
        // too long has no summary, which says that we know nothing about it.
        let start = |graph: &Option<Graph>| {
            let nothing = graph
                .iter()
                .map(|_| (FixedInputs::new(), Summary::default()));
            Known {
                summaries: nothing.collect(),
                hits: Hits::new(),
            }
        };
        let mut known: Vec<Known> = graphs.iter().map(start).collect();
        let sites = group.iter().zip(&graphs);
        let sites = sites.map(|(&number, graph)| Some(self.sites(number, graph.as_ref()?)));
        let sites: Vec<Option<Sites>> = sites.collect();
        let mut todo: BTreeSet<usize> = (0..group.len()).collect();
        let lookups = AtomicUsize::new(0);
        'rounds: for _ in 0..MAX_ROUNDS {
            let mut next = BTreeSet::new();
            while let Some(index) = todo.pop_first() {
                if lookups.load(Ordering::Relaxed) > MAX_LOOKUPS {
                    break 'rounds;
                }
                let Some(sites) = &sites[index] else {
                    continue;
                };
                let mut read = self.read(group[index], sites, &members, &known, &lookups);
                let earlier = std::mem::take(&mut known[index]);
                read.add_earlier(earlier.clone(), &self.matcher.fields);
                let is_new = !read.is_like(&earlier);
                known[index] = read;
                if is_new {
                    for &caller in &callers[index] {
                        match caller > index {
                            true => todo.insert(caller),
                            false => next.insert(caller),
                        };
                    }
                }
            }
            if next.is_empty() {
                return known;
            }
            todo = next;
        }
        let summaries = known
            .iter_mut()
            .flat_map(|read| read.summaries.values_mut());
        summaries.for_each(|summary| summary.is_cut = true);
        known
    }

    /// Reads one function. `known` is what we have so far about its group, by the
    /// index in `members`. Adds to `lookups` how much of that it looked at.
    fn read(
        &self,
        number: usize,
        sites: &Sites,
        members: &HashMap<usize, usize>,
        known: &[Known],
        lookups: &AtomicUsize,
    ) -> Known {
        let lookup = |number: usize, inputs: &FixedInputs| {
            let summaries = match members.get(&number) {
                Some(&index) => &known[index].summaries,
                None => &self.summaries[number],
            };
            let found = summary_for(summaries, inputs);
            lookups.fetch_add(found.map_or(0, Summary::len), Ordering::Relaxed);
            found
        };
        let mut read = Known::default();
        for inputs in &self.inputs[number] {
            if let Some((summary, found)) = follow(sites, inputs, &lookup) {
                read.summaries.insert(inputs.clone(), summary);
                // Nothing is known in the first set, so it has the hits of all
                // others.
                if inputs.is_empty() {
                    read.hits = found;
                }
            }
        }
        read
    }
}
