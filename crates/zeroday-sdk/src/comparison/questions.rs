//! What the answer to one question says about two values.

use zeroday_ast::Kind;

use super::ranges::{end_sign, within};
use super::{Asked, Side, Sign};
use crate::macro_checks::Checked;
use crate::maximums::is_unsigned;
use crate::{Code, Condition, Literal};

/// Everything that a condition compares.
pub(crate) fn asked_by(condition: Condition<'_>) -> Vec<Asked<'_>> {
    let Condition {
        code, about, is, ..
    } = condition;
    if matches!(code.kind(), Kind::OrReturn { .. }) {
        return Vec::new();
    }
    if code != about {
        return by_pattern(code, about, is);
    }
    let both = |left, sign, right| Vec::from_iter(compared(code, is, left, sign, right));
    let between = |left, sign, right| both(Side::Code(left), sign, Side::Code(right));
    match *code.kind() {
        Kind::Binary { op, left, right } => {
            let [left, right] = [left, right].map(|side| code.at(side));
            let Some(sign) = Sign::of(code.text_of(op)) else {
                return Vec::new();
            };
            // `a.cmp(&b) == Ordering::Less`
            if let Some((a, b)) = ordered(left)
                && let Some(can_be) = can_be(right)
                && !sign.is_order()
            {
                let sign = Sign::new(can_be.map(|can_be| can_be == (sign == Sign::Equal)));
                return sign.map_or_else(Vec::new, |sign| between(a, sign, b));
            }
            between(left, sign, right)
        }
        Kind::Macro { .. } if !code.is_for_some_builds() => {
            let checked = code.compared_by_macro();
            Vec::from_iter(checked.and_then(|checked| asked_by_check(code, checked, is)))
        }
        Kind::MethodCall { receiver, .. } => {
            let on = code.at(receiver);
            by_method(code, on, is, &both)
        }
        _ => Vec::new(),
    }
}

/// What a comparison in a macro says, such as the one of an `assert_eq!(a, b)`.
pub(crate) fn asked_by_check<'a>(
    code: Code<'a>,
    checked: Checked<'a>,
    is: bool,
) -> Option<Asked<'a>> {
    let (sign, sides) = match checked {
        Checked::Equal(sides) => (Sign::Equal, sides),
        Checked::NotEqual(sides) => (Sign::NotEqual, sides),
        Checked::Value(_) => return None,
    };
    let [left, right] = sides.map(Side::Code);
    compared(code, is, left, sign, right)
}

/// What the answer to `left < right` says, for any sign.
fn compared<'a>(
    code: Code<'a>,
    is: bool,
    left: Side<'a>,
    sign: Sign,
    right: Side<'a>,
) -> Option<Asked<'a>> {
    // With a NaN, both `a < b` and `a >= b` are wrong.
    let is_clear = is || !sign.is_order() || ![left, right].into_iter().any(can_be_nan);
    is_clear.then(|| Asked {
        code,
        since: code,
        left,
        sign: if is { sign } else { sign.opposite() },
        right,
    })
}

type Both<'f, 'a> = &'f dyn Fn(Side<'a>, Sign, Side<'a>) -> Vec<Asked<'a>>;

/// What something like `a.lt(&b)` or `list.is_empty()` says.
fn by_method<'a>(call: Code<'a>, on: Code<'a>, is: bool, both: Both<'_, 'a>) -> Vec<Asked<'a>> {
    let zero = Side::Number(0);
    let to = call.arg(0);
    let compared = match (call.name(), to) {
        // One of the project can mean anything.
        ("is_empty", None) if !call.sure_targets().is_empty() => None,
        ("is_empty", None) if is => Some((Side::LengthOf(on), Sign::Equal, zero)),
        // The opposite of `<=`.
        ("is_empty", None) => Some((Side::LengthOf(on), Sign::AtMost, zero)),
        ("is_positive", None) => Some((Side::Code(on), Sign::More, zero)),
        ("is_negative", None) => Some((Side::Code(on), Sign::Less, zero)),
        ("contains", Some(value)) => {
            let range = on;
            if is {
                return within(range, value, call, call);
            }
            return outside(range, value, call, call);
        }
        (name, Some(to)) => sign_of(name).map(|sign| (Side::Code(on), sign, Side::Code(to))),
        // `a.cmp(&b).is_lt()`
        (name, None) => ordered(on).and_then(|(a, b)| {
            let sign = sign_of(name.strip_prefix("is_")?)?;
            Some((Side::Code(a), sign, Side::Code(b)))
        }),
    };
    compared.map_or_else(Vec::new, |(left, sign, right)| both(left, sign, right))
}

fn sign_of(method: &str) -> Option<Sign> {
    Some(match method {
        "lt" => Sign::Less,
        "le" => Sign::AtMost,
        "eq" => Sign::Equal,
        "ne" => Sign::NotEqual,
        "ge" => Sign::AtLeast,
        "gt" => Sign::More,
        _ => return None,
    })
}

/// What a range says about a value that is not in it. For `0..10`, that is only something if
/// nothing is below its start.
fn outside<'a>(
    range: Code<'a>,
    value: Code<'a>,
    code: Code<'a>,
    since: Code<'a>,
) -> Vec<Asked<'a>> {
    let (sign, end) = match range.range_ends() {
        Some((Some(start), None)) => (Sign::Less, start),
        Some((None, Some(end))) => (end_sign(range).opposite(), end),
        Some((Some(start), Some(end))) if start.number() == Some(0) && is_unsigned(value) => {
            (end_sign(range).opposite(), end)
        }
        _ => return Vec::new(),
    };
    if can_be_nan(Side::Code(value)) || can_be_nan(Side::Code(end)) {
        return Vec::new();
    }
    vec![Asked {
        code,
        since,
        left: Side::Code(value),
        sign,
        right: Side::Code(end),
    }]
}

/// What a pattern says about a value that fits, or that does not.
fn by_pattern<'a>(question: Code<'a>, on: Code<'a>, is: bool) -> Vec<Asked<'a>> {
    let mut found = Vec::new();
    let mut todo = vec![(question.pattern(), on)];
    while let Some((pattern, on)) = todo.pop() {
        let equal = |sign| Asked {
            code: question,
            since: on,
            left: Side::Code(on),
            sign,
            right: Side::Code(pattern),
        };
        match (pattern.kind(), on.kind()) {
            (Kind::Binding { inner, .. }, _) => {
                todo.extend(inner.map(|inner| (pattern.at(inner), on)));
            }
            _ if let Some((a, b)) = ordered(on) => {
                let sign =
                    can_be(pattern).and_then(|can_be| Sign::new(can_be.map(|can| can == is)));
                found.extend(sign.map(|sign| Asked {
                    left: Side::Code(a),
                    right: Side::Code(b),
                    ..equal(sign)
                }));
            }
            (Kind::AnyOf { options }, _) if !is => {
                todo.extend(options.iter().rev().map(|&option| (pattern.at(option), on)));
            }
            (Kind::AnyOf { .. }, _) => {
                let ends = ends_of(&options_of(pattern)).into_iter();
                found.extend(ends.map(|(sign, end)| Asked {
                    right: Side::Code(end),
                    ..equal(sign)
                }));
            }
            // `match (a, b) { (0, _) => .. }`
            (Kind::Pattern { path: None, parts }, Kind::List { items })
                if parts.len() == items.len() =>
            {
                let pairs = parts.iter().zip(items);
                let pairs = pairs.map(|(&part, &item)| (pattern.at(part), on.at(item)));
                let has_rest = parts.iter().any(|&part| pattern.at(part).text() == "..");
                let mut asks: Vec<_> = pairs.filter(|(part, _)| !part.fits_always()).collect();
                // If it does not fit, nobody knows which part it was.
                if !has_rest && (is || asks.len() == 1) {
                    asks.reverse();
                    todo.extend(asks);
                }
            }
            _ if pattern.range_ends().is_some() => {
                found.extend(match is {
                    true => within(pattern, on, question, on),
                    false => outside(pattern, on, question, on),
                });
            }
            (Kind::Literal(_) | Kind::Path { .. } | Kind::Unary { .. }, _) => {
                found.push(equal(if is { Sign::Equal } else { Sign::NotEqual }));
            }
            _ => {}
        }
    }
    found
}

/// The parts of `1 | 5..=9`. In the tree, `1 | 2 | 3` is a `1 | 2` with one more.
fn options_of(pattern: Code<'_>) -> Vec<Code<'_>> {
    let mut found = Vec::new();
    let mut todo = vec![pattern];
    while let Some(pattern) = todo.pop() {
        match pattern.kind() {
            Kind::AnyOf { options } => {
                todo.extend(options.iter().rev().map(|&option| pattern.at(option)));
            }
            _ => found.push(pattern),
        }
    }
    found
}

/// The smallest and the largest number of `1 | 5..=9`, if we know all of them.
fn ends_of<'a>(options: &[Code<'a>]) -> Vec<(Sign, Code<'a>)> {
    let find = |from_end: bool| {
        let mut found: Option<(u128, Sign, Code<'a>)> = None;
        for &option in options {
            let (sign, code) = match (option.range_ends(), from_end) {
                (Some((_, end)), true) => (end_sign(option), end?),
                (Some((start, _)), false) => (Sign::AtLeast, start?),
                (None, true) => (Sign::AtMost, option),
                (None, false) => (Sign::AtLeast, option),
            };
            let number = code.number()?;
            // `..9` stops one number before `..=9`.
            let last = |number: u128, sign| (number, sign != Sign::Less);
            let is_better = |&(best, best_sign, _): &(u128, Sign, Code)| match from_end {
                true => last(number, sign) > last(best, best_sign),
                false => number < best,
            };
            if found.as_ref().is_none_or(is_better) {
                found = Some((number, sign, code));
            }
        }
        found.map(|(_, sign, code)| (sign, code))
    };
    [find(false), find(true)].into_iter().flatten().collect()
}

/// The `a` and `b` of `a.cmp(&b)`.
fn ordered(call: Code<'_>) -> Option<(Code<'_>, Code<'_>)> {
    let is_cmp = matches!(call.kind(), Kind::MethodCall { .. }) && call.name() == "cmp";
    is_cmp.then_some((call.receiver()?, call.arg(0)?))
}

/// Which answers of `a.cmp(&b)` a pattern such as `Less | Equal` or some code stands for: less,
/// the same, and more.
fn can_be(pattern: Code) -> Option<[bool; 3]> {
    let mut found = [false; 3];
    for option in options_of(pattern) {
        let which = match (option.kind(), option.name()) {
            (Kind::Path { .. }, "Less") => 0,
            (Kind::Path { .. }, "Equal") => 1,
            (Kind::Path { .. }, "Greater") => 2,
            _ => return None,
        };
        found[which] = true;
    }
    Some(found)
}

/// Whether one side is a number such as `0.5` or `1e3`, so that it can be a NaN too.
fn can_be_nan(side: Side) -> bool {
    /// So that strange code does not take forever.
    const MAX_PARTS: usize = 50;

    let Side::Code(code) = side else {
        return false;
    };
    let ty = code.type_of();
    let is_float = |code: Code| {
        let text = code.text();
        // The `e` in `1e3`, but not the one in `3usize`.
        let is_small =
            |(_, after): (&str, &str)| after.starts_with(|one: char| !one.is_alphabetic());
        let has_point = text.contains(['.', 'f']) || text.split_once('e').is_some_and(is_small);
        let is_number = matches!(code.kind(), Kind::Literal(Literal::Number));
        is_number && has_point && !text.starts_with("0x")
    };
    ty.is_some_and(|ty| matches!(&*ty.name, "f32" | "f64"))
        || code.inside().take(MAX_PARTS).any(is_float)
}
