//! Finds out what a function makes sure of, such as `fn check(count: u64) -> Result<(), Error>`.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{ExitKind, Kind, Literal};

use super::changes::Changes;
use super::checked::Checked;
use super::checks::{Check, Region, limited_if};
use super::helpers::{By, CheckHelpers, Limited, Outcome, Promise};
use super::names::{Field, Name};
use super::others::Known;
use super::same::Same;
use super::values::is_length;
use crate::comparison::Harmless;
use crate::{Code, Exit, ProjectCx};

/// How many functions can be between a number and its check.
const MAX_DEPTH: usize = 3;

/// So that strange code does not take forever. What is over this makes sure of nothing.
const MAX_CHECKS: usize = 200;

/// What each function says about its numbers, also with the help of other functions.
pub(super) fn checked<'a>(cx: &ProjectCx<'a>, changes: &Changes<'a>) -> Vec<Checked<'a>> {
    let mut checked: HashMap<Code, Checked> = HashMap::new();
    let mut helpers = CheckHelpers::default();
    let mut todo = cx.functions();
    for depth in 0.. {
        let new = todo.iter();
        checked.extend(new.map(|&function| (function, Checked::of(function, &helpers, changes))));
        if depth == MAX_DEPTH || todo.is_empty() {
            break;
        }
        let mut callers = Vec::new();
        for function in todo {
            let promises = promises(&checked[&function], &helpers, changes, depth > 0);
            if promises.is_empty() || helpers.has(function) {
                continue;
            }
            let mut calls = function.sure_callers();
            // With one function for each system, all of them have to check it.
            calls.retain(|call| call.sure_targets() == [function]);
            callers.extend(calls.iter().filter_map(|call| call.function()));
            helpers.add(function, promises, &calls);
        }
        callers.sort_unstable_by_key(|code| code.place);
        callers.dedup();
        todo = callers;
    }
    let mut checked: Vec<Checked> = checked.into_values().collect();
    checked.sort_unstable_by_key(|function| function.function.place);
    checked
}

fn promises<'a>(
    checked: &Checked<'a>,
    helpers: &CheckHelpers<'a>,
    changes: &Changes<'a>,
    calls_one: bool,
) -> Vec<Promise<'a>> {
    helpers.start_function();
    let function = checked.function;
    let params = function.params();
    // `count <= MAX` and `check(count)` can be the last value, without an `if`.
    let is_answer = calls_one || checked.is_question();
    let can_check = !checked.checks.is_empty() || is_answer;
    if params.is_empty() || !can_check {
        return Vec::new();
    }
    let same = Same::new(function, changes.changed_in(function));
    let inputs = Inputs {
        function,
        params,
        same,
    };
    let known = checked.checks.iter();
    let known = known.map(|check| (check, inputs.promises(&check.limited)));
    let known: Vec<(&Check, Vec<(Known, Promise)>)> = known
        .filter(|(_, all)| !all.is_empty())
        .take(MAX_CHECKS)
        .collect();
    if known.is_empty() && !is_answer {
        return Vec::new();
    }
    let exits = function.exits_without(|_| false);
    let outcomes = [Outcome::Any, Outcome::Good, Outcome::True, Outcome::False];
    let mut found = Vec::new();
    for outcome in outcomes {
        let mut left: Option<Vec<Promise>> = None;
        for exit in exits.iter().filter(|exit| can_be(**exit, outcome)) {
            let value = value(*exit, outcome);
            let end = Region::end_of(exit.code);
            let before = known.iter().filter(|(check, _)| check.region.has(end));
            let before = before.flat_map(|(_, all)| {
                all.iter().map(|(known, promise)| Promise {
                    is_signed: checked.can_be_negative(known, exit.code),
                    ..promise.clone()
                })
            });
            let mut here: Vec<Promise> = before.collect();
            let by_value = match outcome {
                Outcome::Any => Vec::new(),
                Outcome::Good => helpers.limited_after(value, outcome),
                Outcome::True => limited_if(value, true, helpers),
                Outcome::False => limited_if(value, false, helpers),
            };
            let new = by_value.iter().flat_map(|limited| inputs.promises(limited));
            let new: Vec<(Known, Promise)> = new.collect();
            let not_negative = new.iter().filter(|(known, _)| known.says_not_negative());
            let not_negative: HashSet<&Name> = not_negative.map(|(known, _)| &known.name).collect();
            here.extend(new.iter().map(|(known, promise)| Promise {
                is_signed: checked.can_be_negative(known, value)
                    && !not_negative.contains(&known.name),
                ..promise.clone()
            }));
            left = Some(match left {
                None => here,
                Some(mut left) => {
                    left.retain_mut(|promise| {
                        let other = here.iter().find(|one| one.is_same(promise));
                        promise.is_signed |= other.is_some_and(|one| one.is_signed);
                        other.is_some()
                    });
                    left
                }
            });
        }
        let left = left.unwrap_or_default().into_iter();
        found.extend(left.map(|promise| Promise { outcome, ..promise }));
    }
    found
}

/// What an exit gives back. For `true` and `false`, that is the `x` in `Ok(x)`.
pub(super) fn value(exit: Exit<'_>, outcome: Outcome) -> Code<'_> {
    let value = exit.value().unwrap_or(exit.code);
    let is_question = matches!(outcome, Outcome::False | Outcome::True);
    match (value.name(), &value.args()[..]) {
        ("Ok" | "Some", &[inside]) if is_question => inside,
        _ => value,
    }
}

/// Whether a function can have this outcome where it ends.
pub(super) fn can_be(exit: Exit, outcome: Outcome) -> bool {
    let value = value(exit, outcome);
    let is_bool =
        |text| matches!(value.kind(), Kind::Literal(Literal::Bool)) && value.text() == text;
    match (exit.kind, outcome) {
        (ExitKind::Panic, _) => false,
        (_, Outcome::Any) => true,
        (ExitKind::Error, _) => false,
        (_, Outcome::Good) => value.name() != "None",
        (_, Outcome::True) => !is_bool("false"),
        (_, Outcome::False) => !is_bool("true"),
    }
}

/// The inputs of a function, and what it changes.
struct Inputs<'a> {
    function: Code<'a>,
    params: Vec<Code<'a>>,
    same: Same<'a>,
}

impl<'a> Inputs<'a> {
    /// The inputs that a check limits, or a part of one such as `self.count`.
    fn promises(&self, limited: &Limited<'a>) -> Vec<(Known<'a>, Promise<'a>)> {
        let by = limited.by.map_or(By::Nothing, |by| self.by(limited, by));
        let names = limited.names().into_iter();
        // What a function knows about `count as u32` does not help who calls it.
        let names = names.filter(|known| known.cast_to.is_none());
        let all = names.filter_map(|known| {
            let since = known.since.unwrap_or(limited.since);
            let harmless = known.harmless();
            let changes = self.same.changes(&known.name, harmless);
            let (input, field) = self
                .input(&known.name, since, harmless)
                .filter(|_| limited.is_untouched(&changes))?;
            let promise = Promise {
                outcome: Outcome::Any,
                input,
                field,
                parts_of_length: known.parts_of_length,
                by: by.clone(),
                end: known.end,
                check: limited.check,
                is_sure: known.is_sure,
                is_signed: known.is_signed,
            };
            Some((known, promise))
        });
        all.collect()
    }

    /// What the caller knows about something that a number was compared with.
    fn by(&self, limited: &Limited<'a>, by: Code<'a>) -> By<'a> {
        let value = by.without_casts();
        // `let count = rows.len();`, for `rows` that cannot change.
        let is_fixed = |length: &Code| length.receiver().is_some_and(Code::is_fixed_variable);
        let length = value.only_value().filter(|&value| is_length(value));
        let value = length.filter(is_fixed).unwrap_or(value);
        let is_length = limited.by_length.is_some() || is_length(value);
        let name = limited.by_length.clone();
        let name = name.unwrap_or_else(|| Name::of(value));
        let harmless = match is_length && limited.end.is_most() {
            // It is no problem if the list gets longer after that.
            true => Harmless::Larger { surely: false },
            false => Harmless::Nothing,
        };
        match self.input(&name, limited.by_since, harmless) {
            Some((input, field)) if field.is_empty() => By::Input(input),
            Some((input, field)) if is_length && !limited.is_by_changed => By::Length {
                length: by,
                input,
                field,
            },
            _ => By::Code(by),
        }
    }

    /// The input that a name starts with, and the rest of the name. `None` if it can be another
    /// value than the one that the caller has. After the check, a change can be `harmless`.
    fn input(
        &self,
        name: &Name<'a>,
        since: Code<'a>,
        harmless: Harmless,
    ) -> Option<(Code<'a>, Field<'a>)> {
        let (created_by, field) = name.parts()?;
        if !self.params.contains(&created_by) {
            return None;
        }
        let Kind::Param {
            pattern, mutable, ..
        } = *created_by.kind()
        else {
            return None;
        };
        let is_plain = matches!(
            created_by.at(pattern).kind(),
            Kind::Binding { inner: None, .. }
        );
        let is_changed = || {
            let before = self.same.changes(name, Harmless::Nothing);
            !self.same.is_same(&before, self.function, since)
                || !self.same.changes(name, harmless).never()
        };
        let is_same = is_plain && (field.is_empty() || !mutable) && !is_changed();
        is_same.then(|| (created_by, field.clone()))
    }
}
