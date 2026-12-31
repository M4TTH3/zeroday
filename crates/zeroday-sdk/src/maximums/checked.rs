//! What one function says about its numbers.

use std::collections::HashMap;
use std::sync::Arc;

use zeroday_ast::Kind;

use super::bounds::{Bound, bounds};
use super::changes::Changes;
use super::checks::{Check, Region, checks, checks_in_condition, limited_if};
use super::far::End;
use super::given::{given_by, sides_of};
use super::helpers::{CheckHelpers, Limited};
use super::names::Name;
use super::others::Known;
use super::spans::Spans;
use super::values::{is_never_negative, is_signed, is_value};
use crate::Code;
use crate::comparison::{Harmful, Harmless, Step, steps_to};

/// So that strange code does not take forever. What is over these has no limit.
const MAX_CHECKS: usize = 100_000;
/// How often a function can make sure that a number is not less than zero.
const MAX_SIGNS: usize = 50;

pub(super) struct Checked<'a> {
    pub function: Code<'a>,
    pub checks: Vec<Check<'a>>,
    /// Where a number is not less than another one such as zero.
    not_negative: HashMap<Name<'a>, Vec<NotNegative<'a>>>,
    /// What code such as `count.min(MAX)` says about its own value.
    pub given: Vec<Limited<'a>>,
    /// Every `if` and `match` that gives a value to something else.
    pub choices: Vec<Code<'a>>,
    /// What all callers make sure of.
    pub from_callers: Vec<Check<'a>>,
}

/// A number that is not less than zero in a part of a function.
struct NotNegative<'a> {
    region: Region<'a>,
    since: Option<Step>,
    /// Everything that can change that.
    changes: Arc<Harmful>,
}

impl<'a> NotNegative<'a> {
    /// Whether that is so for the value that the number has in some code, and in all of a region.
    fn is_so(&self, at: Code, region: Region) -> bool {
        self.region.start <= region.start
            && region.end() <= self.region.end()
            && self
                .since
                .as_ref()
                .is_some_and(|since| self.changes.is_same(at, since, &steps_to(at)))
    }
}

impl<'a> Checked<'a> {
    pub fn of(function: Code<'a>, helpers: &CheckHelpers<'a>, changes: &Changes<'a>) -> Self {
        helpers.start_function();
        let checks = own_code(function).flat_map(|code| checks(code, helpers));
        // There can be a lot of these, and they only count for a small part of the function. So
        // they come last.
        let small = own_code(function).flat_map(|code| checks_in_condition(code, helpers));
        let checks: Vec<Check> = checks.chain(small).take(MAX_CHECKS).collect();
        let mut not_negative: HashMap<Name, Vec<NotNegative>> = HashMap::new();
        // Only a minimum says that a number is not less than zero.
        for check in checks.iter().filter(|check| !check.limited.end.is_most()) {
            let limited = &check.limited;
            for known in limited.names() {
                if !is_not_negative(known.end) {
                    continue;
                }
                let changes = changes.changed_in(function);
                let changes = changes.harmful(function, &(&known.name).into(), Harmless::Written);
                let all = not_negative.entry(known.name).or_default();
                if limited.is_untouched(&changes) && all.len() < MAX_SIGNS {
                    let since = known.since.unwrap_or(limited.since);
                    all.push(NotNegative {
                        region: check.region,
                        since: steps_to(since).into_iter().next(),
                        changes,
                    });
                }
            }
        }
        let mut checked = Checked {
            function,
            checks,
            not_negative,
            given: Vec::new(),
            choices: Vec::new(),
            from_callers: Vec::new(),
        };
        for code in own_code(function) {
            if is_choice(code) {
                checked.choices.push(code);
            }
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

    /// Whether a number can be less than zero in some code, as far as we know. `-1 as usize` is
    /// huge.
    pub fn can_be_negative(&self, known: &Known<'a>, at: Code<'a>) -> bool {
        known.is_signed && !self.is_not_negative(&known.name, at)
    }

    pub fn is_not_negative(&self, name: &Name<'a>, at: Code<'a>) -> bool {
        self.is_not_negative_in(name, at, Region::end_of(at))
    }

    /// The same for the value that the number has in some code, if somebody checks it before a
    /// region. In `let k = i; if i < 0 { return; }`, that is so for the `k` after it.
    pub fn is_not_negative_in(&self, name: &Name<'a>, at: Code<'a>, region: Region<'a>) -> bool {
        let mut known = self.not_negative.get(name).into_iter().flatten();
        known.any(|known| known.is_so(at, region))
    }

    /// The same for something like `count.min(MAX)`, if nothing in it can be less than zero.
    fn with_sign(&self, limited: Limited<'a>) -> Limited<'a> {
        let is_fine = |by: Code<'a>| {
            is_never_negative(by) || self.is_not_negative(&Name::of(by), limited.number)
        };
        let mut sides = sides_of(limited.number).into_iter().chain(limited.by);
        let is_positive = limited.is_positive || sides.all(is_fine);
        Limited {
            is_positive,
            ..limited
        }
    }

    /// Everything that the function makes sure of.
    pub fn bounds(&self, changes: &Changes<'a>, spans: &mut Spans<'a>) -> Vec<Bound<'a>> {
        // Most functions have none, and then nobody has to know what changes.
        let has_checks = !self.checks.is_empty() || !self.from_callers.is_empty();
        if !has_checks && self.given.is_empty() && !spans.has_sources(self) {
            return Vec::new();
        }
        bounds(self, changes.changed_in(self.function), spans)
    }
}

/// Whether something gets the value of this `if` or `match`. One that is the last thing in another
/// one, or in a function, belongs to that.
fn is_choice(code: Code) -> bool {
    let is_part = |around: Code| {
        matches!(
            around.kind(),
            Kind::Arm { .. }
                | Kind::Block { .. }
                | Kind::Closure { .. }
                | Kind::Function { .. }
                | Kind::If { .. }
                | Kind::Match { .. }
        )
    };
    let gives = matches!(code.kind(), Kind::If { .. } | Kind::Match { .. });
    gives && !code.parent().is_none_or(is_part)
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
    let known: Vec<Known> = limited.iter().flat_map(Limited::names).collect();
    let mut not_negative = known.iter().filter(|known| is_not_negative(known.end));
    let is_positive = not_negative.any(|known| is_input(&known.name));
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
            since: code,
            by_since: code,
            ..limited
        })
    });
    all.collect()
}

/// Whether a number with this minimum is not less than zero.
pub(super) fn is_not_negative(end: End) -> bool {
    matches!(end, End::Least(far) if far.number.is_some())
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
