//! What a value is, as far as somebody knows.

use super::facts::Facts;
use super::patterns::is_condition;
use crate::allowed::{only_asks_if_good, shape_of};
use crate::{Code, Kind, Literal};

#[derive(Clone, Copy, Debug)]
pub(super) struct Case<'a> {
    /// How many `Ok(..)` or `Some(..)` are around it for sure.
    pub good: usize,
    pub inside: Inside<'a>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Inside<'a> {
    /// It can be anything, also one more `Ok(..)` or an `Err(..)`.
    Unknown,
    Is(bool),
    /// An `Err(..)` or a `None`.
    Bad,
    /// It fits this pattern, such as `Event::Login(_)` or `1 | 2`.
    Fits(Code<'a>),
}

impl<'a> Case<'a> {
    pub const UNKNOWN: Self = Case::good(0, Inside::Unknown);
    pub const BAD: Self = Case::good(0, Inside::Bad);
    pub const GOOD: Self = Case::good(1, Inside::Unknown);

    pub const fn good(good: usize, inside: Inside<'a>) -> Self {
        Case { good, inside }
    }

    pub const fn is(is: bool) -> Self {
        Case::good(0, Inside::Is(is))
    }

    /// The same in some more `Ok(..)`.
    pub fn in_good(self, more: usize) -> Self {
        Case {
            good: self.good + more,
            ..self
        }
    }

    /// The `x` of an `Ok(x)`. `None` for an `Err(..)`.
    pub fn content(self) -> Option<Self> {
        match (self.good, self.inside) {
            (0, Inside::Unknown) => Some(self),
            (0, _) => None,
            (good, inside) => Some(Case::good(good - 1, inside)),
        }
    }

    /// Whether it is an `Ok` or `Some`, if we know that.
    pub fn is_good(self) -> Option<bool> {
        match self.inside {
            _ if self.good > 0 => Some(true),
            Inside::Bad => Some(false),
            _ => None,
        }
    }

    pub fn as_bool(self) -> Option<bool> {
        match self.inside {
            Inside::Is(is) if self.good == 0 => Some(is),
            _ => None,
        }
    }

    /// Whether two values are the same. Two errors can be, but nobody knows.
    pub fn is_same(self, other: Self) -> Option<bool> {
        let both = self.good.min(other.good);
        let [one, other] = [self, other].map(|case| Case::good(case.good - both, case.inside));
        match (one.as_bool(), other.as_bool()) {
            (Some(one), Some(other)) => Some(one == other),
            _ => (one.is_good()? != other.is_good()?).then_some(false),
        }
    }

    /// What is written in the code, such as `Ok(false)`, and the code of the part that is not
    /// known.
    pub fn written(code: Code<'a>) -> (Self, Code<'a>) {
        let mut good = 0;
        let mut at = code;
        loop {
            let args = at.args();
            at = match (at.kind(), at.is_for_good()) {
                (Kind::Block { label: None, .. }, _) => match last_line(at) {
                    Some(last) => last,
                    None => break,
                },
                (Kind::Call { .. }, Some(true)) if args.len() == 1 => {
                    good += 1;
                    args[0]
                }
                (Kind::Call { .. } | Kind::Path { .. }, Some(false)) => {
                    return (Case::BAD.in_good(good), at);
                }
                (Kind::Literal(Literal::Bool), _) => {
                    return (Case::is(at.text() == "true").in_good(good), at);
                }
                _ => break,
            };
        }
        (Case::UNKNOWN.in_good(good), at)
    }
}

/// The last value of a block, if there is one for all systems.
fn last_line(block: Code<'_>) -> Option<Code<'_>> {
    let Kind::Block { value, .. } = *block.kind() else {
        return None;
    };
    let value = value.filter(|&value| !block.source().tree.is_conditional(value))?;
    Some(block.at(value))
}

/// Every value that means yes, or every value that means no. Then whether we know all about them.
pub(super) fn cases_of(code: Code<'_>, yes: bool) -> (Vec<Case<'_>>, bool) {
    if is_condition(code) {
        return (vec![Case::is(yes)], true);
    }
    let anything = vec![Case::UNKNOWN];
    let ty = code.type_of();
    let ty = ty.as_ref().map(|ty| ty.awaited().unwrap_or(ty));
    let shape = match ty {
        Some(ty) => shape_of(code, ty),
        None => Some((0, None)),
    };
    // It can never say no, or nobody knows what a no is.
    let Some((good, has_bool)) = shape else {
        return (anything, false);
    };
    let (good, has_bool) = match has_bool {
        Some(has_bool) => (good, Some(has_bool)),
        None => by_use(code, good),
    };
    if good == 0 && has_bool != Some(true) {
        // Nobody looks at it, so the same runs after each answer.
        return (anything, true);
    }
    let content = match (has_bool, yes) {
        (Some(true), is) => Some(Inside::Is(is)),
        (Some(false), false) => None,
        _ => Some(Inside::Unknown),
    };
    let content = content.map(|inside| Case::good(good, inside));
    let bad = (0..good).map(|good| Case::BAD.in_good(good));
    let cases = bad.filter(|_| !yes).chain(content);
    (cases.collect(), has_bool.is_some())
}

/// How many `Ok(..)` or `Some(..)` there are around the answer, and whether there is a `bool` in
/// there, if the code around it says so.
fn by_use(code: Code<'_>, at_least: usize) -> (usize, Option<bool>) {
    let asked = Facts::after(code, Case::UNKNOWN, &[]).asked;
    let good = at_least.max(asked.good).max(asked.bool_in.unwrap_or(0));
    let has_bool = match asked.bool_in {
        Some(inside) if inside == good => Some(true),
        _ if asked.others_in.contains(&good) || only_asks_if_good(code, good.max(1)) => Some(false),
        _ => None,
    };
    (good, has_bool)
}
