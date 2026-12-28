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

use zeroday_ast::{Kind, NodeId, Place, Type};

use crate::constants::{Constants, FixedInputs};
use crate::graph::{Action, Call, Graph, Handed, StepId, Test, Value, Var};
use crate::library::{self, Effect};
use crate::route::{Stop, Trail};
use crate::site::{Output, PassedFunction, Site, Sites};
use crate::walk::{Analysis, walk};

/// Where marked data comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Label {
    /// Something that a rule calls untrusted.
    Source,
    /// An input of the function, by number.
    Input(u32),
}

/// What callers have to know about a function.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// What reaches the result, and how.
    pub result: BTreeMap<Label, Trail>,
    /// What is written to an input, such as `list: &mut Vec<u8>`.
    pub changes: BTreeMap<(Label, usize), Trail>,
    /// Which inputs it can write to, also if it writes nothing that matters.
    pub writable: Vec<usize>,
    /// Which inputs reach a sink, and where that is.
    pub sinks: BTreeMap<(usize, Place), Trail>,
    /// The untrusted data that it calls an input with, as in
    /// `fn each(f: impl Fn(String)) { f(read()) }`. Has the number of the input
    /// that is called, and which of its own inputs gets the data. That is `None` if
    /// it can be any of them, as in `names.for_each(f)`.
    pub given: BTreeMap<(usize, Option<usize>), Trail>,
    /// Whether something was left out, because there was too much.
    pub is_cut: bool,
}

impl Summary {
    /// Whether two summaries say the same, apart from the routes.
    pub fn is_like(&self, other: &Self) -> bool {
        self.result.keys().eq(other.result.keys())
            && self.changes.keys().eq(other.changes.keys())
            && self.sinks.keys().eq(other.sinks.keys())
            && self.given.keys().eq(other.given.keys())
    }

    /// How much callers have to look at.
    pub fn len(&self) -> usize {
        self.result.len() + self.changes.len() + self.sinks.len() + self.given.len()
    }

    /// Adds to a list that callers have to look at, if there is room.
    fn add<K: Ord>(list: &mut BTreeMap<K, Trail>, key: K, trail: Trail, is_cut: &mut bool) {
        /// Each caller copies all of this, so there has to be a limit.
        const MAX: usize = 200;

        match list.len() < MAX {
            true => drop(list.insert(key, trail)),
            false => *is_cut = true,
        }
    }
}

/// Untrusted data that reaches a sink, by the call that does it.
pub type Hits = BTreeMap<(StepId, Place), Trail>;

/// How many hits there can be in one function. A rule cannot report more in one
/// file either.
const MAX_HITS: usize = 1_000;

/// How many traces one function can have. Real ones have up to 100,000.
const MAX_TRACES: usize = 500_000;

/// How many steps a trace can have. The middle of a longer one is left out.
const MAX_DEPTH: u32 = 200;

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
    /// The trails inside called functions that data took so far, by
    /// [`Trail::id`].
    through: Rc<BTreeSet<usize>>,
    /// Is the same for traces with the same steps.
    hash: u64,
}

/// The marks of one value.
type Marks = BTreeMap<Label, TraceId>;

/// A mark that reaches a sink, and how that goes on in the function that is
/// called.
type Reached = (TraceId, Option<Trail>);

/// What is known at one point of a function.
#[derive(Clone, Default)]
pub struct Fact {
    marks: BTreeMap<(Var, Label), TraceId>,
    /// Values that passed a check, such as `p.name`.
    safe: BTreeSet<(Var, String)>,
    pub known: Constants,
}

/// Gives the summary of a function for some known inputs, by its number.
pub type Lookup<'a> = dyn Fn(usize, &FixedInputs) -> Option<&'a Summary> + Sync + 'a;

/// What happens in one function.
pub struct Follower<'a> {
    sites: &'a Sites<'a>,
    graph: &'a Graph,
    calls: HashMap<StepId, Rc<Site>>,
    inputs: &'a FixedInputs,
    lookup: &'a Lookup<'a>,
    traces: Vec<Trace>,
    /// The trace each step made for a mark the first time. In
    /// `for w in words { q = format!("{q}{w}") }` the second round uses it again,
    /// so the loop is on the route only once.
    first: HashMap<(StepId, Var, Label), TraceId>,
    /// The same for what a function gives to one of its arguments, by the number
    /// of the argument and of its input.
    handed: HashMap<(StepId, usize, Option<usize>), TraceId>,
    /// Values that are only used in one block, by its number.
    short_lived: HashMap<usize, Vec<Var>>,
    harmless: HashMap<NodeId, Harmless>,
    hits: BTreeMap<(StepId, Place), Reached>,
    /// The same by the code, with the hash of the way there. A closure that is
    /// called twice has each of its steps twice.
    seen: HashMap<(NodeId, Place, u64), StepId>,
    sinks: BTreeMap<(u32, Place), (StepId, Reached)>,
    /// See [`Summary::given`].
    given: BTreeMap<(u32, Option<usize>), (StepId, Handover)>,
    /// The inputs of this function that can be functions themselves, by number.
    can_be_called: BTreeSet<u32>,
    is_cut: bool,
}

/// How untrusted data gets to an input that is called.
enum Handover {
    /// This function calls it.
    Here(TraceId),
    /// Another function does, which gets the input from here.
    Inside(Trail),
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
    let mut follower = Follower {
        sites,
        graph,
        calls: sites.all(),
        inputs,
        lookup,
        traces: Vec::new(),
        first: HashMap::new(),
        handed: HashMap::new(),
        short_lived: graph.short_lived(),
        harmless: HashMap::new(),
        hits: BTreeMap::new(),
        seen: HashMap::new(),
        sinks: BTreeMap::new(),
        given: BTreeMap::new(),
        can_be_called: sites.inputs_to_call(),
        is_cut: false,
    };
    let known = walk(graph, &mut follower)?;
    let mut summary = Summary::default();
    let mut is_cut = follower.is_cut || sites.is_cut.get();
    if let Some(end) = graph.end.and_then(|end| known[end].as_ref()) {
        for (label, trace) in follower.marks_of(end, graph.result) {
            let trail = follower.trail(trace, None);
            Summary::add(&mut summary.result, label, trail, &mut is_cut);
        }
        for (_, step) in graph.steps() {
            let Action::Input(var, number) = step.action else {
                continue;
            };
            if !graph.var(var).is_seen_by_caller {
                continue;
            }
            summary.writable.push(number);
            for (label, trace) in follower.marks_of(end, var) {
                if label != Label::Input(number as u32) {
                    let trail = follower.trail(trace, None);
                    let key = (label, number);
                    Summary::add(&mut summary.changes, key, trail, &mut is_cut);
                }
            }
        }
    }
    for (&(number, sink), (step, reached)) in &follower.sinks {
        let trail = follower.trail(reached.0, Some((*step, &reached.1)));
        let key = (number as usize, sink);
        Summary::add(&mut summary.sinks, key, trail, &mut is_cut);
    }
    for (&(number, input), (step, handover)) in &follower.given {
        let trail = match handover {
            Handover::Here(trace) => follower.trail(*trace, Some((*step, &None))),
            Handover::Inside(inside) => {
                let stop = Stop::at(follower.place(graph.step(*step).node));
                Trail::new(vec![(stop, Some(inside.clone()))])
            }
        };
        let key = (number as usize, input);
        Summary::add(&mut summary.given, key, trail, &mut is_cut);
    }
    summary.is_cut = is_cut;
    let hits = follower.hits.iter().map(|(&(step, sink), reached)| {
        let trail = follower.trail(reached.0, Some((step, &reached.1)));
        ((step, sink), trail)
    });
    let hits = hits.collect();
    Some((summary, hits))
}

impl<'a> Follower<'a> {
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
        Trail::new(steps)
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

    fn marks_of(&self, fact: &Fact, var: Var) -> Vec<(Label, TraceId)> {
        let marks = fact
            .marks
            .range((var, Label::Source)..=(var, Label::Input(u32::MAX)));
        marks.map(|(&(_, label), &trace)| (label, trace)).collect()
    }

    /// The marks of a value, unless it is safe. `is_text` is set if it is about to
    /// become text, because `3` in a text is no longer a letter.
    fn read(&mut self, fact: &Fact, value: Value, is_text: bool) -> Marks {
        let Value::In(var, node) = value else {
            return Marks::new();
        };
        let marks = self.marks_of(fact, var);
        if marks.is_empty() || self.is_safe(fact, value) || self.is_harmless(node, is_text) {
            return Marks::new();
        }
        marks.into_iter().collect()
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
        for (&label, &trace) in other {
            let kept = *into.entry(label).or_insert(trace);
            self.meet(kept, trace);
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
        let Some((var, path)) = self.path_of(value) else {
            return false;
        };
        let of_var = fact.safe.range((var, String::new())..);
        let mut of_var = of_var.take_while(|(other, _)| *other == var);
        of_var.any(|(_, safe)| {
            let rest = path.strip_prefix(safe.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" ."))
        })
    }

    /// The variable and field a value is, such as `p.name` for
    /// `&p.name.as_str()`.
    fn path_of(&self, value: Value) -> Option<(Var, String)> {
        const MAX_CALLS: usize = 10;

        let tree = &self.sites.file().tree;
        let mut value = value;
        for _ in 0..MAX_CALLS {
            let Value::In(var, mut node) = value else {
                return None;
            };
            while let Kind::Borrow { value, .. }
            | Kind::Await { value }
            | Kind::Cast { value, .. }
            | Kind::Unary { value, .. } = tree.kind(node)
            {
                node = *value;
            }
            let Some(step) = self.graph.var(var).call else {
                let is_path = matches!(tree.kind(node), Kind::Path { .. } | Kind::Field { .. });
                return is_path.then(|| (var, tree.signature(tree.node(node).span)));
            };
            let Action::Call(call) = &self.graph.step(step).action else {
                return None;
            };
            if !library::is_a_view(self.name_of(step)) {
                return None;
            }
            value = *call.args.first()?;
        }
        None
    }

    /// The last name of what a step calls.
    fn name_of(&self, step: StepId) -> &'a str {
        self.sites.name(self.graph.step(step).node)
    }

    /// Puts marks on a variable. With `stop`, this becomes a new step of the
    /// route.
    fn mark(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        marks: &Marks,
        stop: Option<Stop>,
        inside: Option<&Trail>,
    ) {
        for (&label, &before) in marks {
            let trace = match stop {
                Some(stop) => self.trace(step, var, label, Some(before), stop, inside),
                None => before,
            };
            let kept = *fact.marks.entry((var, label)).or_insert(trace);
            self.meet(kept, trace);
        }
    }

    /// Puts a mark on a variable that does not come from another one.
    fn mark_new(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        label: Label,
        stop: Stop,
        inside: Option<&Trail>,
    ) {
        let trace = self.trace(step, var, label, None, stop, inside);
        let kept = *fact.marks.entry((var, label)).or_insert(trace);
        self.meet(kept, trace);
    }

    fn trace(
        &mut self,
        step: StepId,
        var: Var,
        label: Label,
        before: Option<TraceId>,
        stop: Stop,
        inside: Option<&Trail>,
    ) -> TraceId {
        if let Some(&known) = self.first.get(&(step, var, label)) {
            if let Some(before) = before {
                self.meet(known, before);
            }
            self.meet_inside(known, None, inside);
            return known;
        }
        let new = self.new_trace(before, stop, inside);
        self.first.insert((step, var, label), new);
        new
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
            through,
        });
        self.traces.len() as TraceId - 1
    }

    fn clear(&self, fact: &mut Fact, var: Var) {
        for (label, _) in self.marks_of(fact, var) {
            fact.marks.remove(&(var, label));
        }
        no_longer_safe(fact, var);
    }

    // Calls

    fn call(&mut self, fact: &mut Fact, id: StepId, node: NodeId, call: &Call) {
        let Some(site) = self.calls.get(&id).cloned() else {
            return;
        };
        let is_macro = matches!(self.sites.file().tree.kind(node), Kind::Macro { .. });
        let is_text = is_macro || self.name_of(id) == "to_string";
        let args = call.args.iter().map(|&arg| self.read(fact, arg, is_text));
        let changes = call.changes.iter().map(|&(number, _)| number);
        let changes = changes.filter(|number| !site.kept.contains(number));
        let given = CallInput {
            args: args.collect(),
            inputs: fact.known.inputs(self.sites, call),
            closures: &call.closures,
            // Your own functions say what they change.
            changes: changes.collect(),
            stop: Stop::at(self.place(node)),
        };
        for &number in &site.sinks {
            if let Some(marks) = given.args.get(number) {
                self.reach(id, marks, given.stop.place, None);
            }
        }
        let mut came = CallOutput::default();
        self.come_out(&mut came, &given, &site);
        self.hand_on(fact, id, node, call, &given);
        for passed in &site.passed {
            self.run_passed(&mut came, id, node, passed, &given);
        }
        for (kept, other) in came.met {
            self.meet(kept, other);
        }
        for (marks, sink, trail) in &came.sinks {
            self.reach(id, marks, *sink, Some(trail));
        }
        if site.keeps_commands {
            let commands = site
                .sinks
                .iter()
                .filter_map(|&number| given.args.get(number));
            let kept: HashSet<Label> = commands.flat_map(|marks| marks.keys().copied()).collect();
            for (marks, ..) in &mut came.result {
                marks.retain(|label, _| !kept.contains(label));
            }
        }
        for (marks, stop, inside) in &came.result {
            self.mark(fact, id, call.to, marks, *stop, inside.as_ref());
        }
        for (stop, inside) in &came.sources {
            self.mark_new(fact, id, call.to, Label::Source, *stop, inside.as_ref());
        }
        let shared = call.shared.iter().map(|change| (change, false));
        let changes = call.changes.iter().map(|change| (change, came.is_open));
        for (&(number, var), is_open) in changes.chain(shared) {
            // Who knows what `mix(&mut name)` does to a name that was checked.
            if is_open || came.writable.contains(&number) || site.borrowed.contains(&number) {
                no_longer_safe(fact, var);
            }
            for (marks, stop, inside) in came.changes.get(&number).into_iter().flatten() {
                if !marks.is_empty() {
                    no_longer_safe(fact, var);
                    self.mark(fact, id, var, marks, Some(*stop), inside.as_ref());
                }
            }
            for inside in came.source_changes.get(&number).into_iter().flatten() {
                no_longer_safe(fact, var);
                self.mark_new(fact, id, var, Label::Source, given.stop, Some(inside));
            }
        }
    }

    /// Works out what comes out of a call.
    fn come_out(&self, came: &mut CallOutput, given: &CallInput, site: &Site) {
        let all: Vec<usize> = (0..given.args.len()).collect();
        let guess = Stop {
            guess: Some(given.stop.place.node),
            ..given.stop
        };
        let shown = site.is_shown.then_some(given.stop);
        for output in &site.outputs {
            match output {
                Output::Source => came.sources.push((given.stop, None)),
                Output::Only(from) => came.add(given, from, Some(given.stop)),
                Output::Own(functions) | Output::Maybe(functions) => {
                    let has_result = matches!(output, Output::Own(_));
                    for &function in functions {
                        match (self.lookup)(function, &given.inputs) {
                            Some(summary) => {
                                let marks = |number: usize| given.args.get(number);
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
                Output::Library(Effect::Passes) => came.add(given, &all, shown),
                Output::Library(Effect::Clean) => {}
                Output::Library(Effect::First) => came.add(given, &[0], shown),
                // `x.map(run)` has no closure. What `run` does is added later.
                Output::Library(Effect::Closure) => {
                    let is_known = !given.closures.is_empty() || !site.passed.is_empty();
                    let from = if is_known { given.closures } else { &all };
                    came.add(given, from, shown);
                }
                Output::Guess => {
                    came.is_open = true;
                    came.add(given, &all, Some(guess));
                }
            }
        }
    }

    /// Notes if a call gives untrusted data to something that the caller of this
    /// function passed in. That is `run(name)`, where `run` is an input, or
    /// `each(run)`, where `each` does it.
    fn hand_on(&mut self, fact: &Fact, id: StepId, node: NodeId, call: &Call, given: &CallInput) {
        // In `f(name)`, the last value is `f` itself.
        let passed = match self.sites.file().tree.kind(node) {
            Kind::Call { args, .. } => args.len().min(call.args.len()),
            _ => call.args.len(),
        };
        // What each function that this can go to gives to its inputs. The first one is
        // enough for a route.
        let mut inside: BTreeMap<(usize, Option<usize>), &'a Trail> = BTreeMap::new();
        for (&key, trail) in self.summaries_of(node).flat_map(|summary| &summary.given) {
            inside.entry(key).or_insert(trail);
        }
        if passed == call.args.len() && inside.is_empty() && self.can_be_called.is_empty() {
            return;
        }
        // The inputs of this function that each argument can be.
        let inputs_in = |value: &Value| -> Vec<u32> {
            let &Value::In(var, _) = value else {
                return Vec::new();
            };
            let marks = self.marks_of(fact, var).into_iter();
            let inputs = marks.filter_map(|(label, _)| match label {
                Label::Input(number) => Some(number),
                Label::Source => None,
            });
            inputs.collect()
        };
        let inputs: Vec<Vec<u32>> = call.args.iter().map(inputs_in).collect();
        // `decompress_with(archive, save)` gives the entries to `save`.
        let is_new = |&number: &u32| {
            self.can_be_called.contains(&number) && !self.given.contains_key(&(number, None))
        };
        let from_library =
            inputs[..passed].iter().flatten().any(is_new) && self.sites.is_source(node);
        let from_library = from_library.then(|| {
            let stop = Stop::at(self.place(node));
            self.new_trace(None, stop, None)
        });
        let source = |number: usize| given.args[number].get(&Label::Source).copied();
        let mut add = |key, handover: &dyn Fn() -> Handover| {
            self.given.entry(key).or_insert_with(|| (id, handover()));
        };
        for &number in inputs[passed..].iter().take(1).flatten() {
            for (input, trace) in (0..passed).filter_map(|input| Some((input, source(input)?))) {
                add((number, Some(input)), &|| Handover::Here(trace));
            }
        }
        // `names.for_each(f)` can call `f` with every other argument.
        for (index, numbers) in inputs[..passed].iter().enumerate() {
            let mut callable = numbers
                .iter()
                .filter(|n| self.can_be_called.contains(n))
                .peekable();
            if callable.peek().is_none() {
                continue;
            }
            let mut others = (0..passed).filter(|&other| other != index);
            if let Some(trace) = others.find_map(source).or(from_library) {
                callable.for_each(|&number| add((number, None), &|| Handover::Here(trace)));
            }
        }
        for ((argument, input), trail) in inside {
            for &number in inputs.get(argument).into_iter().flatten() {
                add((number, input), &|| Handover::Inside(trail.clone()));
            }
        }
    }

    /// What is known about the project's own functions that a call can go to.
    fn summaries_of(&self, call: NodeId) -> impl Iterator<Item = &'a Summary> + use<'a> {
        let functions = self.sites.own_functions(call).iter();
        let lookup = self.lookup;
        functions.filter_map(move |&function| lookup(function, &FixedInputs::new()))
    }

    /// Untrusted data that a function gives to one of its arguments by itself.
    fn handed(&mut self, id: StepId, handed: Handed) -> Option<TraceId> {
        let mut trails = self.summaries_of(handed.call).filter_map(|summary| {
            let given = |input| summary.given.get(&(handed.argument, input));
            given(handed.input).or_else(|| given(None))
        });
        let trail = trails.next().cloned();
        let has_others = trails.next().is_some();
        // `decompress_with(archive, |entry| ..)` gives an entry of a library.
        if trail.is_none() && !self.sites.is_source(handed.call) {
            return None;
        }
        if let Some(&known) = self.handed.get(&(id, handed.argument, handed.input)) {
            return Some(known);
        }
        let mut stop = Stop::at(self.place(handed.call));
        stop.has_others = has_others;
        let trace = self.new_trace(None, stop, trail.as_ref());
        self.handed
            .insert((id, handed.argument, handed.input), trace);
        Some(trace)
    }

    /// A function that is an argument can get any of the others as its input. It
    /// also gets what the function that runs it gives to it.
    fn run_passed(
        &mut self,
        came: &mut CallOutput,
        id: StepId,
        call: NodeId,
        passed: &PassedFunction,
        given: &CallInput,
    ) {
        let mut others = Marks::new();
        for marks in &given.args {
            self.merge(&mut others, marks);
        }
        let inputs = self
            .summaries_of(call)
            .flat_map(|summary| summary.given.keys());
        let inputs = inputs.filter(|(argument, _)| *argument == passed.number);
        // The one for any input comes first.
        let mut inputs: BTreeSet<Option<usize>> = inputs.map(|&(_, input)| input).collect();
        if self.sites.is_source(call) {
            inputs.insert(None);
        }
        let mut handed: BTreeMap<usize, Marks> = BTreeMap::new();
        let mut all = others.clone();
        for input in inputs {
            let argument = passed.number;
            let one = Handed {
                call,
                argument,
                input,
            };
            let Some(trace) = self.handed(id, one) else {
                continue;
            };
            all.entry(Label::Source).or_insert(trace);
            match input {
                Some(input) => {
                    let mut marks = others.clone();
                    marks.entry(Label::Source).or_insert(trace);
                    handed.insert(input, marks);
                }
                None => {
                    others.entry(Label::Source).or_insert(trace);
                }
            }
        }
        let here = Stop::at(self.place(passed.node));
        if passed.is_sink {
            let inside = Trail::new(vec![(here, None)]);
            self.reach(id, &all, here.place, Some(&inside));
        }
        for output in &passed.outputs {
            match output {
                Output::Source => came.sources.push((here, None)),
                Output::Own(functions) | Output::Maybe(functions) => {
                    let has_result = matches!(output, Output::Own(_));
                    for &function in functions {
                        if let Some(summary) = (self.lookup)(function, &FixedInputs::new()) {
                            let marks = |number| Some(handed.get(&number).unwrap_or(&others));
                            came.add_summary(summary, marks, given.stop, has_result);
                        }
                    }
                }
                Output::Library(Effect::Clean) => {}
                Output::Library(_) | Output::Only(_) => came.result.push((all.clone(), None, None)),
                Output::Guess => {
                    let guess = Some(passed.node);
                    let stop = Stop { guess, ..here };
                    came.result.push((all.clone(), Some(stop), None));
                }
            }
        }
    }

    /// Marked data gets to a sink. `inside` is how that goes on in the function
    /// that is called.
    fn reach(&mut self, id: StepId, marks: &Marks, sink: Place, inside: Option<&Trail>) {
        for (&label, &trace) in marks {
            let hash = self.traces[trace as usize].hash;
            let key = (self.graph.step(id).node, sink, hash);
            let known = match label {
                Label::Source => {
                    let same = self.hits.get(&(id, sink));
                    let copy = || self.hits.get(&(*self.seen.get(&key)?, sink));
                    same.or_else(copy)
                }
                Label::Input(number) => self.sinks.get(&(number, sink)).map(|(_, known)| known),
            };
            if let Some((known, shown)) = known {
                let (known, shown) = (*known, shown.as_ref().map(Trail::id));
                self.meet(known, trace);
                self.meet_inside(known, shown, inside);
                continue;
            }
            let reached = (trace, inside.cloned());
            match label {
                Label::Source if self.hits.len() == MAX_HITS => self.is_cut = true,
                Label::Source => {
                    self.hits.insert((id, sink), reached);
                    self.seen.insert(key, id);
                }
                Label::Input(number) => {
                    self.sinks.insert((number, sink), (id, reached));
                }
            }
        }
    }

    /// Whether a test is about what a check says. `is_allowed(x)?` can also have
    /// `false` in it, if it gives a `Result<bool, Error>`.
    fn is_about_the_answer(&self, tested: Value, check: StepId) -> bool {
        let answer = self.sites.type_of(self.graph.step(check).node);
        let has_bool = answer.is_some_and(|ty| ty.args.first().is_some_and(is_bool));
        let Value::In(_, node) = tested else {
            return !has_bool;
        };
        !has_bool || self.sites.type_of(node).is_some_and(|ty| is_bool(&ty))
    }

    /// The call that a test asks about, and whether a yes means that it is fine.
    /// `is_allowed(&x).is_err()` turns it around.
    fn check_behind(&self, var: Var) -> Option<(StepId, bool)> {
        const MAX_CALLS: usize = 10;

        let mut var = var;
        let mut is_yes = true;
        for _ in 0..MAX_CALLS {
            let step = self.graph.var(var).call?;
            let site = self.calls.get(&step)?;
            if !site.checked.is_empty() {
                return Some((step, is_yes));
            }
            is_yes = is_yes == library::says_the_same(self.name_of(step))?;
            let Action::Call(call) = &self.graph.step(step).action else {
                return None;
            };
            let Some(&Value::In(next, _)) = call.args.first() else {
                return None;
            };
            var = next;
        }
        None
    }
}

/// What goes into one call.
struct CallInput<'a> {
    args: Vec<Marks>,
    inputs: FixedInputs,
    closures: &'a [usize],
    /// The arguments it may change if we cannot read it, by number.
    changes: BTreeSet<usize>,
    /// The call itself.
    stop: Stop,
}

/// What comes out of one call.
#[derive(Default)]
struct CallOutput {
    /// Marks of the result, with the step to show and what happens in it.
    result: Vec<(Marks, Option<Stop>, Option<Trail>)>,
    /// Where the result is untrusted, whatever goes in.
    sources: Vec<(Stop, Option<Trail>)>,
    /// Marks of the arguments that are changed, by number.
    changes: HashMap<usize, Vec<(Marks, Stop, Option<Trail>)>>,
    source_changes: HashMap<usize, Vec<Trail>>,
    /// Sinks in the function that is called.
    sinks: Vec<(Marks, Place, Trail)>,
    /// Pairs of traces that lead to the same place. See [`Follower::meet`].
    met: Vec<(TraceId, TraceId)>,
    /// Which arguments it can write to.
    writable: HashSet<usize>,
    /// Whether we cannot read it, so it may write to every argument it can change.
    is_open: bool,
}

impl CallOutput {
    /// The arguments `from` reach the result, and any argument that the call can
    /// change.
    fn add(&mut self, given: &CallInput, from: &[usize], shown: Option<Stop>) {
        // For each mark, the first two arguments that have it. One of them is
        // not the argument that is changed.
        let mut holders: BTreeMap<Label, Vec<(usize, TraceId)>> = BTreeMap::new();
        for &number in from {
            for (&label, &trace) in given.args.get(number).into_iter().flatten() {
                let holders = holders.entry(label).or_default();
                if let Some(&(_, first)) = holders.first() {
                    self.met.push((first, trace));
                }
                if holders.len() < 2 {
                    holders.push((number, trace));
                }
            }
        }
        let first = holders.iter().map(|(&label, all)| (label, all[0].1));
        self.result.push((first.collect(), shown, None));
        for &to in &given.changes {
            let others = holders.iter().filter_map(|(&label, all)| {
                let other = all.iter().find(|(number, _)| *number != to)?;
                Some((label, other.1))
            });
            let stop = shown.unwrap_or(given.stop);
            let change = (others.collect(), stop, None);
            self.changes.entry(to).or_default().push(change);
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
        let marks = |number: u32| marks(number as usize).cloned().unwrap_or_default();
        for (&label, trail) in &summary.result {
            let trail = trail.clone();
            match label {
                Label::Source => self.sources.push((stop, Some(trail))),
                Label::Input(_) if !has_result => {}
                Label::Input(from) => self.result.push((marks(from), Some(stop), Some(trail))),
            }
        }
        for (&(label, to), trail) in &summary.changes {
            match label {
                Label::Source => {
                    let known = self.source_changes.entry(to).or_default();
                    known.push(trail.clone());
                }
                Label::Input(from) => {
                    let change = (marks(from), stop, Some(trail.clone()));
                    self.changes.entry(to).or_default().push(change);
                }
            }
        }
        for (&(input, sink), trail) in &summary.sinks {
            self.sinks.push((marks(input as u32), sink, trail.clone()));
        }
        self.writable.extend(&summary.writable);
    }
}

fn is_bool(ty: &Type) -> bool {
    ty.name == "bool"
}

fn no_longer_safe(fact: &mut Fact, var: Var) {
    fact.safe.retain(|(other, _)| *other != var);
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
        let is_source = matches!(self.sites.file().tree.kind(step.node), Kind::Param { .. })
            && self.sites.matcher.is_source(self.sites.project, stop.place);
        match &step.action {
            &Action::Input(var, number) => {
                // Data that is untrusted by its type is followed from here, and
                // not again from each caller.
                let label = match is_source {
                    true => Label::Source,
                    false => Label::Input(number as u32),
                };
                self.mark_new(fact, id, var, label, stop, None);
            }
            Action::Set(var, from) => {
                let marks = self.read_all(fact, from);
                self.clear(fact, *var);
                // A value without a name is no step of its own.
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, *var, &marks, shown, None);
                if is_source {
                    self.mark_new(fact, id, *var, Label::Source, stop, None);
                }
            }
            Action::Add(var, from) => {
                let marks = self.read(fact, *from, false);
                if !marks.is_empty() {
                    no_longer_safe(fact, *var);
                }
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, *var, &marks, shown, None);
            }
            Action::Call(call) => self.call(fact, id, step.node, call),
            &Action::Given(var, handed) => {
                if let Some(trace) = self.handed(id, handed) {
                    let marks = Marks::from([(Label::Source, trace)]);
                    self.mark(fact, id, var, &marks, None, None);
                }
            }
        }
        fact.known.step(self.sites, &step.action, self.inputs);
    }

    fn join(&mut self, into: &mut Fact, other: Fact) -> bool {
        let mut is_new = false;
        for (key, trace) in other.marks {
            let kept = *into.marks.entry(key).or_insert_with(|| {
                is_new = true;
                trace
            });
            self.meet(kept, trace);
        }
        let before = into.safe.len();
        into.safe.retain(|safe| other.safe.contains(safe));
        let known = into.known.join(&other.known);
        is_new || known || into.safe.len() != before
    }

    fn leave(&mut self, fact: &mut Fact, block: usize) {
        for &var in self.short_lived.get(&block).into_iter().flatten() {
            self.clear(fact, var);
        }
    }

    fn size(&self, fact: &Fact) -> usize {
        fact.marks.len() + fact.safe.len() + fact.known.len()
    }

    fn is_too_much(&self) -> bool {
        self.traces.len() > MAX_TRACES
    }

    fn branch(&mut self, fact: &mut Fact, test: &Test) -> bool {
        if !fact.known.branch(self.sites, test) {
            return false;
        }
        if let Value::In(var, _) = test.value
            && let Some((step, is_yes)) = self.check_behind(var)
            && is_yes == test.yes
            && self.is_about_the_answer(test.value, step)
            && let Action::Call(call) = &self.graph.step(step).action
        {
            let checked = self.calls[&step].checked.iter();
            let args = checked.filter_map(|&number| call.args.get(number));
            fact.safe.extend(args.filter_map(|&arg| self.path_of(arg)));
        }
        true
    }
}
