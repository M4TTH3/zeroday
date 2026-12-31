//! Which numbers have a maximum because they are a part of one that has it.

use std::collections::HashSet;

use zeroday_ast::{Kind, NodeId};

use super::far::{End, Far};
use super::others::Value;
use super::ranges::largest;
use super::values::{can_overflow, gives_the_number, is_fixed, is_value};
use crate::Code;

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
fn before(far: Far, op: &str, other: Code) -> Option<Far> {
    let other = largest(other)?;
    let times = match op {
        "-" => return Some(far.plus(other)),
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

/// What happens to a value before it is compared.
#[derive(Clone, Copy, Default)]
struct Math {
    /// Something like `count * 4`, which can be too large for the type. If there are more, the
    /// one around all others.
    sum: Option<NodeId>,
    /// How many bits longer it gets by that, such as 2 for `count * 4`.
    bits: u32,
    /// It gets a type with 64 bits before that, as in `count as u64 * 4`.
    is_wider: bool,
}

/// How many bits longer a number gets with `count * 1024` or `count << 10`. 0 if nobody knows.
fn more_bits(op: &str, by: Code) -> u32 {
    match largest(by) {
        Some(bits) if op == "<<" => u32::try_from(bits).unwrap_or(u32::MAX),
        Some(times) => u128::BITS - times.saturating_sub(1).leading_zeros(),
        None => 0,
    }
}

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize + b.c`. `end` says how large the code can be.
pub(super) fn smaller_values<'a>(code: Code<'a>, end: End) -> Vec<Value<'a>> {
    let End::Most(far) = end else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut too_large = HashSet::new();
    let mut todo = vec![(code, true, Math::default(), far)];
    while let Some((code, is_sure, math, far)) = todo.pop() {
        let math = match *code.kind() {
            Kind::Binary { op, .. } if matches!(code.text_of(op), "+" | "*" | "<<") => Math {
                sum: math.sum.or(Some(code.place.node)),
                is_wider: false,
                ..math
            },
            Kind::Cast { .. } | Kind::Call { .. } => Math {
                is_wider: true,
                ..math
            },
            _ => math,
        };
        let mut add = |code, is_still_sure| {
            todo.push((code, is_sure && is_still_sure, math, far));
        };
        match *code.kind() {
            _ if is_value(code) => {
                let has_sum = math.sum.is_some();
                // One with 32 bits still fits in 64 bits after `* 4`, but not after `<< 40`.
                let is_sure =
                    is_sure && !(has_sum && can_overflow(code, math.is_wider)) && math.bits <= 32;
                // If `other` can have any size, `count + other` says nothing about both.
                if has_sum && can_overflow(code, true) {
                    too_large.insert(math.sum);
                }
                let end = End::Most(far);
                found.push((math.sum, Value { code, is_sure, end }));
            }
            Kind::Binary { op, left, right } => {
                let [left, right] = [left, right].map(|side| code.at(side));
                match code.text_of(op) {
                    "+" | "|" => {
                        add(left, true);
                        add(right, true);
                    }
                    op @ ("*" | "<<") => {
                        let mut grown = |side, by| {
                            let bits = math.bits.saturating_add(more_bits(op, by));
                            todo.push((side, is_sure && is_fixed(by), Math { bits, ..math }, far));
                        };
                        grown(left, right);
                        if op == "*" {
                            grown(right, left);
                        }
                    }
                    op @ ("-" | "/" | ">>") => {
                        let known = before(far, op, right).filter(|far| !far.is_vague());
                        let is_sure = is_sure && known.is_some();
                        todo.push((left, is_sure, math, known.unwrap_or(Far::UNKNOWN)));
                    }
                    _ => {}
                }
            }
            // `count as u8` can be small if `count` is not.
            Kind::Cast { value, ty }
                if matches!(code.at(ty).name(), "i128" | "u64" | "u128" | "usize") =>
            {
                add(code.at(value), true);
            }
            Kind::Unary { op, value } if code.text_of(op) == "*" => add(code.at(value), true),
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => add(code.at(value), true),
            Kind::MethodCall {
                receiver, ref args, ..
            } => {
                let receiver = code.at(receiver);
                let others = args.iter().map(|&arg| code.at(arg));
                match &others.collect::<Vec<_>>()[..] {
                    &[other] if LARGER.contains(&code.name()) => {
                        let is_product = code.name().ends_with("mul");
                        add(receiver, !is_product || is_fixed(other));
                        add(other, !is_product || is_fixed(receiver));
                    }
                    _ if gives_the_number(code.name()) => add(receiver, true),
                    _ => {}
                }
            }
            Kind::Call { ref args, .. } if matches!(code.name(), "from" | "try_from") => {
                args.iter().for_each(|&arg| add(code.at(arg), true));
            }
            _ => {}
        }
    }
    let known = |(sum, value): (Option<NodeId>, Value<'a>)| Value {
        is_sure: value.is_sure && !too_large.contains(&sum),
        ..value
    };
    found.into_iter().map(known).collect()
}
