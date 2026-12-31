//! Which numbers have a maximum or a minimum because another one has it.

use zeroday_ast::Kind;

use super::far::End;
use super::larger::larger_values;
use super::names::Name;
use super::smaller::smaller_values;
use super::values::{is_signed, is_value, parts_of_length};
use crate::Code;
use crate::comparison::Harmless;
use crate::number::NumberType;

/// So that strange code does not take forever.
const MAX_NAMES: usize = 50;

/// Whether a check also goes well if there is no number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Missing<'a> {
    Never,
    /// As after `if all > Some(MAX) { return; }`. A huge `count` has no `count.checked_mul(4)`, so
    /// with `let all = count.checked_mul(4);`, this says something about `all`, and nothing about
    /// the `count`.
    Number,
    /// This closure did not run then, as in `if all.is_some_and(|all| all > MAX) { return; }`. So
    /// it says nothing about a variable from outside.
    Closure(Code<'a>),
}

impl<'a> Missing<'a> {
    /// If both are so. `None` for something that is too rare to follow.
    pub fn and(self, other: Self) -> Option<Self> {
        match (self, other) {
            (Missing::Never, one) | (one, Missing::Never) => Some(one),
            _ => None,
        }
    }

    /// Whether a check still says something about a variable or a part of it.
    pub fn has(self, name: &Name<'a>) -> bool {
        let Missing::Closure(closure) = self else {
            return true;
        };
        let created_by = name.own.as_ref().and_then(|own| own.created_by);
        created_by.is_some_and(|by| by.around().any(|around| around == closure))
    }
}

/// Something that we know about a number because of a check.
#[derive(Clone, Debug)]
pub(super) struct Known<'a> {
    pub name: Name<'a>,
    /// If this is only about something like `count as u32`, that type. It says nothing about the
    /// `count`, which can be a lot larger.
    pub cast_to: Option<NumberType>,
    pub end: End,
    /// Whether nothing else decides how large it can be. See [`Value::is_sure`].
    pub is_sure: bool,
    /// Whether it has a sign, as far as we know. Only a maximum says so.
    pub is_signed: bool,
    /// See [`Value::is_positive`].
    pub is_positive: bool,
    /// Where the number was read, if that was before the check. In
    /// `let all = count * 4; if all > MAX { return; }`, that is the end of the `count`.
    pub since: Option<Code<'a>>,
    /// See [`Limited::parts_of_length`](super::helpers::Limited::parts_of_length).
    pub parts_of_length: usize,
    /// Whether this is only so if there is a number. See [`Missing`].
    pub can_be_missing: bool,
}

impl Known<'_> {
    /// Whether the number is not less than zero because of this.
    pub fn says_not_negative(&self) -> bool {
        let has_minimum = matches!(self.end, End::Least(far) if far.number.is_some());
        self.cast_to.is_none() && (self.is_positive || has_minimum)
    }

    /// A change that keeps this maximum or minimum. If we only asked for something that is not zero,
    /// nobody knows how large it is.
    pub fn harmless(&self) -> Harmless {
        match self.end {
            // `count as u32` can get larger if the `count` gets smaller.
            _ if self.cast_to.is_some() => Harmless::Nothing,
            End::Most(_) => Harmless::Smaller { surely: false },
            End::Least(_) => Harmless::Larger { surely: false },
            End::NotZero => Harmless::Nothing,
        }
    }

    /// The code that this is about where somebody uses the number. For something like `count as u32`,
    /// that is all of it, and `None` if the use has another cast or none.
    pub fn at<'a>(&self, number: Code<'a>) -> Option<Code<'a>> {
        let Some(ty) = self.cast_to else {
            return Some(number);
        };
        let around = number.parent()?;
        match *around.kind() {
            Kind::Cast { value, ty: to } if around.at(value) == number => {
                let is_it = NumberType::named(around.at(to).text()) == Some(ty);
                is_it.then_some(around)
            }
            _ => None,
        }
    }
}

/// A value that is in the code that a check is about, and what the check says about it.
pub(super) struct Value<'a> {
    pub code: Code<'a>,
    /// See [`Known::cast_to`].
    pub cast_to: Option<NumberType>,
    /// Whether nothing else decides how large it can be. After `a - b <= MAX`, that depends on
    /// `b` too, and after `a * b <= MAX`, one of them can be zero. After `a * 4 <= MAX`, `a` can
    /// still be huge, because a release build starts again at zero if the result is too large for
    /// the type.
    pub is_sure: bool,
    /// Whether it is not less than zero, as after `count as usize <= MAX`. There, `-1` is huge.
    pub is_positive: bool,
    pub end: End,
    /// Whether this is only so if there is a number, as after `size.unwrap_or(0) <= MAX`.
    pub can_be_missing: bool,
}

/// The names of all values that we know something about if a check says this about some code.
/// With `let total = count * 4`, that is also `count` for `total`.
pub(super) fn known_names<'a>(code: Code<'a>, end: End, missing: Missing<'a>) -> Vec<Known<'a>> {
    let mut names: Vec<Known> = Vec::new();
    let mut todo = vec![(code, true, end, false, missing)];
    while let Some((code, is_sure, end, is_before, missing)) = todo.pop()
        && names.len() < MAX_NAMES
    {
        // For a missing `page.limit`, nobody can use the number. `count.checked_mul(4)` is
        // missing if the `count` is huge.
        if missing == Missing::Number && !is_value(code.unwrapped()) {
            continue;
        }
        let values = match end {
            End::Most(_) => smaller_values(code, end),
            End::Least(_) | End::NotZero => larger_values(code, end),
        };
        for value in values {
            let name = Name::of(value.code);
            let here = match value.can_be_missing {
                true => missing.and(Missing::Number),
                false => Some(missing),
            };
            let Some(here) = here.filter(|_| missing.has(&name)) else {
                continue;
            };
            let known = Known {
                name,
                cast_to: value.cast_to,
                end: value.end,
                is_sure: is_sure && value.is_sure,
                is_signed: value.end.is_most()
                    && value
                        .cast_to
                        .map_or_else(|| is_signed(value.code), NumberType::is_signed),
                is_positive: value.is_positive,
                since: is_before.then_some(value.code),
                parts_of_length: match value.cast_to {
                    Some(_) => 0,
                    None => parts_of_length(value.code),
                },
                can_be_missing: here != Missing::Never,
            };
            let is_sure = known.is_sure;
            let is_same =
                |one: &&mut Known| (&one.name, one.cast_to) == (&known.name, known.cast_to);
            match names.iter_mut().find(is_same) {
                Some(before) if before.is_sure || !is_sure => continue,
                Some(before) => *before = known,
                None => names.push(known),
            }
            let from = match value.cast_to {
                None => read_from(value.code, here),
                Some(_) => None,
            };
            todo.extend(from.map(|(from, missing)| (from, is_sure, value.end, true, missing)));
        }
    }
    names
}

/// What a variable has all of its value from. That is the `b` in `let a = b`,
/// `b.is_some_and(|a| ..)` and `match b { Some(a) => .. }`. It also says if the `b` can be missing.
fn read_from<'a>(variable: Code<'a>, missing: Missing<'a>) -> Option<(Code<'a>, Missing<'a>)> {
    let made_from = variable.always_made_from().map(|from| (from, missing));
    made_from.or_else(|| {
        let by = variable.created_by()?;
        let from = match *by.kind() {
            Kind::Param { .. } => {
                let closure = by.parent()?;
                // An iterator has a `map` and a `filter` too, and that is no number.
                let asks = ["is_none_or", "is_ok_and", "is_some_and", "map_or"];
                let is_option = asks.contains(&closure.parent()?.name());
                let from = closure.runs_for().filter(|_| is_option)?.0;
                let is_it = missing == Missing::Closure(closure);
                (from, if is_it { Missing::Number } else { missing })
            }
            Kind::Arm { .. } => match *by.parent()?.kind() {
                Kind::Match { on, .. } => (by.at(on), missing),
                _ => return None,
            },
            _ => return None,
        };
        is_all_of(by.pattern()).then_some(from)
    })
}

/// Whether a pattern is a name that never changes, or one in a `Some(..)`.
fn is_all_of(pattern: Code) -> bool {
    let inside = match *pattern.kind() {
        Kind::Pattern { ref parts, .. } if parts.len() == 1 => {
            (pattern.is_for_good() == Some(true)).then(|| pattern.at(parts[0]))
        }
        _ => Some(pattern),
    };
    let is_name = |code: Code| {
        matches!(
            code.kind(),
            Kind::Binding {
                mutable: false,
                inner: None,
                ..
            }
        )
    };
    inside.is_some_and(is_name)
}
