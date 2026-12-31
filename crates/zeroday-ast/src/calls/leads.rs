//! The ways over calls that lead to some wanted code, or from some code up to where it starts.
//!
//! Rules wait for this, so nothing here may run in parallel. A waiting thread
//! could get a part of the work and wait for itself.

use std::collections::{HashMap, HashSet, VecDeque};

use super::around::Surroundings;
use super::given::Comes;
use super::{Caller, Calls, Certainty};
use crate::{Kind, NodeId, Place, Project, Tree};

/// Which calls to follow.
#[derive(Clone, Copy)]
pub struct Walk<'w> {
    /// Says which code is not looked into. What it calls does not count either.
    pub stop: Option<&'w dyn Fn(Place) -> bool>,
    /// How sure a call has to be.
    pub least: Certainty,
    /// Whether to go through tests as well.
    pub with_tests: bool,
}

impl Walk<'_> {
    pub(super) fn is_stop(&self, code: Place) -> bool {
        self.stop.is_some_and(|stop| stop(code))
    }
}

/// A function or macro on a way. The number is there if the next step is an `id.into()` that only
/// some of the callers can mean, see [`Through`](super::given::Through).
type Spot = (Place, Option<usize>);

/// The ways to some wanted code, from each function that leads there.
#[derive(Debug, Default)]
pub struct Leads {
    /// What leads on in each function or macro, from top to bottom.
    steps: HashMap<Place, Vec<Step>>,
    /// The first step of the shortest way from each spot.
    next: HashMap<Spot, Step>,
    /// The spot of each function and macro where its shortest way starts.
    first: HashMap<Place, Spot>,
    /// The names of functions on the ways that could have more callers, because too many
    /// functions share their name.
    pub missed: Vec<String>,
}

/// Code that leads on.
#[derive(Clone, Copy, Debug)]
struct Step {
    code: Place,
    /// Where it leads to. `None` if the code itself is wanted.
    then: Option<Spot>,
    /// The closest code around it that a rule does not want to look into.
    stop: Option<NodeId>,
}

impl Leads {
    /// Every function and macro that leads there.
    pub fn functions(&self) -> impl Iterator<Item = Place> {
        self.first.keys().copied()
    }

    /// The shortest way from a function, or from other code in one.
    pub fn shortest_from(&self, project: &Project, code: Place) -> Option<Vec<Place>> {
        match self.first.get(&code).and_then(|spot| self.next.get(spot)) {
            Some(&first) => Some(self.route(Vec::new(), first)),
            None => {
                let steps = self.steps_from(project, code).into_iter();
                let mut ways = steps.map(|(start, step)| self.route(start, step));
                let first = ways.next()?;
                Some(ways.fold(first, |a, b| match b.len() < a.len() {
                    true => b,
                    false => a,
                }))
            }
        }
    }

    /// For each place in some code that leads on, the shortest way from there.
    pub fn from(&self, project: &Project, code: Place) -> Vec<Vec<Place>> {
        let steps = self.steps_from(project, code).into_iter();
        steps.map(|(start, step)| self.route(start, step)).collect()
    }

    fn route(&self, mut start: Vec<Place>, first: Step) -> Vec<Place> {
        let steps = std::iter::successors(Some(first), |step| self.next.get(&step.then?).copied());
        start.extend(steps.map(|step| step.code));
        start
    }

    /// Each step in some code, after the names of the closures that lead there.
    fn steps_from(&self, project: &Project, code: Place) -> Vec<(Vec<Place>, Step)> {
        let mut found = Vec::new();
        let mut seen = HashSet::from([code.node]);
        let functions = functions_of(&project.file(code.file).tree, code.node);
        let starts = functions.into_iter().map(|node| Place { node, ..code });
        let mut todo: VecDeque<_> = starts.map(|start| (Vec::new(), start)).collect();
        while let Some((start, code)) = todo.pop_front() {
            let tree = &project.file(code.file).tree;
            let is_owner = is_owner(tree.kind(code.node));
            let owner = match is_owner {
                true => Some(code.node),
                false => tree
                    .around(code.node)
                    .find(|&id| self::is_owner(tree.kind(id))),
            };
            let owner = owner.map(|node| Place { node, ..code });
            let Some(steps) = owner.and_then(|owner| self.steps.get(&owner)) else {
                continue;
            };
            let span = tree.node(code.node).span;
            let start_of = |step: &Step| tree.node(step.code.node).span.start;
            let first = steps.partition_point(|step| start_of(step) < span.start);
            let steps = steps[first..].iter();
            let steps = steps.take_while(|step| start_of(step) < span.end);
            let is_inside = |node: NodeId| span.contains(tree.node(node).span);
            let is_open = |step: &&Step| {
                let is_stopped = step
                    .stop
                    .is_some_and(|stop| stop != code.node && is_inside(stop));
                is_inside(step.code.node) && !is_stopped
            };
            found.extend(steps.filter(is_open).map(|&step| (start.clone(), step)));
            // A function has all of its closures in it.
            if !is_owner {
                for (name, closure) in closures_named_in(project, code) {
                    if seen.insert(closure.node) && !is_inside(closure.node) {
                        let start = start.iter().copied().chain([name]);
                        todo.push_back((start.collect(), closure));
                    }
                }
            }
        }
        found
    }
}

/// The functions in an `impl`, a trait, a module or a file. For other code, that is the code itself.
fn functions_of(tree: &Tree, code: NodeId) -> Vec<NodeId> {
    let has_functions = matches!(
        tree.kind(code),
        Kind::File { .. } | Kind::Impl { .. } | Kind::Interface { .. } | Kind::Module { .. }
    );
    if !has_functions {
        return vec![code];
    }
    let is_function = |id: &NodeId| is_owner(tree.kind(*id));
    tree.inside(code).filter(is_function).collect()
}

/// The variables in some code that hold a closure or an `async` block, and that one.
fn closures_named_in(project: &Project, code: Place) -> Vec<(Place, Place)> {
    let file = project.file(code.file);
    let tree = &file.tree;
    let paths = tree.inside(code.node);
    let paths = paths.filter(|&node| matches!(tree.kind(node), Kind::Path { .. }));
    // It can be another one in each build.
    let each = paths.flat_map(|node| {
        let variables = file.names.versions_of(node);
        variables.map(move |variable| (node, file.names.created_at(variable)))
    });
    let names = each.filter_map(|(node, created)| {
        let Kind::Let { value, .. } = tree.kind(tree.node(created).parent?) else {
            return None;
        };
        // Also in `Box::new(|| ..)`.
        let mut value = (*value)?;
        while let Kind::Call { args, .. } = tree.kind(value)
            && let [only] = args[..]
        {
            value = only;
        }
        let is_closure = matches!(tree.kind(value), Kind::Closure { .. } | Kind::Async { .. });
        is_closure.then_some((
            Place { node, ..code },
            Place {
                node: value,
                ..code
            },
        ))
    });
    names.collect()
}

/// Whether other code can call this, by its name.
pub(super) fn is_owner(kind: &Kind) -> bool {
    match kind {
        Kind::Function { .. } => true,
        Kind::Other { name, .. } => *name == "macro_rules",
        _ => false,
    }
}

impl Calls {
    /// Every call in a function or macro, and every use of a macro.
    pub fn all_calls(&self, project: &Project) -> impl Iterator<Item = Place> {
        let functions = self.functions.iter();
        let calls = functions.flat_map(|function| function.places().map(|(place, _)| place));
        let macros = self.macros(project);
        let in_macros = macros.places.iter().flat_map(|&at| {
            let calls = super::calls_in(project.file(at.file), at.node).into_iter();
            calls.map(move |node| Place { node, ..at })
        });
        calls.chain(in_macros).chain(macros.uses.iter().copied())
    }

    /// Finds which functions lead to some wanted code, and how.
    pub fn leading_to(
        &self,
        project: &Project,
        wanted: impl IntoIterator<Item = Place>,
        walk: Walk,
    ) -> Leads {
        let mut around = Surroundings::new(self, project, walk, &|_| false);
        let mut leads = Leads::default();
        let mut todo = VecDeque::new();
        let is_test = |at: Place| !walk.with_tests && project.file(at.file).is_test(at.node);
        for code in wanted.into_iter().filter(|&at| !is_test(at)) {
            let tree = &project.file(code.file).tree;
            let (owner, stop) = match is_owner(tree.kind(code.node)) {
                true => (Some(code), None),
                false => match tree.node(code.node).parent {
                    Some(node) => {
                        let around = around.of(Place { node, ..code });
                        (around.owner, around.stop)
                    }
                    None => continue,
                },
            };
            if let Some(owner) = owner {
                let step = Step {
                    code,
                    then: None,
                    stop,
                };
                leads.add((owner, None), step, &mut todo);
            }
        }
        // Go backwards from the wanted code, so the shortest way comes first.
        while let Some(spot) = todo.pop_front() {
            if walk.is_stop(spot.0) {
                continue;
            }
            leads.note_missed(self, project, spot.0, walk);
            for (call, list) in self.leading_there(project, spot, walk) {
                let found = around.of(call);
                if let Some(owner) = found.owner.filter(|_| !is_test(call)) {
                    let step = Step {
                        code: call,
                        then: Some(spot),
                        stop: found.stop,
                    };
                    leads.add((owner, list), step, &mut todo);
                }
            }
        }
        leads.sort(project);
        leads
    }

    /// The calls and macros that lead to a function or macro, each with the list for the function
    /// that it is in.
    fn leading_there<'c>(
        &'c self,
        project: &'c Project,
        (to, list): Spot,
        walk: Walk<'c>,
    ) -> impl Iterator<Item = (Place, Option<usize>)> + 'c {
        let macros = self.macros(project);
        let (number, callers) = match self.numbers.get(&to) {
            Some(&number) => (Some(number), self.callers(to)),
            None => (macros.number(to), &[][..]),
        };
        let through_macros = number.map_or(&[][..], |number| macros.callers(number));
        let all = callers.iter().chain(through_macros);
        let all = all.filter(move |caller| caller.certainty >= walk.least);
        all.filter_map(move |&Caller { call, .. }| {
            let next = match list {
                Some(list) => match self.through.comes(list, call)? {
                    Comes::Here => None,
                    Comes::FromCaller => Some(list),
                },
                None => number.and_then(|number| self.through.list(call, number)),
            };
            Some((call, next))
        })
    }

    /// The shortest way to some code from each function, closure or `async` block that
    /// `is_start` accepts. It goes no further up from there. Also gives the names of functions
    /// that could have more callers.
    pub fn leading_up(
        &self,
        project: &Project,
        code: Place,
        is_start: &dyn Fn(Place) -> bool,
        walk: Walk,
    ) -> (Vec<Vec<Place>>, Vec<String>) {
        let mut around = Surroundings::new(self, project, walk, is_start);
        let mut leads = Leads::default();
        let mut ways = Vec::new();
        // Each call with its list, and with the number of the one that it leads to.
        let mut steps: Vec<(Spot, Option<usize>)> = vec![((code, None), None)];
        let mut seen = HashSet::new();
        let mut number = 0;
        while let Some(&((at, list), _)) = steps.get(number) {
            let tree = &project.file(at.file).tree;
            // Nothing says no to the code that the rule asks for.
            let from = match number == 0 && !is_owner(tree.kind(at.node)) {
                true => tree.node(at.node).parent,
                false => Some(at.node),
            };
            let found = from.map(|node| around.of(Place { node, ..at }));
            let found = found.unwrap_or_default();
            let start = found.start.map(|node| Place { node, ..at });
            if let Some(start) = start {
                if found.stop.is_none() && seen.insert((start, None)) {
                    let way =
                        std::iter::successors(steps.get(number), |(_, then)| steps.get((*then)?));
                    ways.push(way.map(|((place, _), _)| *place).collect());
                }
            } else if let Some(owner) = found.owner.filter(|_| found.stop.is_none())
                && seen.insert((owner, list))
            {
                leads.note_missed(self, project, owner, walk);
                let is_test =
                    |at: &Place| !walk.with_tests && project.file(at.file).is_test(at.node);
                let callers = self.leading_there(project, (owner, list), walk);
                let callers = callers.filter(|(call, _)| !is_test(call));
                steps.extend(callers.map(|call| (call, Some(number))));
            }
            number += 1;
        }
        (ways, leads.missed)
    }
}

impl Leads {
    fn add(&mut self, spot: Spot, step: Step, todo: &mut VecDeque<Spot>) {
        self.steps.entry(spot.0).or_default().push(step);
        if step.stop.is_none() && !self.next.contains_key(&spot) {
            self.next.insert(spot, step);
            self.first.entry(spot.0).or_insert(spot);
            todo.push_back(spot);
        }
    }

    fn note_missed(&mut self, calls: &Calls, project: &Project, function: Place, walk: Walk) {
        let name = project.name_of(function).unwrap_or_default();
        if calls.is_too_common(name, walk.least) {
            self.missed.push(name.to_owned());
        }
    }

    /// Puts the steps in the order of the code. If one call leads to several functions, the
    /// shortest way is first, and the others go.
    fn sort(&mut self, project: &Project) {
        for steps in self.steps.values_mut() {
            let span = |step: &Step| {
                let node = project.file(step.code.file).tree.node(step.code.node);
                (node.span, step.code.node)
            };
            steps.sort_by_key(span);
            steps.dedup_by_key(|step| step.code);
        }
        self.missed.sort_unstable();
        self.missed.dedup();
    }
}
