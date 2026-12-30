//! Where a function changes a value, so that a check before that says nothing about it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{Gives, Kind, gives};

use super::names::Name;
use crate::Code;

/// So that strange code does not take forever. Over this, all of a value can change.
const MAX_FUNCTIONS: usize = 50;
/// The same for the fields that a function changes.
const MAX_FIELDS: usize = 100;

/// The first word of methods that change what they are called on, if nobody knows the method. We
/// cannot count all others too, because most of them only look, as `file.name()` does.
const CHANGES: &[&str] = &[
    "add", "advance", "append", "drain", "extend", "fill", "insert", "next", "pop", "push", "read",
    "recv", "refill", "remove", "replace", "reserve", "resize", "seek", "set", "skip", "swap",
    "take", "truncate", "update",
];

/// What a function changes in one of its inputs: what comes after the input, such as `.count`,
/// and whether only something in that can be another one.
type Parts = Rc<Vec<(String, bool)>>;

/// The changes in all functions. Each function is only read once.
#[derive(Default)]
pub(super) struct Changes<'a> {
    functions: RefCell<HashMap<Code<'a>, Rc<Vec<Change<'a>>>>>,
    inputs: RefCell<HashMap<(Code<'a>, usize), Parts>>,
}

struct Change<'a> {
    name: Name<'a>,
    at: Code<'a>,
    how: How<'a>,
}

#[derive(Clone, Copy)]
enum How<'a> {
    /// It is another value after that, as in `count = 3`.
    All,
    /// Something in it is another one. A method of a library does not change a plain number.
    Inside,
    /// What a function changes in its input with this number.
    Through(Code<'a>, usize),
}

/// The changes in one function.
#[derive(Default)]
pub(super) struct ChangesIn<'a> {
    all: HashMap<Name<'a>, Vec<Code<'a>>>,
    inside: HashMap<Name<'a>, Vec<Code<'a>>>,
}

impl<'a> ChangesIn<'a> {
    /// Every place where a value can become larger. For `header.count`, that is also a change of
    /// `header`.
    pub fn of(&self, name: &Name<'a>) -> impl Iterator<Item = Code<'a>> {
        let inside = name.with_owners().filter(move |owner| owner != name);
        let inside = inside.filter_map(|owner| self.inside.get(&owner));
        let all = name
            .with_owners()
            .filter_map(|owner| self.all.get(&owner))
            .chain(inside);
        all.flatten().copied()
    }
}

impl<'a> Changes<'a> {
    pub fn in_function(&self, function: Code<'a>) -> ChangesIn<'a> {
        let mut found = ChangesIn::default();
        for change in self.direct(function).iter() {
            let mut add = |name: Name<'a>, is_inside| {
                let to = match is_inside {
                    true => &mut found.inside,
                    false => &mut found.all,
                };
                to.entry(name).or_default().push(change.at);
            };
            match change.how {
                How::All => add(change.name.clone(), false),
                How::Inside => add(change.name.clone(), true),
                How::Through(function, input) => {
                    for (field, is_inside) in self.through(function, input).iter() {
                        add(change.name.clone().with_field(field), *is_inside);
                    }
                }
            }
        }
        found
    }

    /// What a function changes in one of its inputs, also with the help of others.
    fn through(&self, function: Code<'a>, input: usize) -> Parts {
        if let Some(known) = self.inputs.borrow().get(&(function, input)) {
            return known.clone();
        }
        let mut found = HashSet::new();
        let mut seen = HashSet::new();
        let mut todo = vec![(function, input, String::new())];
        while let Some(next) = todo.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            let (function, input, before) = next;
            let param = function.params().get(input).copied();
            // Nobody knows what a method of a trait does.
            if seen.len() > MAX_FUNCTIONS || function.body().is_none() || param.is_none() {
                found = HashSet::from([(String::new(), false)]);
                break;
            }
            for change in self.direct(function).iter() {
                let (created_by, field) = change.name.parts();
                if created_by != param {
                    continue;
                }
                let field = format!("{before}{field}");
                match change.how {
                    How::All => _ = found.insert((field, false)),
                    How::Inside => _ = found.insert((field, true)),
                    How::Through(function, input) => todo.push((function, input, field)),
                }
            }
        }
        if found.len() > MAX_FIELDS {
            found = HashSet::from([(String::new(), false)]);
        }
        let found = Rc::new(found.into_iter().collect::<Vec<_>>());
        let mut inputs = self.inputs.borrow_mut();
        inputs.insert((function, input), found.clone());
        found
    }

    /// The changes that are written in a function.
    fn direct(&self, function: Code<'a>) -> Rc<Vec<Change<'a>>> {
        if let Some(known) = self.functions.borrow().get(&function) {
            return known.clone();
        }
        let found = Rc::new(function.inside().flat_map(changes).collect::<Vec<_>>());
        let mut functions = self.functions.borrow_mut();
        functions.insert(function, found.clone());
        found
    }
}

/// What some code changes itself.
fn changes<'a>(code: Code<'a>) -> Vec<Change<'a>> {
    let change = |value: Code<'a>, how| Change {
        name: Name::of(value),
        at: code,
        how,
    };
    match *code.kind() {
        Kind::Assign { target, op, .. } => {
            let op = op.map(|op| code.text_of(op));
            let is_smaller = matches!(op, Some("-=" | "/=" | "%=" | ">>=" | "&="));
            let target = without_star(code.at(target));
            match is_smaller {
                true => Vec::new(),
                false => vec![change(target, How::All)],
            }
        }
        Kind::Borrow {
            mutable: true,
            value,
        } => vec![change(without_star(code.at(value)), How::All)],
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let mut found = Vec::new();
            if let Some(receiver) = code.receiver() {
                let all = by_method(code, receiver).into_iter();
                found.extend(all.map(|how| change(receiver, how)));
            }
            // `fill(header)` with a `header: &mut Header`.
            for (number, arg) in code.args().into_iter().enumerate() {
                if is_mutable_reference(arg) {
                    let input = number + usize::from(code.receiver().is_some());
                    let all = by_input(code, input).into_iter();
                    found.extend(all.map(|how| change(arg, how)));
                }
            }
            found
        }
        _ => Vec::new(),
    }
}

/// How a method changes what it is called on.
fn by_method<'a>(call: Code<'a>, receiver: Code<'a>) -> Vec<How<'a>> {
    let sure = call.sure_targets();
    if sure.is_empty() && !can_change(receiver) {
        return Vec::new();
    }
    let functions = match sure.is_empty() {
        true => guessed(call),
        false => sure,
    };
    if functions.is_empty() {
        let word = call.name().split('_').next().unwrap_or_default();
        // Nobody would write `header.load();` if that did nothing.
        let is_line = call.parent().is_some_and(|parent| match *parent.kind() {
            Kind::Block { value, .. } => value.map(|value| parent.at(value)) != Some(call),
            _ => false,
        });
        let is_change = gives(call.name()) != Some(Gives::Same);
        let is_change = is_change && (is_line || CHANGES.contains(&word));
        return Vec::from_iter(is_change.then_some(How::Inside));
    }
    let changes_it = |function: &Code| {
        let first = function.params().first().map(|param| param.kind());
        matches!(first, Some(Kind::Param { mutable: true, .. }))
    };
    let functions = functions.into_iter().filter(changes_it);
    functions
        .map(|function| How::Through(function, 0))
        .collect()
}

/// How a call changes the value behind a `&mut` that it gets.
fn by_input<'a>(call: Code<'a>, input: usize) -> Vec<How<'a>> {
    let functions = guessed(call);
    if functions.is_empty() {
        return vec![How::All];
    }
    let how = |function: Code<'a>| {
        let param = function.params().get(input).copied();
        match param.map(Code::kind) {
            Some(Kind::Param { mutable: true, .. }) => Some(How::Through(function, input)),
            // It only looks at it.
            _ if param.is_some_and(|param| param.is_borrowed() == Some(true)) => None,
            _ => Some(How::All),
        }
    };
    functions.into_iter().filter_map(how).collect()
}

/// Every function that a call can go to. This does not note in the manifest that a name is too
/// common, as [`Code::possible_targets`] does, because no rule asked for it.
fn guessed(call: Code<'_>) -> Vec<Code<'_>> {
    let project = call.project();
    let targets = project.calls().targets_of_call(project, call.place);
    let places = targets.functions.into_iter();
    places.map(|place| Code { place, ..call }).collect()
}

/// Whether the variable at the start of `header.names` is `mut` or a `&mut`.
fn can_change(code: Code) -> bool {
    let mut first = code;
    while let Kind::Field { of: next, .. } | Kind::MethodCall { receiver: next, .. } = *first.kind()
    {
        first = first.at(next);
    }
    let names = &first.source().names;
    let created = names.variable(first.place.node);
    let created = created.map(|variable| first.at(names.created_at(variable)));
    let is_mut = |code: Code| matches!(code.kind(), Kind::Binding { mutable: true, .. });
    created.is_some_and(is_mut) || is_mutable_reference(first)
}

/// Whether some code is a variable such as `header: &mut Header`.
fn is_mutable_reference(code: Code) -> bool {
    let is_variable = matches!(code.kind(), Kind::Path { .. });
    let created_by = code.created_by().filter(|_| is_variable);
    match created_by.map(|by| (by, by.kind())) {
        Some((_, Kind::Param { mutable, .. })) => *mutable,
        Some((by, Kind::Let { .. })) => by
            .value()
            .is_some_and(|value| matches!(value.kind(), Kind::Borrow { mutable: true, .. })),
        _ => false,
    }
}

/// The `header` in `*header`.
fn without_star(mut code: Code) -> Code {
    while let Kind::Unary { op, value } = *code.kind()
        && code.text_of(op) == "*"
    {
        code = code.at(value);
    }
    code
}
