//! Which numbers have a maximum because they are a part of one that has it.

use zeroday_ast::Kind;

use super::far::{End, Far};
use super::others::Value;
use super::ranges::largest;
use super::sizes::Sizes;
use super::values::{fallback, gives_the_number, is_fixed, is_never_negative, is_signed, is_value};
use crate::Code;
use crate::number::{Cast, HUGE, NumberType};

/// Methods that give a number that is not smaller than any of the two.
const LARGER: &[&str] = &[
    "checked_add",
    "checked_mul",
    "max",
    "saturating_add",
    "saturating_mul",
    "strict_add",
    "strict_mul",
];

/// How large `count` can be if this is for `count - 10`, `count / 10` or `count >> 10`. `None` if
/// nobody knows.
fn before(far: Far, op: &str, by: Code) -> Option<Far> {
    let other = largest(by)?;
    let times = match op {
        "-" => return Some(far.plus(other)),
        // `5 / -1` is small for a huge number.
        _ if !adds(by) => return None,
        ">>" => {
            let bits = u32::try_from(other).ok();
            bits.and_then(|bits| 1_u128.checked_shl(bits))
                .unwrap_or(u128::MAX)
        }
        _ => other.max(1),
    };
    // After `count / 10 <= 3`, it can be 39.
    Some(far.times(times).plus(times - 1))
}

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize + b.c`. `end` says how large the code can be.
pub(super) fn smaller_values<'a>(code: Code<'a>, end: End) -> Vec<Value<'a>> {
    let End::Most(far) = end else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut sizes = Sizes::default();
    // The last one is whether it is surely not less than zero.
    let mut todo = vec![(code, true, far, false)];
    while let Some((code, is_sure, far, is_positive)) = todo.pop() {
        // If `other` can have any size, a small `count + other` says nothing about both.
        let is_sure = is_sure && !sizes.can_be_too_large(code);
        let mut add = |code, is_still_sure| todo.push((code, is_sure && is_still_sure, far, false));
        let value = |code, cast_to| Value {
            code,
            cast_to,
            is_sure,
            is_positive,
            end: End::Most(far),
        };
        match *code.kind() {
            _ if is_value(code) => found.push(value(code, None)),
            Kind::Binary { op, left, right } => {
                let [left, right] = [left, right].map(|side| code.at(side));
                match code.text_of(op) {
                    "+" | "|" => {
                        add(left, adds(right));
                        add(right, adds(left));
                    }
                    "<<" => add(left, is_factor(right)),
                    "*" => {
                        add(left, is_factor(right));
                        add(right, is_factor(left));
                    }
                    op @ ("-" | "/" | ">>") => {
                        let known = before(far, op, right).filter(|far| !far.is_vague());
                        let is_sure = is_sure && known.is_some();
                        todo.push((left, is_sure, known.unwrap_or(Far::UNKNOWN), false));
                    }
                    _ => {}
                }
            }
            Kind::Cast { value: inside, ty } => {
                let (inside, ty) = (code.at(inside), code.at(ty));
                let Some(cast) = Cast::of(inside, ty) else {
                    continue;
                };
                // `count as u8` can be small if `count` is not.
                if cast.says_maximum() {
                    let is_small = |most| is_sure && cast.says_not_negative(most);
                    let is_positive =
                        far.number.is_some_and(is_small) || is_positive && cast.has_sign();
                    todo.push((inside, is_sure, far, is_positive));
                }
                // But the next `count as u8` is the same number.
                if is_value(inside) && !(cast.says_maximum() && cast.keeps_maximum(false)) {
                    found.push(value(inside, NumberType::named(ty.text())));
                }
            }
            Kind::Unary { op, value } if code.text_of(op) == "*" => {
                todo.push((code.at(value), is_sure, far, is_positive));
            }
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => {
                todo.push((code.at(value), is_sure, far, is_positive));
            }
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                let parts = parts_of_call(code, far).into_iter();
                parts.for_each(|(part, is_still_sure)| add(part, is_still_sure));
            }
            _ => {}
        }
    }
    found
}

/// The same for `a.max(b)`, `u64::from(a)` and the like, with whether nothing else decides how large
/// the part can be.
fn parts_of_call<'a>(code: Code<'a>, far: Far) -> Vec<(Code<'a>, bool)> {
    let mut found = match (code.receiver(), &code.args()[..]) {
        (Some(left), &[right]) if LARGER.contains(&code.name()) => {
            let is_sure = |other| keeps(code.name(), other);
            vec![(left, is_sure(right)), (right, is_sure(left))]
        }
        // `count.checked_mul(4).unwrap_or(0)` is small for a huge count.
        (Some(value), _) if gives_the_number(code.name()) => {
            let far = far.number.unwrap_or(HUGE);
            let is_more = |other: Option<u128>| other.is_some_and(|other| other > far);
            let is_it = fallback(code).is_none_or(is_more);
            Vec::from_iter(is_it.then_some((value, true)))
        }
        (None, &[value]) if matches!(code.name(), "from" | "try_from") => vec![(value, true)],
        _ => Vec::new(),
    };
    // One of the project can do anything. To find out where a call goes can take long.
    if !found.is_empty() && !code.sure_targets().is_empty() {
        found.clear();
    }
    found
}

/// Whether `count + other` is never less than the count.
fn adds(other: Code) -> bool {
    !other.text().starts_with('-') && (!is_signed(other) || is_never_negative(other))
}

/// The same for `count * other`. That can be a zero.
fn is_factor(other: Code) -> bool {
    is_fixed(other) && adds(other)
}

/// Whether one of the [`LARGER`] methods never gives less than `count` for this `other`.
fn keeps(method: &str, other: Code) -> bool {
    match method.rsplit('_').next() {
        Some("mul") => is_factor(other),
        Some("add") => adds(other),
        _ => true,
    }
}
