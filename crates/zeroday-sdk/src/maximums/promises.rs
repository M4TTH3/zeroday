//! Finds out what a function makes sure of, such as `fn check(count: u64) -> Result<(), Error>`.

use std::collections::HashMap;

use zeroday_ast::{ExitKind, Kind, Literal};

use super::bounds::harmless;
use super::changes::{Changes, ChangesIn, Effect};
use super::checked::Checked;
use super::checks::{Check, limited_if};
use super::helpers::{By, CheckHelpers, Limited, Outcome, Promise};
use super::names::{Field, Name};
use super::values::is_signed;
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
    let changes = changes.in_function(function);
    let inputs = Inputs { params, changes };
    let known = checked.checks.iter();
    let known = known.map(|check| {
        let is_negative = checked.can_be_negative(&check.limited, check.region.end());
        (check, inputs.promises(&check.limited, is_negative))
    });
    let known: Vec<(&Check, Vec<Promise>)> = known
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
            let before = known.iter().filter(|(check, _)| {
                let (exit, all) = (exit.code.range(), check.region.code.range());
                all.start <= exit.start && check.region.start <= exit.end && exit.end <= all.end
            });
            let mut here: Vec<Promise> = before.flat_map(|(_, all)| all).cloned().collect();
            let by_value = match outcome {
                Outcome::Any => Vec::new(),
                Outcome::Good => helpers.limited_after(value, outcome),
                Outcome::True => limited_if(value, true, helpers),
                Outcome::False => limited_if(value, false, helpers),
            };
            let not_negative = by_value.iter().filter_map(Limited::not_negative);
            let not_negative: Vec<Name> = not_negative.collect();
            for limited in &by_value {
                let is_negative = checked.can_be_negative(limited, value.range().start)
                    && !not_negative.contains(&limited.name());
                here.extend(inputs.promises(limited, is_negative));
            }
            left = Some(match left {
                None => here,
                Some(mut left) => {
                    left.retain(|promise| here.iter().any(|one| one.is_same(promise)));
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
fn value(exit: Exit<'_>, outcome: Outcome) -> Code<'_> {
    let value = match *exit.code.kind() {
        Kind::Return { value: Some(value) } => exit.code.at(value),
        _ => exit.code,
    };
    let is_question = matches!(outcome, Outcome::False | Outcome::True);
    match (value.name(), &value.args()[..]) {
        ("Ok" | "Some", &[inside]) if is_question => inside,
        _ => value,
    }
}

/// Whether a function can have this outcome where it ends.
fn can_be(exit: Exit, outcome: Outcome) -> bool {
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
    params: Vec<Code<'a>>,
    changes: ChangesIn<'a>,
}

impl<'a> Inputs<'a> {
    /// The inputs that a check limits, or a part of one such as `self.count`.
    fn promises(&self, limited: &Limited<'a>, can_be_negative: bool) -> Vec<Promise<'a>> {
        let by = match limited.by {
            None => By::Nothing,
            Some(by) => {
                let input = self.input(&Name::of(by.without_casts()), limited, || None);
                let input = input.filter(|(_, field)| field.is_empty());
                input.map_or(By::Code(by), |(input, _)| By::Input(input))
            }
        };
        let names = limited.names().into_iter();
        let all = names.filter_map(|known| {
            let harmless = || harmless(known.end, || is_signed(limited.number));
            let (input, field) = self.input(&known.name, limited, harmless)?;
            Some(Promise {
                outcome: Outcome::Any,
                input,
                field,
                parts_of_length: known.parts_of_length,
                by,
                end: known.end,
                check: limited.check,
                is_sure: known.is_sure,
                is_signed: can_be_negative,
            })
        });
        all.collect()
    }

    /// The input that a name starts with, and the rest of the name. `None` if it can be another
    /// value than the one that the caller has. After the check, a change can be `harmless`.
    fn input(
        &self,
        name: &Name<'a>,
        limited: &Limited<'a>,
        harmless: impl FnOnce() -> Option<Effect>,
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
        let place = limited.check.range().start;
        let is_before = |change: Code| change.range().start < place;
        let is_changed = || {
            self.changes.of(name, None).any(is_before)
                || self.changes.of(name, harmless()).next().is_some()
        };
        let is_same = is_plain && (field.is_empty() || !mutable) && !is_changed();
        is_same.then(|| (created_by, field.clone()))
    }
}
