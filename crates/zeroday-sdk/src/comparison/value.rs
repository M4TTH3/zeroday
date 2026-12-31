//! Which code has the same value.

use std::collections::HashSet;

use zeroday_ast::{Gives, Kind, NodeId, Type, gives};

use super::changed::Variable;
use crate::Code;
use crate::maximums::{self, Owner, start};
use crate::number::{Cast, NumberType};
use crate::sources::Question;

/// How many references to follow. Real code has one or two.
const MAX_REFERENCES: usize = 10;

/// So that strange code does not take forever.
const MAX_PARTS: usize = 50;
const MAX_COPIES: usize = 10;
const MAX_FUNCTIONS: usize = 20;

/// What some code stands for, so that two pieces of code with the same one have the same value if
/// nothing changes in between. All rules share it, so it has no link to one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Value {
    /// The code without its names, such as `+ # 4` for `start + 4`.
    shape: String,
    pub names: Vec<Name>,
}

/// The same as a [`maximums::Name`](crate::maximums::Name), without a link to the rule.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Name {
    pub own: Option<Part>,
    /// What decides which one it is, such as `i` for `rows[i].count`.
    pub others: Vec<Part>,
    /// If it can be something else each time, nothing else has this name.
    only_here: Option<NodeId>,
}

/// A variable, or a part of one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Part {
    pub variable: Variable,
    /// What comes after the variable, such as `count`.
    pub field: Vec<String>,
}

impl Name {
    fn of(code: Code) -> Self {
        Name::from(&maximums::Name::of(code))
    }

    /// The same for each `[0]` and `[i]` in it. A change of one can be a change of the other one.
    pub fn with_any_index(&self) -> Self {
        let mut name = self.clone();
        let parts = name.own.iter_mut().chain(&mut name.others);
        for part in parts.flat_map(|part| &mut part.field) {
            if part.starts_with('[') {
                "[]".clone_into(part);
            }
        }
        name
    }
}

impl From<&maximums::Name<'_>> for Name {
    fn from(name: &maximums::Name) -> Self {
        Name {
            own: name.own.as_ref().map(Part::of),
            others: name.others.iter().map(Part::of).collect(),
            only_here: name.only_here.map(|code| code.place.node),
        }
    }
}

impl Part {
    pub fn of(owner: &Owner) -> Self {
        let created_by = owner.created_by.map(|code| code.place.node);
        Part {
            variable: (owner.variable.to_owned(), created_by),
            field: owner.field.iter().map(|&part| part.to_owned()).collect(),
        }
    }
}

impl Value {
    pub fn of(code: Code) -> Self {
        let mut shape = String::new();
        let mut names = Vec::new();
        let mut todo = vec![code];
        for count in 0.. {
            let Some(part) = todo.pop() else { break };
            if count == MAX_PARTS || is_another_each_time(part) {
                return Value::only_here(code);
            }
            let part = without_wrappers(part);
            match *part.kind() {
                Kind::Binary { op, left, right } => {
                    shape += part.text_of(op);
                    todo.extend([part.at(right), part.at(left)]);
                }
                Kind::Unary { op, value } => {
                    // `-(a - b)` is not `-a - b`.
                    shape += "only ";
                    shape += part.text_of(op);
                    todo.push(part.at(value));
                }
                Kind::Cast { value, ty } => {
                    shape += "as ";
                    shape += part.at(ty).text();
                    todo.push(part.at(value));
                }
                Kind::Literal(_) => shape += part.text(),
                _ => {
                    shape.push('#');
                    names.push(Name::of(part));
                }
            }
            shape.push(' ');
        }
        Value { shape, names }
    }

    /// For code that can give something else each time.
    fn only_here(code: Code) -> Self {
        Value {
            shape: format!("{:?}", code.place),
            names: Vec::new(),
        }
    }

    /// For the other side of a comparison, and whether that gives something else each time. Then
    /// this has every variable in it, so that somebody can see when the `list` in `list.pop()`
    /// changes.
    pub fn of_other(code: Code) -> (Self, bool) {
        let mut value = Value::of(code);
        let is_fixed = |name: &Name| name.only_here.is_none();
        let is_once = value.names.is_empty() || !value.names.iter().all(is_fixed);
        if is_once {
            let parts = code.inside().take(MAX_PARTS);
            let variables = parts.filter(|part| part.created_by().is_some());
            value.names = variables.map(Name::of).collect();
        }
        (value, is_once)
    }

    /// Whether it is only a variable or a part of one, and not something like `start + 4`.
    pub fn is_name(&self) -> bool {
        self.shape == "# "
    }

    /// What `.len()` of this gives.
    pub fn length(mut self) -> Self {
        match &mut self.names[..] {
            [Name { own: Some(own), .. }] if self.shape == "# " => {
                own.field.push(".len()".to_owned());
            }
            _ => self.shape += "len",
        }
        self
    }
}

/// Some code, and what its variable was made from if that is all of it. For the `i` after
/// `let i = n;`, that is `i` and `n`.
pub(super) fn copies<'a>(code: Code<'a>) -> impl Iterator<Item = Code<'a>> {
    let next = |at: &Code<'a>| copied_from(without_wrappers(*at));
    std::iter::successors(Some(code), next).take(MAX_COPIES)
}

/// The variables that a [`Value`] starts with. For `rows[0].count + 4`, that is `rows`.
pub(super) fn starts_of(code: Code<'_>) -> Vec<Code<'_>> {
    let mut found = Vec::new();
    let mut todo = vec![code];
    for _ in 0..MAX_PARTS {
        let Some(part) = todo.pop() else { break };
        let part = without_wrappers(part);
        match *part.kind() {
            Kind::Binary { left, right, .. } => todo.extend([part.at(right), part.at(left)]),
            Kind::Unary { value, .. } | Kind::Cast { value, .. } => todo.push(part.at(value)),
            Kind::Literal(_) => {}
            _ => {
                let all = std::iter::successors(Some(part), |code| code.towards_start());
                found.extend(all.take(MAX_PARTS).last());
            }
        }
    }
    found
}

/// The `b` in `let a = b` and `match b { a => .. }`, if this is that `a`.
fn copied_from(variable: Code<'_>) -> Option<Code<'_>> {
    let by = only_creator(variable)?;
    let is_all = matches!(by.pattern().kind(), Kind::Binding { mutable: false, .. });
    match *by.kind() {
        Kind::Let { value, .. } if is_all => value.map(|value| by.at(value)),
        Kind::Arm { .. } if is_all => match *by.parent()?.kind() {
            Kind::Match { on, .. } => Some(by.at(on)),
            _ => None,
        },
        _ => None,
    }
}

/// What creates a variable, if it is the same for each system.
pub(super) fn only_creator(variable: Code<'_>) -> Option<Code<'_>> {
    match variable.each_created_by()[..] {
        [only] if matches!(variable.kind(), Kind::Path { .. }) => Some(only),
        _ => None,
    }
}

/// The `n` in `&n`, `n.clone()`, `u64::from(n)`, and in `n as u64` if that is the same number.
pub(super) fn without_wrappers(code: Code<'_>) -> Code<'_> {
    let is_number = |ty: &str| NumberType::named(ty).is_some();
    let mut at = code;
    loop {
        let args = at.args();
        let inside = match *at.kind() {
            Kind::Cast { value, ty } if keeps_number(at.at(value), at.at(ty)) => Some(at.at(value)),
            // Somebody has to look at the error of a `try_from` to get here.
            Kind::Call { callee, .. } if matches!(at.name(), "from" | "try_from") => {
                let ty = at.at(callee).text().rsplit("::").nth(1);
                let is_number = ty.is_some_and(is_number) && args.len() == 1;
                is_number.then(|| args[0])
            }
            _ => at.unwrapped_once(),
        };
        match inside {
            Some(inside) => at = inside,
            None => return at,
        }
    }
}

/// Whether a number can be less than zero. `None` if nobody knows its type.
pub(super) fn has_sign(number: Code) -> Option<bool> {
    let is_float = |ty: Type| matches!(&*ty.name, "f32" | "f64");
    match NumberType::of(number) {
        Some(ty) => Some(ty.is_signed()),
        None => number.type_of().is_some_and(is_float).then_some(true),
    }
}

/// Whether `value as ty` is the same number for each value.
fn keeps_number(value: Code, ty: Code) -> bool {
    Cast::of(value, ty).is_some_and(Cast::keeps_number)
}

/// Whether this can be something else each time without a change that we see, as `flag.load(..)`
/// and `reader.u32()`. Another thread can change it, or something behind a `&`, or it goes on to the
/// next number.
pub(crate) fn is_another_each_time(code: Code) -> bool {
    let parts = std::iter::successors(Some(code), |code| code.towards_start());
    let calls = parts.take(MAX_PARTS);
    let calls = calls.filter(|part| matches!(part.kind(), Kind::MethodCall { .. }));
    let calls: Vec<Code> = calls.collect();
    if calls.is_empty() {
        return false;
    }
    // It takes time to find out where a call goes.
    let find = || is_another_after(calls);
    let question = Question::IsAnotherEachTime;
    code.sources().answer(code.place, question, find)
}

/// The same if we know the calls in it. The one that runs first is the last one in the list.
fn is_another_after(mut calls: Vec<Code>) -> bool {
    // `list.iter()` cannot change the list, and then nothing after that can.
    let mut can_change = true;
    while let Some(call) = calls.pop() {
        let own = call.sure_targets();
        if own.is_empty() {
            if others_can_change(call) || can_change && call.can_change_receiver() {
                return true;
            }
            can_change &= gives(call.name()).is_some();
            continue;
        }
        let is_another = |function: Code| {
            let is_changed = function
                .params()
                .first()
                .is_some_and(|one| one.is_mutable_input());
            let find = || looks_at_shared(function);
            let sources = function.sources();
            is_changed || sources.answer(function.place, Question::LooksAtShared, find)
        };
        if own.into_iter().any(is_another) {
            return true;
        }
        can_change = false;
    }
    false
}

/// Whether a method looks at something that others can change at any time.
fn others_can_change(call: Code) -> bool {
    let name = call.name();
    let is_atomic = name.starts_with("fetch_") || name.starts_with("compare_exchange");
    let is_shared = matches!(
        name,
        "borrow"
            | "borrow_mut"
            | "elapsed"
            | "load"
            | "lock"
            | "now"
            | "read"
            | "recv"
            | "swap"
            | "try_borrow"
            | "try_lock"
            | "try_read"
            | "try_recv"
            | "try_write"
            | "write"
    );
    // Those of a `Cell`.
    let is_cell = matches!(name, "get" | "take") && call.args().is_empty();
    is_atomic || is_shared || is_cell
}

/// The same for a function of the project, also with the help of others.
fn looks_at_shared(function: Code) -> bool {
    let mut seen = HashSet::new();
    let mut todo = vec![function];
    while let Some(function) = todo.pop() {
        if !seen.insert(function) {
            continue;
        }
        if seen.len() > MAX_FUNCTIONS {
            return true;
        }
        for call in function.inside().filter(|code| code.is_call()) {
            let own = call.sure_targets();
            let is_method = call.receiver().is_some() || call.name() == "now";
            if own.is_empty() && is_method && others_can_change(call) {
                return true;
            }
            todo.extend(own);
        }
    }
    false
}

/// The name of a value, and the variable or constant that it starts with. After `let b = &a.c;`, the
/// name of `b.size` is `a.c.size`. `None` if it can be something else each time.
pub(crate) fn real_name<'a>(code: Code<'a>) -> Option<(maximums::Name<'a>, Code<'a>)> {
    let mut at = code;
    let mut after = Vec::new();
    let mut others = Vec::new();
    for _ in 0..MAX_REFERENCES {
        if is_another_each_time(at) {
            return None;
        }
        let mut name = maximums::Name::of(at);
        let own = name.own.as_mut()?;
        after = std::iter::chain(own.field.drain(..), after).collect();
        others.append(&mut name.others);
        let first = start(at);
        match borrowed_by(first) {
            Some(next) => at = next,
            None => {
                own.field = after;
                name.others = others;
                return Some((name, first));
            }
        }
    }
    None
}

/// The `a.c` after `let b = &a.c;`, for this `b`. After `let b = a;`, only if `a` is a reference, as
/// that can be a copy otherwise. Not if `b` can become something else.
fn borrowed_by(variable: Code<'_>) -> Option<Code<'_>> {
    let mut at = variable.only_value()?;
    let mut is_borrowed = false;
    loop {
        at = match *at.kind() {
            Kind::Borrow { value, .. } => {
                is_borrowed = true;
                at.at(value)
            }
            Kind::Unary { op, value } if at.text_of(op) == "*" => at.at(value),
            Kind::MethodCall { receiver, .. }
                if at.gives() == Some(Gives::Same)
                    && (at.name().starts_with("as_") || at.name().starts_with("deref")) =>
            {
                is_borrowed = true;
                at.at(receiver)
            }
            _ => break,
        };
    }
    // In `&rows[i]`, somebody can change the `i` after that.
    let parts = std::iter::successors(Some(at), |code| code.towards_start());
    let mut parts = parts.map(Code::kind);
    let is_name = parts.all(|kind| matches!(kind, Kind::Field { .. } | Kind::Path { .. }));
    (is_name && (is_borrowed || is_reference(at))).then_some(at)
}

/// Whether a variable is a reference, as `b` after `let b = &a;`, or after `let c = &a; let b = c;`.
fn is_reference(variable: Code) -> bool {
    let mut at = variable;
    for _ in 0..MAX_REFERENCES {
        let Some(value) = at.only_value() else {
            return false;
        };
        match value.kind() {
            Kind::Borrow { .. } => return true,
            Kind::Path { .. } => at = value,
            _ => return false,
        }
    }
    false
}

/// See [`Code::is_same_variable`].
pub(super) fn is_same_variable<'a>(one: Code<'a>, other: Code<'a>) -> bool {
    let [one, other] = [one, other].map(|code| match code.pattern().unwrapped() {
        // Its uses have the same name.
        code if matches!(code.kind(), Kind::Binding { .. }) => {
            let mut uses = code.variable_uses().into_iter();
            uses.find(|used| only_creator(*used).is_some())
                .unwrap_or(code)
        }
        code => code,
    });
    if one == other && matches!(one.kind(), Kind::Binding { .. }) {
        return true;
    }
    let (Some((name, first)), Some((other_name, other_first))) = (real_name(one), real_name(other))
    else {
        return false;
    };
    let names = [name, other_name];
    let [Some(own), Some(other_own)] = names.each_ref().map(|name| name.own.as_ref()) else {
        return false;
    };
    let starts = [first, other_first];
    let is_variable = |code: Code| code.created_by().is_some();
    match starts.map(is_variable) {
        [true, true] => names[0] == names[1],
        // `CONFIG.size` in two files.
        [false, false] => {
            let [one_name, other_name] = starts.map(Code::full_names);
            let has_same_start = !one_name.is_empty() && one_name == other_name;
            has_same_start && own.field == other_own.field && names[0].others == names[1].others
        }
        _ => false,
    }
}
