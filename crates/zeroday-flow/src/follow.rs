//! Follows marks through one function.
//!
//! A mark says where the data in a value comes from. That is untrusted data, or
//! one of the inputs of the function. In
//!
//! ```ignore
//! fn like(column: &str, term: &str) -> String { format!("{column} LIKE '{term}'") }
//! ```
//!
//! the result has the marks of input 0 and 1. The [`Summary`] keeps that for the callers.
//! Untrusted data that reaches a sink is found on the same pass.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use zeroday_ast::{CallFact, InMap, Kind, NodeId, Passes, Place, Through, Type};

use crate::constants::{Constants, FixedInputs};
use crate::fields::{Fields, Meeting, Path};
use crate::filled;
use crate::graph::{Action, Call, Graph, Handed, Needed, StepId, Test, Value, Var};
use crate::letters;
use crate::library;
use crate::marks::{Label, Mark, Marked};
use crate::route::{ByField, Stop, Trail};
use crate::site::{Output, PassedFunction, Site, Sites, Untrusted};
use crate::walk::{Analysis, walk};

/// The answer, which is a yes for `true`, `Ok` and `Some`. Then the number of the input that is
/// safe after that, and the field in there, such as `. name`.
type Checks = BTreeSet<(bool, usize, String)>;

/// What callers have to know about a function.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// What reaches the result, and how.
    pub result: Marked<(), Trail>,
    /// What is written to an input, such as `list: &mut Vec<u8>`, by its number.
    pub changes: Marked<usize, Trail>,
    /// Which inputs it can write to, also if it writes nothing that matters.
    pub writable: Vec<usize>,
    /// Which inputs reach a sink, and where that is. The mark says which part of the
    /// input does.
    pub sinks: Marked<(usize, Place), Trail>,
    /// The data that it calls an input with, as in
    /// `fn each(f: impl Fn(String)) { f(read()) }`. Has the number of the input
    /// that is called, and which of its own inputs gets the data. That is `None` if
    /// it can be any of them, as in `names.for_each(f)`.
    pub given: Marked<(usize, Option<usize>), Trail>,
    /// The inputs that can also be called with something that is not in `given`, such as one
    /// that is kept for later.
    pub kept: BTreeSet<usize>,
    /// What is in values of the project's own types that go to code which we cannot read, by the
    /// full name of the type. That can give them to any other function. Only if a rule goes
    /// [`through_fields`](crate::Taint::through_fields).
    pub given_away: BTreeMap<String, Marked<(), Trail>>,
    /// The inputs that are safe after some answer. `None` before the function is read.
    pub checks: Option<Checks>,
    /// Whether something was left out, because there was too much.
    pub is_cut: bool,
}

impl Summary {
    /// Whether two summaries say the same, apart from the routes.
    pub fn is_like(&self, other: &Self) -> bool {
        self.result.is_like(&other.result)
            && self.changes.is_like(&other.changes)
            && self.sinks.is_like(&other.sinks)
            && self.given.is_like(&other.given)
            && self.kept == other.kept
            && self.given_away.keys().eq(other.given_away.keys())
            && self
                .given_away
                .values()
                .zip(other.given_away.values())
                .all(|(own, other)| own.is_like(other))
            && self.checks == other.checks
    }

    /// How much callers have to look at.
    pub fn len(&self) -> usize {
        let given_away = self.given_away.values().map(Marked::len).sum::<usize>();
        self.result.len() + self.changes.len() + self.sinks.len() + self.given.len() + given_away
    }

    /// Adds what an earlier look at the same function found. This way it only ever says
    /// more, so functions that call each other come to rest.
    pub fn add_earlier(&mut self, earlier: Summary, fields: &Fields) {
        for (of, mark, trail) in earlier.result.iter() {
            self.result.put(of, mark, trail.clone(), fields);
        }
        for (of, mark, trail) in earlier.changes.iter() {
            self.changes.put(of, mark, trail.clone(), fields);
        }
        for (of, mark, trail) in earlier.sinks.iter() {
            self.sinks.put(of, mark, trail.clone(), fields);
        }
        for (key, mark, trail) in earlier.given.iter() {
            self.given.put(key, mark, trail.clone(), fields);
        }
        for (ty, given) in earlier.given_away {
            let known = self.given_away.entry(ty).or_default();
            for (of, mark, trail) in given.iter() {
                known.put(of, mark, trail.clone(), fields);
            }
        }
        self.kept.extend(earlier.kept);
        if let (Some(ours), Some(earlier)) = (&mut self.checks, earlier.checks) {
            ours.retain(|check| earlier.contains(check));
        }
    }

    /// Leaves out what is too much. Each caller copies all of this.
    fn limit(&mut self, fields: &Fields) {
        const MAX: usize = 200;
        /// Of these there are more, because all sinks of the functions below count. If a
        /// thousand functions call each other, 5,000 already takes 2 GB.
        const MAX_SINKS: usize = 1_000;

        self.is_cut |= self.changes.limit(MAX, fields, Trail::len)
            | self.sinks.limit(MAX_SINKS, fields, Trail::len)
            | self.given.limit(MAX, fields, Trail::len);
        for given in self.given_away.values_mut() {
            self.is_cut |= given.limit(MAX, fields, Trail::len);
        }
    }
}

/// Untrusted data that reaches a sink, by the call that does it.
/// The label says from which source.
pub type Hits = BTreeMap<(StepId, Place, Label), Trail>;

/// How many hits there can be in one function. A rule cannot report more in one
/// file either.
const MAX_HITS: usize = 1_000;

/// How many traces one function can have. Real ones have up to 100,000.
const MAX_TRACES: usize = 500_000;

/// How many steps a trace can have. The middle of a longer one is left out. A rule can ask
/// for routes with 200 lines, and several steps can be on one line.
const MAX_DEPTH: u32 = 800;

/// The number of a [`Trace`].
type TraceId = u32;

/// One step of a mark, and the one before it.
struct Trace {
    stop: Stop,
    before: Option<TraceId>,
    /// What happens in the function that is called there.
    inside: Option<Trail>,
    /// How many are before it.
    depth: u32,
    /// How many steps that are, with everything in the functions that were called.
    length: usize,
    by_field: ByField,
    /// The trails inside called functions that data took so far, by
    /// [`Trail::id`].
    through: Rc<BTreeSet<usize>>,
    /// Is the same for traces with the same steps.
    hash: u64,
}

/// What says which one of two ways is better. That is what it has to do with fields, and how
/// long it is.
type Quality = (ByField, usize);

/// The marks of one value.
type Marks = BTreeMap<Mark, TraceId>;

/// A mark that reaches a sink, and how that goes on in the function that is
/// called.
type Reached = (TraceId, Option<Trail>);

/// What is known at one point of a function.
#[derive(Clone, Default)]
pub struct Fact {
    marks: Marked<Var, TraceId>,
    /// Values that passed a check, such as `p.name`.
    safe: BTreeSet<(Var, String)>,
    /// The variables that still have a part of another value, as after `let owner = file.owner`
    /// and `let File { owner, name } = file`. Only if a rule has a
    /// [`Taint::trusted_check_of_part`](crate::Taint::trusted_check_of_part).
    parts: BTreeMap<Var, (Var, String)>,
    pub known: Constants,
}

/// Gives the summary of a function for some known inputs, by its number.
pub type Lookup<'a> = dyn Fn(usize, &FixedInputs) -> Option<&'a Summary> + Sync + 'a;

/// What happens in one function.
pub struct Follower<'a> {
    sites: &'a Sites<'a>,
    graph: &'a Graph,
    calls: &'a HashMap<StepId, Site>,
    inputs: &'a FixedInputs,
    lookup: &'a Lookup<'a>,
    traces: Vec<Trace>,
    /// The best trace that each step made for a mark. In
    /// `for w in words { q = format!("{q}{w}") }` the second round uses it again,
    /// so the loop is on the route only once.
    first: HashMap<(StepId, Var, Mark), TraceId>,
    /// The same for what a function gives to one of its arguments, by the number
    /// of the argument and of its input, and where the data is from.
    handed: HashMap<(StepId, usize, Option<usize>, Label), TraceId>,
    /// See [`Graph::needed`].
    needed: &'a Needed,
    harmless: HashMap<NodeId, Harmless>,
    hits: BTreeMap<(StepId, Place, Label), Reached>,
    /// The same by the code, with the hash of the way there. A closure that is
    /// called twice has each of its steps twice.
    seen: HashMap<(NodeId, Place, u64), StepId>,
    /// The same for each input. The mark says which part of it.
    sinks: Marked<(u32, Place), Rc<(StepId, Reached)>>,
    /// See [`Summary::given`].
    given: Marked<(u32, Option<usize>), Rc<Handover>>,
    /// See [`Summary::given_away`].
    given_away: BTreeMap<String, Marked<(), Rc<(StepId, Reached)>>>,
    /// The inputs of this function that can be functions themselves, by number.
    can_be_called: BTreeMap<u32, bool>,
    /// Those that go to something that can keep them for later.
    kept: BTreeSet<u32>,
    /// The step of each call. `None` if there are several, such as in a closure that is
    /// called twice.
    steps_of_calls: HashMap<NodeId, Option<StepId>>,
    is_cut: bool,
    /// Whether there are [`MAX_HITS`] sinks with one hit each, so that no other one fits.
    is_full: bool,
}

/// Which input gets a mark, the way to it, and how that goes on in the function that is
/// called. See [`Handover`].
type Handing<'a> = (
    (u32, Option<usize>),
    Mark,
    Option<TraceId>,
    Option<&'a Trail>,
);

/// How data gets to an input that is called.
struct Handover {
    step: StepId,
    /// The way to this step. `None` if the data comes out of a function that is called here.
    trace: Option<TraceId>,
    /// How it goes on, if this function does not call the input by itself.
    inside: Option<Trail>,
}

/// Whether a value cannot hold text that a visitor chose.
#[derive(Clone, Copy, PartialEq)]
enum Harmless {
    Yes,
    No,
    /// It is a `u8`. A list of those can be text, but one alone is a number when
    /// it is written.
    AsText,
}

/// Follows marks through a function. Gives `None` if that takes far too long.
pub fn follow<'a>(
    sites: &'a Sites<'a>,
    inputs: &'a FixedInputs,
    lookup: &'a Lookup<'a>,
) -> Option<(Summary, Hits)> {
    let graph = sites.graph;
    let mut follower = Follower::new(sites, inputs, lookup);
    let known = walk(graph, &mut follower)?;
    let fields = &sites.matcher.fields;
    let mut summary = Summary {
        is_cut: follower.is_cut || sites.is_cut(),
        checks: Some(checks(graph, &known)),
        ..Summary::default()
    };
    if let Some(end) = graph.end.and_then(|end| known[end].as_ref()) {
        for (mark, &trace) in end.marks.of(graph.result) {
            let trail = follower.trail(trace, None);
            summary.result.put((), mark, trail, fields);
        }
        for (_, step) in graph.steps() {
            let Action::Input(var, number) = step.action else {
                continue;
            };
            if !graph.var(var).is_seen_by_caller {
                continue;
            }
            summary.writable.push(number);
            for (mark, &trace) in end.marks.of(var) {
                // It was already there before.
                let old = Mark::new(Label::Input(number as u32));
                if !old.covers(mark, fields) {
                    let trail = follower.trail(trace, None);
                    summary.changes.put(number, mark, trail, fields);
                }
            }
        }
    }
    for ((number, sink), mark, way) in follower.sinks.iter() {
        let (step, reached) = &**way;
        let trail = follower.trail(reached.0, Some((*step, &reached.1)));
        summary
            .sinks
            .put((number as usize, sink), mark, trail, fields);
    }
    follower.what_inputs_get(&mut summary);
    for (ty, given) in &follower.given_away {
        let known = summary.given_away.entry(ty.clone()).or_default();
        for (_, mark, way) in given.iter() {
            let (step, reached) = &**way;
            let trail = follower.trail(reached.0, Some((*step, &reached.1)));
            known.put((), mark, trail, fields);
        }
    }
    summary.limit(fields);
    let hits = follower
        .hits
        .iter()
        .map(|(&(step, sink, source), reached)| {
            let trail = follower.trail(reached.0, Some((step, &reached.1)));
            ((step, sink, source), trail)
        });
    let hits = hits.collect();
    Some((summary, hits))
}

/// What is known about a value that goes into a call.
#[derive(Debug, Default)]
pub struct Arriving {
    pub marks: BTreeSet<Mark>,
    /// Whether it passed a check, every time.
    pub is_safe: bool,
    /// Whether it is `true` or `false`, if it is the same every time.
    pub constant: Option<bool>,
}

/// What goes into each call, by the number of the argument. Code that runs in several places,
/// such as a closure, has all of it together.
pub fn arriving<'a>(
    sites: &'a Sites<'a>,
    inputs: &'a FixedInputs,
    lookup: &'a Lookup<'a>,
) -> BTreeMap<(NodeId, usize), Arriving> {
    let graph = sites.graph;
    let mut follower = Follower::new(sites, inputs, lookup);
    let facts = walk(graph, &mut follower).unwrap_or_default();
    let mut all: BTreeMap<(NodeId, usize), Arriving> = BTreeMap::new();
    for (block, fact) in graph.blocks.iter().zip(facts) {
        let Some(mut fact) = fact else {
            continue;
        };
        for &id in &block.steps {
            let step = graph.step(id);
            if let Action::Call(call) = &step.action {
                let constants = fact.known.inputs(sites, call);
                for (number, &arg) in call.args.iter().enumerate() {
                    let marks = follower.read(&fact, arg, false);
                    let is_safe = follower.is_safe(&fact, arg);
                    let constant = constants.get(number).copied().flatten();
                    let entry = all.entry((step.node, number)).or_insert(Arriving {
                        marks: BTreeSet::new(),
                        is_safe,
                        constant,
                    });
                    entry.marks.extend(marks.into_keys());
                    entry.is_safe &= is_safe;
                    entry.constant = entry.constant.filter(|_| entry.constant == constant);
                }
            }
            follower.step(&mut fact, id);
        }
    }
    all
}

/// See [`Summary::checks`]. `known` is what is known at the start of each block.
fn checks(graph: &Graph, known: &[Option<Fact>]) -> Checks {
    /// Who calls this has all of them too. So if each function asks two others, there are
    /// twice as many at each level. Without the others, there are only more routes.
    const MAX: usize = 200;
    /// How long a field such as `.address.city` can be.
    const MAX_LENGTH: usize = 200;

    let inputs = graph.steps().filter_map(|(_, step)| match step.action {
        Action::Input(var, number) if !graph.var(var).is_own_copy => Some((var, number)),
        _ => None,
    });
    let inputs: HashMap<Var, usize> = inputs.collect();
    let safe_after = |answer: bool| {
        let blocks = graph.answers.iter().filter(|(_, is_yes)| *is_yes == answer);
        let facts = blocks.filter_map(|&(block, _)| known[block].as_ref());
        let safe = facts.map(|fact| {
            let safe = fact.safe.iter().filter_map(|(var, path)| {
                let start = path.find(' ').unwrap_or(path.len());
                let field = path[start..].trim_start();
                let number = *inputs.get(var)?;
                (field.len() <= MAX_LENGTH).then(|| (answer, number, field.to_owned()))
            });
            safe.collect::<Checks>()
        });
        let all = safe.reduce(|all, other| all.intersection(&other).cloned().collect());
        all.unwrap_or_default()
    };
    let all = [true, false].into_iter().flat_map(safe_after);
    all.take(MAX).collect()
}

/// See [`Follower::steps_of_calls`].
fn steps_of_calls(graph: &Graph) -> HashMap<NodeId, Option<StepId>> {
    let mut found = HashMap::new();
    for (id, step) in graph.steps().filter(|(_, step)| step.runs()) {
        let known = found.entry(step.node).or_insert(Some(id));
        if *known != Some(id) {
            *known = None;
        }
    }
    found
}

impl<'a> Follower<'a> {
    fn new(sites: &'a Sites<'a>, inputs: &'a FixedInputs, lookup: &'a Lookup<'a>) -> Self {
        let graph = sites.graph;
        Follower {
            sites,
            graph,
            calls: sites.all(),
            inputs,
            lookup,
            traces: Vec::new(),
            first: HashMap::new(),
            handed: HashMap::new(),
            needed: sites.needed(),
            harmless: HashMap::new(),
            hits: BTreeMap::new(),
            seen: HashMap::new(),
            sinks: Marked::default(),
            given: Marked::default(),
            given_away: BTreeMap::new(),
            can_be_called: sites.inputs_to_call(),
            kept: BTreeSet::new(),
            steps_of_calls: steps_of_calls(graph),
            is_cut: false,
            is_full: false,
        }
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.sites.file_id,
            node,
        }
    }

    // Traces

    /// The whole route of a mark, and then on to the last step with what happens
    /// in it.
    fn trail(&self, trace: TraceId, last: Option<(StepId, &Option<Trail>)>) -> Trail {
        let before = |id: &TraceId| self.traces[*id as usize].before;
        let all = std::iter::successors(Some(trace), before);
        let mut steps: Vec<(Stop, Option<Trail>)> = all
            .map(|id| {
                let trace = &self.traces[id as usize];
                (trace.stop, trace.inside.clone())
            })
            .collect();
        steps.reverse();
        steps.extend(last.map(|(step, inside)| {
            let stop = Stop::at(self.place(self.graph.step(step).node));
            (stop, inside.clone())
        }));
        let is_unsure = |call: NodeId| {
            let step = self.steps_of_calls.get(&call).copied().flatten();
            let site = step.and_then(|step| self.calls.get(&step));
            site.is_some_and(|site| site.is_unsure)
        };
        for (stop, inside) in &mut steps {
            stop.is_unsure = inside.is_some() && is_unsure(stop.place.node);
        }
        Trail::new(steps)
    }

    /// Two traces lead to the same place, and this gives the one to keep.
    fn better(&mut self, known: TraceId, new: TraceId) -> TraceId {
        let (kept, other) = match is_better(self.quality(new), self.quality(known)) {
            true => (new, known),
            false => (known, new),
        };
        self.meet(kept, other);
        self.replace(known, kept);
        kept
    }

    /// If `kept` is there instead of `known`, it also has to say if there were others.
    fn replace(&mut self, known: TraceId, kept: TraceId) {
        let get = |id: TraceId| &self.traces[id as usize];
        let mut way = std::iter::successors(Some(known), |&id| get(id).before);
        if kept != known && way.any(|id| get(id).stop.has_others) {
            self.traces[kept as usize].stop.has_others = true;
        }
    }

    /// Two traces lead to the same place, and only `kept` will be shown. If the
    /// other one goes through more functions, nobody would see them.
    fn meet(&mut self, kept: TraceId, other: TraceId) {
        let through = |id: TraceId| &self.traces[id as usize].through;
        if kept != other && !through(other).is_subset(through(kept)) {
            self.traces[kept as usize].stop.has_others = true;
        }
    }

    /// Like [`Follower::meet`], for what happens in the function that is called.
    /// `if a { one(x) } else { two(x) }` can end in the same place.
    fn meet_inside(&mut self, kept: TraceId, shown: Option<usize>, other: Option<&Trail>) {
        let kept = &mut self.traces[kept as usize];
        if let Some(other) = other.map(Trail::id)
            && shown != Some(other)
            && !kept.through.contains(&other)
        {
            kept.stop.has_others = true;
        }
    }

    // Marks

    fn fields(&self) -> &'a Fields {
        &self.sites.matcher.fields
    }

    /// The marks of a value, unless it is safe. `is_text` is set if it is about to
    /// become text, because `3` in a text is no longer a letter.
    fn read(&mut self, fact: &Fact, value: Value, is_text: bool) -> Marks {
        let Value::In(var, node, part) = value else {
            return Marks::new();
        };
        let marks: Vec<_> = fact
            .marks
            .of(var)
            .map(|(mark, &trace)| (mark, trace))
            .collect();
        if marks.is_empty() || self.is_safe(fact, value) || self.is_harmless(node, is_text) {
            return Marks::new();
        }
        let mut found = Marks::new();
        for (mark, trace) in marks {
            if let Some(mark) = mark.read(part, self.fields()) {
                let kept = found.entry(mark).or_insert(trace);
                *kept = self.better(*kept, trace);
            }
        }
        found
    }

    fn read_all(&mut self, fact: &Fact, values: &[Value]) -> Marks {
        let mut all = Marks::new();
        for &value in values {
            let marks = self.read(fact, value, false);
            self.merge(&mut all, &marks);
        }
        all
    }

    fn merge(&mut self, into: &mut Marks, other: &Marks) {
        for (&mark, &trace) in other {
            let kept = into.entry(mark).or_insert(trace);
            *kept = self.better(*kept, trace);
        }
    }

    /// Whether a value cannot hold any text, such as a number.
    fn is_harmless(&mut self, node: NodeId, is_text: bool) -> bool {
        if !self.sites.matcher.numbers_are_clean {
            return false;
        }
        let kind = *self
            .harmless
            .entry(node)
            .or_insert_with(|| match self.sites.type_of(node) {
                Some(ty) if library::is_letter(&ty.name) => Harmless::AsText,
                Some(ty) if self.sites.matcher.is_harmless(self.sites.project, &ty) => {
                    Harmless::Yes
                }
                _ => Harmless::No,
            });
        kind == Harmless::Yes || is_text && kind == Harmless::AsText
    }

    fn is_safe(&self, fact: &Fact, value: Value) -> bool {
        if fact.safe.is_empty() {
            return false;
        }
        let is_in = |(var, path): &(Var, String)| {
            let of_var = fact.safe.range((*var, String::new())..);
            let mut of_var = of_var.take_while(|(other, _)| other == var);
            of_var.any(|(_, safe)| {
                let rest = path.strip_prefix(safe.as_str());
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" ."))
            })
        };
        let path = self.path_of(value);
        path.is_some_and(|path| is_in(&path) || fact.parts.get(&path.0).is_some_and(is_in))
    }

    /// The variable and field a value is, such as `p.name` for
    /// `&p.name.as_str()`.
    fn path_of(&self, value: Value) -> Option<(Var, String)> {
        const MAX_CALLS: usize = 10;

        let tree = &self.sites.file().tree;
        let mut value = value;
        for _ in 0..MAX_CALLS {
            let Value::In(var, mut node, _) = value else {
                return None;
            };
            while let Some((value, through)) = tree.behind(node) {
                let is_same = match through {
                    Through::Ref { .. } | Through::Await | Through::Cast => true,
                    Through::Sign(_) => !self.sites.is_of_own_type(value),
                    // `name[..]` is all of it.
                    Through::Item(index) => tree.text(tree.node(index).span) == "..",
                    Through::Field(_) | Through::OrLeave | Through::Block { .. } => false,
                };
                if !is_same {
                    break;
                }
                node = value;
            }
            let Some(step) = self.graph.var(var).call else {
                let is_path = matches!(tree.kind(node), Kind::Path { .. } | Kind::Field { .. });
                let span = tree.node(node).span;
                // The text of `"{name}"` is one token, so there is none for the name.
                let path = Some(tree.signature(span)).filter(|path| !path.is_empty());
                let path = path.unwrap_or_else(|| tree.text(span).to_owned());
                return (is_path && !self.has_index(node)).then_some((var, path));
            };
            let Action::Call(call) = &self.graph.step(step).action else {
                return None;
            };
            // `name.as_str()[..8]` is only a part of the name.
            if node != self.graph.step(step).node {
                return None;
            }
            if self.graph.step(step).runs() && !self.sites.is_a_view(node) {
                return None;
            }
            value = *call.args.first()?;
        }
        None
    }

    /// The same for what the value is a part of, such as `file` for `file.owner`,
    /// `file.owner.0` or `file.owner()`. For a variable, that is the variable.
    fn path_of_owner(&self, value: Value) -> Option<(Var, String)> {
        if let Some((var, path)) = self.path_of(value) {
            return Some((var, owner_of(&path).to_owned()));
        }
        let Value::In(var, ..) = value else {
            return None;
        };
        // What a method without other inputs gives is also a part. But who has a list does not
        // depend on how long it is.
        let step = self.graph.var(var).call?;
        match &self.graph.step(step).action {
            Action::Call(call)
                if call.args.len() == 1
                    && !library::only_describes(
                        self.sites.project.libraries(),
                        self.name_of(step),
                    ) =>
            {
                self.path_of(call.args[0])
            }
            _ => None,
        }
    }

    /// The same, and also `file` for `owner` after `let owner = file.owner`.
    fn paths_of_owners(&self, fact: &Fact, value: Value) -> Vec<(Var, String)> {
        let path = self.path_of_owner(value);
        // For `user.id`, that is the whole `user`, and not what the `user` is from.
        let is_whole = self.path_of(value) == path;
        let from = path.as_ref().filter(|_| is_whole);
        let from = from.and_then(|(var, _)| fact.parts.get(var)).cloned();
        path.into_iter().chain(from).collect()
    }

    /// For a variable with this value, what it is a part of, see [`Fact::parts`].
    fn part_of(&self, value: Value) -> Option<(Var, String)> {
        let Value::In(from, _, part) = value else {
            return None;
        };
        let (var, path) = self.path_of(value)?;
        // After `file.owner.clone()`, `part` is only about the copy.
        let known = match self.graph.var(from).call {
            Some(_) => 0,
            None => path.matches(" . ").count(),
        };
        let is_clear = !part.is_vague() && !part.is_answer();
        match part.parts().len().checked_sub(known) {
            Some(0) if is_clear && path.contains(" . ") => Some((var, owner_of(&path).to_owned())),
            // `let File { owner, .. } = file`
            Some(1) if is_clear => Some((var, path)),
            _ => None,
        }
    }

    /// Whether there is something like `rows[i]` in a path. The `i` can change, and then
    /// it is another one.
    fn has_index(&self, path: NodeId) -> bool {
        let tree = &self.sites.file().tree;
        let is_open = |node: NodeId| match tree.kind(node) {
            Kind::Index { index, .. } => !matches!(tree.kind(*index), Kind::Literal(_)),
            _ => false,
        };
        tree.inside(path).any(is_open)
    }

    /// The last name of what a step calls.
    fn name_of(&self, step: StepId) -> &'a str {
        self.sites.name(self.graph.step(step).node)
    }

    /// Puts marks on a variable, or on a part of it. With `stop`, this becomes a new
    /// step of the route.
    fn mark(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        (var, part): (Var, Path),
        marks: &Marks,
        stop: Option<Stop>,
        inside: Option<&Trail>,
    ) {
        for (&mark, &before) in marks {
            let mark = mark.inside(part);
            let trace = match stop {
                Some(stop) => self.trace(step, var, mark, Some(before), stop, inside),
                None => before,
            };
            self.put(fact, var, mark, trace);
        }
    }

    /// Adds a mark, and says whether it is new.
    fn put(&mut self, fact: &mut Fact, var: Var, mark: Mark, trace: TraceId) -> bool {
        match fact.marks.put(var, mark, trace, self.fields()) {
            // The known way is for more than this part, which the new one says nothing about.
            Some((known, before)) if known != mark => {
                self.meet(before, trace);
                false
            }
            Some((_, before)) => {
                let kept = self.better(before, trace);
                if kept != before {
                    fact.marks.set(var, mark, kept);
                }
                false
            }
            None => true,
        }
    }

    /// The label for data that is untrusted from this place on.
    fn source(&self, place: Place) -> Label {
        Label::Source(self.sites.matcher.taint.every_source.then_some(place))
    }

    /// Marks what is untrusted in an input. `is_all_of_it` is not set for a variable that has
    /// some part of the input.
    fn mark_untrusted(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        untrusted: Option<Untrusted>,
        is_all_of_it: bool,
    ) {
        let stop = Stop::at(self.place(self.graph.step(step).node));
        let source = Mark::new(self.source(stop.place));
        let (parts, is_through_field) = match &untrusted {
            None => return,
            Some(Untrusted::All) if is_all_of_it => {
                for part in self.sites.untrusted_parts(self.graph.step(step).node) {
                    self.mark_new(fact, step, var, source.inside(part), stop, None);
                }
                return;
            }
            Some(Untrusted::All) => return self.mark_new(fact, step, var, source, stop, None),
            Some(Untrusted::Parts(parts)) => (*parts, false),
            Some(Untrusted::Fields(parts)) => (parts.as_slice(), true),
        };
        let stop = Stop {
            is_through_field,
            ..stop
        };
        for &(part, ref trail) in parts {
            let part = if is_all_of_it { part } else { Path::WHOLE };
            self.mark_new(fact, step, var, source.inside(part), stop, Some(trail));
        }
    }

    /// Puts a mark on a variable that does not come from another one.
    fn mark_new(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        mark: Mark,
        stop: Stop,
        inside: Option<&Trail>,
    ) {
        let trace = self.trace(step, var, mark, None, stop, inside);
        self.put(fact, var, mark, trace);
    }

    fn trace(
        &mut self,
        step: StepId,
        var: Var,
        mark: Mark,
        before: Option<TraceId>,
        stop: Stop,
        inside: Option<&Trail>,
    ) -> TraceId {
        let known = self.first.get(&(step, var, mark)).copied();
        let new = (
            self.by_field(before, &stop, inside),
            self.length_with(before, inside),
        );
        if let Some(known) = known
            && !is_better(new, self.quality(known))
        {
            if let Some(before) = before {
                self.meet(known, before);
            }
            self.meet_inside(known, None, inside);
            return known;
        }
        let new = self.new_trace(before, stop, inside);
        if let Some(known) = known {
            self.meet(new, known);
            self.replace(known, new);
        }
        self.first.insert((step, var, mark), new);
        new
    }

    /// How long a trace is with one more step.
    fn length_with(&self, before: Option<TraceId>, inside: Option<&Trail>) -> usize {
        let before = before.map_or(0, |id| self.traces[id as usize].length);
        // A trail can be so long that nobody can count it.
        before
            .saturating_add(inside.map_or(0, Trail::len))
            .saturating_add(1)
    }

    /// What it has to do with data in fields, with one more step.
    fn by_field(&self, before: Option<TraceId>, stop: &Stop, inside: Option<&Trail>) -> ByField {
        let before = before.map(|id| self.traces[id as usize].by_field);
        before.unwrap_or_default().then(stop, inside)
    }

    fn quality(&self, id: TraceId) -> Quality {
        let trace = &self.traces[id as usize];
        (trace.by_field, trace.length)
    }

    fn new_trace(
        &mut self,
        before: Option<TraceId>,
        mut stop: Stop,
        inside: Option<&Trail>,
    ) -> TraceId {
        /// Nobody reads a route through more functions than this.
        const MAX_THROUGH: usize = 30;

        let get = |id: TraceId| &self.traces[id as usize];
        let mut before = before;
        if before.is_some_and(|id| get(id).depth == MAX_DEPTH) {
            let earlier = std::iter::successors(before, |&id| get(id).before);
            before = earlier.take(MAX_DEPTH as usize / 2).last();
            stop.is_after_gap = true;
        }
        let mut through = before.map_or_else(Rc::default, |id| get(id).through.clone());
        if let Some(function) = inside.map(Trail::id)
            && !through.contains(&function)
        {
            match through.len() < MAX_THROUGH {
                true => drop(Rc::make_mut(&mut through).insert(function)),
                false => stop.has_others = true,
            }
        }
        let mut hasher = DefaultHasher::new();
        (stop.place, before.map(|id| get(id).hash)).hash(&mut hasher);
        self.traces.push(Trace {
            hash: hasher.finish(),
            stop,
            before,
            inside: inside.cloned(),
            depth: before.map_or(0, |id| get(id).depth + 1),
            length: self.length_with(before, inside),
            by_field: self.by_field(before, &stop, inside),
            through,
        });
        self.traces.len() as TraceId - 1
    }

    fn clear(&self, fact: &mut Fact, var: Var) {
        fact.marks.clear(var);
        no_longer_safe(fact, var);
    }

    // Calls

    fn call(&mut self, fact: &mut Fact, id: StepId, node: NodeId, call: &Call) {
        let Some(site) = self.calls.get(&id) else {
            return;
        };
        // Somebody checked `user.name` before, and reads it again.
        if !self.graph.step(id).runs() && call.args.iter().any(|&arg| self.is_safe(fact, arg)) {
            return;
        }
        let code = self.sites.file().tree.call(node);
        let is_macro = code.is_some_and(|code| code.is_macro());
        let is_text = is_macro || self.name_of(id) == "to_string";
        let own_args = self.own_args(node, call);
        // `join!(load(), save())` gives what goes in, and no text.
        let is_new_text = is_text && !site.keeps_fields && site.places.is_empty();
        let args = call.args.iter().enumerate().map(|(number, &arg)| {
            let marks = self.read(fact, arg, is_text);
            let marks = match is_new_text && marks.keys().any(|mark| mark.at.is_error()) {
                true => in_a_text(&marks),
                false => marks,
            };
            match number < own_args {
                true => marks,
                // Something that `f` holds can come out of `f(name)`.
                false => {
                    let marks = marks.iter();
                    marks.map(|(m, &trace)| (m.answered(), trace)).collect()
                }
            }
        });
        let changes = call.changes.iter().map(|change| change.argument);
        let changes = changes.filter(|number| !site.kept.contains(number));
        let args: Vec<Marks> = args.collect();
        let mut itself: BTreeMap<usize, Marks> = BTreeMap::new();
        for &(number, closure) in &call.itself {
            let marks = self.read(fact, closure, false);
            self.merge(itself.entry(number).or_insert(args[number].clone()), &marks);
        }
        let given = CallInput {
            qualities: self.qualities(args.iter().chain(itself.values())),
            args,
            itself,
            inputs: fact.known.inputs(self.sites, call),
            closures: &call.closures,
            is_unclear: call.is_unclear,
            // Your own functions say what they change.
            changes: changes.collect(),
            stop: Stop::at(self.place(node)),
        };
        for &number in &site.sinks {
            if let Some(marks) = given.all_of(number) {
                self.reach(id, marks, given.stop.place, None);
            }
        }
        let mut came = CallOutput::new(self.fields());
        self.come_out(&mut came, &given, site);
        self.hand_on(fact, id, node, call, &given);
        if self.sites.matcher.taint.through_fields {
            self.give_away(id, node, call, &given, site);
        }
        let drops_answers = site.drops_answers();
        for passed in &site.passed {
            let before = (came.result.len(), came.sources.len());
            self.run_passed(&mut came, fact, id, node, passed, &given);
            if drops_answers || passed.only_answers {
                came.result.truncate(before.0);
                came.sources.truncate(before.1);
            }
        }
        came.tell_answers(&given, &site.asked);
        for (kept, other) in std::mem::take(&mut came.met) {
            self.meet(kept, other);
            self.replace(other, kept);
        }
        for (marks, sink, trail) in &came.sinks {
            self.reach(id, marks, *sink, Some(trail));
        }
        if site.keeps_commands {
            came.keep_commands(&given, &site.sinks);
        }
        for (marks, stop, inside) in &came.result {
            let to = (call.to, Path::WHOLE);
            self.mark(fact, id, to, marks, *stop, inside.as_ref());
        }
        for (source, at, stop, inside) in &came.sources {
            let mark = Mark::new(*source).inside(*at);
            self.mark_new(fact, id, call.to, mark, *stop, inside.as_ref());
        }
        self.take_by_type(fact, id, node, call.to, given.stop);
        self.change_inputs(fact, id, call, &came, given.stop, site);
        // This one asks by itself, so there is no `if` for the answer.
        if is_macro && !site.checked.is_empty() && library::stops_unless_same(self.name_of(id)) {
            let same = call.args.iter().take(2);
            let same = same.flat_map(|&arg| self.paths_of_owners(fact, arg));
            let same: Vec<_> = same.collect();
            fact.safe.extend(same);
        }
    }

    /// Marks what a call writes into its inputs, as in `read(&mut name)`.
    fn change_inputs(
        &mut self,
        fact: &mut Fact,
        id: StepId,
        call: &Call,
        came: &CallOutput,
        stop: Stop,
        site: &Site,
    ) {
        for number in &site.emptied {
            let mut targets = call.changes.iter().filter(|to| to.argument == *number);
            // If it can be one of several variables, the others keep what they have.
            if let (Some(change), None) = (targets.next(), targets.next())
                && change.is_everything
            {
                match change.part {
                    Path::WHOLE => self.clear(fact, change.var),
                    part => fact.marks.clear_part(change.var, part, self.fields()),
                }
            }
        }
        let shared = call.shared.iter().map(|change| (change, false, true));
        let changes = call.changes.iter();
        let changes = changes.map(|change| (change, came.is_open, false));
        for (change, is_open, is_shared) in changes.chain(shared) {
            let (number, var, part) = (change.argument, change.var, change.part);
            fact.parts.remove(&var);
            // Who knows what `mix(&mut name)` does to a name that was checked.
            if is_open || came.writable.contains(&number) || site.borrowed.contains(&number) {
                no_longer_safe(fact, var);
            }
            // After `let mut copy = app.clone()`, `copy.set_name(name)` cannot reach the
            // `app.name`, but `copy.names.insert(name)` can reach the `app.names`.
            let sites = self.sites;
            let fields = &sites.matcher.fields;
            let stays =
                |at: Path| fields.is_unshared(at) && sites.has_own_fields(call, change, is_shared);
            // The same mark, as seen from the variable.
            let there = |mark: Mark| match fields.meet(mark.at, change.at) {
                Meeting::Together(at, _) if !stays(mark.at) => Some(Mark { at, ..mark }),
                _ => None,
            };
            for (marks, from, inside) in came.changes.get(&number).into_iter().flatten() {
                let there = |(&mark, &trace)| Some((there(mark)?, trace));
                let marks: Marks = marks.iter().filter_map(there).collect();
                if !marks.is_empty() {
                    no_longer_safe(fact, var);
                    self.mark(fact, id, (var, part), &marks, Some(*from), inside.as_ref());
                }
            }
            for (source, at, inside) in came.source_changes.get(&number).into_iter().flatten() {
                if let Some(mark) = there(Mark::new(*source).inside(*at)) {
                    no_longer_safe(fact, var);
                    self.mark_new(fact, id, var, mark.inside(part), stop, Some(inside));
                }
            }
        }
    }

    /// Works out what comes out of a call.
    fn come_out(&self, came: &mut CallOutput, given: &CallInput, site: &Site) {
        came.keeps_fields = site.keeps_fields;
        let all: Vec<usize> = (0..given.args.len()).collect();
        let guess = Stop {
            guess: Some(given.stop.place.node),
            ..given.stop
        };
        let shown = site.is_shown.then_some(given.stop);
        for output in &site.outputs {
            match output {
                Output::Source => {
                    let source = self.source(given.stop.place);
                    came.sources.push((source, Path::WHOLE, given.stop, None));
                }
                Output::Only(from) => came.add(given, from, Some(given.stop)),
                Output::Own(functions) | Output::Maybe(functions) => {
                    // A guess is not enough to say that a client is in its own answer.
                    let is_own = matches!(output, Output::Own(_));
                    let has_result = is_own || !site.asked.is_empty();
                    for &function in functions {
                        match (self.lookup)(function, &given.inputs) {
                            Some(summary) => {
                                let marks = |number: usize| given.all_of(number);
                                came.add_summary(summary, marks, given.stop, has_result);
                            }
                            // It is too long to read.
                            None => {
                                came.is_open = true;
                                came.add(given, &all, Some(guess));
                            }
                        }
                    }
                }
                Output::Library(Passes::All) if !site.places.is_empty() => {
                    came.put(given, &site.places, shown);
                }
                Output::Library(Passes::All) => came.add(given, &all, shown),
                Output::InMap(does) => came.add_in_map(given, *does, shown),
                Output::Library(Passes::Nothing) => {}
                Output::Library(Passes::Only(inputs)) => {
                    came.add(given, &inputs.numbers().collect::<Vec<_>>(), shown);
                }
                Output::Library(Passes::First) => came.add(given, &[0], shown),
                Output::Library(Passes::FirstTwo) => {
                    came.add(given, &all[..all.len().min(2)], shown);
                }
                Output::Library(Passes::FirstAndLast) => {
                    came.add(given, &[0, all.len().max(1) - 1], shown);
                }
                Output::Library(Passes::Old) => {
                    let (old, all) = (came.holders(given, &[0]), came.holders(given, &all));
                    came.add_result(&old, shown);
                    came.add_changes(&all, given, shown);
                }
                // This is the `map_or` of some other type.
                Output::Library(Passes::ClosureOrOther) if given.args.len() != 3 => {
                    came.is_open = true;
                    came.add(given, &all, Some(guess));
                }
                // `x.map(run)` has no closure. What `run` does is added later.
                Output::Library(effect @ (Passes::Closure | Passes::ClosureOrOther)) => {
                    let is_known = !given.is_unclear
                        && (!given.closures.is_empty() || !site.passed.is_empty());
                    let from = if is_known { given.closures } else { &all };
                    came.add(given, from, shown);
                    if *effect == Passes::ClosureOrOther {
                        came.add(given, &[1], shown);
                    }
                }
                Output::Guess => {
                    came.is_open = true;
                    came.add(given, &all, Some(guess));
                }
            }
        }
        if let Some(gives) = &site.only_gives {
            came.result.clear();
            let holders = came.holders(given, &gives.from);
            came.add_result(&holders, Some(given.stop));
            if gives.is_safe {
                came.sources.clear();
            }
        }
        if site.only_adds {
            came.changes.clear();
        }
        for &(from, to) in &site.adds {
            came.add_to(given, from, to);
        }
    }

    /// How many of the values of a call are its arguments. In `f(name)`, the last value is
    /// `f` itself.
    fn own_args(&self, node: NodeId, call: &Call) -> usize {
        match self.sites.file().tree.call(node) {
            Some(code) if code.is_function() => code.args.len().min(call.args.len()),
            _ => call.args.len(),
        }
    }

    /// Adds what the functions get that this one has as inputs.
    fn what_inputs_get(&self, summary: &mut Summary) {
        let fields = self.fields();
        for ((number, input), mark, handover) in self.given.iter() {
            let &Handover {
                step,
                trace,
                ref inside,
            } = &**handover;
            let trail = match trace {
                Some(trace) => self.trail(trace, Some((step, inside))),
                None => {
                    let stop = Stop::at(self.place(self.graph.step(step).node));
                    Trail::new(vec![(stop, inside.clone())])
                }
            };
            let key = (number as usize, input);
            summary.given.put(key, mark, trail, fields);
        }
        let kept_in_result = match self.sites.gives_nothing() {
            true => None,
            false => Some(summary.result.iter().map(|(_, mark, _)| mark)),
        };
        let kept_in_result = kept_in_result.into_iter().flatten();
        let kept_in_input = summary.changes.iter().map(|(_, mark, _)| mark);
        let kept = kept_in_result.chain(kept_in_input);
        let kept = kept.filter_map(|mark| self.input_behind(&mark));
        let kept = kept.chain(self.kept.iter().copied());
        // A struct can have a function in it, and we do not see who calls that.
        let inputs = self
            .graph
            .steps()
            .filter_map(|(_, step)| match step.action {
                Action::Input(_, number) => Some(number as u32),
                _ => None,
            });
        let unclear = inputs.filter(|number| !self.can_be_called.contains_key(number));
        summary.kept = kept.chain(unclear).map(|number| number as usize).collect();
    }

    /// The input of this function that a mark is about, if somebody can call it. What
    /// `f(name)` gives back is from `f`, but it is not `f`.
    fn input_behind(&self, mark: &Mark) -> Option<u32> {
        match mark.label {
            Label::Input(number) => {
                let is_one = self.can_be_called.get(&number).copied();
                (!mark.from.is_answer() || is_one != Some(true)).then_some(number)
            }
            Label::Source(_) => None,
        }
    }

    /// Notes if a call gives data to something that the caller of this
    /// function passed in. That is `run(name)`, where `run` is an input, or
    /// `each(run)`, where `each` does it.
    fn hand_on(&mut self, fact: &Fact, id: StepId, node: NodeId, call: &Call, given: &CallInput) {
        let passed = self.own_args(node, call);
        let mut inside = self.summaries_of(node);
        let gives_nothing = inside.all(|summary| summary.given.len() == 0);
        if passed == call.args.len() && gives_nothing && self.can_be_called.is_empty() {
            return;
        }
        let inputs = self.inputs_behind(fact, call, given);
        let (args, called) = inputs.split_at(passed);
        let mut found: Vec<Handing> = Vec::new();
        for &number in called.iter().take(1).flatten() {
            for (input, marks) in given.args[..passed].iter().enumerate() {
                let marks = marks.iter();
                found.extend(
                    marks.map(|(&mark, &trace)| ((number, Some(input)), mark, Some(trace), None)),
                );
            }
        }
        found.extend(self.handed_on_inside(node, given, &inputs));
        found.extend(self.handed_on_by_others(id, node, given, args));
        for (key, mark, trace, inside) in found {
            let is_known = self.given.of(key).any(|(known, _)| known == mark);
            if !is_known {
                let handover = Handover {
                    step: id,
                    trace,
                    inside: inside.cloned(),
                };
                let fields = self.fields();
                self.given.put(key, mark, Rc::new(handover), fields);
            }
        }
    }

    /// Marks what is in the fields of the result of `depot.obtain::<App>()`.
    fn take_by_type(&mut self, fact: &mut Fact, id: StepId, node: NodeId, to: Var, stop: Stop) {
        let project = self.sites.project;
        let known = self.sites.matcher.given_by_type(project, stop.place);
        let known = known.filter(|_| self.sites.own_functions(node).is_empty());
        for (at, trail) in known.into_iter().flatten() {
            let mark = Mark::new(self.source(stop.place)).inside(at);
            let stop = Stop {
                is_through_field: true,
                ..stop
            };
            self.mark_new(fact, id, to, mark, stop, Some(&trail));
        }
    }

    /// Notes what is in the own types that go to code which we cannot read. After
    /// `lib::serve(app)`, each function that gets an `App` can have this one.
    fn give_away(&mut self, id: StepId, node: NodeId, call: &Call, given: &CallInput, site: &Site) {
        let tree = &self.sites.file().tree;
        // Nobody makes an `Extension(app)` or a `Json(page)` for something else.
        let holds_it = || {
            let is_a_type = library::is_type_name(self.name_of(id));
            is_a_type && !site.keeps_fields && !self.sites.is_own(node)
        };
        let is_unknown = site.outputs.contains(&Output::Guess) || holds_it();
        // The router in `router.with_state(app)` keeps the `app`, and we only follow the router.
        let is_kept = site.outputs.contains(&Output::Library(Passes::First))
            // We do not see what is in a cache, and who gets a value out of it.
            || !given.changes.contains(&0)
                && site.outputs.iter().any(|output| match output {
                    Output::InMap(does) => does.puts(),
                    _ => false,
                });
        let mut found: Vec<(String, Mark, Reached)> = Vec::new();
        for (number, (value, marks)) in call.args.iter().zip(&given.args).enumerate() {
            if marks.is_empty() || !is_unknown && !(is_kept && number > 0) {
                continue;
            }
            let &Value::In(_, code, _) = value else {
                continue;
            };
            let code = match *tree.kind(code) {
                // Who gets a `&app` cannot keep it for later.
                _ if let Some((_, Through::Ref { .. })) = tree.behind(code) => continue,
                Kind::Closure { body, .. } => body,
                _ => code,
            };
            let Some(ty) = self.sites.type_of(code) else {
                continue;
            };
            for (at, ty) in filled::own_types(self.sites.project, self.fields(), &ty) {
                let marks = marks.iter().filter_map(|(mark, &trace)| {
                    let mark = mark.read(at, self.fields())?;
                    Some((ty.clone(), mark, (trace, None)))
                });
                found.extend(marks);
            }
        }
        for (ty, all) in self.summaries_of(node).flat_map(|known| &known.given_away) {
            for (_, mark, trail) in all.iter() {
                let Label::Input(number) = mark.label else {
                    continue;
                };
                for (own, &trace) in given.args.get(number as usize).into_iter().flatten() {
                    if let Some(own) = own.read(mark.from, self.fields()) {
                        let way = (trace, Some(trail.clone()));
                        found.push((ty.clone(), own.inside(mark.at), way));
                    }
                }
            }
        }
        // If we no longer know which field it is, that would hide the others.
        let is_clear = |mark: &Mark| {
            let is_input = matches!(mark.label, Label::Input(_)) && !mark.from.is_vague();
            is_input || !mark.at.parts().is_empty()
        };
        for (ty, mark, way) in found.into_iter().filter(|(_, mark, _)| is_clear(mark)) {
            let fields = self.fields();
            let known = self.given_away.entry(ty).or_default();
            known.put((), mark, Rc::new((id, way)), fields);
        }
    }

    /// The inputs of this function that each argument of a call can be.
    fn inputs_behind(&self, fact: &Fact, call: &Call, given: &CallInput) -> Vec<BTreeSet<u32>> {
        let inputs_in = |value: &Value| -> BTreeSet<u32> {
            let &Value::In(var, _, part) = value else {
                return BTreeSet::new();
            };
            let marks = fact.marks.of(var);
            let marks = marks.filter_map(|(mark, _)| mark.read(part, self.fields()));
            marks.filter_map(|mark| self.input_behind(&mark)).collect()
        };
        let mut inputs: Vec<BTreeSet<u32>> = call.args.iter().map(inputs_in).collect();
        // Who calls `|x| run()` does not give the `x` to `run`.
        for &number in given.closures.iter().filter(|_| !given.is_unclear) {
            inputs[number].clear();
        }
        inputs
    }

    /// What your own functions give to an input of this one, as `each` does in `each(run)`.
    fn handed_on_inside(
        &self,
        node: NodeId,
        given: &CallInput,
        inputs: &[BTreeSet<u32>],
    ) -> Vec<Handing<'a>> {
        let mut found: Vec<Handing> = Vec::new();
        let inside = self.summaries_of(node);
        for (key, mark, trail) in inside.flat_map(|summary| summary.given.iter()) {
            for &number in inputs.get(key.0).into_iter().flatten() {
                let key = (number, key.1);
                match mark.label {
                    Label::Source(_) => found.push((key, mark, None, Some(trail))),
                    Label::Input(from) => {
                        let marks = given.args.get(from as usize).into_iter().flatten();
                        found.extend(marks.filter_map(|(own, &trace)| {
                            let own = own.read(mark.from, self.fields())?.inside(mark.at);
                            Some((key, own, Some(trace), Some(trail)))
                        }));
                    }
                }
            }
        }
        found
    }

    /// What code that we cannot read can give to an input of this function. With
    /// `names.for_each(f)`, that is every other argument.
    fn handed_on_by_others(
        &mut self,
        id: StepId,
        node: NodeId,
        given: &CallInput,
        inputs: &[BTreeSet<u32>],
    ) -> Vec<Handing<'a>> {
        let mut found: Vec<Handing> = Vec::new();
        let known = self.known_functions(id);
        // `decompress_with(archive, save)` gives the entries to `save`.
        let mut from_library = None;
        for (index, numbers) in inputs.iter().enumerate() {
            let can_be_called = |number: &&u32| self.can_be_called.contains_key(number);
            let callable: Vec<u32> = numbers.iter().filter(can_be_called).copied().collect();
            if callable.is_empty() {
                continue;
            }
            // We see everything that these do with it.
            if let Some(known) = &known {
                if known.iter().any(|summary| summary.kept.contains(&index)) {
                    self.kept.extend(callable);
                }
                continue;
            }
            // `queue.send(Job { f, name })` can keep it for later, with the data.
            let name = self.name_of(id);
            if library::may_run_later(self.sites.project.libraries(), name)
                && !self.sites.project.effect_of(name).is(CallFact::SameFields)
            {
                self.kept.extend(&callable);
            }
            let others = given.args[..inputs.len()].iter().enumerate();
            let others = others.filter(|&(other, _)| other != index);
            let others = others.flat_map(|(_, marks)| marks);
            let mut others: Vec<(Mark, TraceId)> =
                others.map(|(mark, &trace)| (mark.vague(), trace)).collect();
            if self.sites.is_source(node) {
                let trace = *from_library.get_or_insert_with(|| {
                    let stop = Stop::at(self.place(node));
                    self.new_trace(None, stop, None)
                });
                others.push((Mark::new(self.source(self.place(node))), trace));
            }
            for number in callable {
                let others = others.iter();
                found
                    .extend(others.map(|&(mark, trace)| ((number, None), mark, Some(trace), None)));
            }
        }
        found
    }

    /// What we know about every function that a call can go to. `None` if it can go to one
    /// that we cannot read.
    fn known_functions(&self, id: StepId) -> Option<Vec<&'a Summary>> {
        let site = self.calls.get(&id)?;
        let mut known = Vec::new();
        for output in &site.outputs {
            let Output::Own(functions) = output else {
                return None;
            };
            for &function in functions {
                let summary = (self.lookup)(function, &FixedInputs::new())?;
                known.push(Some(summary).filter(|summary| !summary.is_cut)?);
            }
        }
        (!known.is_empty()).then_some(known)
    }

    /// Whether a call gives the rows of a table to a closure, and is not your own function.
    fn reads_rows(&self, id: StepId) -> bool {
        let is_own = |output: &Output| matches!(output, Output::Own(_) | Output::Maybe(_));
        let outputs = self.calls.get(&id).map(|site| &site.outputs);
        self.sites
            .project
            .effect_of(self.name_of(id))
            .is(CallFact::Rows)
            && outputs.is_some_and(|all| !all.iter().any(is_own))
            && !self.sites.gives_back(self.graph.step(id).node)
    }

    /// The marks that a call gives to an input of a function that it gets. `None` if we do
    /// not know that. Then it can be anything that the call gets.
    ///
    /// This is without the data that comes out of a function by itself, see
    /// [`Follower::handed`].
    fn given_by(&mut self, fact: &Fact, step: StepId, handed: Handed) -> Option<Marks> {
        let id = (*self.steps_of_calls.get(&handed.call)?)?;
        let known = match self.known_functions(id) {
            None if self.reads_rows(id) => return Some(Marks::new()),
            known => known?,
        };
        let graph = self.graph;
        let Action::Call(call) = &graph.step(id).action else {
            return None;
        };
        if call.is_unclear {
            return None;
        }
        let stop = Stop::at(self.place(handed.call));
        let mut found = Marks::new();
        // Somebody calls it later with anything that is there. After
        // `handlers.insert(name, run)`, that is not what the other handlers give back.
        let is_kept = known
            .iter()
            .any(|summary| summary.kept.contains(&handed.argument));
        if is_kept {
            for &value in &call.args {
                let marks = self.read(fact, value, false).into_iter();
                let marks =
                    marks.filter_map(|(m, trace)| Some((m.uncalled(self.fields())?, trace)));
                let marks = marks.collect();
                self.merge(&mut found, &marks);
            }
        }
        for summary in known {
            let keys = [handed.input, None].map(|input| (handed.argument, input));
            // For one that is kept, `None` is only a guess that a list calls what is put in it.
            // But after `run(load()); handlers.push(run)`, it surely gets what `load` gives.
            let last = if is_kept { 1 } else { 2 };
            let keys = &keys[usize::from(handed.input.is_none())..last];
            for (mark, trail) in keys.iter().flat_map(|&key| summary.given.of(key)) {
                let Label::Input(from) = mark.label else {
                    continue;
                };
                let Some(&value) = call.args.get(from as usize) else {
                    continue;
                };
                for (own, before) in self.read(fact, value, false) {
                    if let Some(own) = own.read(mark.from, self.fields()) {
                        let mark = own.inside(mark.at);
                        let var = call.to;
                        let trace = self.trace(step, var, mark, Some(before), stop, Some(trail));
                        found.entry(mark).or_insert(trace);
                    }
                }
            }
        }
        Some(found)
    }

    /// What is known about the project's own functions that a call can go to.
    fn summaries_of(&self, call: NodeId) -> impl Iterator<Item = &'a Summary> + use<'a> {
        let functions = self.sites.own_functions(call).iter();
        let lookup = self.lookup;
        functions.filter_map(move |&function| lookup(function, &FixedInputs::new()))
    }

    /// Untrusted data that a function gives to one of its arguments by itself.
    fn handed(&mut self, id: StepId, handed: Handed) -> Vec<(Label, TraceId)> {
        // The first trail of each source, and whether another function has one too.
        let mut trails: BTreeMap<Label, (Option<Trail>, bool)> = BTreeMap::new();
        for summary in self.summaries_of(handed.call) {
            let given = |input| {
                let mut first: BTreeMap<Label, &Trail> = BTreeMap::new();
                for (mark, trail) in summary.given.of((handed.argument, input)) {
                    if let Label::Source(_) = mark.label {
                        first.entry(mark.label).or_insert(trail);
                    }
                }
                Some(first).filter(|first| !first.is_empty())
            };
            let found = given(handed.input).or_else(|| given(None));
            for (source, trail) in found.into_iter().flatten() {
                let known = trails.entry(source);
                known
                    .and_modify(|(_, has_others)| *has_others = true)
                    .or_insert_with(|| (Some(trail.clone()), false));
            }
        }
        let place = self.place(handed.call);
        // `decompress_with(archive, |entry| ..)` gives an entry of a library.
        if trails.is_empty() && self.sites.is_source(handed.call) {
            trails.insert(self.source(place), (None, false));
        }
        let mut found = Vec::new();
        for (source, (trail, has_others)) in trails {
            let key = (id, handed.argument, handed.input, source);
            let known = self.handed.get(&key).copied();
            let trace = known.unwrap_or_else(|| {
                let mut stop = Stop::at(place);
                stop.has_others = has_others;
                self.new_trace(None, stop, trail.as_ref())
            });
            self.handed.insert(key, trace);
            found.push((source, trace));
        }
        found
    }

    /// What each input of the function in the argument `argument` of a call gets. The second is
    /// for the inputs that nobody knows more about, and the last is all of it.
    fn given_to_passed(
        &mut self,
        fact: &Fact,
        id: StepId,
        call: NodeId,
        argument: usize,
        given: &CallInput,
        keeps_fields: bool,
    ) -> (BTreeMap<usize, Marks>, Marks, Marks) {
        let handed_to = |input| Handed {
            call,
            argument,
            input,
        };
        let is_callee = self.sites.is_callee(call, argument);
        let mut others = match self.given_by(fact, id, handed_to(None)) {
            _ if is_callee => Marks::new(),
            Some(known) => known,
            None => {
                let mut others = Marks::new();
                for marks in &given.args {
                    // It can get any part of them, but `pairs.map(run)` gives it a whole pair.
                    match keeps_fields {
                        true => self.merge(&mut others, marks),
                        false => self.merge(&mut others, &vague(marks)),
                    }
                }
                others
            }
        };
        let inputs = self
            .summaries_of(call)
            .flat_map(|summary| summary.given.iter().map(|(key, ..)| key));
        let inputs = inputs.filter(|(number, _)| *number == argument);
        // The one for any input comes first.
        let mut inputs: BTreeSet<Option<usize>> = inputs.map(|(_, input)| input).collect();
        if self.sites.is_source(call) {
            inputs.insert(None);
        }
        let mut handed: BTreeMap<usize, Marks> = BTreeMap::new();
        let mut all = others.clone();
        // After `let run = load`, each argument of `run(name)` has its own place.
        for (number, marks) in given.args[..argument]
            .iter()
            .enumerate()
            .filter(|_| is_callee)
        {
            self.merge(&mut all, marks);
            handed.insert(number, marks.clone());
        }
        for input in inputs {
            let mut marks = match input {
                Some(_) => self.given_by(fact, id, handed_to(input)),
                None => None,
            };
            for (source, trace) in self.handed(id, handed_to(input)) {
                let marks = marks.get_or_insert_with(|| others.clone());
                marks.entry(Mark::new(source)).or_insert(trace);
            }
            let Some(marks) = marks else {
                continue;
            };
            self.merge(&mut all, &marks);
            match input {
                Some(input) => drop(handed.insert(input, marks)),
                None => others = marks,
            }
        }
        (handed, others, all)
    }

    /// A function that is an argument can get any of the others as its input. It
    /// also gets what the function that runs it gives to it.
    fn run_passed(
        &mut self,
        came: &mut CallOutput,
        fact: &Fact,
        id: StepId,
        call: NodeId,
        passed: &PassedFunction,
        given: &CallInput,
    ) {
        // `from_fn_with_state(app, guard)` gives all of `app` to `State(app)`.
        let keeps_fields = came.keeps_fields || passed.gets.is_some();
        let (handed, others, all) =
            self.given_to_passed(fact, id, call, passed.number, given, keeps_fields);
        let part_of_state = vague(&others);
        let here = Stop::at(self.place(passed.node));
        let in_result = || match passed.place {
            Some(place) => {
                let marks = all.iter();
                marks.map(|(m, &trace)| (m.inside(place), trace)).collect()
            }
            // `pairs.map(run)` has each pair in the result, and not its parts.
            None => vague(&all),
        };
        if passed.is_sink {
            let inside = Trail::new(vec![(here, None)]);
            self.reach(id, &all, here.place, Some(&inside));
        }
        let before = (came.result.len(), came.sources.len());
        for output in &passed.outputs {
            match output {
                Output::Source => {
                    let source = self.source(here.place);
                    came.sources.push((source, Path::WHOLE, here, None));
                }
                Output::Own(functions) | Output::Maybe(functions) => {
                    let has_result = matches!(output, Output::Own(_));
                    for &function in functions {
                        if let Some(summary) = (self.lookup)(function, &FixedInputs::new()) {
                            let not_handed = |number: usize| match &passed.gets {
                                None => Some(&others),
                                Some(gets) => gets.get(&number).map(|&is_all| match is_all {
                                    true => &others,
                                    false => &part_of_state,
                                }),
                            };
                            let marks = |number| handed.get(&number).or_else(|| not_handed(number));
                            came.add_summary(summary, marks, given.stop, has_result);
                        }
                    }
                }
                Output::Library(Passes::Nothing) => {}
                Output::Guess | Output::Library(_) | Output::InMap(_) | Output::Only(_) => {
                    let guess = (*output == Output::Guess).then_some(passed.node);
                    let stop = guess.map(|_| Stop { guess, ..here });
                    came.result.push((in_result(), stop, None));
                }
            }
        }
        if let Some(gives) = &passed.only_gives {
            came.result.truncate(before.0);
            if !gives.from.is_empty() {
                came.result.push((in_result(), None, None));
            }
            if gives.is_safe {
                came.sources.truncate(before.1);
            }
        }
    }

    fn qualities<'b>(&self, args: impl Iterator<Item = &'b Marks>) -> HashMap<TraceId, Quality> {
        let traces = args.flat_map(Marks::values);
        traces.map(|&id| (id, self.quality(id))).collect()
    }

    /// Marked data gets to a sink. `inside` is how that goes on in the function
    /// that is called.
    fn reach(&mut self, id: StepId, marks: &Marks, sink: Place, inside: Option<&Trail>) {
        for (&Mark { label, from, .. }, &trace) in marks {
            let way = (trace, inside.cloned());
            match label {
                Label::Source(_) => {
                    let hash = self.traces[trace as usize].hash;
                    let key = (self.graph.step(id).node, sink, hash);
                    let known = |id: StepId| Some((id, self.hits.get(&(id, sink, label))?.clone()));
                    let known = known(id).or_else(|| known(*self.seen.get(&key)?));
                    if let Some((at, known)) = known {
                        self.seen.entry(key).or_insert(at);
                        if self.is_better_way(&way, &known) {
                            self.hits.insert((at, sink, label), way);
                        }
                    } else if self.has_room(id, sink) {
                        self.hits.insert((id, sink, label), way);
                        self.seen.insert(key, id);
                    }
                }
                Label::Input(number) => {
                    let mark = Mark::new(Label::default()).inside(from);
                    let way = Rc::new((id, way));
                    let to = (number, sink);
                    let known = self.sinks.put(to, mark, way.clone(), self.fields());
                    match known {
                        None => {}
                        Some((at, known)) if at != mark => {
                            let (known, shown) = &known.1;
                            self.meet(*known, trace);
                            self.meet_inside(*known, shown.as_ref().map(Trail::id), inside);
                        }
                        Some((_, known)) if self.is_better_way(&way.1, &known.1) => {
                            self.sinks.set(to, mark, way);
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }

    /// Whether there can be one more hit for a sink. If there are too many already, one for a
    /// new sink takes the place of a second one for another sink.
    fn has_room(&mut self, id: StepId, sink: Place) -> bool {
        if self.hits.len() < MAX_HITS {
            return true;
        }
        self.is_cut = true;
        let (first, last) = (Label::Source(None), Label::Input(u32::MAX));
        let mut same = self.hits.range((id, sink, first)..=(id, sink, last));
        if self.is_full || same.next().is_some() {
            return false;
        }
        let mut counts: BTreeMap<(StepId, Place), usize> = BTreeMap::new();
        for &(id, sink, _) in self.hits.keys() {
            *counts.entry((id, sink)).or_default() += 1;
        }
        let most = counts.into_iter().max_by_key(|&(_, count)| count);
        let most = most.filter(|&(_, count)| count > 1);
        let extra = most.and_then(|((id, sink), _)| {
            let mut all = self.hits.range((id, sink, first)..=(id, sink, last));
            all.next_back().map(|(&key, _)| key)
        });
        self.is_full = extra.is_none();
        extra.is_some_and(|extra| self.hits.remove(&extra).is_some())
    }

    /// Like [`Follower::better`], for two ways to a sink. Says whether to keep the new one.
    fn is_better_way(&mut self, new: &Reached, known: &Reached) -> bool {
        let inside = |(_, inside): &Reached| inside.as_ref().map_or(0, Trail::len);
        let quality = |way: &Reached| {
            let (by_field, _) = self.quality(way.0);
            let length = self.length_with(Some(way.0), None);
            (by_field, length.saturating_add(inside(way)))
        };
        let is_new = is_better(quality(new), quality(known));
        let (kept, other) = if is_new { (new, known) } else { (known, new) };
        self.meet(kept.0, other.0);
        self.replace(known.0, kept.0);
        self.meet_inside(kept.0, kept.1.as_ref().map(Trail::id), other.1.as_ref());
        is_new
    }

    /// Whether a test is about what a check says. `is_allowed(x)?` can also have
    /// `false` in it, if it gives a `Result<bool, Error>`.
    fn is_about_the_answer(&self, tested: Value, check: StepId) -> bool {
        let answer = self.sites.type_of(self.graph.step(check).node);
        let has_bool = answer.is_some_and(|ty| {
            let ty = ty.awaited().unwrap_or(&ty);
            ty.args.first().is_some_and(is_bool)
        });
        let Value::In(_, node, _) = tested else {
            return !has_bool;
        };
        // `is_allowed(x).is_ok()` is another question.
        let tree = &self.sites.file().tree;
        let is_method = tree.call(node).is_some_and(|call| call.is_method());
        let is_other = is_method
            && tree
                .last_name(node)
                .is_some_and(|name| name.starts_with("is_"));
        !has_bool || !is_other && self.sites.type_of(node).is_some_and(|ty| is_bool(&ty))
    }

    /// Whether a value that fits this can only be harmless. After `c == '/'`, that depends on
    /// which characters the rule allows.
    fn fits_harmless(&self, test: &Test) -> bool {
        let tree = &self.sites.file().tree;
        match (self.sites.letters(), test.fits) {
            (Some(letters), Some(code)) if letters::has_a_character(tree, code) => {
                letters.are_harmless(tree, code)
            }
            _ => test.is_fixed,
        }
    }

    /// For `name.chars()`, the `name`.
    fn whole_text(&self, value: Value) -> Value {
        let mut value = value;
        while let Value::In(var, ..) = value
            && let Some(step) = self.graph.var(var).call
            && letters::gives_all_letters(
                self.sites.project,
                self.place(self.graph.step(step).node),
            )
            && let Action::Call(call) = &self.graph.step(step).action
            && let Some(&text) = call.args.first()
        {
            value = text;
        }
        value
    }

    /// What a call of the project's own functions says about its arguments.
    fn checked_inside(&self, call: StepId) -> Checks {
        let known = self.known_functions(call).unwrap_or_default();
        let checks = known
            .iter()
            .map(|summary| summary.checks.clone().unwrap_or_default());
        let all = checks.reduce(|all, other| all.intersection(&other).cloned().collect());
        all.unwrap_or_default()
    }

    /// The `false` in `is_allowed(&x).unwrap_or(false)`.
    fn or_else_bool(&self, call: StepId) -> Option<bool> {
        let tree = &self.sites.file().tree;
        let code = tree.call(self.graph.step(call).node);
        let args = code.filter(|code| code.is_method())?.args;
        match (self.name_of(call), args) {
            ("unwrap_or_default", []) => Some(false),
            ("unwrap_or", &[other]) => match tree.text(tree.node(other).span) {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// The call that a test asks about, and whether a yes there is a yes of that call.
    /// `is_allowed(&x).is_err()` turns it around. `says` is the answer to the test. A `false` of
    /// `is_allowed(&x).unwrap_or(false)` says nothing, as it can be an error.
    fn check_behind(&self, var: Var, says: bool) -> Option<(StepId, bool)> {
        const MAX_CALLS: usize = 10;

        let mut var = var;
        let mut is_yes = true;
        for _ in 0..MAX_CALLS {
            let step = self.graph.var(var).call?;
            let site = self.calls.get(&step)?;
            let is_check = !site.checked.is_empty() || site.lets_through.is_some();
            if is_check || !self.checked_inside(step).is_empty() {
                return Some((step, is_yes));
            }
            if self.graph.step(step).runs() {
                match self.or_else_bool(step) {
                    Some(other) if (says == is_yes) != other => {}
                    Some(_) => return None,
                    None => is_yes = is_yes == library::says_the_same(self.name_of(step))?,
                }
            }
            let Action::Call(call) = &self.graph.step(step).action else {
                return None;
            };
            let Some(&Value::In(next, ..)) = call.args.first() else {
                return None;
            };
            var = next;
        }
        None
    }
}

/// Leaves out the last part of a path. The number in `file.owner.0` is none by itself, because
/// a type such as `struct Id(u64)` only gives a number another name.
fn owner_of(path: &str) -> &str {
    let mut rest = path;
    while let Some((owner, part)) = rest.rsplit_once(" . ") {
        rest = owner;
        if !part.starts_with(|c: char| c.is_ascii_digit()) {
            break;
        }
    }
    rest
}

/// What goes into one call.
struct CallInput<'a> {
    args: Vec<Marks>,
    /// The same for closures that a rule asks for, with what it says about the closure and not
    /// only about what it gives back.
    itself: BTreeMap<usize, Marks>,
    /// How good each trace in there is.
    qualities: HashMap<TraceId, Quality>,
    inputs: FixedInputs,
    closures: &'a [usize],
    is_unclear: bool,
    /// The arguments it may change if we cannot read it, by number.
    changes: BTreeSet<usize>,
    /// The call itself.
    stop: Stop,
}

impl CallInput<'_> {
    /// Everything that is known about an argument.
    fn all_of(&self, number: usize) -> Option<&Marks> {
        self.itself.get(&number).or_else(|| self.args.get(number))
    }
}

/// The same marks for something that can look different.
fn vague(marks: &Marks) -> Marks {
    let marks = marks.iter();
    marks.map(|(mark, &trace)| (mark.vague(), trace)).collect()
}

/// The same after they are written into a text.
fn in_a_text(marks: &Marks) -> Marks {
    let marks = marks.iter();
    marks
        .map(|(mark, &trace)| (mark.in_a_text(), trace))
        .collect()
}

/// For each mark, the numbers of the arguments that have it.
type Holders = BTreeMap<Mark, Vec<(usize, TraceId)>>;

/// What comes out of one call.
struct CallOutput<'a> {
    fields: &'a Fields,
    /// Whether the result has the same fields as what goes in.
    keeps_fields: bool,
    /// Marks of the result, with the step to show and what happens in it.
    result: Vec<(Marks, Option<Stop>, Option<Trail>)>,
    /// The parts of the result that are untrusted, whatever goes in.
    sources: Vec<(Label, Path, Stop, Option<Trail>)>,
    /// Marks of the arguments that are changed, by number.
    changes: HashMap<usize, Vec<(Marks, Stop, Option<Trail>)>>,
    source_changes: HashMap<usize, Vec<(Label, Path, Trail)>>,
    /// Sinks in the function that is called.
    sinks: Vec<(Marks, Place, Trail)>,
    /// Pairs of traces that lead to the same place. See [`Follower::meet`].
    met: Vec<(TraceId, TraceId)>,
    /// Which arguments it can write to.
    writable: HashSet<usize>,
    /// Whether we cannot read it, so it may write to every argument it can change.
    is_open: bool,
}

impl<'a> CallOutput<'a> {
    fn new(fields: &'a Fields) -> Self {
        CallOutput {
            fields,
            keeps_fields: false,
            result: Vec::new(),
            sources: Vec::new(),
            changes: HashMap::new(),
            source_changes: HashMap::new(),
            sinks: Vec::new(),
            met: Vec::new(),
            writable: HashSet::new(),
            is_open: false,
        }
    }

    /// Each argument gets its own place in the result.
    fn put(&mut self, given: &CallInput, places: &[Path], shown: Option<Stop>) {
        for (marks, &place) in given.args.iter().zip(places) {
            let marks = marks.iter().map(|(mark, &trace)| match place.is_vague() {
                true => (mark.vague(), trace),
                false => (mark.inside(place), trace),
            });
            self.result.push((marks.collect(), shown, None));
        }
    }

    /// The arguments `from` reach the result, and any argument that the call can
    /// change.
    fn add(&mut self, given: &CallInput, from: &[usize], shown: Option<Stop>) {
        let holders = self.holders(given, from);
        self.add_result(&holders, shown);
        self.add_changes(&holders, given, shown);
    }

    /// For each mark, the arguments of `from` that have it, with the best trace first.
    fn holders(&mut self, given: &CallInput, from: &[usize]) -> Holders {
        let mut holders = Holders::new();
        for &number in from {
            for (&mark, &trace) in given.args.get(number).into_iter().flatten() {
                let mark = match self.keeps_fields {
                    true => mark,
                    false => mark.vague(),
                };
                let all = holders.entry(mark).or_default();
                let quality = |trace: TraceId| given.qualities[&trace];
                let first = all.first().map(|&(_, first)| first);
                let is_first = first.is_some_and(|first| is_better(quality(trace), quality(first)));
                let at = if is_first { 0 } else { all.len() };
                all.insert(at, (number, trace));
            }
        }
        for all in holders.values() {
            let others = all[1..].iter();
            self.met.extend(others.map(|other| (all[0].1, other.1)));
        }
        holders
    }

    fn add_result(&mut self, holders: &Holders, shown: Option<Stop>) {
        let first = holders.iter().map(|(&mark, all)| (mark, all[0].1));
        self.result.push((first.collect(), shown, None));
    }

    /// Leaves out what is in the commands of a call, for [`Site::keeps_commands`].
    fn keep_commands(&mut self, given: &CallInput, sinks: &[usize]) {
        let commands = sinks.iter().filter_map(|&number| given.args.get(number));
        let kept = commands.flat_map(|marks| marks.keys().map(|mark| mark.vague()));
        let kept: HashSet<Mark> = kept.collect();
        for (marks, ..) in &mut self.result {
            marks.retain(|mark, _| !kept.contains(&mark.vague()));
        }
    }

    /// Says which marks of the result only come from the arguments in [`Site::asked`].
    fn tell_answers(&mut self, given: &CallInput, asked: &[usize]) {
        if asked.is_empty() {
            return;
        }
        let (lent, held): (Vec<_>, Vec<_>) = given
            .args
            .iter()
            .enumerate()
            .partition(|(number, _)| asked.contains(number));
        let traces = |args: &[(usize, &Marks)]| -> HashSet<TraceId> {
            args.iter()
                .flat_map(|(_, marks)| marks.values().copied())
                .collect()
        };
        // The same data can be in the client and in what we ask it. A closure gets the client.
        let also_held = |mark: Mark| {
            let texts = held.iter().filter(|(at, _)| !given.closures.contains(at));
            let mut marks = texts.flat_map(|(_, marks)| marks.iter());
            marks.find_map(|(one, &trace)| (one.label == mark.label).then_some((mark, trace)))
        };
        let (lent, held_traces) = (traces(&lent), traces(&held));
        for (marks, stop, inside) in std::mem::take(&mut self.result) {
            // For your own functions, we see what they do with it.
            let is_answer = |trace: &TraceId| {
                inside.is_none() && lent.contains(trace) && !held_traces.contains(trace)
            };
            let (answers, mut others): (Marks, Marks) =
                marks.into_iter().partition(|(_, trace)| is_answer(trace));
            others.extend(answers.keys().filter_map(|&mark| also_held(mark)));
            if !answers.is_empty() {
                let stop = Stop {
                    is_answer: true,
                    ..stop.unwrap_or(given.stop)
                };
                self.result.push((answers, Some(stop), None));
            }
            self.result.push((others, stop, inside));
        }
    }

    /// One argument ends up in another one, and nothing else changes.
    fn add_to(&mut self, given: &CallInput, from: usize, to: usize) {
        let marks = given.args.get(from).into_iter().flatten();
        let marks = marks.map(|(mark, &trace)| (mark.vague(), trace));
        let change = (marks.collect(), given.stop, None);
        self.changes.entry(to).or_default().push(change);
    }

    fn add_changes(&mut self, holders: &Holders, given: &CallInput, shown: Option<Stop>) {
        for &to in &given.changes {
            let others = holders.iter().filter_map(|(&mark, all)| {
                let other = all.iter().find(|(number, _)| *number != to)?;
                Some((mark, other.1))
            });
            let stop = shown.unwrap_or(given.stop);
            let change = (others.collect(), stop, None);
            self.changes.entry(to).or_default().push(change);
        }
    }

    /// The same for a method of a map, where a key is no part of the values. It is the first
    /// part of a pair, as if somebody goes through the map.
    fn add_in_map(&mut self, given: &CallInput, does: InMap, shown: Option<Stop>) {
        let [key, value] = [0, 1].map(|number| self.fields.in_tuple(number, 2));
        let [map, keys, values] = [0, 1, 2].map(|number| given.args.get(number));
        let part = |marks: Option<&Marks>, part: Path| -> Marks {
            let marks = marks.into_iter().flatten();
            let marks = marks.filter_map(|(mark, &at)| Some((mark.read(part, self.fields)?, at)));
            marks.collect()
        };
        // What is not in one of the two is in both.
        let item = |wanted: Path, other: Path| -> Marks {
            let marks = map.into_iter().flatten();
            let marks = marks.filter_map(|(mark, &at)| {
                let is_other = || mark.read(other, self.fields).is_some();
                let mark = mark
                    .read(wanted, self.fields)
                    .or((!is_other()).then_some(*mark))?;
                Some((mark, at))
            });
            marks.collect()
        };
        let mut result = match does {
            InMap::KeyOfItem => item(key, value),
            InMap::ValueOfItem => item(value, key),
            InMap::Keys => part(map, key),
            InMap::Pair | InMap::Swaps => part(map, Path::WHOLE),
            InMap::Puts | InMap::Values | InMap::Fills | InMap::Entry => part(map, value),
        };
        if does == InMap::Fills {
            result.extend(values.into_iter().flatten());
        }
        if does == InMap::Entry {
            result.extend(keys.map(vague).into_iter().flatten());
        }
        let mut put = Marks::new();
        if does.puts() {
            for (marks, part) in [(keys, key), (values, value)] {
                let marks = marks.into_iter().flatten();
                put.extend(marks.map(|(mark, &at)| (mark.inside(part), at)));
            }
        }
        self.result.push((result, shown, None));
        if given.changes.contains(&0) {
            let stop = shown.unwrap_or(given.stop);
            self.changes.entry(0).or_default().push((put, stop, None));
        }
    }

    /// `marks` gives those of an argument, by its number. Without `has_result`,
    /// it does not matter which arguments the function gives back.
    fn add_summary<'m>(
        &mut self,
        summary: &Summary,
        marks: impl Fn(usize) -> Option<&'m Marks>,
        stop: Stop,
        has_result: bool,
    ) {
        // What is in the part `from` of an input, and goes to the part `at`.
        let fields = self.fields;
        let marks = |number: usize, from: Path, at: Path| {
            let mut found = Marks::new();
            for (mark, &trace) in marks(number).into_iter().flatten() {
                if let Some(mark) = mark.read(from, fields) {
                    found.entry(mark.inside(at)).or_insert(trace);
                }
            }
            found
        };
        for (_, Mark { label, from, at }, trail) in summary.result.iter() {
            let trail = trail.clone();
            match label {
                Label::Source(_) => self.sources.push((label, at, stop, Some(trail))),
                Label::Input(_) if !has_result => {}
                Label::Input(number) => {
                    let marks = marks(number as usize, from, at);
                    self.result.push((marks, Some(stop), Some(trail)));
                }
            }
        }
        for (to, Mark { label, from, at }, trail) in summary.changes.iter() {
            match label {
                Label::Source(_) => {
                    let known = self.source_changes.entry(to).or_default();
                    known.push((label, at, trail.clone()));
                }
                Label::Input(number) => {
                    let marks = marks(number as usize, from, at);
                    let change = (marks, stop, Some(trail.clone()));
                    self.changes.entry(to).or_default().push(change);
                }
            }
        }
        for ((input, sink), mark, trail) in summary.sinks.iter() {
            let marks = marks(input, mark.at, Path::WHOLE);
            self.sinks.push((marks, sink, trail.clone()));
        }
        self.writable.extend(&summary.writable);
    }
}

/// Which of two ways to the same place to show, by how long they are. Normally that is the
/// first one, which often has more of what happens to the data. But a short way should not be
/// hidden behind a very long one, which nobody looks at. In one function, what we show is
/// mostly not more than `EASY` steps longer than the shortest way.
///
/// A vague one comes last, because it does not lead to other fields.
fn is_better((new_field, new): Quality, (known_field, known): Quality) -> bool {
    /// Everybody can read that many steps.
    const EASY: usize = 10;

    match new_field.is_vague == known_field.is_vague {
        true => known > EASY && new < known,
        false => known_field.is_vague,
    }
}

fn is_bool(ty: &Type) -> bool {
    ty.name == "bool"
}

fn no_longer_safe(fact: &mut Fact, var: Var) {
    fact.safe.retain(|(other, _)| *other != var);
    fact.parts
        .retain(|part, (owner, _)| *part != var && *owner != var);
}

impl Analysis for Follower<'_> {
    type Fact = Fact;

    fn at_start(&mut self) -> Fact {
        Fact::default()
    }

    fn step(&mut self, fact: &mut Fact, id: StepId) {
        let graph = self.graph;
        let step = graph.step(id);
        let stop = Stop::at(self.place(step.node));
        let matcher = self.sites.matcher;
        let untrusted = match self.sites.file().tree.kind(step.node) {
            Kind::Param { .. } => matcher.untrusted(self.sites.project, stop.place),
            _ => None,
        };
        match &step.action {
            &Action::Input(var, number) => {
                // Data that is untrusted by its type is followed from here, and
                // not again from each caller.
                if !matches!(untrusted, Some(Untrusted::All)) {
                    let mark = Mark::new(Label::Input(number as u32));
                    self.mark_new(fact, id, var, mark, stop, None);
                }
                self.mark_untrusted(fact, id, var, untrusted, true);
            }
            Action::Set(var, from) => {
                let handed = graph.inputs_of_closures.get(&id);
                let known = handed.and_then(|&handed| self.given_by(fact, id, handed));
                let marks = known.unwrap_or_else(|| self.read_all(fact, from));
                self.clear(fact, *var);
                if let [value] = from[..]
                    && !matcher.taint.part_checks.is_empty()
                {
                    let part = self.part_of(value).filter(|(owner, _)| owner != var);
                    fact.parts.extend(part.map(|part| (*var, part)));
                }
                // A value without a name is no step of its own.
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, (*var, Path::WHOLE), &marks, shown, None);
                let tree = &self.sites.file().tree;
                let is_in_closure = tree
                    .around(step.node)
                    .next()
                    .is_some_and(|around| matches!(tree.kind(around), Kind::Closure { .. }));
                // The variables in the pattern of a function get this from its input.
                if is_in_closure {
                    let is_one = matches!(tree.kind(step.node), Kind::Param { pattern, .. }
                        if matches!(tree.kind(*pattern), Kind::Binding { .. }));
                    // With a pattern, only the value without a name has all fields.
                    let is_all_of_it = is_one || !graph.var(*var).is_named;
                    let is_about_fields = matches!(untrusted, Some(Untrusted::Fields(_)));
                    if is_one || is_all_of_it == is_about_fields {
                        self.mark_untrusted(fact, id, *var, untrusted, is_all_of_it);
                    }
                }
            }
            Action::Make(var, parts) => {
                let parts = parts.iter();
                let parts: Vec<_> = parts
                    .map(|&(at, value)| (at, self.read(fact, value, false)))
                    .collect();
                self.clear(fact, *var);
                for (at, marks) in parts {
                    self.mark(fact, id, (*var, at), &marks, None, None);
                }
            }
            Action::Add(var, part, from) | Action::Replace(var, _, part, from) => {
                let marks = self.read(fact, *from, false);
                // After `owner += 1`, it is no longer the owner of the file.
                fact.parts.remove(var);
                if !marks.is_empty() {
                    no_longer_safe(fact, *var);
                }
                if let &Action::Replace(_, target, ..) = &step.action {
                    fact.marks.clear_part(*var, *part, self.fields());
                    // There can still be a mark for the whole variable.
                    let is_safe = marks.is_empty();
                    let path = self.path_of(Value::In(*var, target, *part));
                    fact.safe.extend(path.filter(|_| is_safe));
                }
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, (*var, *part), &marks, shown, None);
            }
            Action::Call(call) => self.call(fact, id, step.node, call),
            &Action::Given(var, handed) => {
                let handed = self.handed(id, handed).into_iter();
                let marks: Marks = handed
                    .map(|(source, trace)| (Mark::new(source), trace))
                    .collect();
                if !marks.is_empty() {
                    self.mark(fact, id, (var, Path::WHOLE), &marks, None, None);
                }
            }
        }
        fact.known.step(self.sites, &step.action, self.inputs);
    }

    fn join(&mut self, into: &mut Fact, other: Fact) -> bool {
        let mut is_new = false;
        for var in into.marks.changed_in(&other.marks) {
            for (mark, &trace) in other.marks.of(var) {
                is_new |= self.put(into, var, mark, trace);
            }
        }
        let size = |fact: &Fact| fact.safe.len() + fact.parts.len();
        let before = size(into);
        into.safe.retain(|safe| other.safe.contains(safe));
        into.parts
            .retain(|var, part| other.parts.get(var) == Some(part));
        let known = into.known.join(&other.known);
        is_new || known || size(into) != before
    }

    fn enter(&mut self, fact: &mut Fact, block: usize) {
        fact.marks.keep(|var| self.needed.has(block, var));
    }

    fn size(&self, fact: &Fact) -> usize {
        fact.marks.len() + fact.safe.len() + fact.parts.len() + fact.known.len()
    }

    fn is_too_much(&self) -> bool {
        self.traces.len() > MAX_TRACES
    }

    fn branch(&mut self, fact: &mut Fact, test: &Test) -> bool {
        if !fact.known.branch(self.sites, test) {
            return false;
        }
        if self.fits_harmless(test) {
            fact.safe.extend(self.path_of(test.value));
        }
        if let Value::In(var, ..) = test.value
            && let Some(says) = test.yes
            && let Some((step, is_yes)) = self.check_behind(var, says)
            && let answer = says == is_yes
            && self.is_about_the_answer(test.value, step)
            && let Action::Call(call) = &self.graph.step(step).action
        {
            let site = &self.calls[&step];
            let checked = site.checked.iter();
            let checked = checked.filter(|checked| checked.answer == answer);
            let checked = checked.flat_map(|checked| {
                let arg = call.args.get(checked.number).copied();
                match checked.is_part {
                    true => arg.map_or_else(Vec::new, |arg| self.paths_of_owners(fact, arg)),
                    false => arg.and_then(|arg| self.path_of(arg)).into_iter().collect(),
                }
            });
            let checked: Vec<_> = checked.collect();
            fact.safe.extend(checked);
            let text = call.args.first();
            let text = text.filter(|_| site.lets_through == Some(answer));
            let text = text.map(|&text| self.whole_text(text));
            fact.safe.extend(text.and_then(|text| self.path_of(text)));
            let inside = self.checked_inside(step).into_iter();
            for (_, number, field) in inside.filter(|(after, ..)| *after == answer) {
                let path = call.args.get(number).and_then(|&arg| self.path_of(arg));
                fact.safe
                    .extend(path.map(|(var, path)| match field.is_empty() {
                        true => (var, path),
                        false => (var, format!("{path} {field}")),
                    }));
            }
        }
        true
    }
}
