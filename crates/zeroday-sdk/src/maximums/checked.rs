//! What one function says about its numbers.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use zeroday_ast::Kind;

use super::Maximum;
use super::changes::{Changes, ChangesIn, Effect};
use super::checks::{Check, checks, limited_if};
use super::helpers::{CheckHelpers, Limited};
use super::names::Name;
use super::ranges::cut_to;
use super::values::{is_fixed, is_positive, is_signed, is_value};
use crate::Code;

/// So that strange code does not take forever. What is over these has no limit.
const MAX_USES: usize = 100_000;
/// How often a function can change a number, or make sure that it is not less than zero.
const MAX_CHANGES: usize = 50;

pub(super) struct Checked<'a> {
    pub function: Code<'a>,
    pub checks: Vec<Check<'a>>,
    /// From where to where a number is not less than another one such as zero.
    not_negative: HashMap<Name<'a>, Vec<Range<usize>>>,
    filters: Vec<Maximum<'a>>,
}

impl<'a> Checked<'a> {
    pub fn of(function: Code<'a>, helpers: &CheckHelpers<'a>, changes: &Changes<'a>) -> Self {
        helpers.start_function();
        let checks = own_code(function).flat_map(|code| checks(code, helpers));
        let checks: Vec<Check> = checks.take(MAX_USES).collect();
        let mut not_negative: HashMap<Name, Vec<Range<usize>>> = HashMap::new();
        let known = checks.iter();
        let known = known.filter_map(|check| Some((check, check.limited.not_negative()?)));
        let known: Vec<(&Check, Name)> = known.collect();
        // Most functions have none, and then nobody has to know what changes.
        if !known.is_empty() {
            let changes = changes.in_function(function);
            for (check, name) in known {
                if let Some(end) = end_of(check, &name, &changes, Effect::Written) {
                    let parts = not_negative.entry(name).or_default();
                    parts.push(check.region.start..end);
                }
            }
        }
        Checked {
            function,
            checks,
            not_negative,
            filters: own_code(function)
                .flat_map(|code| filtered(code, helpers))
                .collect(),
        }
    }

    /// Whether the function answers with `true` or `false`, maybe in a `Result`.
    pub fn is_question(&self) -> bool {
        let result = self.function.result();
        result.is_some_and(|result| result.inside().any(|part| part.text() == "bool"))
    }

    /// Whether a number can be less than zero at some byte of the file, as far as we know.
    /// `-1 as usize` is huge.
    pub fn can_be_negative(&self, limited: &Limited<'a>, at: usize) -> bool {
        limited.is_signed && !self.is_not_negative(&limited.name(), at)
    }

    fn is_not_negative(&self, name: &Name<'a>, at: usize) -> bool {
        let parts = self.not_negative.get(name).into_iter().flatten();
        let mut parts = parts.take(MAX_CHANGES);
        parts.any(|part| part.start <= at && at <= part.end)
    }

    pub fn maximums(&self, changes: &Changes<'a>) -> Vec<Maximum<'a>> {
        let mut all: Vec<Maximum> = own_code(self.function)
            .filter_map(|code| self.cut(code))
            .chain(self.filters.iter().cloned())
            .collect();
        if self.checks.is_empty() {
            return all;
        }
        let mut uses: HashMap<Name, Vec<Code>> = HashMap::new();
        for code in own_code(self.function).filter(|&code| is_value(code)) {
            uses.entry(Name::of(code)).or_default().push(code);
        }
        let changes = changes.in_function(self.function);
        let mut left = MAX_USES;
        for check in &self.checks {
            let own = check.limited.name();
            // By whether something else decides about the number, and whether it can be negative.
            let mut found: BTreeMap<(bool, bool), Vec<Code>> = BTreeMap::new();
            for (name, is_sure) in check.limited.names() {
                let Some(end) = end_of(check, &name, &changes, Effect::Smaller) else {
                    continue;
                };
                // After `let all = n * 4; if all < 0 { return; }`, `n -= 1` does not change `all`.
                let same_sign = match name == own {
                    true => Some(end),
                    false => end_of(check, &name, &changes, Effect::Written),
                };
                let safe = uses.get(&name).into_iter().flatten().copied();
                for one in safe.filter(|one| (check.region.start..end).contains(&one.range().start))
                {
                    let at = one.range().start;
                    let has_same_sign = same_sign.is_some_and(|end| at < end);
                    let is_negative = self.can_be_negative(&check.limited, at)
                        || check.limited.is_signed && !has_same_sign;
                    let group = found.entry((!is_sure, is_negative)).or_default();
                    group.push(one);
                }
            }
            left = left.saturating_sub(found.values().map(Vec::len).sum());
            if left == 0 {
                break;
            }
            for ((is_unsure, can_be_negative), mut uses) in found {
                uses.sort_unstable_by_key(|code| code.range().start);
                all.push(Maximum {
                    check: check.limited.check,
                    by: check.limited.by.into_iter().collect(),
                    uses,
                    is_signed: check.limited.is_signed,
                    can_be_negative,
                    is_sure: !is_unsure,
                });
            }
        }
        all
    }

    /// Something like `count.min(MAX)`, that is not larger than any of its parts.
    fn cut(&self, code: Code<'a>) -> Option<Maximum<'a>> {
        let by = cut_to(code)?;
        let is_signed = |part: Code<'a>| is_signed(part) && !is_fixed(part);
        let is_negative = |&part: &Code<'a>| {
            let place = code.range().start;
            let is_checked = self.is_not_negative(&Name::of(part), place) || is_positive(part);
            is_signed(part) && !is_checked
        };
        Some(Maximum {
            check: code,
            is_signed: by.iter().any(|&part| is_signed(part)),
            can_be_negative: !is_positive(code) && by.iter().any(is_negative),
            by,
            uses: vec![code],
            is_sure: true,
        })
    }
}

/// What `wanted.filter(|&count| count <= MAX)` gives, if some code is that.
fn filtered<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Maximum<'a>> {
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
    let is_checked = not_negative.any(|name| is_input(&name));
    // The input of a closure mostly has no type, but what it comes from can have one.
    let is_signed = code.inside().any(|part| is_value(part) && is_signed(part));
    let all = limited.iter().filter_map(|limited| {
        let mut names = limited.names().into_iter();
        let (_, is_sure) = names.find(|(name, _)| is_input(name))?;
        Some(Maximum {
            check: limited.check,
            by: limited.by.into_iter().collect(),
            uses: vec![code],
            is_signed,
            can_be_negative: is_signed && !is_checked,
            is_sure,
        })
    });
    all.collect()
}

/// Where a check says nothing about a number any more, because of a change after it that can do
/// harm. `None` if it never says anything, or if there are too many changes.
fn end_of<'a>(
    check: &Check<'a>,
    name: &Name<'a>,
    changes: &ChangesIn<'a>,
    harmless: Effect,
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
fn own_code<'a>(function: Code<'a>) -> impl Iterator<Item = Code<'a>> {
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
