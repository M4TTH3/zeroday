//! Which function calls which.
//!
//! Rules only get the calls we are sure about. For `other.f()` that means the
//! type of `other` is written down. Guessing by name would be worse, because a
//! `clone` often calls `clone` on something inside. Following data needs the
//! unsure ones too, and [`Calls::targets_of`] can give every method with the name.
//!
//! A function that is passed on, as in `list.map(f)`, counts as called.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use rayon::prelude::*;

use crate::project::{File, Place, Project};
use crate::{Kind, NodeId};

/// One call in a function.
#[derive(Clone, Debug)]
struct Call {
    node: NodeId,
    found: Found,
    /// For a method of an unknown type, where [`Calls::same_name`] has all with
    /// its name.
    same_name: Option<usize>,
    /// Whether there are too many of those to list.
    is_too_common: bool,
}

/// How many functions one call can go to. Real calls have a few at most.
const MAX_TARGETS: usize = 16;

/// The project's own functions that a call can go to.
#[derive(Clone, Debug, Default)]
struct Found {
    functions: Vec<usize>,
    /// Whether we could not tell which one it is.
    is_unsure: bool,
    /// Whether there are more.
    is_cut: bool,
}

impl Found {
    /// The functions, if it is sure that the call goes to one of them.
    fn sure(&self) -> &[usize] {
        match self.is_unsure {
            true => &[],
            false => &self.functions,
        }
    }

    fn add(&mut self, other: Found) {
        self.functions.extend(other.functions);
        self.functions.sort_unstable();
        self.functions.dedup();
        self.is_cut |= other.is_cut || self.functions.len() > MAX_TARGETS;
        self.is_unsure |= other.is_unsure || self.is_cut;
        self.functions.truncate(MAX_TARGETS);
    }

    fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }
}

/// A call, and the project's own functions it can go to.
#[derive(Clone, Debug)]
pub struct Targets {
    /// The call.
    pub node: NodeId,
    /// The functions. Often there is one, but `X::from(a)` can go to several.
    pub functions: Vec<Place>,
    /// Whether some are left out, because there are far too many.
    pub is_cut: bool,
}

/// One function of the project.
#[derive(Debug)]
struct Function {
    place: Place,
    calls: Vec<Call>,
}

impl Function {
    /// Where its calls are, and the functions each one goes to for sure.
    fn places(&self) -> impl Iterator<Item = (Place, &[usize])> {
        self.calls.iter().map(|call| {
            let place = Place {
                node: call.node,
                ..self.place
            };
            (place, call.found.sure())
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
    /// The calls that lead from a function to the wanted one.
    pub fn route(&self, function: Place) -> Option<Vec<Place>> {
        let first = self.next.get(self.starts.get(&function)?);
        let steps = std::iter::successors(first, |lead| self.next.get(&lead.then?));
        Some(steps.map(|lead| lead.call).collect())
    }
}

/// Whether a method is one that the project adds to types of others, as in
/// `impl Users for PgPool`. A trait can have its code too.
fn is_added(project: &Project, file: &File, method: NodeId) -> bool {
    file.tree.around(method).any(|id| match file.tree.kind(id) {
        Kind::Impl { target, .. } => {
            let mut names = file.names.globals(*target).iter();
            !names.any(|name| project.is_own(name))
        }
        Kind::Interface { .. } => true,
        _ => false,
    })
}

/// Whether nobody says where the type of a method comes from. A macro may have
/// made it, or it is from a `use web::*`.
fn is_of_nobody(method: &str) -> bool {
    let Some((ty, _)) = method.rsplit_once("::") else {
        return false;
    };
    let is_std = matches!(
        ty,
        "BTreeMap"
            | "BTreeSet"
            | "Box"
            | "HashMap"
            | "HashSet"
            | "Option"
            | "Result"
            | "String"
            | "Vec"
    );
    ty.starts_with(char::is_uppercase) && !ty.contains("::") && !is_std
}

/// Whether a method is in something like `impl<T: Read> ReadMore for T`.
fn is_for_any_type(file: &File, method: NodeId) -> bool {
    file.tree.around(method).any(|id| match file.tree.kind(id) {
        Kind::Impl { target, .. } => {
            let target = file.tree.text(file.tree.node(*target).span);
            let mut generics = file.tree.generics(id).iter();
            generics.any(|&name| file.tree.text(name) == target)
        }
        _ => false,
    })
}

/// The map of all calls between the project's functions.
#[derive(Debug, Default)]
pub struct Calls {
    functions: Vec<Function>,
    numbers: HashMap<Place, usize>,
    /// The traits each type has.
    traits: HashMap<String, Vec<String>>,
    /// The types that have each trait.
    types: HashMap<String, Vec<String>>,
    /// The methods with the same name, for all names that are not too common.
    same_name: Vec<Vec<usize>>,
    /// The names of the methods that the project adds to types of others.
    added: HashSet<String>,
}

impl Calls {
    /// Whether the project adds a method with this name to a type that is not its
    /// own.
    pub fn is_added(&self, method: &str) -> bool {
        self.added.contains(method)
    }

    pub(crate) fn of(project: &Project) -> Self {
        let mut calls = Calls::default();
        let mut methods: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        // Methods from something like `impl<T: Read> ReadMore for T`.
        let mut of_any_type: HashSet<&str> = HashSet::new();
        for (id, file) in project.files() {
            for &node in file.names.impls() {
                if let Kind::Impl {
                    target,
                    interface: Some(interface),
                    ..
                } = file.tree.kind(node)
                {
                    let interfaces = file.names.globals(*interface);
                    let targets = file.names.globals(*target);
                    for ty in targets {
                        let traits = calls.traits.entry(ty.clone()).or_default();
                        traits.extend_from_slice(interfaces);
                    }
                    for interface in interfaces {
                        let types = calls.types.entry(interface.clone()).or_default();
                        types.extend_from_slice(targets);
                    }
                }
            }
            for &node in file.names.definitions() {
                let place = Place { file: id, node };
                if let Kind::Function {
                    body: Some(_),
                    params,
                    name,
                    ..
                } = file.tree.kind(node)
                {
                    let number = calls.functions.len();
                    calls.numbers.insert(place, number);
                    calls.functions.push(Function {
                        place,
                        calls: Vec::new(),
                    });
                    let is_self = |&first: &NodeId| match file.tree.kind(first) {
                        Kind::Param { pattern, .. } => file.tree.is_self_name(*pattern),
                        _ => false,
                    };
                    if params.first().is_some_and(is_self) {
                        let name = file.tree.text(*name);
                        methods.entry(name).or_default().push(number);
                        if is_for_any_type(file, node) {
                            of_any_type.insert(name);
                        }
                        if is_added(project, file, node) {
                            calls.added.insert(name.to_owned());
                        }
                    }
                }
            }
        }
        let common = methods.extract_if(.., |_, same| same.len() > MAX_TARGETS);
        let too_common: HashSet<&str> = common.map(|(name, _)| name).collect();
        let (names, same_name): (Vec<&str>, Vec<_>) = methods.into_iter().unzip();
        calls.same_name = same_name;
        let names: HashMap<&str, usize> = names.into_iter().zip(0..).collect();
        let functions = calls.functions.par_iter();
        let found: Vec<Vec<Call>> = functions
            .map(|function| {
                let file = project.file(function.place.file);
                let nodes = calls_in(file, function.place.node).into_iter();
                let call = |node| {
                    let place = Place {
                        node,
                        ..function.place
                    };
                    let method = match file.tree.kind(node) {
                        Kind::MethodCall { method, .. } => file.tree.text(*method),
                        _ => "",
                    };
                    let same_name = names.get(method);
                    // A type of yours can also lead to another one with `Deref`.
                    let is_unknown = || {
                        let names = project.method_names(place);
                        names
                            .last()
                            .is_none_or(|name| project.is_own(name) || is_of_nobody(name))
                            || of_any_type.contains(method)
                    };
                    Call {
                        node,
                        found: calls.targets(project, place),
                        same_name: same_name.copied().filter(|_| is_unknown()),
                        is_too_common: too_common.contains(method) && is_unknown(),
                    }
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
    fn targets(&self, project: &Project, call: Place) -> Found {
        let found = self.through_type(project, call);
        if !found.is_empty() {
            return found;
        }
        let names = project.full_names(call);
        // A type hides what it points to, so the first name that fits is it.
        let kind = project.file(call.file).tree.kind(call.node);
        let of_method = matches!(kind, Kind::MethodCall { .. });
        let mut targets = names.iter().map(|name| self.named(project, name));
        match of_method {
            true => targets.find(|found| !found.is_empty()).unwrap_or_default(),
            false => {
                let mut all = Found::default();
                targets.for_each(|found| all.add(found));
                all
            }
        }
    }

    /// For `<Cache as Show>::show(x)`, the `show` that `Cache` has.
    fn through_type(&self, project: &Project, call: Place) -> Found {
        let file = project.file(call.file);
        let tree = &file.tree;
        let name = tree.name_node(call.node);
        let Kind::Path { segments, types } = tree.kind(name) else {
            return Found::default();
        };
        let (Some(&method), Some(&ty)) = (segments.last(), types.last()) else {
            return Found::default();
        };
        if segments.len() < 2 || !tree.text(tree.node(name).span).starts_with('<') {
            return Found::default();
        }
        let owners = file.names.globals(ty).iter();
        let names = owners.map(|owner| format!("{owner}::{}", tree.text(method)));
        let mut found = names.map(|name| self.named(project, &name));
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// Where the functions are that a call goes to for sure. Only the project's
    /// own.
    pub fn definitions(&self, project: &Project, call: Place) -> Vec<Place> {
        let found = self.targets(project, call);
        let numbers = found.sure().iter();
        numbers
            .map(|&number| self.functions[number].place)
            .collect()
    }

    /// The functions a name can be. A method that a type does not have itself
    /// can be in one of its traits.
    fn named(&self, project: &Project, name: &str) -> Found {
        let Some((owner, method)) = name.rsplit_once("::") else {
            return self.with_name(project, name);
        };
        if !project.defined(name).is_empty() {
            let mut all = self.with_name(project, name);
            // The method of a trait can be that of any type with the trait.
            for ty in self.types.get(owner).into_iter().flatten() {
                all.add(self.with_name(project, &format!("{ty}::{method}")));
                all.is_unsure = true;
            }
            return all;
        }
        let mut all = Found::default();
        for name in self.traits.get(owner).into_iter().flatten() {
            let found = self.with_name(project, &format!("{name}::{method}"));
            all.is_unsure |= !all.is_empty() && !found.is_empty();
            all.add(found);
        }
        all
    }

    /// The functions with exactly this name. A type can have several methods
    /// with one name, such as `from` for `From<A>` and `From<B>`. Then we cannot
    /// tell which one it is. With `#[cfg]` there can also be a few versions.
    fn with_name(&self, project: &Project, name: &str) -> Found {
        let places = project.defined(name);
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
        let is_cut = places.len() > MAX_TARGETS;
        let places = &places[..places.len().min(MAX_TARGETS)];
        let mut owners = places.iter().map(owner);
        let first = owners.next();
        let numbers = places.iter().filter_map(|place| self.numbers.get(place));
        Found {
            functions: numbers.copied().collect(),
            is_unsure: is_cut || owners.any(|other| Some(other) != first),
            is_cut,
        }
    }

    /// Circles of functions that call each other. Each group of functions that
    /// can reach one another gives one circle, as the calls that make it.
    pub fn loops(&self) -> Vec<Vec<Place>> {
        let mut groups = self.groups(|_, call| call.found.sure());
        groups.iter_mut().for_each(|group| group.sort_unstable());
        groups.sort();
        let circle = |group: &Vec<usize>| {
            let is_member = |other: usize| group.binary_search(&other).is_ok();
            self.circle(group[0], is_member)
        };
        groups.iter().filter_map(circle).collect()
    }

    /// Every function with a body, in groups that can reach each other. A group
    /// comes after all others it can call. `can_guess` is for
    /// [`Calls::targets_of`].
    pub fn in_order(&self, can_guess: impl Fn(Place) -> bool) -> Vec<Vec<Place>> {
        let place = |number: usize| self.functions[number].place;
        let groups = self.groups(|function, call| {
            let node = call.node;
            self.functions_of(call, || can_guess(Place { node, ..function }))
        });
        let groups = groups.into_iter();
        groups
            .map(|group| group.into_iter().map(place).collect())
            .collect()
    }

    /// The functions a call can go to. If the type of a method is unknown and we
    /// may guess, those are all methods with its name.
    fn functions_of<'c>(&'c self, call: &'c Call, can_guess: impl Fn() -> bool) -> &'c [usize] {
        match call.same_name {
            Some(same) if call.found.is_empty() && can_guess() => &self.same_name[same],
            _ => &call.found.functions,
        }
    }

    /// The calls in a function, each with the functions it can go to. A function
    /// that is passed on counts as called.
    ///
    /// `can_guess` says for which methods of an unknown type to give every method
    /// with that name. That is wrong for a name like `clone`, which most types
    /// have. If too many methods have the name, there are none, and the call is cut.
    pub fn targets_of(
        &self,
        function: Place,
        can_guess: impl Fn(Place) -> bool,
    ) -> impl Iterator<Item = Targets> {
        let number = self.numbers.get(&function);
        let calls = number.into_iter().flat_map(|&n| &self.functions[n].calls);
        calls.map(move |call| {
            let node = call.node;
            let can_guess = || can_guess(Place { node, ..function });
            let functions = self.functions_of(call, can_guess).iter();
            Targets {
                node,
                functions: functions.map(|&to| self.functions[to].place).collect(),
                is_cut: call.found.is_cut
                    || call.is_too_common && call.found.is_empty() && can_guess(),
            }
        })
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

    /// Puts functions that can reach each other in one group. A group comes after
    /// all others it calls, and most functions in it come after those they call.
    /// This is Tarjan's algorithm, without calling itself.
    fn groups<'c>(&'c self, follow: impl Fn(Place, &'c Call) -> &'c [usize]) -> Vec<Vec<usize>> {
        const NONE: usize = usize::MAX;
        let count = self.functions.len();
        let targets: Vec<Vec<usize>> = self
            .functions
            .iter()
            .map(|f| {
                let targets = f.calls.iter().flat_map(|call| follow(f.place, call));
                targets.copied().collect()
            })
            .collect();
        let mut order = vec![NONE; count];
        let mut lowest = vec![0; count];
        let mut is_done = vec![false; count];
        let mut groups = Vec::new();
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
                    if !is_done[child] {
                        lowest[function] = lowest[function].min(lowest[child]);
                    }
                }
                if let Some(&child) = targets[function].get(step) {
                    work.push((function, step + 1));
                    if order[child] == NONE {
                        work.push((child, 0));
                    }
                } else if lowest[function] == order[function] {
                    let start = open.iter().rposition(|&member| member == function);
                    let mut group = open.split_off(start.unwrap_or_default());
                    group.iter().for_each(|&member| is_done[member] = true);
                    group.reverse();
                    groups.push(group);
                }
            }
        }
        groups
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
