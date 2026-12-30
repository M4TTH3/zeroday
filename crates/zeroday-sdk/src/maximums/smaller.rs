//! Which numbers have a maximum because another one has it.

use std::collections::HashMap;

use zeroday_ast::Kind;

use super::names::Name;
use super::ranges::largest;
use super::values::{can_overflow, gives_the_number, is_fixed, is_value};
use crate::Code;
use crate::number::HUGE;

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

/// So that strange code does not take forever.
const MAX_NAMES: usize = 50;

/// If nobody knows how large `MAX` is, `count / 1024 <= MAX` still says something about `count`.
/// With a larger number than this, it does not. It is 1 MB for bytes.
const SMALL: u128 = 1 << 20;

/// A value that has a maximum because of another one.
struct Smaller<'a> {
    code: Code<'a>,
    /// Whether nothing else decides how large it can be. After `a - b <= MAX`, that depends on
    /// `b` too, and after `a * b <= MAX`, one of them can be zero. After `a * 4 <= MAX`, `a` can
    /// still be huge, because a release build starts again at zero if the result is too large for
    /// the type.
    is_sure: bool,
    most: Most,
}

/// How large a value can be.
#[derive(Clone, Copy)]
enum Most {
    Known(u128),
    /// So many times as large as something that nobody knows.
    Times(u128),
}

impl Most {
    fn of(by: Option<Code>) -> Self {
        by.and_then(largest).map_or(Most::Times(1), Most::Known)
    }

    /// How large `count` can be if this is for `count - 10`, `count / 10` or `count >> 10`.
    /// `None` if nobody knows.
    fn before(self, op: &str, other: Code) -> Option<Self> {
        let other = largest(other)?;
        let times = match op {
            "-" => 1,
            ">>" => {
                let bits = u32::try_from(other).ok();
                bits.and_then(|bits| 1_u128.checked_shl(bits))
                    .unwrap_or(u128::MAX)
            }
            _ => other,
        };
        let more = if op == "-" { other } else { 0 };
        match self {
            // After `count >> 32 == 0`, it can be nearly `1 << 32`.
            Most::Known(most) if times > 1 => Some(Most::Known(most.max(1).saturating_mul(times))),
            Most::Known(most) => Some(Most::Known(most.saturating_add(more))),
            Most::Times(before) => {
                let times = before.saturating_mul(times);
                (times.max(more) <= SMALL).then_some(Most::Times(times))
            }
        }
    }

    fn is_huge(self) -> bool {
        matches!(self, Most::Known(most) if most > HUGE)
    }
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
/// `a as usize + b.c`. `most` is how large the code can be.
fn smaller_values(code: Code<'_>, most: Most) -> Vec<Smaller<'_>> {
    let mut found = Vec::new();
    let mut todo = vec![(code, true, Math::default(), most)];
    while let Some((code, is_sure, math, most)) = todo.pop() {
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
            todo.push((code, is_sure && is_still_sure, math, most));
        };
        match *code.kind() {
            _ if is_value(code) => {
                let is_sure = is_sure && !(math.grows && can_overflow(code, math.is_wider));
                found.push(Smaller {
                    code,
                    is_sure,
                    most,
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
                        let before = most.before(op, right);
                        let is_sure = is_sure && before.is_some();
                        let most = before.unwrap_or(most);
                        // `count / (1 << 30) <= MAX` lets nearly everything through.
                        if !most.is_huge() {
                            todo.push((left, is_sure, math, most));
                        }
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

/// The names of all values that have a maximum if some code is not larger than `by`, and whether
/// that is sure as in [`Smaller`]. With `let total = count * 4`, that is also `count` for `total`.
pub(super) fn smaller_names<'a>(code: Code<'a>, by: Option<Code<'a>>) -> HashMap<Name<'a>, bool> {
    let mut names: HashMap<Name, bool> = HashMap::new();
    let mut todo = vec![(code, true, Most::of(by))];
    while let Some((code, is_sure, most)) = todo.pop()
        && names.len() < MAX_NAMES
    {
        for value in smaller_values(code, most) {
            let is_sure = is_sure && value.is_sure;
            let name = Name::of(value.code);
            if names.get(&name).is_none_or(|&before| is_sure && !before) {
                names.insert(name, is_sure);
                let from = value.code.always_made_from();
                todo.extend(from.map(|from| (from, is_sure, value.most)));
            }
        }
    }
    names
}
