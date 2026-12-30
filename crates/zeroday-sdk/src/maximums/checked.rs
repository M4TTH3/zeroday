//! What one function says about its numbers.

use std::collections::HashMap;

use zeroday_ast::Kind;

use super::Maximum;
use super::changes::{Changes, ChangesIn};
use super::checks::{Check, Part, checks, cut_to};
use super::helpers::{Helpers, Limited};
use super::names::Name;
use super::values::{is_fixed, is_positive, is_signed, is_value};
use crate::Code;

/// So that strange code does not take forever. What is over these has no limit.
const MAX_USES: usize = 100_000;
/// How often a function can change a number, or make sure that it is not less than zero.
const MAX_CHANGES: usize = 50;

pub(super) struct Checked<'a> {
    pub function: Code<'a>,
    pub checks: Vec<Check<'a>>,
    /// Where a number is not less than another one such as zero.
    not_negative: HashMap<Name<'a>, Vec<Part<'a>>>,
}

impl<'a> Checked<'a> {
    pub fn of(function: Code<'a>, helpers: &Helpers<'a>) -> Self {
        let checks = own_code(function).flat_map(|code| checks(code, helpers));
        let checks: Vec<Check> = checks.take(MAX_USES).collect();
        let mut not_negative: HashMap<Name, Vec<Part>> = HashMap::new();
        for check in &checks {
            if let Some(name) = check.limited.not_negative() {
                not_negative.entry(name).or_default().push(check.part);
            }
        }
        Checked {
            function,
            checks,
            not_negative,
        }
    }

    /// Whether the function answers with `true` or `false`.
    pub fn is_question(&self) -> bool {
        let result = self.function.result();
        result.is_some_and(|result| result.text() == "bool")
    }

    /// Whether a number can be less than zero at some byte of the file, as far as we know.
    /// `-1 as usize` is huge.
    pub fn can_be_negative(&self, limited: &Limited<'a>, at: usize) -> bool {
        limited.is_signed && !self.is_not_negative(&limited.name(), at)
    }

    fn is_not_negative(&self, name: &Name<'a>, at: usize) -> bool {
        let parts = self.not_negative.get(name).into_iter().flatten();
        let mut parts = parts.take(MAX_CHANGES);
        parts.any(|part| part.start <= at && at <= part.end())
    }

    pub fn maximums(&self, changes: &Changes<'a>) -> Vec<Maximum<'a>> {
        let mut all: Vec<Maximum> = own_code(self.function)
            .filter_map(|code| self.cut(code))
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
            let mut maximum = Maximum {
                check: check.limited.check,
                by: check.limited.by.into_iter().collect(),
                uses: Vec::new(),
                can_be_negative: self.can_be_negative(&check.limited, check.part.end()),
                is_sure: true,
            };
            let mut unsure = Vec::new();
            for (name, is_sure) in check.limited.names() {
                let Some(end) = end_of(check, &name, &changes) else {
                    continue;
                };
                let safe = uses.get(&name).into_iter().flatten().copied();
                let safe = safe.filter(|one| (check.part.start..end).contains(&one.range().start));
                match is_sure {
                    true => maximum.uses.extend(safe),
                    false => unsure.extend(safe),
                }
            }
            left = left.saturating_sub(maximum.uses.len() + unsure.len());
            if left == 0 {
                break;
            }
            let other = Maximum {
                uses: unsure,
                is_sure: false,
                ..maximum.clone()
            };
            for mut found in [maximum, other] {
                if !found.uses.is_empty() {
                    found.uses.sort_unstable_by_key(|code| code.range().start);
                    all.push(found);
                }
            }
        }
        all
    }

    /// Something like `count.min(MAX)`, that is not larger than any of its parts.
    fn cut(&self, code: Code<'a>) -> Option<Maximum<'a>> {
        let by = cut_to(code)?;
        let is_negative = |&part: &Code<'a>| {
            let place = code.range().start;
            let is_checked = self.is_not_negative(&Name::of(part), place) || is_positive(part);
            is_signed(part) && !is_checked && !is_fixed(part)
        };
        Some(Maximum {
            check: code,
            can_be_negative: !is_positive(code) && by.iter().any(is_negative),
            by,
            uses: vec![code],
            is_sure: true,
        })
    }
}

/// Where a number can be larger again, because of a change after the check. `None` if there are
/// too many changes.
fn end_of<'a>(check: &Check<'a>, name: &Name<'a>, changes: &ChangesIn<'a>) -> Option<usize> {
    let changes: Vec<Code> = changes.of(name).take(MAX_CHANGES + 1).collect();
    let start = check.limited.since.unwrap_or(check.part.start);
    let places = changes
        .iter()
        .filter_map(|&change| starts_after(change, start));
    let end = places.min().unwrap_or(check.part.end());
    (changes.len() <= MAX_CHANGES).then(|| end.min(check.part.end()))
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
