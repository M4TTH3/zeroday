//! Which function calls which.
//!
//! Only calls we are sure about are followed, such as `f()`, `Type::f()` and
//! `self.f()`. For `other.f()` we often do not know the type. Guessing by name
//! would be worse, because a `clone` often calls `clone` on something inside.

use std::collections::{HashMap, VecDeque};

use crate::project::{File, FileId, Place};
use crate::{Kind, NodeId};

/// One call in a function.
#[derive(Clone, Debug)]
struct Call {
    node: NodeId,
    /// The project's own functions this can be.
    targets: Vec<usize>,
}

/// One function of the project.
#[derive(Debug)]
struct Function {
    place: Place,
    calls: Vec<Call>,
}

/// The map of all calls between the project's functions.
#[derive(Debug, Default)]
pub struct Calls {
    functions: Vec<Function>,
    numbers: HashMap<Place, usize>,
}

impl Calls {
    pub(crate) fn of(files: &[File], definitions: &HashMap<String, Vec<Place>>) -> Self {
        let mut calls = Calls::default();
        for (file, number) in files.iter().zip(0..) {
            for definition in file.names.definitions() {
                let place = Place {
                    file: FileId::new(number),
                    node: definition.node,
                };
                if let Kind::Function { body: Some(_), .. } = file.tree.kind(definition.node) {
                    calls.numbers.insert(place, calls.functions.len());
                    calls.functions.push(Function {
                        place,
                        calls: Vec::new(),
                    });
                }
            }
        }
        for index in 0..calls.functions.len() {
            let place = calls.functions[index].place;
            let file = &files[place.file.index()];
            let found = calls_in(file, place.node)
                .into_iter()
                .map(|node| {
                    let names = file.names.globals(called_name(file, node));
                    let targets = names
                        .iter()
                        .flat_map(|name| calls.targets(files, definitions, name))
                        .collect();
                    Call { node, targets }
                })
                .collect();
            calls.functions[index].calls = found;
        }
        calls
    }

    /// The functions a name can be. If a type has several methods with that name
    /// from different traits, we cannot tell which one it is.
    fn targets(
        &self,
        files: &[File],
        definitions: &HashMap<String, Vec<Place>>,
        name: &str,
    ) -> Vec<usize> {
        let places = definitions.get(name).map_or(&[][..], Vec::as_slice);
        let trait_of = |place: &Place| {
            let tree = &files[place.file.index()].tree;
            let parent = tree.node(place.node).parent?;
            match tree.kind(parent) {
                Kind::Impl {
                    interface: Some(interface),
                    ..
                } => Some(tree.text(tree.node(*interface).span)),
                _ => None,
            }
        };
        let mut traits = places.iter().map(trait_of);
        let first = traits.next();
        if traits.any(|other| Some(other) != first) {
            return Vec::new();
        }
        let numbers = places.iter().filter_map(|place| self.numbers.get(place));
        numbers.copied().collect()
    }

    /// Circles of functions that call each other. Each group of functions that
    /// can reach one another gives one circle, as the calls that make it.
    pub fn loops(&self) -> Vec<Vec<Place>> {
        let mut circles = Vec::new();
        let mut done = vec![false; self.functions.len()];
        let groups = self.groups();
        for start in 0..self.functions.len() {
            if std::mem::replace(&mut done[start], true) {
                continue;
            }
            let in_group = |other: usize| groups[other] == groups[start];
            let circle = self.route(start, in_group, |_, targets| targets.contains(&start));
            if let Some(circle) = circle {
                for other in (start..done.len()).filter(|&other| in_group(other)) {
                    done[other] = true;
                }
                circles.push(circle);
            }
        }
        circles
    }

    /// The calls that lead from a function to a wanted call, including that one.
    pub fn find(&self, from: Place, mut wanted: impl FnMut(Place) -> bool) -> Option<Vec<Place>> {
        let start = *self.numbers.get(&from)?;
        self.route(start, |_| true, |call, _| wanted(call))
    }

    /// The shortest list of calls from `start` to a wanted one. `follow` says
    /// which functions may be on the way.
    fn route(
        &self,
        start: usize,
        follow: impl Fn(usize) -> bool,
        mut wanted: impl FnMut(Place, &[usize]) -> bool,
    ) -> Option<Vec<Place>> {
        // For each function, who called it first and from where.
        let mut callers: HashMap<usize, (usize, Place)> = HashMap::new();
        let mut todo = VecDeque::from([start]);
        while let Some(function) = todo.pop_front() {
            for call in &self.functions[function].calls {
                let place = Place {
                    file: self.functions[function].place.file,
                    node: call.node,
                };
                if wanted(place, &call.targets) {
                    let back = std::iter::successors(callers.get(&function), |(caller, _)| {
                        callers.get(caller)
                    });
                    let mut route: Vec<Place> = back.map(|&(_, place)| place).collect();
                    route.reverse();
                    route.push(place);
                    return Some(route);
                }
                for &target in &call.targets {
                    if target != start && follow(target) && !callers.contains_key(&target) {
                        callers.insert(target, (function, place));
                        todo.push_back(target);
                    }
                }
            }
        }
        None
    }

    /// Gives every function a group number. Functions that can reach each other
    /// get the same one. This is Tarjan's algorithm, without calling itself.
    fn groups(&self) -> Vec<usize> {
        const NONE: usize = usize::MAX;
        let count = self.functions.len();
        let targets: Vec<Vec<usize>> = self
            .functions
            .iter()
            .map(|f| f.calls.iter().flat_map(|c| c.targets.clone()).collect())
            .collect();
        let mut order = vec![NONE; count];
        let mut lowest = vec![0; count];
        let mut group = vec![NONE; count];
        let mut open = Vec::new();
        let mut next = 0;
        for root in 0..count {
            let mut work = vec![(root, 0)];
            while let Some((function, step)) = work.pop() {
                if step == 0 {
                    if order[function] != NONE {
                        continue;
                    }
                    (order[function], lowest[function]) = (next, next);
                    next += 1;
                    open.push(function);
                }
                if step > 0 {
                    let child = targets[function][step - 1];
                    if group[child] == NONE {
                        lowest[function] = lowest[function].min(lowest[child]);
                    }
                }
                if let Some(&child) = targets[function].get(step) {
                    work.push((function, step + 1));
                    if order[child] == NONE {
                        work.push((child, 0));
                    }
                } else if lowest[function] == order[function] {
                    while let Some(member) = open.pop() {
                        group[member] = function;
                        if member == function {
                            break;
                        }
                    }
                }
            }
        }
        group
    }
}

/// The calls in a function, without those in functions defined inside it.
fn calls_in(file: &File, function: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut todo = vec![function];
    while let Some(id) = todo.pop() {
        match file.tree.kind(id) {
            Kind::Function { .. } if id != function => continue,
            Kind::Call { .. } | Kind::MethodCall { .. } => found.push(id),
            _ => {}
        }
        file.tree.each_child(id, &mut |child| todo.push(child));
    }
    found.sort_by_key(|&id| file.tree.node(id).span);
    found
}

/// The node that holds the name of what is called.
pub(crate) fn called_name(file: &File, call: NodeId) -> NodeId {
    match file.tree.kind(call) {
        Kind::Call { callee, .. } => *callee,
        _ => call,
    }
}
