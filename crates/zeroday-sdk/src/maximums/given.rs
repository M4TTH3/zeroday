//! What some code says about the number or the text that it gives, as `count.min(MAX)` does.

use zeroday_ast::Kind;

use super::far::{End, Far};
use super::helpers::{Limited, given, given_length, index_in_data};
use super::ranges::{goes_through_data, largest, smallest};
use super::texts::has_characters;
use super::values::{is_fixed, is_length, is_positive, is_signed, is_unsigned};
use crate::Code;
use crate::number::NumberType;

/// Everything that some code says about what it gives.
pub(super) fn given_by(code: Code<'_>) -> Vec<Limited<'_>> {
    let mut found = Vec::new();
    match *code.kind() {
        Kind::Binary { op, left, right } => {
            let sides = [left, right].map(|side| code.at(side));
            found = by_operator(code, code.text_of(op), sides);
        }
        // `text[..100]`
        Kind::Index { index, .. } => found.extend(by_range(code, code.at(index))),
        Kind::Call { .. } | Kind::MethodCall { .. } => found = by_call(code),
        _ => {}
    }
    found
}

fn by_operator<'a>(code: Code<'a>, op: &str, sides: [Code<'a>; 2]) -> Vec<Limited<'a>> {
    let [left, right] = sides;
    match op {
        "%" => remainder(code, sides),
        "&" if matches!(right.kind(), Kind::Literal(_)) => {
            // `-13 & 0xff` is 243.
            let left = (!is_signed(left)).then_some((left, Far::SAME));
            at_most(code, left.into_iter().chain([(right, Far::SAME)]))
        }
        "+" => sum(code, sides),
        // `-2 | 1` is `-1`.
        "|" if is_signed(left) => {
            let is_set = smallest(right).is_some_and(|number| number > 0);
            Vec::from_iter(is_set.then(|| given(code, right, End::NotZero)))
        }
        "|" => Vec::from_iter(at_least(code, right)),
        _ => Vec::new(),
    }
}

fn by_call(code: Code<'_>) -> Vec<Limited<'_>> {
    let args = code.args();
    let sides = match (code.receiver(), &args[..]) {
        (Some(left), &[right, ..]) => [left, right],
        (None, &[left, right]) => [left, right],
        _ => return Vec::new(),
    };
    let [left, right] = sides;
    let is_method = code.receiver().is_some();
    let found = match (code.name(), args.len()) {
        ("min", _) => at_most(code, [(left, Far::SAME), (right, Far::SAME)]),
        ("max", _) => sides
            .into_iter()
            .filter_map(|by| at_least(code, by))
            .collect(),
        ("clamp", 2) if is_method => {
            // It can be larger than the left one, but only if that was less than the right one.
            let least = largest(right).filter(|&least| least > 0 || is_unsigned(left));
            let mut found = at_most(code, [(args[1], Far::SAME)]);
            found.extend(least.and_then(|least| {
                let far = Far::SAME.of(largest(left)).or(least);
                let end = End::Most(far);
                let by_left = at_most(code, [(left, far)]).pop()?;
                Some(Limited { end, ..by_left })
            }));
            found.extend(at_least(code, right));
            found
        }
        // `overflowing_rem` gives a `bool` too.
        (name, 1)
            if is_method
                && !name.starts_with("overflowing_")
                && (name.ends_with("_rem") || name.ends_with("rem_euclid")) =>
        {
            remainder(code, sides)
        }
        ("checked_add" | "saturating_add" | "strict_add", 1) if is_method => sides
            .into_iter()
            .filter_map(|by| known_part(code, by))
            .collect(),
        ("position" | "rposition", 1) if is_method && goes_through_data(left) => {
            vec![index_in_data(code, code)]
        }
        ("get", 1) if is_method => Vec::from_iter(by_range(code, right)),
        // The first ones of a list, or of what a file has.
        ("take", 1) if is_method => vec![length_up_to(code, right, false)],
        _ => return Vec::new(),
    };
    if found.is_empty() || !code.sure_targets().is_empty() {
        return Vec::new();
    }
    found
}

/// A number that is not larger than any of these.
fn at_most<'a>(code: Code<'a>, by: impl IntoIterator<Item = (Code<'a>, Far)>) -> Vec<Limited<'a>> {
    let has_sign = |part: Code| is_signed(part) && !is_fixed(part);
    let is_signed = sides_of(code).into_iter().any(has_sign);
    let all = by.into_iter().map(|(part, far)| Limited {
        is_signed,
        is_positive: is_positive(code),
        ..given(code, part, End::Most(far.of(largest(part))))
    });
    all.collect()
}

/// What `left % right` gives. For numbers with a sign, `-5 % 3` is more than `-5`, and `5 % -8` is
/// more than `-8`.
fn remainder<'a>(code: Code<'a>, [left, right]: [Code<'a>; 2]) -> Vec<Limited<'a>> {
    let has_sign = [left, right].into_iter().any(is_signed);
    let by_left = (!has_sign).then_some((left, Far::SAME));
    let is_known = !has_sign || largest(right).is_some();
    let by_right = is_known.then_some((right, Far::LESS));
    at_most(code, by_left.into_iter().chain(by_right))
}

/// Both numbers in `a.min(b)`.
pub(super) fn sides_of(code: Code<'_>) -> Vec<Code<'_>> {
    match *code.kind() {
        Kind::Binary { left, right, .. } => vec![code.at(left), code.at(right)],
        _ => code.receiver().into_iter().chain(code.args()).collect(),
    }
}

fn at_least<'a>(code: Code<'a>, by: Code<'a>) -> Option<Limited<'a>> {
    // A minimum of zero says nothing about a number without a sign.
    let number = smallest(by);
    let is_new = number != Some(0) || is_signed(code);
    is_new.then(|| given(code, by, End::Least(Far::SAME.of(number))))
}

/// `names.len() + 1` is not zero. For most other numbers it can be, since `u64::MAX + 1` is zero.
fn sum<'a>(code: Code<'a>, [left, right]: [Code<'a>; 2]) -> Vec<Limited<'a>> {
    let sides = [(left, right), (right, left)].into_iter();
    let sides = sides.filter(|&(_, other)| is_far_from_the_end(other));
    sides.filter_map(|(by, _)| known_part(code, by)).collect()
}

/// Whether a number is never so large that a small one more is too much for its type.
fn is_far_from_the_end(number: Code) -> bool {
    let is_wider = |part: Code| {
        let value = match *part.kind() {
            Kind::Cast { value, .. } => Some(part.at(value)),
            Kind::Call { .. } if part.name() == "from" => part.arg(0),
            _ => None,
        };
        let [from, to] = [value, Some(part)].map(|code| code.and_then(NumberType::of));
        from.zip(to)
            .is_some_and(|(from, to)| !from.is_signed() && from.largest() < to.largest())
    };
    is_length(number.without_casts()) || is_wider(number)
}

fn known_part<'a>(code: Code<'a>, by: Code<'a>) -> Option<Limited<'a>> {
    let is_known = smallest(by).is_some_and(|number| number > 0);
    let is_known = is_known && !is_signed(code);
    is_known.then(|| at_least(code, by)).flatten()
}

/// What `text[..100]` and `text.get(..100)` say about how long that is.
fn by_range<'a>(code: Code<'a>, range: Code<'a>) -> Option<Limited<'a>> {
    let end = range.range_ends()?.1?;
    Some(length_up_to(code, end, range.range_includes_end()))
}

fn length_up_to<'a>(code: Code<'a>, by: Code<'a>, is_more: bool) -> Limited<'a> {
    let far = if is_more { Far::MORE } else { Far::SAME };
    let far = far.of(largest(by));
    // Each character can have up to 4 bytes.
    let is_text = has_characters(code, &["char_indices", "chars"]);
    given_length(
        code,
        by,
        End::Most(if is_text { far.times(4) } else { far }),
    )
}
