//! Finds the maximum or minimum that a `match` makes sure of, as in `match count { 0..=100 => .., _ => return }`.

use zeroday_ast::{Answer, Kind};

use super::checks::{Check, Region, answers_if, limited_by_all, rest};
use super::helpers::{CheckHelpers, Limited};
use super::names::Name;
use crate::Code;

/// So that a `match` with thousands of arms does not take forever. Of the arms before an arm,
/// only the first ones count.
const MAX_BEFORE: usize = 50;

/// What each arm of a `match` limits, and what is limited after all of it.
pub(super) fn checks_of_match<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Check<'a>> {
    let Kind::Match { on, arms } = code.kind() else {
        return Vec::new();
    };
    let on = code.at(*on);
    // Another build does not have an arm with `#[cfg(unix)]`, and nobody asks its guard then.
    let tree = &code.source().tree;
    let missing = arms.iter().filter(|&&arm| tree.is_conditional(arm));
    let missing: Vec<_> = missing.map(|&arm| code.at(arm).range()).collect();
    let is_missing = |answer: &Answer| {
        let start = code.at(answer.question).range().start;
        missing.iter().any(|arm| arm.contains(&start))
    };
    let mut found = Vec::new();
    // What all arms say that go on after the `match`.
    let mut after: Option<Vec<Limited>> = None;
    let mut ways = Vec::new();
    for arm in arms.iter().map(|&arm| code.at(arm)) {
        let Kind::Arm {
            pattern,
            guard,
            body,
        } = *arm.kind()
        else {
            continue;
        };
        let guard = guard.map(|guard| arm.at(guard));
        let answers = answers_if(guard.unwrap_or(arm.at(pattern)), true, code, helpers);
        let answers = answers.into_iter().filter(|answer| !is_missing(answer));
        let is_own = |answer: &Answer| arm.range().contains(&arm.at(answer.question).range().start);
        let (own, mut answers): (Vec<Answer>, Vec<_>) = answers.partition(is_own);
        answers.truncate(MAX_BEFORE);
        answers.extend(own);
        let here = limited_by_all(answers, on, helpers);
        let (pattern, body) = (arm.at(pattern), arm.at(body));
        let own = pattern.variable_uses().first().copied();
        let own = own.filter(|_| matches!(pattern.kind(), Kind::Binding { .. }));
        for limited in &here {
            let region = Region::all_of(body);
            let is_on = limited.field.is_empty() && Name::of(limited.number) == Name::of(on);
            let number = own.filter(|_| is_on).into_iter();
            for number in number.chain([limited.number]) {
                let limited = Limited {
                    number,
                    ..limited.clone()
                };
                let ways = Vec::from_iter(guard);
                found.push(Check {
                    limited,
                    region,
                    ways,
                });
            }
        }
        if !body.always_leaves() {
            ways.extend(guard);
            ways.push(body);
            after = Some(match after {
                None => here,
                Some(mut after) => {
                    after.retain(|one| here.iter().any(|other| is_same(one, other)));
                    after
                }
            });
        }
    }
    let after = after.unwrap_or_default().into_iter();
    let region = rest(code);
    found.extend(after.map(|limited| Check {
        limited,
        region,
        ways: ways.clone(),
    }));
    found
}

fn is_same(a: &Limited, b: &Limited) -> bool {
    (a.number, a.by, a.check, a.end, &a.field) == (b.number, b.by, b.check, b.end, &b.field)
}
