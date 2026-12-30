//! Finds the maximum that a `match` makes sure of, as in `match count { 0..=100 => .., _ => return }`.

use zeroday_ast::{Kind, ends};

use super::checks::{Check, Part, compared, limited_if, rest};
use super::helpers::{Helpers, Limited};
use crate::Code;

/// So that a `match` with thousands of arms does not take forever. Of more limits, only the
/// first ones count.
const MAX_BEFORE: usize = 5;

/// What each arm of a `match` limits, and what is limited after all of it.
pub(super) fn checks_of_match<'a>(code: Code<'a>, helpers: &Helpers<'a>) -> Vec<Check<'a>> {
    let Kind::Match { on, arms } = code.kind() else {
        return Vec::new();
    };
    let on = code.at(*on);
    let mut found = Vec::new();
    // What the arms before say, because the code did not go there.
    let mut before: Vec<Limited> = Vec::new();
    // What all arms say that go on after the `match`.
    let mut after: Option<Vec<Limited>> = None;
    for arm in arms.iter().map(|&arm| code.at(arm)) {
        let Kind::Arm {
            pattern,
            guard,
            body,
        } = *arm.kind()
        else {
            continue;
        };
        let (pattern, body) = (arm.at(pattern), arm.at(body));
        let mut here = before.clone();
        here.extend(in_range(pattern, on));
        // The arm can have a name of its own for the value, as in `n => load(n)`.
        let own = pattern.variable_uses().first().copied();
        let own = own.filter(|_| matches!(pattern.kind(), Kind::Binding { .. }));
        for limited in &here {
            let part = Part::all_of(body);
            let number = own.filter(|_| limited.number == on).into_iter();
            for number in number.chain([limited.number]) {
                let limited = Limited {
                    number,
                    ..limited.clone()
                };
                found.push(Check { limited, part });
            }
        }
        if !leaves(body) {
            after = Some(match after {
                None => here,
                Some(mut after) => {
                    after.retain(|one| here.iter().any(|other| is_same(one, other)));
                    after
                }
            });
        }
        if let Some(guard) = guard.filter(|_| takes_all(pattern)) {
            let others = limited_if(arm.at(guard), false, helpers).into_iter();
            before.extend(others.map(|limited| {
                let is_own = limited.number.created_by() == Some(arm);
                let is_own = is_own && matches!(limited.number.kind(), Kind::Path { .. });
                Limited {
                    number: if is_own { on } else { limited.number },
                    ..limited
                }
            }));
            before.truncate(MAX_BEFORE);
        }
    }
    let after = after.unwrap_or_default().into_iter();
    let part = rest(code);
    found.extend(after.map(|limited| Check { limited, part }));
    found
}

/// What `1..=100` or `n @ 1..=100` says about a value.
fn in_range<'a>(pattern: Code<'a>, on: Code<'a>) -> Vec<Limited<'a>> {
    let range = match *pattern.kind() {
        Kind::Binding {
            inner: Some(inner), ..
        } => pattern.at(inner),
        _ => pattern,
    };
    let Some((min, Some(max))) = range.range_ends() else {
        return Vec::new();
    };
    let min = min.map(|min| compared(range, min, Some(on)));
    let max = compared(range, on, Some(max));
    min.into_iter().chain([max]).collect()
}

/// Whether a pattern is `_` or a name, so that only the `if` after it decides.
fn takes_all(pattern: Code) -> bool {
    match pattern.kind() {
        // `[]` has no parts either.
        Kind::Pattern { path: None, parts } => parts.is_empty() && pattern.text().starts_with('_'),
        Kind::Binding { inner: None, .. } => true,
        _ => false,
    }
}

/// Whether an arm always leaves the function or the loop, also without a block as in
/// `_ => return`.
fn leaves(body: Code) -> bool {
    match body.kind() {
        Kind::Return { .. } | Kind::Break { .. } | Kind::Continue { .. } => true,
        _ => {
            let end = ends(body.project(), body.place);
            body.always_leaves() || end.is_some_and(|(_, is_sure)| is_sure)
        }
    }
}

fn is_same(a: &Limited, b: &Limited) -> bool {
    (a.number, a.by, a.check, &a.field) == (b.number, b.by, b.check, &b.field)
}
