//! Follows data through the whole project.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{Kind, NodeId, Place, Project};

use crate::ask::{Function, Speed, Taint};
use crate::graph::{Action, Graph, StepId};
use crate::route::Way;
use crate::site::{Rule, Sites};
use crate::taint::{self, Constants, Hits, Known, Summary};
use crate::walk::{Analysis, walk};

/// What was found.
#[derive(Debug, Default)]
pub struct Outcome {
    /// The ways from a source to a sink, by the place of the sink.
    pub routes: Vec<Way>,
    /// Functions that are too long to look at.
    pub skipped: Vec<Place>,
    /// Functions of the project in a risky setting that nobody calls, with the
    /// setting. They may have a new name.
    pub unused: Vec<(&'static str, &'static str)>,
}

/// How many different sets of `true` and `false` a function is read for. If
/// there are more, it is read once for all of them.
const MAX_INPUTS: usize = 16;

/// How often functions that call each other are read. Real ones need three or
/// four rounds.
const MAX_ROUNDS: usize = 50;

/// Finds every way from a source to a sink.
///
/// With `is_strict`, settings that can hide something are ignored.
pub fn run(project: &Project, taint: &Taint, is_strict: bool) -> Outcome {
    let settings = match is_strict {
        true => &taint.clone().strict(),
        false => taint,
    };
    let rule = Rule::new(settings);
    let mut outcome = Outcome {
        unused: unused(project, settings),
        ..Outcome::default()
    };
    let sources = functions_with_a_source(project, &rule);
    if sources.is_empty() {
        return outcome;
    }
    let mut work = Work::new(project, &rule, &sources);
    if settings.speed == Speed::Precise {
        work.find_known_inputs();
    }
    let mut hits = work.read_all();
    outcome.skipped = work.skipped();
    hits.sort_by_key(|way| {
        let ends = [way.last(), way.first()];
        ends.map(|stop| stop.map(|stop| stop.place))
    });
    outcome.routes = hits;
    outcome
}

/// The functions with something that a rule calls a source.
fn functions_with_a_source(project: &Project, rule: &Rule) -> HashSet<Place> {
    let files: Vec<_> = project.files().collect();
    let found = files.par_iter().flat_map_iter(|&(id, file)| {
        let place = move |node| Place { file: id, node };
        let is_source = move |node: &NodeId| match file.tree.kind(*node) {
            Kind::Param { .. } => rule.is_source(project, place(*node)),
            Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Path { .. } => {
                rule.may_be_source(project, place(*node))
            }
            _ => false,
        };
        let functions = file.tree.nodes().filter(is_source).filter_map(move |node| {
            let mut around = file.tree.around(node);
            around.find(|&id| matches!(file.tree.kind(id), Kind::Function { .. }))
        });
        functions.map(place)
    });
    found.collect()
}

/// The functions in risky settings that nobody calls. Only those of the project,
/// because not everyone uses every library.
fn unused(project: &Project, taint: &Taint) -> Vec<(&'static str, &'static str)> {
    let named = taint.risky_functions();
    let mut named: Vec<(&'static str, &Function)> = named
        .filter(|(_, function)| function.name.starts_with("crate::"))
        .collect();
    let files: Vec<_> = project.files().collect();
    let is_used = |function: &Function| {
        files.par_iter().any(|&(id, file)| {
            file.tree.nodes().any(|node| {
                let call = Place { file: id, node };
                crate::site::may_be(project, call, function)
            })
        })
    };
    named.retain(|(_, function)| !is_used(function));
    let named = named.into_iter();
    named
        .map(|(setting, function)| (setting, function.name))
        .collect()
}

/// One function that has to be read.
struct Reading {
    place: Place,
    /// Functions that call each other have the same group. A function comes
    /// after all groups it calls.
    group: usize,
    /// The project's own functions that each call can go to, by number.
    targets: HashMap<NodeId, Vec<usize>>,
}

struct Work<'a> {
    project: &'a Project,
    rule: &'a Rule<'a>,
    functions: Vec<Reading>,
    /// Groups that do not need each other, from the bottom up.
    levels: Vec<Vec<Vec<usize>>>,
    /// For each function, the known inputs it is read for. The first set is
    /// always empty.
    inputs: Vec<BTreeSet<Known>>,
    summaries: Vec<BTreeMap<Known, Summary>>,
}

impl<'a> Work<'a> {
    /// Collects the functions that matter. Those are the ones that can get
    /// untrusted data from something they call, and everything they call.
    fn new(project: &'a Project, rule: &'a Rule<'a>, sources: &HashSet<Place>) -> Self {
        let calls = project.calls();
        let order = calls.in_order();
        let mut gets_data: HashSet<Place> = sources.clone();
        // A function comes after those it calls, unless they call each other.
        for group in &order {
            let mut targets = group.iter().flat_map(|&place| calls.targets_of(place));
            let is_one = group.iter().any(|place| sources.contains(place))
                || targets.any(|(_, to)| to.iter().any(|to| gets_data.contains(to)));
            if is_one {
                gets_data.extend(group);
            }
        }
        let mut needed = gets_data;
        for group in order.iter().rev() {
            if group.iter().any(|place| needed.contains(place)) {
                needed.extend(group);
                let targets = group.iter().flat_map(|&place| calls.targets_of(place));
                needed.extend(targets.flat_map(|(_, to)| to));
            }
        }

        let groups = order.into_iter().filter(|group| needed.contains(&group[0]));
        let groups: Vec<Vec<Place>> = groups.collect();
        let places = groups.iter().flatten();
        let numbers: HashMap<Place, usize> = places.zip(0..).map(|(&p, n)| (p, n)).collect();
        let mut functions = Vec::new();
        let mut levels: Vec<Vec<Vec<usize>>> = Vec::new();
        let mut level_of: Vec<usize> = Vec::new();
        for (number, group) in groups.iter().enumerate() {
            let mut level = 0;
            for &place in group {
                let targets = calls.targets_of(place).map(|(node, to)| {
                    let to = to.iter().filter_map(|to| numbers.get(to).copied());
                    (node, to.collect::<Vec<usize>>())
                });
                let targets: HashMap<NodeId, Vec<usize>> = targets.collect();
                for to in targets.values().flatten() {
                    if let Some(below) = functions.get(*to).map(|f: &Reading| f.group)
                        && below != number
                    {
                        level = level.max(level_of[below] + 1);
                    }
                }
                functions.push(Reading {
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
            rule,
            functions,
            levels,
            inputs: vec![BTreeSet::from([Known::new()]); count],
            summaries: vec![BTreeMap::new(); count],
        }
    }

    fn graph(&self, number: usize) -> Option<Graph> {
        let place = self.functions[number].place;
        Graph::of(self.project.file(place.file), place.node)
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
                    self.inputs[number] = BTreeSet::from([Known::new()]);
                }
            }
            let found = functions.par_iter().flat_map_iter(|&number| {
                let reading = &self.functions[number];
                let graph = self.graph(number);
                let mut found = Vec::new();
                for graph in graph.iter() {
                    let sites = Sites::new(
                        self.project,
                        self.rule,
                        graph,
                        reading.place.file,
                        &reading.targets,
                    );
                    for inputs in &self.inputs[number] {
                        let mut finder = InputFinder {
                            sites: &sites,
                            inputs,
                            found: &mut found,
                        };
                        walk(graph, &mut finder);
                    }
                }
                let group = reading.group;
                found.retain(|&(to, _): &(usize, Known)| self.functions[to].group != group);
                found
            });
            for (to, inputs) in found.collect::<Vec<_>>() {
                self.inputs[to].insert(inputs);
            }
        }
    }

    /// Reads every function, from the bottom up. Gives the ways to a sink.
    fn read_all(&mut self) -> Vec<Way> {
        let mut hits = Vec::new();
        for level in std::mem::take(&mut self.levels) {
            let read = level.par_iter().map(|group| self.read_group(group));
            for (group, read) in level.iter().zip(read.collect::<Vec<_>>()) {
                for (&number, (summaries, found)) in group.iter().zip(read) {
                    self.summaries[number] = summaries;
                    hits.extend(found.into_values());
                }
            }
        }
        hits
    }

    /// Reads functions that call each other, until nothing new turns up.
    fn read_group(&self, group: &[usize]) -> Vec<(BTreeMap<Known, Summary>, Hits)> {
        let graphs: Vec<Option<Graph>> = group.iter().map(|&number| self.graph(number)).collect();
        let is_alone = {
            let first = &self.functions[group[0]];
            let mut targets = first.targets.values().flatten();
            group.len() == 1 && targets.all(|&to| to != group[0])
        };
        let mut known: Vec<(BTreeMap<Known, Summary>, Hits)> =
            vec![Default::default(); group.len()];
        for _ in 0..MAX_ROUNDS {
            let mut is_new = false;
            for (index, &number) in group.iter().enumerate() {
                let Some(graph) = &graphs[index] else {
                    continue;
                };
                let read = self.read(number, graph, group, &known);
                let is_like = |(a, b): (&Summary, &Summary)| a.is_like(b);
                let old = &known[index].0;
                is_new |=
                    old.len() != read.0.len() || !old.values().zip(read.0.values()).all(is_like);
                known[index] = read;
            }
            if is_alone || !is_new {
                break;
            }
        }
        known
    }

    /// Reads one function. `known` is what we have so far about its group.
    fn read(
        &self,
        number: usize,
        graph: &Graph,
        group: &[usize],
        known: &[(BTreeMap<Known, Summary>, Hits)],
    ) -> (BTreeMap<Known, Summary>, Hits) {
        let reading = &self.functions[number];
        let nothing = Known::new();
        let lookup = |number: usize, inputs: &Known| {
            let member = group.iter().position(|&member| member == number);
            let summaries = match member {
                Some(index) => &known[index].0,
                None => &self.summaries[number],
            };
            summaries.get(inputs).or_else(|| summaries.get(&nothing))
        };
        let sites = Sites::new(
            self.project,
            self.rule,
            graph,
            reading.place.file,
            &reading.targets,
        );
        let mut summaries = BTreeMap::new();
        let mut hits = Hits::new();
        for inputs in &self.inputs[number] {
            if let Some((summary, found)) = taint::run(&sites, inputs, &lookup) {
                summaries.insert(inputs.clone(), summary);
                // The first set covers all others.
                if inputs.is_empty() {
                    hits = found;
                }
            }
        }
        (summaries, hits)
    }

    fn skipped(&self) -> Vec<Place> {
        let functions = self.functions.iter().zip(&self.summaries);
        let skipped = functions.filter(|(_, summaries)| summaries.is_empty());
        let mut places: Vec<Place> = skipped.map(|(function, _)| function.place).collect();
        places.sort();
        places
    }
}

/// Looks for calls with a fixed `true` or `false`.
struct InputFinder<'a> {
    sites: &'a Sites<'a>,
    inputs: &'a Known,
    found: &'a mut Vec<(usize, Known)>,
}

impl Analysis for InputFinder<'_> {
    type Fact = Constants;

    fn at_start(&mut self) -> Constants {
        Constants::default()
    }

    fn step(&mut self, fact: &mut Constants, step: StepId) {
        let step = self.sites.graph.step(step);
        if let Action::Call(call) = &step.action
            && let Some(targets) = self.sites.targets.get(&step.node)
        {
            let inputs = fact.inputs(self.sites, call);
            if !inputs.is_empty() {
                let found = targets.iter().map(|&to| (to, inputs.clone()));
                self.found.extend(found);
            }
        }
        fact.step(self.sites, &step.action, self.inputs);
    }

    fn join(&mut self, into: &mut Constants, other: Constants) -> bool {
        into.join(&other)
    }

    fn branch(&mut self, fact: &mut Constants, test: &crate::graph::Test) -> bool {
        fact.branch(self.sites, test)
    }
}
