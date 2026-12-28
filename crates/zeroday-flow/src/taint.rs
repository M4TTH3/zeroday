//! Follows marks through one function.
//!
//! A mark says that a value holds untrusted data, or data from one of the inputs
//! of the function. Following both at once gives the bugs in the function and
//! its [`Summary`] in one go.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use zeroday_ast::{Kind, NodeId, Place, Type};

use crate::graph::{Action, Call, Graph, StepId, Test, Value, Var};
use crate::library::{self, Effect};
use crate::route::{Builder, Stop, Way};
use crate::site::{Passed, Result, Site, Sites};
use crate::walk::{Analysis, walk};

/// Where marked data comes from. 0 is a source, and `n + 1` is input `n` of the
/// function.
pub type Label = usize;

const SOURCE: Label = 0;

/// The inputs that are known to be `true` or `false`. Empty if none are.
pub type Known = Vec<Option<bool>>;

/// What callers have to know about a function.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// What reaches the result, and how.
    pub result: BTreeMap<Label, Way>,
    /// What is written to an input, such as `list: &mut Vec<u8>`.
    pub changes: BTreeMap<(Label, usize), Way>,
    /// Which inputs reach a sink, and where that is.
    pub sinks: BTreeMap<(Label, Place), Way>,
}

impl Summary {
    /// Whether two summaries say the same, apart from the routes.
    pub fn is_like(&self, other: &Self) -> bool {
        self.result.keys().eq(other.result.keys())
            && self.changes.keys().eq(other.changes.keys())
            && self.sinks.keys().eq(other.sinks.keys())
    }
}

/// Untrusted data that reaches a sink, by the call that does it.
pub type Hits = BTreeMap<(StepId, Place), Way>;

/// How many sinks a summary has at most.
const MAX_SINKS: usize = 200;

/// The number of a [`Trace`].
type TraceId = u32;

/// One step of a mark, and the one before it.
struct Trace {
    stop: Stop,
    before: Option<TraceId>,
    /// What happens in the function that is called there.
    inside: Option<Way>,
}

/// The marks of one value.
type Marks = BTreeMap<Label, TraceId>;

/// What is known at one point of a function.
#[derive(Clone, Default)]
pub struct Fact {
    marks: BTreeMap<(Var, Label), TraceId>,
    /// Values that passed a check, such as `p.name`.
    safe: BTreeSet<(Var, String)>,
    pub known: Constants,
}

/// Variables that are `true` or `false` for sure.
#[derive(Clone, Default)]
pub struct Constants(BTreeMap<Var, bool>);

impl Constants {
    fn set(&mut self, sites: &Sites, var: Var, from: &[Value]) {
        let value = match from {
            [value] => self.get(sites, *value),
            _ => None,
        };
        match value {
            Some(value) => self.0.insert(var, value),
            None => self.0.remove(&var),
        };
    }

    /// Whether a value is `true` or `false`, if that is known.
    fn get(&self, sites: &Sites, value: Value) -> Option<bool> {
        match value {
            Value::Fixed(known) => known,
            // `!ok` also reads `ok`, so only the plain name counts.
            Value::In(var, node) => {
                let is_name = matches!(sites.file().tree.kind(node), Kind::Path { .. });
                self.0.get(&var).copied().filter(|_| is_name)
            }
        }
    }

    pub fn step(&mut self, sites: &Sites, action: &Action, inputs: &Known) {
        match action {
            Action::Input(var, number) => {
                if let Some(&Some(value)) = inputs.get(*number) {
                    self.0.insert(*var, value);
                }
            }
            Action::Set(var, from) => self.set(sites, *var, from),
            Action::Add(var, _) => {
                self.0.remove(var);
            }
            Action::Call(call) => {
                for (_, var) in &call.changes {
                    self.0.remove(var);
                }
            }
        }
    }

    pub fn join(&mut self, other: &Self) -> bool {
        let before = self.0.len();
        self.0.retain(|var, value| other.0.get(var) == Some(value));
        self.0.len() != before
    }

    pub fn branch(&self, sites: &Sites, test: &Test) -> bool {
        self.get(sites, test.value)
            .is_none_or(|yes| yes == test.yes)
    }

    /// What a call is given.
    pub fn inputs(&self, sites: &Sites, call: &Call) -> Known {
        let known = call.args.iter().map(|&arg| self.get(sites, arg));
        let known: Known = known.collect();
        match known.iter().all(Option::is_none) {
            true => Known::new(),
            false => known,
        }
    }
}

/// Gives the summary of a function for some known inputs, by its number.
pub type Lookup<'a> = dyn Fn(usize, &Known) -> Option<&'a Summary> + Sync + 'a;

/// What happens in one function.
pub struct Follower<'a> {
    sites: &'a Sites<'a>,
    graph: &'a Graph,
    calls: HashMap<StepId, Site>,
    inputs: &'a Known,
    lookup: &'a Lookup<'a>,
    traces: Vec<Trace>,
    /// The first trace of each mark. Later rounds use it again, so a route never
    /// goes in circles.
    first: HashMap<(StepId, Var, Label), TraceId>,
    harmless: HashMap<NodeId, bool>,
    hits: Hits,
    sinks: BTreeMap<(Label, Place), Way>,
}

/// Follows marks through a function. Gives `None` if that takes far too long.
pub fn run<'a>(
    sites: &'a Sites<'a>,
    inputs: &'a Known,
    lookup: &'a Lookup<'a>,
) -> Option<(Summary, Hits)> {
    let graph = sites.graph;
    let mut taint = Follower {
        sites,
        graph,
        calls: sites.all(),
        inputs,
        lookup,
        traces: Vec::new(),
        first: HashMap::new(),
        harmless: HashMap::new(),
        hits: Hits::new(),
        sinks: BTreeMap::new(),
    };
    let known = walk(graph, &mut taint)?;
    let mut summary = Summary::default();
    if let Some(end) = graph.end.and_then(|end| known[end].as_ref()) {
        for (label, trace) in taint.marks_of(end, graph.result) {
            summary.result.insert(label, taint.way(trace, None));
        }
        for (_, step) in graph.steps() {
            let Action::Input(var, number) = step.action else {
                continue;
            };
            let kind = sites.file().tree.kind(step.node);
            if !matches!(kind, Kind::Param { mutable: true, .. }) {
                continue;
            }
            for (label, trace) in taint.marks_of(end, var) {
                if label != number + 1 {
                    let way = taint.way(trace, None);
                    summary.changes.insert((label, number), way);
                }
            }
        }
    }
    summary.sinks = std::mem::take(&mut taint.sinks);
    Some((summary, taint.hits))
}

impl<'a> Follower<'a> {
    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.sites.file_id,
            node,
        }
    }

    // Traces

    /// The whole route of a mark, and then on to `last`.
    fn way(&self, trace: TraceId, last: Option<(Stop, &[Stop])>) -> Way {
        let next = |id: &TraceId| self.traces[*id as usize].before;
        let mut all: Vec<TraceId> = std::iter::successors(Some(trace), next).collect();
        all.reverse();
        let mut route = Builder::new(self.sites.project);
        for id in all {
            let trace = &self.traces[id as usize];
            route.add(trace.stop.clone());
            for stop in trace.inside.iter().flat_map(|way| way.iter()) {
                route.add(stop.clone());
            }
        }
        match last {
            Some((stop, [])) => route.end_at(stop),
            Some((stop, inside)) => {
                route.add(stop);
                inside.iter().for_each(|stop| route.add(stop.clone()));
            }
            None => {}
        }
        route.finish()
    }

    // Marks

    fn marks_of(&self, fact: &Fact, var: Var) -> Vec<(Label, TraceId)> {
        let marks = fact.marks.range((var, 0)..=(var, Label::MAX));
        marks.map(|(&(_, label), &trace)| (label, trace)).collect()
    }

    /// The marks of a value, unless it is safe.
    fn read(&mut self, fact: &Fact, value: Value) -> Marks {
        let Value::In(var, node) = value else {
            return Marks::new();
        };
        let marks = self.marks_of(fact, var);
        if marks.is_empty() || self.is_safe(fact, value) || self.is_harmless(node) {
            return Marks::new();
        }
        marks.into_iter().collect()
    }

    fn read_all(&mut self, fact: &Fact, values: &[Value]) -> Marks {
        let mut all = Marks::new();
        for &value in values {
            merge(&mut all, &self.read(fact, value));
        }
        all
    }

    /// Whether a value cannot hold any text, such as a number.
    fn is_harmless(&mut self, node: NodeId) -> bool {
        if !self.sites.rule.numbers_are_clean {
            return false;
        }
        if let Some(&known) = self.harmless.get(&node) {
            return known;
        }
        let project = self.sites.project;
        let ty = project.type_of(self.place(node));
        let is_harmless = ty.is_some_and(|ty| is_harmless(project, &ty));
        self.harmless.insert(node, is_harmless);
        is_harmless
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
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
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
            if !library::is_a_view(&self.calls.get(&step)?.name) {
                return None;
            }
            value = *call.args.first()?;
        }
        None
    }

    /// Puts marks on a variable. With `stop`, this becomes a new step of the
    /// route.
    fn mark(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        marks: &Marks,
        stop: Option<&Stop>,
        inside: Option<&Way>,
    ) {
        for (&label, &before) in marks {
            if fact.marks.contains_key(&(var, label)) {
                continue;
            }
            let trace = match stop {
                Some(stop) => self.trace(step, var, label, Some(before), stop, inside),
                None => before,
            };
            fact.marks.insert((var, label), trace);
        }
    }

    /// Puts a mark on a variable that does not come from another one.
    fn mark_new(
        &mut self,
        fact: &mut Fact,
        step: StepId,
        var: Var,
        label: Label,
        stop: &Stop,
        inside: Option<&Way>,
    ) {
        let trace = self.trace(step, var, label, None, stop, inside);
        fact.marks.entry((var, label)).or_insert(trace);
    }

    fn trace(
        &mut self,
        step: StepId,
        var: Var,
        label: Label,
        before: Option<TraceId>,
        stop: &Stop,
        inside: Option<&Way>,
    ) -> TraceId {
        *self.first.entry((step, var, label)).or_insert_with(|| {
            self.traces.push(Trace {
                stop: stop.clone(),
                before,
                inside: inside.cloned(),
            });
            self.traces.len() as TraceId - 1
        })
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
        let stop = Stop {
            place: self.place(node),
            guess: None,
        };
        let given = Given {
            args: call.args.iter().map(|&arg| self.read(fact, arg)).collect(),
            inputs: fact.known.inputs(self.sites, call),
            closures: &call.closures,
            changes: &call.changes,
            stop,
        };
        for &number in &site.sinks {
            if let Some(marks) = given.args.get(number) {
                self.reach(id, marks, &given.stop, given.stop.place, &[]);
            }
        }
        let mut came = Came::default();
        self.come_out(&mut came, &given, &site);
        for passed in &site.passed {
            self.run_passed(&mut came, id, passed, &given);
        }
        for (marks, sink, way) in &came.sinks {
            self.reach(id, marks, &given.stop, *sink, way);
        }
        for (marks, stop, inside) in &came.result {
            self.mark(fact, id, call.to, marks, stop.as_ref(), inside.as_ref());
        }
        if let Some((stop, inside)) = &came.source {
            self.mark_new(fact, id, call.to, SOURCE, stop, inside.as_ref());
        }
        for &(number, var) in &call.changes {
            for (to, marks, stop, inside) in &came.changes {
                if *to == number && !marks.is_empty() {
                    no_longer_safe(fact, var);
                    self.mark(fact, id, var, marks, Some(stop), inside.as_ref());
                }
            }
            for (to, inside) in &came.source_changes {
                if *to == number {
                    no_longer_safe(fact, var);
                    self.mark_new(fact, id, var, SOURCE, &given.stop, Some(inside));
                }
            }
        }
    }

    /// Works out what comes out of a call.
    fn come_out(&self, came: &mut Came, given: &Given, site: &Site) {
        let all: Vec<usize> = (0..given.args.len()).collect();
        let guess = Stop {
            guess: Some(site.name.clone()),
            ..given.stop.clone()
        };
        let shown = site.is_shown.then_some(&given.stop);
        match &site.result {
            Result::Source => came.source = Some((given.stop.clone(), None)),
            Result::Only(from) => came.add(given, from, Some(&given.stop)),
            Result::Own(functions) => {
                for &function in functions {
                    match (self.lookup)(function, &given.inputs) {
                        Some(summary) => came.add_summary(summary, &given.args, &given.stop),
                        // It is too long to read.
                        None => came.add(given, &all, Some(&guess)),
                    }
                }
            }
            Result::Known(Effect::Passes) => came.add(given, &all, shown),
            Result::Known(Effect::Clean) => {}
            Result::Known(Effect::First) => came.add(given, &[0], shown),
            // `x.map(run)` has no closure. What `run` does is added later.
            Result::Known(Effect::Closure) => came.add(given, given.closures, shown),
            Result::Guess => came.add(given, &all, Some(&guess)),
        }
    }

    /// A function that is an argument can get any of the others as its input.
    fn run_passed(&mut self, came: &mut Came, id: StepId, passed: &Passed, given: &Given) {
        let mut all = Marks::new();
        given.args.iter().for_each(|marks| merge(&mut all, marks));
        let here = Stop {
            place: self.place(passed.node),
            guess: None,
        };
        if passed.is_sink {
            let inside = std::slice::from_ref(&here);
            self.reach(id, &all, &given.stop, here.place, inside);
        }
        match &passed.result {
            Result::Source => came.source = Some((here, None)),
            Result::Own(functions) => {
                for &function in functions {
                    if let Some(summary) = (self.lookup)(function, &Known::new()) {
                        let args = vec![all.clone(); MAX_PASSED_INPUTS];
                        came.add_summary(summary, &args, &given.stop);
                    }
                }
            }
            Result::Known(Effect::Clean) => {}
            Result::Known(_) | Result::Only(_) => came.result.push((all, None, None)),
            Result::Guess => {
                let guess = Some(self.sites.name(passed.node).to_owned());
                came.result.push((all, Some(Stop { guess, ..here }), None));
            }
        }
    }

    /// Marked data gets to a sink.
    fn reach(&mut self, id: StepId, marks: &Marks, stop: &Stop, sink: Place, inside: &[Stop]) {
        for (&label, &trace) in marks {
            if label == SOURCE {
                if !self.hits.contains_key(&(id, sink)) {
                    let way = self.way(trace, Some((stop.clone(), inside)));
                    self.hits.insert((id, sink), way);
                }
            } else if self.sinks.len() < MAX_SINKS && !self.sinks.contains_key(&(label, sink)) {
                let way = self.way(trace, Some((stop.clone(), inside)));
                self.sinks.insert((label, sink), way);
            }
        }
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
            if site.is_check {
                return Some((step, is_yes));
            }
            match site.name.as_str() {
                "is_err" | "is_none" | "err" => is_yes = !is_yes,
                "is_ok" | "is_some" | "ok" | "map_err" | "context" | "with_context" | "ok_or"
                | "ok_or_else" | "wrap_err" | "unwrap" | "expect" | "inspect_err" => {}
                _ => return None,
            }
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

/// How many inputs a function has at most that is passed on.
const MAX_PASSED_INPUTS: usize = 5;

/// What goes into one call.
struct Given<'a> {
    args: Vec<Marks>,
    inputs: Known,
    closures: &'a [usize],
    changes: &'a [(usize, Var)],
    /// The call itself.
    stop: Stop,
}

/// What comes out of one call.
#[derive(Default)]
struct Came {
    /// Marks of the result, with the step to show and what happens in it.
    result: Vec<(Marks, Option<Stop>, Option<Way>)>,
    /// Set if the result is untrusted, whatever goes in.
    source: Option<(Stop, Option<Way>)>,
    /// Marks of an argument that is changed, by its number.
    changes: Vec<(usize, Marks, Stop, Option<Way>)>,
    source_changes: Vec<(usize, Way)>,
    /// Sinks in the function that is called.
    sinks: Vec<(Marks, Place, Way)>,
}

impl Came {
    /// The arguments `from` reach the result, and any argument that the call can
    /// change.
    fn add(&mut self, given: &Given, from: &[usize], shown: Option<&Stop>) {
        // For each mark, the first two arguments that have it. One of them is
        // not the argument that is changed.
        let mut holders: BTreeMap<Label, Vec<(usize, TraceId)>> = BTreeMap::new();
        for &number in from {
            for (&label, &trace) in given.args.get(number).into_iter().flatten() {
                let holders = holders.entry(label).or_default();
                if holders.len() < 2 {
                    holders.push((number, trace));
                }
            }
        }
        let first = holders.iter().map(|(&label, all)| (label, all[0].1));
        self.result.push((first.collect(), shown.cloned(), None));
        for &(to, _) in given.changes {
            let others = holders.iter().filter_map(|(&label, all)| {
                let other = all.iter().find(|(number, _)| *number != to)?;
                Some((label, other.1))
            });
            let stop = shown.unwrap_or(&given.stop).clone();
            self.changes.push((to, others.collect(), stop, None));
        }
    }

    fn add_summary(&mut self, summary: &Summary, args: &[Marks], stop: &Stop) {
        let marks = |label: Label| args.get(label - 1).cloned().unwrap_or_default();
        for (&label, way) in &summary.result {
            match label {
                SOURCE => self.source = Some((stop.clone(), Some(way.clone()))),
                _ => {
                    let result = (marks(label), Some(stop.clone()), Some(way.clone()));
                    self.result.push(result);
                }
            }
        }
        for (&(label, to), way) in &summary.changes {
            match label {
                SOURCE => self.source_changes.push((to, way.clone())),
                _ => {
                    let change = (to, marks(label), stop.clone(), Some(way.clone()));
                    self.changes.push(change);
                }
            }
        }
        for (&(label, sink), way) in &summary.sinks {
            self.sinks.push((marks(label), sink, way.clone()));
        }
    }
}

fn merge(into: &mut Marks, other: &Marks) {
    for (&label, &trace) in other {
        into.entry(label).or_insert(trace);
    }
}

fn no_longer_safe(fact: &mut Fact, var: Var) {
    fact.safe.retain(|(other, _)| *other != var);
}

fn is_harmless(project: &zeroday_ast::Project, ty: &Type) -> bool {
    let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
    let (is_harmless_itself, depends) = library::is_harmless(last);
    if is_harmless_itself {
        return true;
    }
    if depends {
        // A list of `u8` is often text.
        let is_byte = |ty: &Type| ty.name == "u8" && !matches!(last, "Option" | "Result");
        let first = ty.args.first();
        return first.is_some_and(|ty| !is_byte(ty) && is_harmless(project, ty));
    }
    // An enum without data can only be one of a few fixed values.
    let [place] = project.defined(&ty.name)[..] else {
        return false;
    };
    let tree = &project.file(place.file).tree;
    match tree.kind(place.node) {
        Kind::TypeDef { parts, .. } => {
            let is_plain = |&part: &NodeId| match tree.kind(part) {
                Kind::Variant { parts, .. } => parts.is_empty(),
                _ => false,
            };
            !parts.is_empty() && parts.iter().all(is_plain)
        }
        _ => false,
    }
}

impl Analysis for Follower<'_> {
    type Fact = Fact;

    fn at_start(&mut self) -> Fact {
        Fact::default()
    }

    fn step(&mut self, fact: &mut Fact, id: StepId) {
        let graph = self.graph;
        let step = graph.step(id);
        let stop = Stop {
            place: self.place(step.node),
            guess: None,
        };
        let is_source = matches!(self.sites.file().tree.kind(step.node), Kind::Param { .. })
            && self.sites.rule.is_source(self.sites.project, stop.place);
        match &step.action {
            &Action::Input(var, number) => {
                self.mark_new(fact, id, var, number + 1, &stop, None);
                if is_source {
                    self.mark_new(fact, id, var, SOURCE, &stop, None);
                }
            }
            Action::Set(var, from) => {
                let marks = self.read_all(fact, from);
                self.clear(fact, *var);
                // A value without a name is no step of its own.
                let shown = graph.var(*var).is_named.then_some(&stop);
                self.mark(fact, id, *var, &marks, shown, None);
                if is_source {
                    self.mark_new(fact, id, *var, SOURCE, &stop, None);
                }
            }
            Action::Add(var, from) => {
                let marks = self.read(fact, *from);
                if !marks.is_empty() {
                    no_longer_safe(fact, *var);
                }
                let shown = graph.var(*var).is_named.then_some(&stop);
                self.mark(fact, id, *var, &marks, shown, None);
            }
            Action::Call(call) => self.call(fact, id, step.node, call),
        }
        fact.known.step(self.sites, &step.action, self.inputs);
    }

    fn join(&mut self, into: &mut Fact, other: Fact) -> bool {
        let mut is_new = false;
        for (key, trace) in other.marks {
            into.marks.entry(key).or_insert_with(|| {
                is_new = true;
                trace
            });
        }
        let before = into.safe.len();
        into.safe.retain(|safe| other.safe.contains(safe));
        let known = into.known.join(&other.known);
        is_new || known || into.safe.len() != before
    }

    fn branch(&mut self, fact: &mut Fact, test: &Test) -> bool {
        if !fact.known.branch(self.sites, test) {
            return false;
        }
        if let Value::In(var, _) = test.value
            && let Some((step, is_yes)) = self.check_behind(var)
            && is_yes == test.yes
            && let Action::Call(call) = &self.graph.step(step).action
        {
            let safe = call.args.iter().filter_map(|&arg| self.path_of(arg));
            fact.safe.extend(safe);
        }
        true
    }
}
