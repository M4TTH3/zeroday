//! Which numbers have a minimum because they are a part of one that has it.

use zeroday_ast::Kind;

use super::far::{End, Far};
use super::others::Value;
use super::ranges::{largest, smallest};
use super::values::{can_be_missing, gives_the_number, is_signed, is_value};
use crate::Code;
use crate::number::{Cast, Kept, NumberType};

/// The values that some code says something about if it has this minimum. After
/// `a.min(b) > 0`, these are `a` and `b`. It says nothing about them for `a + b` and `a - b`,
/// because the second one starts again at the largest number if `b` is larger.
pub(super) fn larger_values(code: Code<'_>, end: End) -> Vec<Value<'_>> {
    let mut found = Vec::new();
    // The last one is whether the number can be missing.
    let mut todo = vec![(code, end, false)];
    while let Some((code, end, is_missing)) = todo.pop() {
        // `count.checked_sub(9)` is missing for a small count, but nobody can use a missing
        // `page.start`.
        if is_missing && !is_value(code.unwrapped()) {
            continue;
        }
        let end = end.of(code);
        let value = |code, cast_to| Value {
            code,
            cast_to,
            is_sure: true,
            is_positive: false,
            end,
            can_be_missing: is_missing,
        };
        let with = |(code, end)| (code, end, is_missing);
        if is_value(code) {
            found.push(value(code, None));
            continue;
        }
        match *code.kind() {
            Kind::Binary { op, left, right } => {
                let sides = [left, right].map(|side| code.at(side));
                todo.extend(parts(code.text_of(op), sides, end).into_iter().map(with));
            }
            Kind::Cast { value: inside, ty } => {
                let (inside, ty) = (code.at(inside), code.at(ty));
                let cast = Cast::of(inside, ty);
                let is_all = |cast: Cast| cast.says_minimum() == Kept::All;
                let is_all = cast.is_some_and(is_all);
                // `count as u32` can be zero for another `count`, but this one is not.
                let is_new = cast.is_some_and(|cast| !is_all || cast.keeps_minimum() != Kept::All);
                if is_new && is_value(inside) {
                    found.push(value(inside, NumberType::named(ty.text())));
                }
                // `-1 as usize` is huge.
                let end = if is_all {
                    Some(end)
                } else {
                    end.only_not_zero()
                };
                todo.extend(end.map(|end| with((inside, end))));
            }
            Kind::Unary { op, value } if code.text_of(op) == "*" => {
                todo.push(with((code.at(value), end)));
            }
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => {
                todo.push(with((code.at(value), end)));
            }
            Kind::MethodCall { .. } | Kind::Call { .. } => {
                let fits = |other| match end {
                    End::Most(_) => true,
                    End::Least(far) => far.number.is_none_or(|least| other >= least),
                    End::NotZero => other != 0,
                };
                let is_missing = is_missing || can_be_missing(code, fits);
                let parts = parts_of_call(code, end).into_iter();
                todo.extend(parts.map(|(code, end)| (code, end, is_missing)));
            }
            _ => {}
        }
    }
    found
}

/// The same for `a.min(b)`, `u64::from(a)` and the like.
fn parts_of_call<'a>(code: Code<'a>, end: End) -> Vec<(Code<'a>, End)> {
    let args = code.args();
    let name = code.name();
    let mut found = match (code.receiver(), &args[..]) {
        (Some(value), _) if gives_the_number(name) => vec![(value, end)],
        (Some(left), &[right]) => match name.rsplit_once('_') {
            _ if name == "min" => vec![(left, end), (right, end)],
            Some(("checked" | "saturating" | "strict", op)) => {
                let op = match op {
                    "add" => "+",
                    "div" => "/",
                    "mul" => "*",
                    "rem" => "%",
                    // This one never starts again at the largest number.
                    "sub" => "saturating -",
                    _ => return Vec::new(),
                };
                parts(op, [left, right], end)
            }
            _ => Vec::new(),
        },
        (None, &[left, right]) if name == "min" => vec![(left, end), (right, end)],
        (None, &[value]) if matches!(name, "from" | "try_from") => vec![(value, end)],
        _ => Vec::new(),
    };
    // To find out where a call goes can take long.
    if !found.is_empty() && !code.sure_targets().is_empty() {
        found.clear();
    }
    found
}

/// What this says about both sides of something like `a * b`.
fn parts<'a>(op: &str, [left, right]: [Code<'a>; 2], end: End) -> Vec<(Code<'a>, End)> {
    let has_sign = || is_signed(left) || is_signed(right);
    let not_zero = |value| end.only_not_zero().map(|end| (value, end));
    let mut found = Vec::new();
    match (op, end) {
        ("+", End::Least(far)) => {
            for (value, other) in [(left, right), (right, left)] {
                let less = largest(other).map(|other| far.minus(other));
                found.extend(less.map(|far| (value, End::Least(far))));
            }
        }
        // If one of them is zero, all of it is.
        ("*", _) => {
            for (value, other) in [(left, right), (right, left)] {
                let known = match end {
                    End::Least(far) if !has_sign() => far.number.zip(largest(other)),
                    _ => None,
                };
                let known = known.filter(|&(number, _)| number > 0);
                let known = known.map(|(number, by)| Far::only(number.div_ceil(by.max(1))));
                found.extend(known.map_or(not_zero(value), |far| Some((value, End::Least(far)))));
            }
        }
        ("/", End::Least(far)) if !has_sign() => {
            let far = far.times(smallest(right).unwrap_or(1).max(1));
            found.push((left, End::Least(far)));
        }
        // `a.saturating_sub(b)`
        ("saturating -", End::Least(far)) if !has_sign() => {
            let far = far.plus(smallest(right).unwrap_or(0));
            found.push((left, End::Least(far)));
        }
        ("%" | ">>", End::Least(_)) if !has_sign() => found.push((left, end)),
        ("&", End::Least(_)) if !has_sign() => found.extend([(left, end), (right, end)]),
        ("&", _) => found.extend([left, right].into_iter().filter_map(not_zero)),
        ("/" | "%" | ">>" | "<<", _) => found.extend(not_zero(left)),
        _ => {}
    }
    found
}
