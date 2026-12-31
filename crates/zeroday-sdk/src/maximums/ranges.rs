//! Compares numbers that are written in the code, and knows what loops over ranges say.

use zeroday_ast::{Gives, Kind, gives};

use super::asked::limits_of;
use super::helpers::{Limited, compared, index_in_data};
use super::values::{gives_the_number, is_never_negative, is_unsigned};
use crate::Code;
use crate::comparison::{Value, gives_each, range_of, within};
use crate::number::Cast;

/// What a loop such as `for i in 0..count` says. `(0..count).map(|i| ..)` is one too.
pub(super) struct Loop<'a> {
    /// That is something about the `i`, but also about the `count`. It is at least 1 if somebody
    /// gets into the loop.
    pub said: Vec<Limited<'a>>,
    /// What runs for each `i`.
    pub body: Code<'a>,
}

impl<'a> Loop<'a> {
    pub fn of(code: Code<'a>) -> Option<Self> {
        let (pattern, over, body) = match *code.kind() {
            Kind::For {
                pattern,
                over,
                body,
                ..
            } => (code.at(pattern), code.at(over), code.at(body)),
            Kind::MethodCall { receiver, .. } if gives_each(code.name()) => {
                let &[closure] = &code.args()[..] else {
                    return None;
                };
                let input = *closure.params().first()?;
                (input.pattern(), code.at(receiver), closure.body()?)
            }
            _ => return None,
        };
        if over.name() == "enumerate" && over.receiver().is_some_and(goes_through_data) {
            let index = only_first(pattern)?;
            let said = vec![index_in_data(over, index)];
            return Some(Loop { said, body });
        }
        let range = range_of(over)?;
        let is_all = matches!(
            pattern.unwrapped().kind(),
            Kind::Binding { inner: None, .. }
        );
        let uses = pattern.variable_uses();
        let number = uses.first().filter(|_| is_all);
        let asked = number.map(|&number| within(range, number, range, range));
        let asked = asked.into_iter().flatten();
        let mut said: Vec<Limited> = asked.flat_map(limits_of).collect();
        if let Some((Some(start), Some(end))) = range.range_ends() {
            said.extend(compared(range, start, end, !range.range_includes_end()));
        }
        Some(Loop { said, body })
    }
}

/// The first use of the `i` in `(i, row)`.
fn only_first(pattern: Code<'_>) -> Option<Code<'_>> {
    let Kind::Pattern { path: None, parts } = pattern.kind() else {
        return None;
    };
    let first = pattern.at(*parts.first()?);
    let is_plain = matches!(first.kind(), Kind::Binding { inner: None, .. });
    first.variable_uses().first().copied().filter(|_| is_plain)
}

/// Whether an iterator goes through something that is in memory already, as `rows.iter().rev()`
/// does. So it cannot give more than there is.
pub(super) fn goes_through_data(iterator: Code) -> bool {
    start_of_data(iterator).is_some()
}

/// The `rows.iter()` in `rows.iter().rev()`. See [`goes_through_data`].
pub(super) fn start_of_data(iterator: Code<'_>) -> Option<Code<'_>> {
    /// So that strange code does not take forever.
    const MAX_STEPS: usize = 20;

    let is_same = |code: &Code| {
        matches!(
            code.name(),
            "by_ref"
                | "cloned"
                | "copied"
                | "enumerate"
                | "filter"
                | "filter_map"
                | "inspect"
                | "map"
                | "peekable"
                | "rev"
                | "skip"
                | "skip_while"
                | "step_by"
                | "take"
                | "take_while"
                | "zip"
        )
    };
    let mut calls = std::iter::successors(Some(iterator), |code| code.receiver());
    let first = calls.by_ref().take(MAX_STEPS).find(|code| !is_same(code));
    first.filter(|code| {
        let starts = matches!(
            code.name(),
            "char_indices"
                | "chars"
                | "chunks"
                | "chunks_exact"
                | "drain"
                | "iter"
                | "iter_mut"
                | "keys"
                | "values"
                | "values_mut"
                | "windows"
        );
        // A file has these too, and can go on for a long time.
        let is_of_text = || matches!(code.name(), "bytes" | "lines") && is_text(code.receiver());
        let starts = (starts && code.receiver().is_some()) || is_of_text();
        starts && code.sure_targets().is_empty()
    })
}

fn is_text(code: Option<Code>) -> bool {
    let ty = code.and_then(Code::type_of);
    ty.is_some_and(|ty| matches!(ty.name.rsplit("::").next(), Some("String" | "str")))
}

/// Whether we know that a number is not larger than another one.
pub(super) fn is_at_most(number: Code, other: Code) -> bool {
    Value::of(number) == Value::of(other)
        || largest(number)
            .zip(smallest(other))
            .is_some_and(|(number, other)| number <= other)
}

/// What some code is never larger than, such as 100 for `count.min(100)`. It can be less than zero,
/// if we do not know the number itself. `None` if nobody knows it.
pub(super) fn largest(code: Code) -> Option<u128> {
    /// So that strange code does not take forever.
    const MAX_PARTS: usize = 20;

    let mut found: Option<u128> = None;
    // The second one is how much less than that it is.
    let mut todo = vec![(code, 0)];
    for _ in 0..MAX_PARTS {
        let Some((code, less)) = todo.pop() else {
            break;
        };
        match largest_written(code) {
            Some(number) => {
                let number = number.saturating_sub(less);
                found = Some(found.map_or(number, |found| found.min(number)));
            }
            None => {
                let parts = not_smaller(code).into_iter();
                todo.extend(parts.map(|(part, more)| (part, less + more)));
            }
        }
    }
    found
}

/// The parts of some code that are never smaller than all of it, and how much larger they are at
/// least.
fn not_smaller(code: Code<'_>) -> Vec<(Code<'_>, u128)> {
    let is_known = |side: &Code| side.is_known_number();
    let mut parts = match *code.kind() {
        Kind::Binary { op, left, right } => {
            let [left, right] = [left, right].map(|side| code.at(side));
            return match code.text_of(op) {
                // `5 % -8` is 5, and `-13 & 0xff` is 243.
                "%" => {
                    let left = Some((left, 0)).filter(|(left, _)| is_unsigned(*left));
                    let right = Some((right, 1)).filter(|(right, _)| is_known(right));
                    left.into_iter().chain(right).collect()
                }
                "&" => {
                    let sides = [left, right].into_iter();
                    let sides = sides.filter(|side| is_known(side) || is_unsigned(*side));
                    sides.map(|side| (side, 0)).collect()
                }
                _ => Vec::new(),
            };
        }
        Kind::Cast { value, ty } => {
            let value = code.at(value);
            let cast = Cast::of(value, code.at(ty));
            let is_kept = cast.is_some_and(|cast| cast.keeps_maximum(is_never_negative(value)));
            return Vec::from_iter(is_kept.then_some((value, 0)));
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            match (code.name(), code.receiver(), &code.args()[..]) {
                ("min", Some(left), &[right]) | ("min", None, &[left, right]) => vec![left, right],
                ("clamp", Some(_), &[_, max]) => vec![max],
                ("from" | "try_from", None, &[value]) => vec![value],
                (name, Some(value), _)
                    if gives_the_number(name) && gives(name) != Some(Gives::InsideOr) =>
                {
                    vec![value]
                }
                _ => Vec::new(),
            }
        }
        _ => return Vec::from_iter(code.unwrapped_once().map(|inside| (inside, 0))),
    };
    // One of the project can do anything.
    if !parts.is_empty() && !code.sure_targets().is_empty() {
        parts.clear();
    }
    parts.into_iter().map(|part| (part, 0)).collect()
}

/// The largest number that some code can stand for, if we know all of them.
pub(super) fn largest_written(code: Code) -> Option<u128> {
    numbers(code)?.into_iter().max()
}

/// The same for the smallest one.
pub(super) fn smallest(code: Code) -> Option<u128> {
    numbers(code)?.into_iter().min()
}

fn numbers(code: Code) -> Option<Vec<u128>> {
    code.possible_numbers().into_iter().collect()
}
