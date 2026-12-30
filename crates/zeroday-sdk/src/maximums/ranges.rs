//! Compares numbers that are written in the code, and finds the largest one of a range.

use zeroday_ast::{Kind, Literal};

use super::checks::compared;
use super::helpers::Limited;
use crate::Code;

/// What `1..=100`, `n @ 1..=100` or `0 | 5..=100` says about a value.
pub(super) fn in_range<'a>(pattern: Code<'a>, on: Code<'a>) -> Vec<Limited<'a>> {
    let Some((min, max)) = ends_of(pattern) else {
        return Vec::new();
    };
    let min = min.map(|min| compared(pattern, min, Some(on)));
    let max = compared(pattern, on, Some(max));
    min.into_iter().chain([max]).collect()
}

/// The smallest and the largest number that fits to a pattern. `None` if nobody knows the largest
/// one.
fn ends_of(pattern: Code<'_>) -> Option<(Option<Code<'_>>, Code<'_>)> {
    let mut found: Option<(Option<Code>, Code)> = None;
    let mut todo = vec![pattern];
    while let Some(part) = todo.pop() {
        let (min, max) = match part.kind() {
            Kind::Binding {
                inner: Some(inner), ..
            } => {
                todo.push(part.at(*inner));
                continue;
            }
            Kind::AnyOf { options } => {
                todo.extend(options.iter().map(|&option| part.at(option)));
                continue;
            }
            Kind::Literal(Literal::Number) => (Some(part), part),
            _ => {
                let (min, max) = part.range_ends()?;
                (min, max?)
            }
        };
        found = Some(match found {
            None => (min, max),
            Some((least, most)) => {
                let least = least.zip(min).and_then(|(a, b)| in_order(a, b));
                (least.map(|[least, _]| least), in_order(most, max)?[1])
            }
        });
    }
    found
}

/// Two numbers with the larger one at the end, if we know which one that is.
fn in_order<'a>(a: Code<'a>, b: Code<'a>) -> Option<[Code<'a>; 2]> {
    match (is_at_most(a, b), is_at_most(b, a)) {
        (true, _) => Some([a, b]),
        (_, true) => Some([b, a]),
        _ => None,
    }
}

/// Whether we know that a number is not larger than another one.
pub(super) fn is_at_most(number: Code, other: Code) -> bool {
    let is_smaller = || Some(largest(number)? <= numbers(other)?.into_iter().min()?);
    number.text() == other.text() || is_smaller() == Some(true)
}

/// The largest number that some code can stand for. `None` if nobody knows one of them.
pub(super) fn largest(code: Code) -> Option<u128> {
    numbers(code)?.into_iter().max()
}

fn numbers(code: Code) -> Option<Vec<u128>> {
    code.possible_numbers().into_iter().collect()
}

/// What `count.min(MAX)` cannot be larger than, if some code is that. These are both of its
/// parts.
pub(super) fn cut_to(code: Code) -> Option<Vec<Code>> {
    let args = code.args();
    let by = match (code.kind(), code.name(), &args[..]) {
        (Kind::MethodCall { .. }, "min", &[max])
        | (Kind::MethodCall { .. }, "clamp", &[_, max]) => {
            vec![code.receiver()?, max]
        }
        (Kind::Call { .. }, "min", &[a, b]) => vec![a, b],
        (&Kind::Binary { op, left, right }, ..) => {
            let [left, right] = [left, right].map(|side| code.at(side));
            match code.text_of(op) {
                "%" => vec![left, right],
                "&" if matches!(right.kind(), Kind::Literal(_)) => vec![left, right],
                _ => return None,
            }
        }
        _ => return None,
    };
    code.sure_targets().is_empty().then_some(by)
}
