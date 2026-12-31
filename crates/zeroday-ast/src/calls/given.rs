//! Which `from` runs for the `id.into()` in `fn make(id: impl Into<Id>)`. Only those who call
//! `make` say what it gets, so a way through it has to fit the call that it comes from.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{Calls, Certainty, Found, Guess};
use crate::project::{Place, Project};
use crate::ty::Type;
use crate::{Kind, NodeId, Tree};

/// How many calls we look at for one input. With more, any `from` stays possible.
const MAX_CALLS: usize = 200;

/// For an `id.into()` and one `from`, the calls that can lead there.
#[derive(Debug, Default)]
pub(super) struct Through {
    /// The number of the list for a function that some code calls without its name.
    numbers: HashMap<(Place, usize), usize>,
    /// Each call that a way can come from. `true` means that it only passes on an input of the
    /// function around it, so there the same list says who comes next.
    lists: Vec<HashMap<Place, bool>>,
}

impl Through {
    pub fn list(&self, call: Place, to: usize) -> Option<usize> {
        self.numbers.get(&(call, to)).copied()
    }

    /// Whether a way with this list can come from a call. If so, the list for the way before that.
    pub fn next(&self, list: usize, call: Place) -> Option<Option<usize>> {
        let is_passed = self.lists[list].get(&call)?;
        Some(is_passed.then_some(list))
    }
}

/// An input of a function.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Input {
    function: Place,
    param: NodeId,
}

/// Where the value of an input comes from. The input itself has the number 0, and after it come
/// those of other functions that only pass it on.
#[derive(Default)]
struct Sources {
    /// All types that we know of.
    types: Vec<Type>,
    /// Each call with such a type, with the numbers of the type and the input.
    known: Vec<(Place, usize, usize)>,
    /// Each call where nobody knows the type.
    unclear: Vec<Place>,
    /// Each call that passes on an input, with the numbers of that one and of the next one.
    passed: Vec<(Place, usize, usize)>,
    /// The inputs that can get other types too, because we do not see all calls.
    open: Vec<usize>,
    /// How many inputs there are.
    count: usize,
}

impl Sources {
    /// For each input, whether it can get one of the types that `is_it` accepts.
    fn with(&self, is_it: impl Fn(usize) -> bool) -> Vec<bool> {
        let mut next = vec![Vec::new(); self.count];
        for &(_, from, to) in &self.passed {
            next[from].push(to);
        }
        let known = self.known.iter().filter(|(_, ty, _)| is_it(*ty));
        let known = known.map(|(_, _, input)| input);
        let mut todo: Vec<usize> = self.open.iter().chain(known).copied().collect();
        let mut found = vec![false; self.count];
        while let Some(input) = todo.pop() {
            if !std::mem::replace(&mut found[input], true) {
                todo.extend(&next[input]);
            }
        }
        found
    }

    /// Every call that can lead to a `from` for these types, see [`Through`].
    fn calls_with(&self, types: &[usize]) -> HashMap<Place, bool> {
        let is_it = |ty: usize| types.contains(&ty);
        let inputs = self.with(is_it);
        let passed = self.passed.iter().filter(|(_, from, _)| inputs[*from]);
        let mut calls: HashMap<Place, bool> = passed.map(|(call, ..)| (*call, true)).collect();
        let known = self.known.iter().filter(|(_, ty, _)| is_it(*ty));
        let known = known.map(|(call, ..)| *call);
        calls.extend(
            known
                .chain(self.unclear.iter().copied())
                .map(|call| (call, false)),
        );
        calls
    }
}

/// What we have to know about the whole project. Most projects never need it.
#[derive(Default)]
struct Known<'p> {
    /// All that can call each function, by its number.
    callers: OnceCell<HashMap<usize, Vec<Place>>>,
    /// Every word where we do not see each call: in the macros of the project, and in code that
    /// nobody could read.
    hidden: OnceCell<HashSet<&'p str>>,
    sources: HashMap<Input, Option<Rc<Sources>>>,
}

impl Calls {
    /// Finds out for each `id.into()` which `from` the callers can mean.
    pub(super) fn look_at_callers(&mut self, project: &Project) {
        let mut known = Known::default();
        let mut through = Through::default();
        // Many of them in one function can share a list.
        let mut shared: HashMap<(Input, Vec<usize>), usize> = HashMap::new();
        let mut found = Vec::new();
        for (number, function) in self.functions.iter().enumerate() {
            for (at, (_, call)) in function.implicit.iter().enumerate() {
                let place = Place {
                    node: call.node,
                    ..function.place
                };
                if !call.found.is_unsure || call.found.is_cut {
                    continue;
                }
                let Some(input) = what_turns(project, place) else {
                    continue;
                };
                let sources = match known.sources.get(&input) {
                    Some(sources) => sources.clone(),
                    None => {
                        let sources = self.sources_of(project, input, &known).map(Rc::new);
                        known.sources.insert(input, sources.clone());
                        sources
                    }
                };
                let Some(sources) = sources else { continue };
                let (targets, types) = self.given_by(project, place, &call.found, &sources);
                for (to, types) in types {
                    let list = shared
                        .entry((input, types))
                        .or_insert_with_key(|(_, types)| {
                            through.lists.push(sources.calls_with(types));
                            through.lists.len() - 1
                        });
                    through.numbers.insert((place, to), *list);
                }
                found.push((number, at, targets));
            }
        }
        self.through = through;
        // From the end, so that the others keep their numbers.
        for (number, at, targets) in found.into_iter().rev() {
            let implicit = &mut self.functions[number].implicit;
            match targets.is_empty() {
                true => _ = implicit.remove(at),
                false => implicit[at].1.found = targets,
            }
        }
    }

    /// Where an `id.into()` goes for all sources of the `id`. If that is not always the same, this
    /// also says for each function which types lead there, by their numbers.
    fn given_by(
        &self,
        project: &Project,
        at: Place,
        old: &Found,
        sources: &Sources,
    ) -> (Found, Vec<(usize, Vec<usize>)>) {
        let ways = |ty: &Type| {
            let ways = project.converted_from(at, ty.clone());
            self.of_ways(project, at, ways)
        };
        let ways: Vec<Found> = sources.types.iter().map(ways).collect();
        let is_all = sources.open.is_empty() && sources.unclear.is_empty();
        let mut found = Found::default();
        for way in &ways {
            found.add(way.clone());
        }
        found.is_unsure |= ways.iter().any(|way| way.functions != ways[0].functions);
        if !is_all {
            found = old.clone();
        }
        if !found.is_unsure {
            return (found, Vec::new());
        }
        let types_to = |&to: &usize| {
            let all = ways.iter().enumerate();
            let types = all.filter(|(_, way)| way.functions.contains(&to));
            (to, types.map(|(number, _)| number).collect())
        };
        let types = found.functions.iter().map(types_to).collect();
        (found, types)
    }

    /// `None` if there is nothing to find out, or if it is too much.
    fn sources_of<'p>(
        &self,
        project: &'p Project,
        input: Input,
        known: &Known<'p>,
    ) -> Option<Sources> {
        let mut left = MAX_CALLS;
        let mut found = Sources::default();
        let mut inputs = vec![input];
        let mut numbers = HashMap::from([(input, 0)]);
        while let Some(&Input { function, param }) = inputs.get(found.count) {
            let to = found.count;
            found.count += 1;
            if !self.has_all_callers(project, function, known) {
                found.open.push(to);
            }
            let callers = known.callers.get_or_init(|| self.all_callers());
            let callers = callers.get(self.numbers.get(&function)?).into_iter();
            // Those in macros and attributes are in no function.
            let outside = self.callers_outside(project, function).iter();
            let outside = outside.map(|caller| caller.call);
            for call in callers.flatten().copied().chain(outside) {
                left = left.checked_sub(1)?;
                let given = project.inputs_of_call(call, function).into_iter();
                let mut given = given.filter(|(own, _)| *own == param);
                let Some((_, node)) = given.next() else {
                    found.unclear.push(call);
                    continue;
                };
                let arg = Place { node, ..call };
                if let Some(other) = open_input(project, arg) {
                    let from = *numbers.entry(other).or_insert_with(|| {
                        inputs.push(other);
                        inputs.len() - 1
                    });
                    found.passed.push((call, from, to));
                    continue;
                }
                let ty = project.outer_type_of(arg);
                let Some(ty) = ty.filter(|ty| !ty.is_open() && ty.parameter().is_none()) else {
                    found.unclear.push(call);
                    continue;
                };
                let number = found.types.iter().position(|other| *other == ty);
                let number = number.unwrap_or_else(|| {
                    found.types.push(ty);
                    found.types.len() - 1
                });
                found.known.push((call, number, to));
            }
        }
        (!found.types.is_empty()).then_some(found)
    }

    /// Whether we see everybody who calls a function.
    fn has_all_callers<'p>(
        &self,
        project: &'p Project,
        function: Place,
        known: &Known<'p>,
    ) -> bool {
        let tree = &project.file(function.file).tree;
        let Some(name) = tree.kind(function.node).name() else {
            return false;
        };
        let name = tree.text(name);
        let is_hidden = |id: NodeId| match tree.kind(id) {
            // Others can call it through the trait.
            Kind::Impl { interface, .. } => interface.is_some(),
            Kind::Interface { .. } => true,
            // What a macro makes can have other names.
            Kind::Other { name, .. } => *name == "macro_rules",
            _ => false,
        };
        !tree.around(function.node).any(is_hidden)
            && !self.is_too_common(name, Certainty::SameName)
            && !project.is_exported(function)
            && !known
                .hidden
                .get_or_init(|| hidden_words(project))
                .contains(name)
    }

    fn all_callers(&self) -> HashMap<usize, Vec<Place>> {
        let mut callers: HashMap<usize, Vec<Place>> = HashMap::new();
        for function in &self.functions {
            for call in function.all_calls() {
                let place = Place {
                    node: call.node,
                    ..function.place
                };
                for &to in &*self.functions_of(call, || Guess::Any) {
                    callers.entry(to).or_default().push(place);
                }
            }
        }
        callers
    }
}

/// The `id` of an `id.into()`, if it is an input that can have several types.
fn what_turns(project: &Project, call: Place) -> Option<Input> {
    let tree = &project.file(call.file).tree;
    let Kind::MethodCall {
        receiver, method, ..
    } = *tree.kind(call.node)
    else {
        return None;
    };
    let on = Place {
        node: receiver,
        ..call
    };
    let is_it = matches!(tree.text(method), "into" | "try_into");
    is_it.then(|| open_input(project, on))?
}

/// The input that a variable is, if each caller can give another type, as for an
/// `impl Into<Id>` and for the `T` in `fn make<T: Into<Id>>(id: T)`.
fn open_input(project: &Project, variable: Place) -> Option<Input> {
    let file = project.file(variable.file);
    let tree = &file.tree;
    let binding = file.names.created_at(file.names.variable(variable.node)?);
    let param = tree.node(binding).parent?;
    let Kind::Param { ty: Some(ty), .. } = *tree.kind(param) else {
        return None;
    };
    let node = tree.node(param).parent?;
    let is_function = matches!(tree.kind(node), Kind::Function { .. });
    (is_function && is_open(tree, ty, file.names.globals(ty))).then_some(Input {
        function: Place { node, ..variable },
        param,
    })
}

fn is_open(tree: &Tree, ty: NodeId, names: &[String]) -> bool {
    let is_parameter = |name: &String| name.starts_with('<') && name.ends_with('>');
    tree.text(tree.node(ty).span).starts_with("impl ") || names.iter().any(is_parameter)
}

fn hidden_words(project: &Project) -> HashSet<&str> {
    let unread = project.files().flat_map(|(_, file)| {
        let unread = file.tree.unread().iter();
        unread.map(|unread| (&file.tree, unread.span))
    });
    let macros = project.all_macros().flat_map(|(_, places)| places);
    let macros = macros.map(|at| {
        let tree = &project.file(at.file).tree;
        (tree, tree.node(at.node).span)
    });
    let words = unread.chain(macros).flat_map(|(tree, span)| {
        let tokens = tree.tokens(span).iter();
        tokens.map(|&token| tree.text(token))
    });
    words.collect()
}
