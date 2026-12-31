//! Which numbers have a maximum or a minimum because another one has it.

use super::far::End;
use super::larger::larger_values;
use super::names::Name;
use super::smaller::smaller_values;
use super::values::{is_signed, parts_of_length};
use crate::Code;

/// So that strange code does not take forever.
const MAX_NAMES: usize = 50;

/// Something that we know about a number because of a check.
#[derive(Clone, Debug)]
pub(super) struct Known<'a> {
    pub name: Name<'a>,
    pub end: End,
    /// Whether nothing else decides how large it can be. See [`Value::is_sure`].
    pub is_sure: bool,
    /// Whether it can be less than zero, as far as this check knows. Only a maximum says so.
    pub is_signed: bool,
    /// Where the number was read, if that was before the check. In
    /// `let all = count * 4; if all > MAX { return; }`, that is the end of the `count`.
    pub since: Option<Code<'a>>,
    /// See [`Limited::parts_of_length`](super::helpers::Limited::parts_of_length).
    pub parts_of_length: usize,
}

/// A value that is in the code that a check is about, and what the check says about it.
pub(super) struct Value<'a> {
    pub code: Code<'a>,
    /// Whether nothing else decides how large it can be. After `a - b <= MAX`, that depends on
    /// `b` too, and after `a * b <= MAX`, one of them can be zero. After `a * 4 <= MAX`, `a` can
    /// still be huge, because a release build starts again at zero if the result is too large for
    /// the type.
    pub is_sure: bool,
    pub end: End,
}

/// The names of all values that we know something about if a check says this about some code.
/// With `let total = count * 4`, that is also `count` for `total`.
pub(super) fn known_names<'a>(code: Code<'a>, end: End) -> Vec<Known<'a>> {
    let mut names: Vec<Known> = Vec::new();
    let mut todo = vec![(code, true, end, false)];
    while let Some((code, is_sure, end, is_before)) = todo.pop()
        && names.len() < MAX_NAMES
    {
        let values = match end {
            End::Most(_) => smaller_values(code, end),
            End::Least(_) | End::NotZero => larger_values(code, end),
        };
        for value in values {
            let known = Known {
                name: Name::of(value.code),
                end: value.end,
                is_sure: is_sure && value.is_sure,
                is_signed: value.end.is_most() && is_signed(value.code),
                since: is_before.then_some(value.code),
                parts_of_length: parts_of_length(value.code),
            };
            let is_sure = known.is_sure;
            match names.iter_mut().find(|one| one.name == known.name) {
                Some(before) if before.is_sure || !is_sure => continue,
                Some(before) => *before = known,
                None => names.push(known),
            }
            let from = value.code.always_made_from();
            todo.extend(from.map(|from| (from, is_sure, value.end, true)));
        }
    }
    names
}
