//! Where a function changes a value, so that a check before that says nothing about it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{Gives, Kind, can_change_by_name, gives};

use super::names::{Field, Name, Owner};
use super::unsure::{By, Can, Variables, has_mut, targets_of};
use super::uses::is_used;
use crate::Code;

/// So that strange code does not take forever. Over this, all of a value can change.
const MAX_FUNCTIONS: usize = 50;
/// The same for the fields that a function changes.
const MAX_FIELDS: usize = 100;

/// What a function changes in one of its inputs, by what comes after the input, such as `.count`.
type FieldEffects<'a> = Rc<Vec<(Field<'a>, Effect)>>;

/// What a value is after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Effect {
    /// Another value, as after `count = other`.
    Other,
    /// A number that is written in the code, as after `count = 3`. That is never below zero.
    Written,
    /// Smaller, as after `count -= 1`.
    Smaller,
    /// Larger, as after `count += 1`.
    Larger,
    /// Something in it is another one. A method of a library does not change a plain number.
    Inside,
    /// It can be another one, but nobody knows. Only [`Code::comparisons`] and
    /// [`Code::if_it_says`] want to be that sure.
    Unsure(By),
}

/// The changes in all functions. Each function is only read once.
#[derive(Default)]
pub(crate) struct Changes<'a> {
    functions: RefCell<HashMap<Code<'a>, Rc<Vec<Change<'a>>>>>,
    inputs: RefCell<HashMap<Code<'a>, FieldEffects<'a>>>,
}

struct Change<'a> {
    owner: Owner<'a>,
    at: Code<'a>,
    how: How<'a>,
}

#[derive(Clone, Copy)]
enum How<'a> {
    Itself(Effect),
    /// What a function changes in this input.
    Through(Code<'a>),
}

const INSIDE: How = How::Itself(Effect::Inside);
const OTHER: How = How::Itself(Effect::Other);

/// The changes in one function.
#[derive(Default)]
pub(crate) struct ChangesIn<'a>(pub HashMap<Owner<'a>, Vec<(Code<'a>, Effect)>>);

impl<'a> ChangesIn<'a> {
    /// Every place where a value can be another one, but not those with an effect that does no
    /// harm. For `rows[i].count`, that is also a change of `rows` or `i`.
    pub fn of(&self, name: &Name<'a>, harmless: Option<Effect>) -> impl Iterator<Item = Code<'a>> {
        let find = |(owner, is_all): (Owner<'a>, bool)| {
            let changes = self.0.get(&owner).into_iter().flatten();
            let changes = changes.filter(|(_, effect)| !matches!(effect, Effect::Unsure(_)));
            changes.filter(move |(_, effect)| !is_all || *effect != Effect::Inside)
        };
        let list = name.list_of_length();
        let own = name.owners().enumerate().flat_map(move |(parts, owner)| {
            let is_list = Some(parts) == list;
            find(owner).filter(move |&&(code, effect)| match effect {
                Effect::Inside if is_list => {
                    let effect = effect_on_length(code.name());
                    effect.is_none_or(|effect| effect != Effect::Inside && Some(effect) != harmless)
                }
                _ => Some(effect) != harmless,
            })
        });
        own.chain(name.owners_of_others().flat_map(find))
            .map(|&(code, _)| code)
    }
}

/// What a method of a library does to the length of a list or text. With [`Effect::Inside`], it
/// stays the same. `None` if nobody knows.
fn effect_on_length(method: &str) -> Option<Effect> {
    Some(match method {
        "copy_from_slice"
        | "copy_within"
        | "fill"
        | "make_ascii_lowercase"
        | "make_ascii_uppercase"
        | "reserve"
        | "reverse"
        | "rotate_left"
        | "rotate_right"
        | "shrink_to_fit"
        | "sort"
        | "sort_by"
        | "sort_by_key"
        | "sort_unstable"
        | "sort_unstable_by"
        | "sort_unstable_by_key"
        | "swap" => Effect::Inside,
        "advance" | "clear" | "dedup" | "drain" | "pop" | "pop_back" | "pop_front" | "remove"
        | "retain" | "split_off" | "split_to" | "swap_remove" | "truncate" => Effect::Smaller,
        "append" | "extend" | "extend_from_slice" | "insert" | "push" | "push_back"
        | "push_front" | "push_str" => Effect::Larger,
        _ => return None,
    })
}

impl<'a> Changes<'a> {
    pub fn in_function(&self, function: Code<'a>) -> ChangesIn<'a> {
        let mut found = ChangesIn::default();
        for change in self.direct(function).iter() {
            let mut add = |field: &[&'a str], effect| {
                let mut owner = change.owner.clone();
                owner.field.extend(field);
                found.0.entry(owner).or_default().push((change.at, effect));
            };
            match change.how {
                How::Itself(effect) => add(&[], effect),
                How::Through(input) => {
                    let all = self.through(input);
                    all.iter().for_each(|(field, effect)| add(field, *effect));
                }
            }
        }
        found
    }

    /// What a function changes in one of its inputs, also with the help of others.
    fn through(&self, input: Code<'a>) -> FieldEffects<'a> {
        if let Some(known) = self.inputs.borrow().get(&input) {
            return known.clone();
        }
        let mut found = HashSet::new();
        let mut seen = HashSet::new();
        let mut todo = vec![(input, Field::new())];
        while let Some(next) = todo.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            let (param, before) = next;
            let function = param.parent().filter(|function| function.body().is_some());
            // Nobody knows what a method of a trait does.
            let Some(function) = function.filter(|_| seen.len() <= MAX_FUNCTIONS) else {
                found = HashSet::from([(Field::new(), Effect::Other)]);
                break;
            };
            for change in self.direct(function).iter() {
                if change.owner.created_by != Some(param) {
                    continue;
                }
                let field = [&before[..], &change.owner.field].concat();
                match change.how {
                    How::Itself(effect) => _ = found.insert((field, effect)),
                    How::Through(input) => todo.push((input, field)),
                }
            }
        }
        if found.len() > MAX_FIELDS {
            found = HashSet::from([(Field::new(), Effect::Other)]);
        }
        let found = Rc::new(found.into_iter().collect::<Vec<_>>());
        let mut inputs = self.inputs.borrow_mut();
        inputs.insert(input, found.clone());
        found
    }

    /// The changes that are written in a function.
    fn direct(&self, function: Code<'a>) -> Rc<Vec<Change<'a>>> {
        if let Some(known) = self.functions.borrow().get(&function) {
            return known.clone();
        }
        let variables = Variables::default();
        let found = function.inside().flat_map(|code| changes(code, &variables));
        let found = Rc::new(found.collect::<Vec<_>>());
        let mut functions = self.functions.borrow_mut();
        functions.insert(function, found.clone());
        found
    }
}

/// Every place that can change one of these variables, by the code that creates each of them.
pub(crate) fn changes_of<'a>(variables: &[Code<'a>]) -> Vec<Code<'a>> {
    let changes = Changes::default();
    let mut found = Vec::new();
    for variable in variables {
        let Some(function) = variable.function() else {
            continue;
        };
        let all = changes.in_function(function).0.into_iter();
        let own = all.filter(|(owner, _)| owner.is_a_part_of(*variable));
        let sure = own.flat_map(|(_, places)| places);
        let sure = sure.filter(|(_, effect)| !matches!(effect, Effect::Unsure(_)));
        found.extend(sure.map(|(code, _)| code));
    }
    found
}

/// What some code changes itself.
fn changes<'a>(code: Code<'a>, variables: &Variables<'a>) -> Vec<Change<'a>> {
    let change = |value: Code<'a>, how| {
        let (owner, is_cut) = Owner::of_change(value)?;
        let how = if is_cut { INSIDE } else { how };
        Some(Change {
            owner,
            at: code,
            how,
        })
    };
    match *code.kind() {
        Kind::Assign { target, op, value } => {
            let effect = match op.map(|op| code.text_of(op)) {
                Some("-=" | "/=" | "%=" | ">>=" | "&=") => Effect::Smaller,
                Some("+=" | "|=") => Effect::Larger,
                None if code.at(value).is_known_number() => Effect::Written,
                _ => Effect::Other,
            };
            let targets = targets(code.at(target)).into_iter();
            targets
                .filter_map(|target| change(target, How::Itself(effect)))
                .collect()
        }
        Kind::Borrow {
            mutable: true,
            value,
        } => change(code.at(value), OTHER).into_iter().collect(),
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let mut found = Vec::new();
            if let Some(receiver) = code.receiver() {
                let all = by_method(code, receiver, variables).into_iter();
                found.extend(all.filter_map(|how| change(receiver, how)));
            }
            // `fill(header)` with a `header: &mut Header`.
            let mut args = code.args();
            args.retain(|&arg| variables.gives_reference(arg) != Can::No);
            for arg in args {
                let all = by_input(code, arg).into_iter();
                found.extend(all.filter_map(|how| change(arg, how)));
            }
            found
        }
        Kind::Macro { .. } => {
            let mut args = code.args();
            args.retain(|&arg| variables.can_change(arg) == Can::Yes);
            args.retain(|_| code.project().macro_inputs(code.place).are_changed);
            let args = args.into_iter();
            args.filter_map(|arg| change(arg, OTHER)).collect()
        }
        Kind::Path { .. } => {
            let unsure = variables.unsure(code);
            let change = unsure.and_then(|unsure| {
                let effect = unsure.by.map_or(Effect::Other, Effect::Unsure);
                let mut change = change(unsure.value, How::Itself(effect))?;
                change.at = unsure.at;
                if unsure.is_items {
                    change.owner.field.push("[]");
                }
                Some(change)
            });
            change.into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// What an assignment changes. For `(a, b.c) = x`, that is `a` and `b.c`.
fn targets(target: Code<'_>) -> Vec<Code<'_>> {
    let mut found: Vec<Code> = Vec::new();
    for part in target.inside() {
        let is_target = matches!(part.kind(), Kind::Path { .. }) || part.towards_start().is_some();
        let end = found.last().map_or(0, |last| last.range().end);
        if is_target && part.range().start >= end {
            found.push(part);
        }
    }
    found
}

/// How a method changes what it is called on.
fn by_method<'a>(call: Code<'a>, receiver: Code<'a>, variables: &Variables<'a>) -> Vec<How<'a>> {
    let sure = call.sure_targets();
    let can_change = match sure.is_empty() {
        true => variables.can_change(receiver),
        false => Can::Yes,
    };
    if can_change == Can::No {
        return Vec::new();
    }
    let functions = match sure.is_empty() {
        true => guessed(call),
        false => sure,
    };
    if functions.is_empty() {
        let name = call.name();
        let is_change =
            can_change_by_name(name) || gives(name) != Some(Gives::Same) && !is_used(call);
        return Vec::from_iter((is_change && can_change == Can::Yes).then_some(INSIDE));
    }
    let inputs = functions.into_iter().filter_map(|function| {
        let first = function.params().first().copied()?;
        first.is_mutable_input().then_some(How::Through(first))
    });
    inputs.collect()
}

/// How a call changes the value behind a `&mut` that it gets.
fn by_input<'a>(call: Code<'a>, arg: Code<'a>) -> Vec<How<'a>> {
    let functions = guessed(call);
    let is_reference = arg.is_mutable_reference();
    if functions.is_empty() {
        return Vec::from_iter(is_reference.then_some(OTHER));
    }
    let how = |function: Code<'a>| {
        let inputs = call.args_for(function).into_iter();
        let mut inputs = inputs.filter(|(_, given)| *given == arg);
        match inputs.next() {
            Some((input, _)) if has_mut(input) => Some(How::Through(input)),
            // It only looks at it.
            Some((input, _)) if input.is_borrowed() == Some(true) => None,
            _ => is_reference.then_some(OTHER),
        }
    };
    functions.into_iter().filter_map(how).collect()
}

fn guessed(call: Code<'_>) -> Vec<Code<'_>> {
    let places = targets_of(call).functions.into_iter();
    places.map(|place| Code { place, ..call }).collect()
}
