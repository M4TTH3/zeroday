//! Where a function changes a value, so that a check before that says nothing about it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{Gives, Kind, gives};

use super::names::{Field, Name, Owner, inner, start};
use super::values::can_change_by_name;
use crate::Code;

/// So that strange code does not take forever. Over this, all of a value can change.
const MAX_FUNCTIONS: usize = 50;
/// The same for the fields that a function changes.
const MAX_FIELDS: usize = 100;

/// What a function changes in one of its inputs, by what comes after the input, such as `.count`.
type Parts<'a> = Rc<Vec<(Field<'a>, Effect)>>;

/// What a value is after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Effect {
    /// Another value, as after `count = other`.
    Other,
    /// A number that is written in the code, as after `count = 3`. That is never below zero.
    Written,
    /// Smaller, as after `count -= 1`.
    Smaller,
    /// Something in it is another one. A method of a library does not change a plain number.
    Inside,
}

/// The changes in all functions. Each function is only read once.
#[derive(Default)]
pub(super) struct Changes<'a> {
    functions: RefCell<HashMap<Code<'a>, Rc<Vec<Change<'a>>>>>,
    inputs: RefCell<HashMap<Code<'a>, Parts<'a>>>,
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
pub(super) struct ChangesIn<'a>(HashMap<Owner<'a>, Vec<(Code<'a>, Effect)>>);

impl<'a> ChangesIn<'a> {
    /// Every place where a value can be another one, but not those with an effect that does no
    /// harm. For `rows[i].count`, that is also a change of `rows` or `i`.
    pub fn of(&self, name: &Name<'a>, harmless: Effect) -> impl Iterator<Item = Code<'a>> {
        let find = |(owner, is_all): (Owner<'a>, bool)| {
            let changes = self.0.get(&owner).into_iter().flatten();
            changes.filter(move |(_, effect)| !is_all || *effect != Effect::Inside)
        };
        let own = name.owners().flat_map(find);
        let own = own.filter(move |(_, effect)| *effect != harmless);
        own.chain(name.owners_of_others().flat_map(find))
            .map(|&(code, _)| code)
    }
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
    fn through(&self, input: Code<'a>) -> Parts<'a> {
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
        let found = Rc::new(function.inside().flat_map(changes).collect::<Vec<_>>());
        let mut functions = self.functions.borrow_mut();
        functions.insert(function, found.clone());
        found
    }
}

/// What some code changes itself.
fn changes<'a>(code: Code<'a>) -> Vec<Change<'a>> {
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
                let all = by_method(code, receiver).into_iter();
                found.extend(all.filter_map(|how| change(receiver, how)));
            }
            // `fill(header)` with a `header: &mut Header`.
            let mut args = code.args();
            args.retain(|&arg| is_mutable_reference(arg));
            for arg in args {
                let all = by_input(code, arg).into_iter();
                found.extend(all.filter_map(|how| change(arg, how)));
            }
            found
        }
        Kind::Macro { .. } => {
            let mut args = code.args();
            args.retain(|&arg| can_change(arg));
            args.retain(|_| changes_inputs(code));
            let args = args.into_iter();
            args.filter_map(|arg| change(arg, OTHER)).collect()
        }
        _ => Vec::new(),
    }
}

/// What an assignment changes. For `(a, b.c) = x`, that is `a` and `b.c`.
fn targets(target: Code<'_>) -> Vec<Code<'_>> {
    let mut found: Vec<Code> = Vec::new();
    for part in target.inside() {
        let is_target = matches!(part.kind(), Kind::Path { .. }) || inner(part).is_some();
        let end = found.last().map_or(0, |last| last.range().end);
        if is_target && part.range().start >= end {
            found.push(part);
        }
    }
    found
}

/// Whether a macro of the project can change what it gets, because there is something like
/// `$x = 1`, `$x.push(1)` or `&mut $x` in it.
fn changes_inputs(call: Code) -> bool {
    let Kind::Macro { path, .. } = *call.kind() else {
        return false;
    };
    let project = call.project();
    let definitions = project.macro_definitions(call.at(path).place).into_iter();
    let mut definitions = definitions.map(|place| Code { place, ..call }.text());
    definitions.any(|text| {
        let inputs = text.match_indices('$');
        let mut inputs = inputs.map(|(at, _)| (&text[..at], &text[at + 1..]));
        inputs
            .any(|(before, after)| before.trim_end().ends_with("&mut") || starts_with_change(after))
    })
}

/// Whether some code is like `x = 1`, `x.count += 1` or `x.push(1)`.
fn starts_with_change(code: &str) -> bool {
    const ASSIGNS: &[&str] = &[
        "=", "+=", "*=", "|=", "^=", "<<=", "-=", "/=", "%=", "&=", ">>=",
    ];
    let is_name = |one: char| one.is_alphanumeric() || matches!(one, '_' | '.');
    let end = code.find(|one| !is_name(one)).unwrap_or(code.len());
    let (name, after) = code.split_at(end);
    let after = after.trim_start();
    let mut rest = ASSIGNS.iter().filter_map(|op| after.strip_prefix(op));
    let method = name.rsplit_once('.').map(|(_, method)| method);
    rest.any(|rest| !rest.starts_with(['=', '>']))
        || after.starts_with('(') && method.is_some_and(can_change_by_name)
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
        let is_change = gives(call.name()) != Some(Gives::Same);
        let is_change = is_change && (is_ignored(call) || can_change_by_name(call.name()));
        return Vec::from_iter(is_change.then_some(INSIDE));
    }
    let inputs = functions.into_iter().filter_map(|function| {
        let first = function.params().first().copied()?;
        is_mutable(first).then_some(How::Through(first))
    });
    inputs.collect()
}

/// Whether an input is a `&mut`.
fn is_mutable(input: Code) -> bool {
    matches!(input.kind(), Kind::Param { mutable: true, .. })
}

/// Whether nobody uses what a call gives, but maybe if there was an error. Nobody would write
/// `header.load()?;` or `let _ = header.load();` if that did nothing.
fn is_ignored(call: Code) -> bool {
    let mut code = call;
    while let Some(parent) = code.parent() {
        let is_it = |node| parent.at(node) == code;
        match *parent.kind() {
            Kind::Block { value, .. } => return !value.is_some_and(is_it),
            Kind::Let { pattern, .. } => return parent.at(pattern).text().starts_with('_'),
            Kind::LetCondition { pattern, .. } => {
                return parent.at(pattern).is_for_good() == Some(false);
            }
            Kind::MethodCall { receiver, .. } if is_it(receiver) => match parent.name() {
                "is_err" => return true,
                name if gives(name).is_some() => {}
                _ => return false,
            },
            Kind::Await { .. } | Kind::OrReturn { .. } => {}
            _ => return false,
        }
        code = parent;
    }
    false
}

/// How a call changes the value behind a `&mut` that it gets.
fn by_input<'a>(call: Code<'a>, arg: Code<'a>) -> Vec<How<'a>> {
    let functions = guessed(call);
    if functions.is_empty() {
        return vec![OTHER];
    }
    let how = |function: Code<'a>| {
        let inputs = call.args_for(function).into_iter();
        let mut inputs = inputs.filter(|(_, given)| *given == arg);
        match inputs.next() {
            Some((input, _)) if is_mutable(input) => Some(How::Through(input)),
            // It only looks at it.
            Some((input, _)) if input.is_borrowed() == Some(true) => None,
            _ => Some(OTHER),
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
    let first = start(code);
    let names = &first.source().names;
    let created = names.variable(first.place.node);
    let created = created.map(|variable| first.at(names.created_at(variable)));
    let is_mut = |code: Code| matches!(code.kind(), Kind::Binding { mutable: true, .. });
    created.is_some_and(is_mut) || is_mutable_reference(first)
}

/// Whether some code is a variable such as `header: &mut Header`, or the `row` in
/// `for row in rows.iter_mut()`.
fn is_mutable_reference(code: Code) -> bool {
    /// How many variables to follow. Real code has a few.
    const MAX: usize = 10;

    let mut code = code;
    for _ in 0..MAX {
        let created_by = code.created_by();
        let is_variable = matches!(code.kind(), Kind::Path { .. });
        let Some(by) = created_by.filter(|_| is_variable) else {
            return false;
        };
        let from = match *by.kind() {
            Kind::Param { mutable: true, .. } => return true,
            Kind::For { over, .. } => Some(by.at(over)),
            // The `row` in `rows.iter_mut().for_each(|row| ..)`.
            Kind::Param { .. } => by
                .parent()
                .filter(|closure| matches!(closure.kind(), Kind::Closure { .. }))
                .and_then(|closure| closure.parent()?.receiver()),
            Kind::Arm { .. } => by.parent().and_then(|parent| match *parent.kind() {
                Kind::Match { on, .. } => Some(parent.at(on)),
                _ => None,
            }),
            _ => by.value(),
        };
        let Some(from) = from else {
            return false;
        };
        if gives_mutable(from) {
            return true;
        }
        code = from;
    }
    false
}

/// Whether some code is like `&mut rows` or `rows.iter_mut().enumerate()`. What is in a field
/// after that can be a plain number.
fn gives_mutable(code: Code) -> bool {
    let is_field = |code: &Code| matches!(code.kind(), Kind::Field { .. } | Kind::Index { .. });
    let parts = std::iter::successors(Some(code), |&code| inner(code));
    let mut parts = parts.take_while(|part| !is_field(part));
    parts.any(|part| match part.kind() {
        Kind::Borrow { mutable, .. } => *mutable,
        Kind::MethodCall { .. } => part.name().ends_with("_mut"),
        _ => false,
    })
}
