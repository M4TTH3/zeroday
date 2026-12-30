//! What is around some code: the function that it is in, and what keeps it from running there.

use std::collections::{HashMap, HashSet};

use super::leads::{Walk, is_owner};
use super::{Calls, Certainty};
use crate::{Kind, NodeId, Order, Place, Project, VariableId};

/// What is around some code, up to its function. The code itself counts too.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Around {
    /// The function or `macro_rules` that it is in.
    pub owner: Option<Place>,
    /// The closest code that a rule does not want to look into.
    pub stop: Option<NodeId>,
    /// The closest function, closure or `async` block that is a start. Then `stop` is only for
    /// what is inside of that.
    pub start: Option<NodeId>,
}

/// Looks up what is around code, once for each node.
pub(super) struct Surroundings<'c> {
    calls: &'c Calls,
    project: &'c Project,
    walk: Walk<'c>,
    is_start: &'c dyn Fn(Place) -> bool,
    known: HashMap<Place, Around>,
    /// Whether what is in a variable or an input only runs somewhere else, by where that is
    /// created. See [`Self::is_given_away`].
    runs_elsewhere: HashMap<Place, bool>,
    /// Where each variable of a function is used.
    uses: HashMap<Place, HashMap<VariableId, Vec<NodeId>>>,
}

impl<'c> Surroundings<'c> {
    pub fn new(
        calls: &'c Calls,
        project: &'c Project,
        walk: Walk<'c>,
        is_start: &'c dyn Fn(Place) -> bool,
    ) -> Self {
        Surroundings {
            calls,
            project,
            walk,
            is_start,
            known: HashMap::new(),
            runs_elsewhere: HashMap::new(),
            uses: HashMap::new(),
        }
    }

    pub fn of(&mut self, at: Place) -> Around {
        let tree = &self.project.file(at.file).tree;
        let mut path = Vec::new();
        let mut found = Around::default();
        for node in std::iter::once(at.node).chain(tree.around(at.node)) {
            let place = Place { node, ..at };
            if let Some(&known) = self.known.get(&place) {
                found = known;
                break;
            }
            path.push(place);
            if is_owner(tree.kind(node)) {
                break;
            }
        }
        for place in path.into_iter().rev() {
            let kind = tree.kind(place.node);
            if is_owner(kind) {
                found.owner = Some(place);
            }
            if Order::is_root(kind) && (self.is_start)(place) {
                found.start = Some(place.node);
                found.stop = None;
            } else if self.walk.is_stop(place) || self.is_given_away(place) {
                found.stop = Some(place.node);
            }
            self.known.insert(place, found);
        }
        found
    }

    /// Whether some code is a closure or a function that only runs in code which a rule does not
    /// look into. For a rule that stops at `spawn_blocking`, that is the closure in
    /// `let work = || save(); spawn_blocking(work)`, and also the one in `run(|| save())` with a
    /// `fn run(work: Work) { spawn_blocking(work) }`.
    fn is_given_away(&mut self, code: Place) -> bool {
        if self.walk.stop.is_none() {
            return false;
        }
        let Some(variable) = self.variable_with(code) else {
            return false;
        };
        if let Some(&known) = self.runs_elsewhere.get(&variable) {
            return known;
        }
        let mut seen = HashSet::from([variable]);
        let mut todo = vec![variable];
        let mut runs_here = false;
        while let Some(variable) = todo.pop() {
            match self.given_on(variable) {
                Some(others) => todo.extend(others.into_iter().filter(|&to| seen.insert(to))),
                None => {
                    runs_here = true;
                    break;
                }
            }
        }
        self.runs_elsewhere.insert(variable, !runs_here);
        !runs_here
    }

    /// Where the variable is created that gets a closure, a future or the name of a function.
    /// For something that a function of the project gets, that is its input.
    fn variable_with(&self, code: Place) -> Option<Place> {
        let tree = &self.project.file(code.file).tree;
        if !matches!(
            tree.kind(code.node),
            Kind::Closure { .. } | Kind::Async { .. } | Kind::Path { .. }
        ) {
            return None;
        }
        let mut value = code.node;
        for node in tree.around(code.node) {
            match tree.kind(node) {
                Kind::Let {
                    pattern,
                    value: Some(given),
                    ..
                } if *given == value => {
                    let is_one = matches!(tree.kind(*pattern), Kind::Binding { .. });
                    return is_one.then_some(Place {
                        node: *pattern,
                        ..code
                    });
                }
                Kind::Call { args, .. } | Kind::MethodCall { args, .. }
                    if args.contains(&value) =>
                {
                    let call = Place { node, ..code };
                    if let Some(input) = self.input_for(call, value) {
                        return Some(input);
                    }
                    // `Box::new(|| ..)` is still the same closure.
                    let name = tree.kind(tree.name_node(node)).name()?;
                    if !matches!(tree.text(name), "new" | "pin" | "Some") {
                        return None;
                    }
                    value = node;
                }
                _ => return None,
            }
        }
        None
    }

    /// The input of a function of the project that an argument becomes.
    fn input_for(&self, call: Place, arg: NodeId) -> Option<Place> {
        let targets = self.calls.targets_of_call(self.project, call);
        let [function] = targets.functions[..] else {
            return None;
        };
        if targets.certainty < Certainty::Sure {
            return None;
        }
        let pairs = self.project.inputs_of_call(call, function);
        let (input, _) = pairs.into_iter().find(|&(_, given)| given == arg)?;
        match self.project.file(function.file).tree.kind(input) {
            Kind::Param { pattern, .. } => Some(Place {
                node: *pattern,
                ..function
            }),
            _ => None,
        }
    }

    /// The other variables that get what is in this one. `None` if it can run right there.
    fn given_on(&mut self, created: Place) -> Option<Vec<Place>> {
        let file = self.project.file(created.file);
        let tree = &file.tree;
        let variable = file.names.variable(created.node)?;
        let function = tree.item_around(created.node);
        let place = Place {
            node: function,
            ..created
        };
        let all = self.uses.entry(place).or_insert_with(|| {
            let mut all: HashMap<VariableId, Vec<NodeId>> = HashMap::new();
            for node in tree.inside(function) {
                if let Kind::Path { .. } = tree.kind(node)
                    && let Some(variable) = file.names.variable(node)
                {
                    all.entry(variable).or_default().push(node);
                }
            }
            all
        });
        let uses = all.get(&variable)?.clone();
        let mut others = Vec::new();
        for node in uses {
            let around = tree.around(node).take_while(|&id| id != function);
            let around = std::iter::once(node).chain(around);
            let around: Vec<Place> = around.map(|node| Place { node, ..created }).collect();
            if !around.iter().any(|&place| self.walk.is_stop(place)) {
                others.push(around.iter().find_map(|&place| self.variable_with(place))?);
            }
        }
        Some(others)
    }
}
