//! What one function says about its numbers.

use std::collections::HashMap;
use std::ops::Range;

use zeroday_ast::Kind;

use super::bounds::{Bound, bounds};
use super::changes::{Changes, ChangesIn, Effect};
use super::checks::{Check, checks, checks_in_condition, limited_if};
use super::given::given_by;
use super::helpers::{CheckHelpers, Limited};
use super::names::Name;
use super::values::{is_positive, is_signed, is_value};
use crate::Code;

/// So that strange code does not take forever. What is over these has no limit.
const MAX_CHECKS: usize = 100_000;
/// How often a function can change a number, or make sure that it is not less than zero.
const MAX_CHANGES: usize = 50;

pub(super) struct Checked<'a> {
    pub function: Code<'a>,
    pub checks: Vec<Check<'a>>,
    /// From where to where a number is not less than another one such as zero.
    not_negative: HashMap<Name<'a>, Vec<Range<usize>>>,
    /// What code such as `count.min(MAX)` says about its own value.
    pub given: Vec<Limited<'a>>,
}

impl<'a> Checked<'a> {
    pub fn of(function: Code<'a>, helpers: &CheckHelpers<'a>, changes: &Changes<'a>) -> Self {
        helpers.start_function();
        let checks = own_code(function).flat_map(|code| checks(code, helpers));
        // There can be a lot of these, and they only count for a small part of the function. So
        // they come last.
        let small = own_code(function).flat_map(|code| checks_in_condition(code, helpers));
        let checks: Vec<Check> = checks.chain(small).take(MAX_CHECKS).collect();
        let mut not_negative: HashMap<Name, Vec<Range<usize>>> = HashMap::new();
        let known = checks.iter();
        let known = known.filter_map(|check| Some((check, check.limited.not_negative()?)));
        let known: Vec<(&Check, Name)> = known.collect();
        // Most functions have none, and then nobody has to know what changes.
        if !known.is_empty() {
            let changes = changes.in_function(function);
            for (check, name) in known {
                if let Some(end) = end_of(check, &name, &changes, Some(Effect::Written)) {
                    let parts = not_negative.entry(name).or_default();
                    parts.push(check.region.start..end);
                }
            }
        }
        let mut checked = Checked {
            function,
            checks,
            not_negative,
            given: Vec::new(),
        };
        for code in own_code(function) {
            let given = given_by(code)
                .into_iter()
                .map(|limited| checked.with_sign(limited));
            let given: Vec<Limited> = given.chain(filtered(code, helpers)).collect();
            checked.given.extend(given);
        }
        checked
    }

    /// Whether the function answers with `true` or `false`, maybe in a `Result`.
    pub fn is_question(&self) -> bool {
        let result = self.function.result();
        result.is_some_and(|result| result.inside().any(|part| part.text() == "bool"))
    }

    /// Whether a number can be less than zero at some byte of the file, as far as we know.
    /// `-1 as usize` is huge.
    pub fn can_be_negative(&self, limited: &Limited<'a>, at: usize) -> bool {
        limited.is_signed && !limited.is_positive && !self.is_not_negative(&limited.name(), at)
    }

    fn is_not_negative(&self, name: &Name<'a>, at: usize) -> bool {
        let parts = self.not_negative.get(name).into_iter().flatten();
        let mut parts = parts.take(MAX_CHANGES);
        parts.any(|part| part.start <= at && at <= part.end)
    }

    /// The same for something like `count.min(MAX)`, if nothing in it can be less than zero.
    fn with_sign(&self, limited: Limited<'a>) -> Limited<'a> {
        let place = limited.number.range().start;
        let is_negative = |by: Code<'a>| {
            let is_checked = || self.is_not_negative(&Name::of(by), place) || is_positive(by);
            is_signed(by) && !is_checked()
        };
        let sides = sides_of(limited.number).into_iter();
        let is_positive = limited.is_positive || !sides.chain(limited.by).any(is_negative);
        Limited {
            is_positive,
            ..limited
        }
    }

    /// Everything that the function makes sure of.
    pub fn bounds(&self, changes: &Changes<'a>) -> Vec<Bound<'a>> {
        // Most functions have none, and then nobody has to know what changes.
        if self.checks.is_empty() && self.given.is_empty() {
            return Vec::new();
        }
        bounds(self, changes.in_function(self.function))
    }
}

/// Both numbers in `a.min(b)`.
fn sides_of(code: Code<'_>) -> Vec<Code<'_>> {
    match *code.kind() {
        Kind::Binary { left, right, .. } => vec![code.at(left), code.at(right)],
        _ => code.receiver().into_iter().chain(code.args()).collect(),
    }
}

/// What `wanted.filter(|&count| count <= MAX)` gives, if some code is that.
fn filtered<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Limited<'a>> {
    let args = code.args();
    let &[closure] = &args[..] else {
        return Vec::new();
    };
    let is_filter = code.name() == "filter" && code.sure_targets().is_empty();
    let (Some(body), &[input]) = (closure.body(), &closure.params()[..]) else {
        return Vec::new();
    };
    if !is_filter {
        return Vec::new();
    }
    let limited = limited_if(body, true, helpers);
    let is_input = |name: &Name<'a>| {
        let parts = name.parts();
        parts.is_some_and(|(by, field)| by == input && field.is_empty())
    };
    let mut not_negative = limited.iter().filter_map(Limited::not_negative);
    let is_positive = not_negative.any(|name| is_input(&name));
    // The input of a closure mostly has no type, but what it comes from can have one.
    let is_signed = code.inside().any(|part| is_value(part) && is_signed(part));
    let all = limited.into_iter().filter_map(|limited| {
        let mut names = limited.names().into_iter();
        let known = names.find(|known| is_input(&known.name))?;
        Some(Limited {
            number: code,
            field: Vec::new(),
            parts_of_length: 0,
            end: known.end,
            is_sure: known.is_sure,
            is_signed: is_signed && known.end.is_most(),
            is_positive,
            ..limited
        })
    });
    all.collect()
}

/// Where a check says nothing about a number any more, because of a change after it that can do
/// harm. `None` if it never says anything, or if there are too many changes.
pub(super) fn end_of<'a>(
    check: &Check<'a>,
    name: &Name<'a>,
    changes: &ChangesIn<'a>,
    harmless: Option<Effect>,
) -> Option<usize> {
    let changes = changes.of(name, harmless);
    let changes: Vec<Code> = changes.take(MAX_CHANGES + 1).collect();
    let first_after = |start| {
        let places = changes.iter();
        places
            .filter_map(|&change| starts_after(change, start))
            .min()
    };
    let between = &check.limited.between;
    let is_in_a_way = |change: &Code| check.ways.iter().any(|way| way.contains(*change));
    let is_changed = first_after(between.start).is_some_and(|place| place < between.end)
        || changes.iter().any(is_in_a_way);
    if is_changed || changes.len() > MAX_CHANGES {
        return None;
    }
    let end = first_after(check.region.start).unwrap_or(check.region.end());
    Some(end.min(check.region.end()))
}

/// Where a change counts from, if that is after `start`. In a loop, that is where the loop
/// starts, because it can run again.
fn starts_after(change: Code, start: usize) -> Option<usize> {
    let loops = change.around().filter(|code| {
        let kind = code.kind();
        matches!(
            kind,
            Kind::Loop { .. } | Kind::While { .. } | Kind::For { .. }
        )
    });
    let places = loops.chain([change]).map(|code| code.range().start);
    places.filter(|&place| place >= start).min()
}

/// The code of a function, without that of a function inside of it.
pub(super) fn own_code<'a>(function: Code<'a>) -> impl Iterator<Item = Code<'a>> {
    let mut end = 0;
    function.inside().filter(move |&code| {
        let range = code.range();
        if code != function && range.start >= end && matches!(code.kind(), Kind::Function { .. }) {
            end = range.end;
            return false;
        }
        range.start >= end
    })
}
