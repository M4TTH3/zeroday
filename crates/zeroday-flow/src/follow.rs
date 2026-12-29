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
use crate::fields::{Fields, Path};
use crate::graph::{Action, Call, Graph, Handed, StepId, Test, Value, Var};
use crate::library::{self, Effect};
use crate::marks::{Label, Mark, Marked};
use crate::route::{Stop, Trail};
use crate::site::{Output, PassedFunction, Site, Sites};
use crate::walk::{Analysis, walk};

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
        self.result.is_like(&other.result)
            && self.changes.is_like(&other.changes)
            && self.sinks.is_like(&other.sinks)
            && self.given.keys().eq(other.given.keys())
    }

    /// How much callers have to look at.
    pub fn len(&self) -> usize {
        self.result.len() + self.changes.len() + self.sinks.len() + self.given.len()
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
        for (key, trail) in earlier.given {
            self.given.entry(key).or_insert(trail);
        }
    }

    /// Leaves out what is too much. Each caller copies all of this.
    fn limit(&mut self, fields: &Fields) {
        const MAX: usize = 200;

        self.is_cut |= self.changes.limit(MAX, fields)
            | self.sinks.limit(MAX, fields)
            | (self.given.len() > MAX);
        while self.given.len() > MAX {
            self.given.pop_last();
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
    /// The trails inside called functions that data took so far, by
    /// [`Trail::id`].
    through: Rc<BTreeSet<usize>>,
    /// Is the same for traces with the same steps.
    hash: u64,
}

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
    /// The best trace that each step made for a mark. In
    /// `for w in words { q = format!("{q}{w}") }` the second round uses it again,
    /// so the loop is on the route only once.
    first: HashMap<(StepId, Var, Mark), TraceId>,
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
    /// The same for each input. The mark says which part of it.
    sinks: Marked<(u32, Place), Rc<(StepId, Reached)>>,
    /// See [`Summary::given`].
    given: BTreeMap<(u32, Option<usize>), (StepId, Handover)>,
    /// The inputs of this function that can be functions themselves, by number.
    can_be_called: BTreeMap<u32, bool>,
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
        sinks: Marked::default(),
        given: BTreeMap::new(),
        can_be_called: sites.inputs_to_call(),
        is_cut: false,
    };
    let known = walk(graph, &mut follower)?;
    let fields = &sites.matcher.fields;
    let mut summary = Summary {
        is_cut: follower.is_cut || sites.is_cut.get(),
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
    for (&(number, input), (step, handover)) in &follower.given {
        let trail = match handover {
            Handover::Here(trace) => follower.trail(*trace, Some((*step, &None))),
            Handover::Inside(inside) => {
                let stop = Stop::at(follower.place(graph.step(*step).node));
                Trail::new(vec![(stop, Some(inside.clone()))])
            }
        };
        summary.given.insert((number as usize, input), trail);
    }
    summary.limit(fields);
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

    /// Two traces lead to the same place, and this gives the one to keep.
    fn better(&mut self, known: TraceId, new: TraceId) -> TraceId {
        let length = |id: TraceId| self.traces[id as usize].length;
        let (kept, other) = match is_better(length(new), length(known)) {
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
            let Value::In(var, mut node, _) = value else {
                return None;
            };
            while let Kind::Borrow { value, .. }
            | Kind::Await { value }
            | Kind::Cast { value, .. }
            | Kind::Unary { value, .. } = tree.kind(node)
            {
                let is_other = matches!(tree.kind(node), Kind::Unary { .. });
                if is_other && self.sites.is_of_own_type(*value) {
                    return None;
                }
                node = *value;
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
        let length = self.length_with(before, inside);
        if let Some(known) = known
            && !is_better(length, self.traces[known as usize].length)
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
        let Some(site) = self.calls.get(&id).cloned() else {
            return;
        };
        // Somebody checked `user.name` before, and reads it again.
        if !self.graph.step(id).runs() && call.args.iter().any(|&arg| self.is_safe(fact, arg)) {
            return;
        }
        let is_macro = matches!(self.sites.file().tree.kind(node), Kind::Macro { .. });
        let is_text = is_macro || self.name_of(id) == "to_string";
        let own_args = self.own_args(node, call);
        let args = call.args.iter().enumerate().map(|(number, &arg)| {
            let marks = self.read(fact, arg, is_text);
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
        let given = CallInput {
            lengths: self.lengths(&args),
            args,
            inputs: fact.known.inputs(self.sites, call),
            closures: &call.closures,
            is_unclear: call.is_unclear,
            // Your own functions say what they change.
            changes: changes.collect(),
            stop: Stop::at(self.place(node)),
        };
        for &number in &site.sinks {
            if let Some(marks) = given.args.get(number) {
                self.reach(id, marks, given.stop.place, None);
            }
        }
        let mut came = CallOutput::new(self.fields());
        self.come_out(&mut came, &given, &site);
        self.hand_on(fact, id, node, call, &given);
        for passed in &site.passed {
            self.run_passed(&mut came, id, node, passed, &given);
        }
        for (kept, other) in came.met {
            self.meet(kept, other);
            self.replace(other, kept);
        }
        for (marks, sink, trail) in &came.sinks {
            self.reach(id, marks, *sink, Some(trail));
        }
        if site.keeps_commands {
            let commands = site
                .sinks
                .iter()
                .filter_map(|&number| given.args.get(number));
            let kept = commands.flat_map(|marks| marks.keys().map(|mark| mark.vague()));
            let kept: HashSet<Mark> = kept.collect();
            for (marks, ..) in &mut came.result {
                marks.retain(|mark, _| !kept.contains(&mark.vague()));
            }
        }
        for (marks, stop, inside) in &came.result {
            let to = (call.to, Path::WHOLE);
            self.mark(fact, id, to, marks, *stop, inside.as_ref());
        }
        for (at, stop, inside) in &came.sources {
            let mark = Mark::new(Label::Source).inside(*at);
            self.mark_new(fact, id, call.to, mark, *stop, inside.as_ref());
        }
        let shared = call.shared.iter().map(|change| (change, false));
        let changes = call.changes.iter().map(|change| (change, came.is_open));
        for (change, is_open) in changes.chain(shared) {
            let (number, var, part) = (change.argument, change.var, change.part);
            // Who knows what `mix(&mut name)` does to a name that was checked.
            if is_open || came.writable.contains(&number) || site.borrowed.contains(&number) {
                no_longer_safe(fact, var);
            }
            for (marks, stop, inside) in came.changes.get(&number).into_iter().flatten() {
                if !marks.is_empty() {
                    no_longer_safe(fact, var);
                    self.mark(fact, id, (var, part), marks, Some(*stop), inside.as_ref());
                }
            }
            for (at, inside) in came.source_changes.get(&number).into_iter().flatten() {
                no_longer_safe(fact, var);
                let mark = Mark::new(Label::Source).inside(*at).inside(part);
                self.mark_new(fact, id, var, mark, given.stop, Some(inside));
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
                Output::Source => came.sources.push((Path::WHOLE, given.stop, None)),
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
                Output::Library(Effect::Passes) if !site.places.is_empty() => {
                    came.put(given, &site.places, shown);
                }
                Output::Library(Effect::Passes) => came.add(given, &all, shown),
                Output::Library(Effect::Clean) => {}
                Output::Library(Effect::First) => came.add(given, &[0], shown),
                // This is the `map_or` of some other type.
                Output::Library(Effect::ClosureOrOther) if given.args.len() != 3 => {
                    came.is_open = true;
                    came.add(given, &all, Some(guess));
                }
                // `x.map(run)` has no closure. What `run` does is added later.
                Output::Library(effect @ (Effect::Closure | Effect::ClosureOrOther)) => {
                    let is_known = !given.is_unclear
                        && (!given.closures.is_empty() || !site.passed.is_empty());
                    let from = if is_known { given.closures } else { &all };
                    came.add(given, from, shown);
                    if *effect == Effect::ClosureOrOther {
                        came.add(given, &[1], shown);
                    }
                }
                Output::Guess => {
                    came.is_open = true;
                    came.add(given, &all, Some(guess));
                }
            }
        }
    }

    /// How many of the values of a call are its arguments. In `f(name)`, the last value is
    /// `f` itself.
    fn own_args(&self, node: NodeId, call: &Call) -> usize {
        match self.sites.file().tree.kind(node) {
            Kind::Call { args, .. } => args.len().min(call.args.len()),
            _ => call.args.len(),
        }
    }

    /// Notes if a call gives untrusted data to something that the caller of this
    /// function passed in. That is `run(name)`, where `run` is an input, or
    /// `each(run)`, where `each` does it.
    fn hand_on(&mut self, fact: &Fact, id: StepId, node: NodeId, call: &Call, given: &CallInput) {
        let passed = self.own_args(node, call);
        // What each function that this can go to gives to its inputs. The first one is
        // enough for a route.
        let mut inside: BTreeMap<(usize, Option<usize>), &'a Trail> = BTreeMap::new();
        for (&key, trail) in self.summaries_of(node).flat_map(|summary| &summary.given) {
            inside.entry(key).or_insert(trail);
        }
        if passed == call.args.len() && inside.is_empty() && self.can_be_called.is_empty() {
            return;
        }
        // The inputs of this function that each argument can be. What `f(name)` gives back is
        // from `f`, but it is not `f`, so nobody can call it.
        let is_it = |mark: &Mark| match mark.label {
            Label::Input(number) => {
                !mark.from.is_answer() || !self.can_be_called.get(&number).is_some_and(|&one| one)
            }
            Label::Source => false,
        };
        let inputs_in = |value: &Value| -> Vec<u32> {
            let &Value::In(var, _, part) = value else {
                return Vec::new();
            };
            let marks = fact.marks.of(var);
            let marks = marks.filter_map(|(mark, _)| mark.read(part, self.fields()));
            let inputs = marks.filter(is_it).filter_map(|mark| match mark.label {
                Label::Input(number) => Some(number),
                Label::Source => None,
            });
            inputs.collect()
        };
        let inputs: Vec<Vec<u32>> = call.args.iter().map(inputs_in).collect();
        // `decompress_with(archive, save)` gives the entries to `save`.
        let is_new = |&number: &u32| {
            self.can_be_called.contains_key(&number) && !self.given.contains_key(&(number, None))
        };
        let from_library =
            inputs[..passed].iter().flatten().any(is_new) && self.sites.is_source(node);
        let from_library = from_library.then(|| {
            let stop = Stop::at(self.place(node));
            self.new_trace(None, stop, None)
        });
        let source = |number: usize| source_in(&given.args[number]);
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
                .filter(|n| self.can_be_called.contains_key(n))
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
            // It can get any part of them.
            self.merge(&mut others, &vague(marks));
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
            let source = Mark::new(Label::Source);
            all.entry(source).or_insert(trace);
            match input {
                Some(input) => {
                    let mut marks = others.clone();
                    marks.entry(source).or_insert(trace);
                    handed.insert(input, marks);
                }
                None => {
                    others.entry(source).or_insert(trace);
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
                Output::Source => came.sources.push((Path::WHOLE, here, None)),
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

    fn lengths(&self, args: &[Marks]) -> HashMap<TraceId, usize> {
        let traces = args.iter().flat_map(Marks::values);
        traces
            .map(|&id| (id, self.traces[id as usize].length))
            .collect()
    }

    /// Marked data gets to a sink. `inside` is how that goes on in the function
    /// that is called.
    fn reach(&mut self, id: StepId, marks: &Marks, sink: Place, inside: Option<&Trail>) {
        for (&Mark { label, from, .. }, &trace) in marks {
            let way = (trace, inside.cloned());
            match label {
                Label::Source => {
                    let hash = self.traces[trace as usize].hash;
                    let key = (self.graph.step(id).node, sink, hash);
                    let known = |id: StepId| Some((id, self.hits.get(&(id, sink))?.clone()));
                    let known = known(id).or_else(|| known(*self.seen.get(&key)?));
                    if let Some((at, known)) = known {
                        self.seen.entry(key).or_insert(at);
                        if self.is_better_way(&way, &known) {
                            self.hits.insert((at, sink), way);
                        }
                    } else if self.hits.len() == MAX_HITS {
                        self.is_cut = true;
                    } else {
                        self.hits.insert((id, sink), way);
                        self.seen.insert(key, id);
                    }
                }
                Label::Input(number) => {
                    let mark = Mark::new(Label::Source).inside(from);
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

    /// Like [`Follower::better`], for two ways to a sink. Says whether to keep the new one.
    fn is_better_way(&mut self, new: &Reached, known: &Reached) -> bool {
        let inside = |(_, inside): &Reached| inside.as_ref().map_or(0, Trail::len);
        let length = |way: &Reached| {
            self.length_with(Some(way.0), None)
                .saturating_add(inside(way))
        };
        let is_new = is_better(length(new), length(known));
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
        let has_bool = answer.is_some_and(|ty| ty.args.first().is_some_and(is_bool));
        let Value::In(_, node, _) = tested else {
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
            if self.graph.step(step).runs() {
                is_yes = is_yes == library::says_the_same(self.name_of(step))?;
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

/// What goes into one call.
struct CallInput<'a> {
    args: Vec<Marks>,
    /// How long each trace in there is.
    lengths: HashMap<TraceId, usize>,
    inputs: FixedInputs,
    closures: &'a [usize],
    is_unclear: bool,
    /// The arguments it may change if we cannot read it, by number.
    changes: BTreeSet<usize>,
    /// The call itself.
    stop: Stop,
}

/// The same marks for something that can look different.
fn vague(marks: &Marks) -> Marks {
    let marks = marks.iter();
    marks.map(|(mark, &trace)| (mark.vague(), trace)).collect()
}

/// Untrusted data anywhere in a value.
fn source_in(marks: &Marks) -> Option<TraceId> {
    let mut marks = marks.iter();
    let found = marks.find(|(mark, _)| mark.label == Label::Source);
    found.map(|(_, &trace)| trace)
}

/// What comes out of one call.
struct CallOutput<'a> {
    fields: &'a Fields,
    /// Whether the result has the same fields as what goes in.
    keeps_fields: bool,
    /// Marks of the result, with the step to show and what happens in it.
    result: Vec<(Marks, Option<Stop>, Option<Trail>)>,
    /// The parts of the result that are untrusted, whatever goes in.
    sources: Vec<(Path, Stop, Option<Trail>)>,
    /// Marks of the arguments that are changed, by number.
    changes: HashMap<usize, Vec<(Marks, Stop, Option<Trail>)>>,
    source_changes: HashMap<usize, Vec<(Path, Trail)>>,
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
        // For each mark, the arguments that have it, with the best trace first.
        let mut holders: BTreeMap<Mark, Vec<(usize, TraceId)>> = BTreeMap::new();
        for &number in from {
            for (&mark, &trace) in given.args.get(number).into_iter().flatten() {
                let mark = match self.keeps_fields {
                    true => mark,
                    false => mark.vague(),
                };
                let all = holders.entry(mark).or_default();
                let length = |trace: TraceId| given.lengths[&trace];
                let first = all.first().map(|&(_, first)| first);
                let is_first = first.is_some_and(|first| is_better(length(trace), length(first)));
                let at = if is_first { 0 } else { all.len() };
                all.insert(at, (number, trace));
            }
        }
        for all in holders.values() {
            let others = all[1..].iter();
            self.met.extend(others.map(|other| (all[0].1, other.1)));
        }
        let first = holders.iter().map(|(&mark, all)| (mark, all[0].1));
        self.result.push((first.collect(), shown, None));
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
                Label::Source => self.sources.push((at, stop, Some(trail))),
                Label::Input(_) if !has_result => {}
                Label::Input(number) => {
                    let marks = marks(number as usize, from, at);
                    self.result.push((marks, Some(stop), Some(trail)));
                }
            }
        }
        for (to, Mark { label, from, at }, trail) in summary.changes.iter() {
            match label {
                Label::Source => {
                    let known = self.source_changes.entry(to).or_default();
                    known.push((at, trail.clone()));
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
fn is_better(new: usize, known: usize) -> bool {
    /// Everybody can read that many steps.
    const EASY: usize = 10;

    known > EASY && new < known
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
                self.mark_new(fact, id, var, Mark::new(label), stop, None);
            }
            Action::Set(var, from) => {
                let marks = self.read_all(fact, from);
                self.clear(fact, *var);
                // A value without a name is no step of its own.
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, (*var, Path::WHOLE), &marks, shown, None);
                if is_source {
                    self.mark_new(fact, id, *var, Mark::new(Label::Source), stop, None);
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
            Action::Add(var, part, from) => {
                let marks = self.read(fact, *from, false);
                if !marks.is_empty() {
                    no_longer_safe(fact, *var);
                }
                let shown = graph.var(*var).is_named.then_some(stop);
                self.mark(fact, id, (*var, *part), &marks, shown, None);
            }
            Action::Call(call) => self.call(fact, id, step.node, call),
            &Action::Given(var, handed) => {
                if let Some(trace) = self.handed(id, handed) {
                    let marks = Marks::from([(Mark::new(Label::Source), trace)]);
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
        if test.is_fixed {
            fact.safe.extend(self.path_of(test.value));
        }
        if let Value::In(var, ..) = test.value
            && let Some((step, is_yes)) = self.check_behind(var)
            && test.yes == Some(is_yes)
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
