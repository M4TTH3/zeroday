//! Which numbers have a maximum because they are a part of one that has it.

use zeroday_ast::Kind;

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
    /// Something like `count * 4`, which can be too large for the type.
    grows: bool,
    /// It gets a type with 64 bits before that, as in `count as u64 * 4`.
    is_wider: bool,
}

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize + b.c`. `end` says how large the code can be.
pub(super) fn smaller_values(code: Code<'_>, end: End) -> Vec<Value<'_>> {
    let End::Most(far) = end else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut todo = vec![(code, true, Math::default(), far)];
    while let Some((code, is_sure, math, far)) = todo.pop() {
        let math = match *code.kind() {
            Kind::Binary { op, .. } if matches!(code.text_of(op), "+" | "*" | "<<") => Math {
                grows: true,
                is_wider: false,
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
                let is_sure = is_sure && !(math.grows && can_overflow(code, math.is_wider));
                found.push(Value {
                    code,
                    is_sure,
                    end: End::Most(far),
                });
            }
            Kind::Binary { op, left, right } => {
                let [left, right] = [left, right].map(|side| code.at(side));
                match code.text_of(op) {
                    "+" | "|" => {
                        add(left, true);
                        add(right, true);
                    }
                    "*" => {
                        add(left, is_fixed(right));
                        add(right, is_fixed(left));
                    }
                    "<<" => add(left, true),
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
    found
}
