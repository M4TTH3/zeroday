//! What some code says about the number or the text that it gives, as `count.min(MAX)` does.

use zeroday_ast::Kind;

use super::far::{End, Far};
use super::helpers::{Limited, given, given_length};
use super::ranges::{largest, smallest};
use super::values::{can_overflow, is_fixed, is_positive, is_signed};
use crate::Code;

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
        "%" => at_most(code, &[(left, Far::SAME), (right, Far::LESS)]),
        "&" if matches!(right.kind(), Kind::Literal(_)) => {
            at_most(code, &[(left, Far::SAME), (right, Far::SAME)])
        }
        "+" => sum(code, sides),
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
        ("min", _) => at_most(code, &[(left, Far::SAME), (right, Far::SAME)]),
        ("max", _) => sides
            .into_iter()
            .filter_map(|by| at_least(code, by))
            .collect(),
        ("clamp", 2) if is_method => {
            let mut found = at_most(code, &[(left, Far::SAME), (args[1], Far::SAME)]);
            found.extend(at_least(code, right));
            found
        }
        ("checked_add" | "saturating_add" | "strict_add", 1) if is_method => sides
            .into_iter()
            .filter_map(|by| known_part(code, by))
            .collect(),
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
fn at_most<'a>(code: Code<'a>, by: &[(Code<'a>, Far)]) -> Vec<Limited<'a>> {
    let has_sign = |&(part, _): &(Code, Far)| is_signed(part) && !is_fixed(part);
    let all = by.iter().map(|&(part, far)| Limited {
        is_signed: by.iter().any(has_sign),
        is_positive: is_positive(code),
        ..given(code, part, End::Most(far.of(largest(part))))
    });
    all.collect()
}

fn at_least<'a>(code: Code<'a>, by: Code<'a>) -> Option<Limited<'a>> {
    // A minimum of zero says nothing about a number without a sign.
    let number = smallest(by);
    let is_new = number != Some(0) || is_signed(code);
    is_new.then(|| given(code, by, End::Least(Far::SAME.of(number))))
}

/// `count + 1` is not zero.
fn sum<'a>(code: Code<'a>, [left, right]: [Code<'a>; 2]) -> Vec<Limited<'a>> {
    let sides = [(left, right), (right, left)].into_iter();
    // `u64::MAX + 1` is zero.
    let sides = sides.filter(|&(_, other)| !is_signed(other) && !can_overflow(other, false));
    sides.filter_map(|(by, _)| known_part(code, by)).collect()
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
    given_length(code, by, End::Most(far.of(largest(by))))
}
