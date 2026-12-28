//! Which function calls which.
//!
//! Only calls we are sure about are followed. For `other.f()` that means the
//! type of `other` is written down. Guessing by name would be worse, because a
//! `clone` often calls `clone` on something inside.
//!
//! A function that is passed on, as in `list.map(f)`, counts as called.

use std::collections::{HashMap, VecDeque};

use rayon::prelude::*;

use crate::project::{File, Place, Project};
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

impl Function {
    /// Where its calls are, and the functions each one can go to.
    fn places(&self) -> impl Iterator<Item = (Place, &[usize])> {
        self.calls.iter().map(|call| {
            let place = Place {
                node: call.node,
                ..self.place
            };
            (place, &call.targets[..])
        })
    }
}

/// The ways to some wanted calls.
#[derive(Debug)]
pub struct Leads {
    starts: HashMap<Place, usize>,
    next: HashMap<usize, Lead>,
}

/// The next step on the way to a wanted call.
#[derive(Debug)]
struct Lead {
    call: Place,
    /// The function it goes to. `None` if the call itself is wanted.
    then: Option<usize>,
}

impl Leads {
    /// Whether a function leads to a wanted call.
    pub fn has(&self, function: Place) -> bool {
        self.starts.contains_key(&function)
    }

    /// The calls that lead from a function to the wanted one.
    pub fn route(&self, function: Place) -> Option<Vec<Place>> {
        let first = self.next.get(self.starts.get(&function)?);
        let steps = std::iter::successors(first, |lead| self.next.get(&lead.then?));
        Some(steps.map(|lead| lead.call).collect())
    }
}

/// The map of all calls between the project's functions.
#[derive(Debug, Default)]
pub struct Calls {
    functions: Vec<Function>,
    numbers: HashMap<Place, usize>,
    /// The traits each type has.
    traits: HashMap<String, Vec<String>>,
}

impl Calls {
    pub(crate) fn of(project: &Project) -> Self {
        let mut calls = Calls::default();
        for (id, file) in project.files() {
            for &node in file.names.impls() {
                if let Kind::Impl {
                    target,
                    interface: Some(interface),
                    ..
                } = file.tree.kind(node)
                {
                    let interfaces = file.names.globals(*interface);
                    for ty in file.names.globals(*target) {
                        let traits = calls.traits.entry(ty.clone()).or_default();
                        traits.extend_from_slice(interfaces);
                    }
                }
            }
            for &node in file.names.definitions() {
                let place = Place { file: id, node };
                if let Kind::Function { body: Some(_), .. } = file.tree.kind(node) {
                    calls.numbers.insert(place, calls.functions.len());
                    calls.functions.push(Function {
                        place,
                        calls: Vec::new(),
                    });
                }
            }
        }
        let functions = calls.functions.par_iter();
        let found: Vec<Vec<Call>> = functions
            .map(|function| {
                let file = project.file(function.place.file);
                let nodes = calls_in(file, function.place.node).into_iter();
                let call = |node| Call {
                    node,
                    targets: calls.targets(
                        project,
                        Place {
                            node,
                            ..function.place
                        },
                    ),
                };
                nodes.map(call).collect()
            })
            .collect();
        for (function, found) in calls.functions.iter_mut().zip(found) {
            function.calls = found;
        }
        calls
    }

    /// The functions a call can go to.
    fn targets(&self, project: &Project, call: Place) -> Vec<usize> {
        let file = project.file(call.file);
        let names = match file.tree.kind(call.node) {
            Kind::Call { callee, .. } => file.names.globals(*callee).to_vec(),
            Kind::MethodCall { .. } => project.method_names(call),
            _ => file.names.globals(call.node).to_vec(),
        };
        // A type hides what it points to, so the first name that fits is it.
        let of_method = matches!(file.tree.kind(call.node), Kind::MethodCall { .. });
        let mut targets = names.iter().map(|name| self.named(project, name));
        match of_method {
            true => targets.find(|found| !found.is_empty()).unwrap_or_default(),
            false => targets.flatten().collect(),
        }
    }

    /// Where the functions are that a call can go to. Only the project's own.
    pub fn definitions(&self, project: &Project, call: Place) -> Vec<Place> {
        let targets = self.targets(project, call).into_iter();
        targets.map(|number| self.functions[number].place).collect()
    }

    /// The functions a name can be. A method that a type does not have itself
    /// can be in one of its traits.
    fn named(&self, project: &Project, name: &str) -> Vec<usize> {
        if !project.defined(name).is_empty() {
            return self.with_name(project, name);
        }
        let Some((owner, method)) = name.rsplit_once("::") else {
            return Vec::new();
        };
        let traits = self.traits.get(owner).into_iter().flatten();
        let mut found = traits.map(|name| self.with_name(project, &format!("{name}::{method}")));
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// The functions with exactly this name. A type can have several methods
    /// with one name, such as `from` for `From<A>` and `From<B>`. Then we cannot
    /// tell which one it is.
    fn with_name(&self, project: &Project, name: &str) -> Vec<usize> {
        /// With `#[cfg]` there can be a few versions of a function.
        const MAX_VERSIONS: usize = 16;

        let places = project.defined(name);
        if places.len() > MAX_VERSIONS {
            return Vec::new();
        }
        let owner = |place: &Place| {
            let tree = &project.file(place.file).tree;
            let parent = tree.node(place.node).parent?;
            let text = |id: NodeId| tree.signature(tree.node(id).span);
            match tree.kind(parent) {
                Kind::Impl {
                    target, interface, ..
                } => Some((text(*target), interface.map(text))),
                _ => None,
            }
        };
        if places.len() > 1 {
            let mut owners = places.iter().map(owner);
            let first = owners.next();
            if owners.any(|other| Some(other) != first) {
                return Vec::new();
            }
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
            let circle = self.circle(start, in_group);
            if let Some(circle) = circle {
                for other in (start..done.len()).filter(|&other| in_group(other)) {
                    done[other] = true;
                }
                circles.push(circle);
            }
        }
        circles
    }

    /// Finds which functions lead to a wanted call, and how.
    pub fn leading_to(&self, wanted: impl Fn(Place) -> bool) -> Leads {
        // Not in parallel, because rules wait for this. A waiting thread could
        // get a part of this work and wait for itself.
        let functions = self.functions.iter();
        let direct: Vec<Option<Place>> = functions
            .map(|function| {
                let mut places = function.places().map(|(place, _)| place);
                places.find(|&place| wanted(place))
            })
            .collect();
        let mut callers: Vec<Vec<(usize, Place)>> = vec![Vec::new(); self.functions.len()];
        for (number, function) in self.functions.iter().enumerate() {
            for (place, targets) in function.places() {
                for &target in targets {
                    callers[target].push((number, place));
                }
            }
        }
        // Go backwards from the wanted calls, so the shortest way comes first.
        let mut next: HashMap<usize, Lead> = HashMap::new();
        let mut todo = VecDeque::new();
        for (number, place) in direct.into_iter().enumerate() {
            if let Some(call) = place {
                next.insert(number, Lead { call, then: None });
                todo.push_back(number);
            }
        }
        while let Some(function) = todo.pop_front() {
            for &(caller, call) in &callers[function] {
                next.entry(caller).or_insert_with(|| {
                    todo.push_back(caller);
                    Lead {
                        call,
                        then: Some(function),
                    }
                });
            }
        }
        let numbers = self.numbers.iter();
        let starts = numbers.filter(|(_, number)| next.contains_key(number));
        Leads {
            starts: starts.map(|(&place, &number)| (place, number)).collect(),
            next,
        }
    }

    /// The shortest circle of calls through `start`. `follow` says which
    /// functions may be on the way.
    fn circle(&self, start: usize, follow: impl Fn(usize) -> bool) -> Option<Vec<Place>> {
        // For each function, who called it first and from where.
        let mut callers: HashMap<usize, (usize, Place)> = HashMap::new();
        let mut todo = VecDeque::from([start]);
        while let Some(function) = todo.pop_front() {
            for (place, targets) in self.functions[function].places() {
                if targets.contains(&start) {
                    let back = std::iter::successors(callers.get(&function), |(caller, _)| {
                        callers.get(caller)
                    });
                    let mut route: Vec<Place> = back.map(|&(_, place)| place).collect();
                    route.reverse();
                    route.push(place);
                    return Some(route);
                }
                for &target in targets {
                    if follow(target) && !callers.contains_key(&target) {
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
    let tree = &file.tree;
    let mut found = Vec::new();
    let mut todo = vec![function];
    while let Some(id) = todo.pop() {
        // The name in a call, a macro or a pattern is not a function that is
        // passed on.
        let name = match tree.kind(id) {
            Kind::Function { .. } if id != function => continue,
            Kind::Call { callee, .. } => {
                found.push(id);
                Some(*callee)
            }
            Kind::MethodCall { .. } => {
                found.push(id);
                None
            }
            Kind::Path { .. } if is_function_name(file, id) => {
                found.push(id);
                None
            }
            Kind::Macro { path, .. } | Kind::Attribute { path, .. } => Some(*path),
            Kind::Pattern { path, .. } => *path,
            _ => None,
        };
        let is_path = |id: NodeId| matches!(tree.kind(id), Kind::Path { .. });
        tree.each_child(id, &mut |child| {
            if name != Some(child) || !is_path(child) {
                todo.push(child);
            }
        });
    }
    found.sort_by_key(|&id| tree.node(id).span);
    found
}

/// Whether a name looks like a function. Types and constants start with a
/// capital.
fn is_function_name(file: &File, id: NodeId) -> bool {
    let name = file.tree.kind(id).name().map(|name| file.tree.text(name));
    let is_small =
        name.is_some_and(|name| name.starts_with(|c: char| c.is_lowercase() || c == '_'));
    is_small && !file.names.globals(id).is_empty()
}
