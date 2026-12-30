//! Which numbers have a maximum because another one has it.

use std::collections::HashMap;

use zeroday_ast::Kind;

use super::names::Name;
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

/// So that strange code does not take forever.
const MAX_NAMES: usize = 50;

/// A value, and whether nothing else decides how large it can be. After `a - b <= MAX`, that
/// depends on `b` too, and after `a * b <= MAX`, one of them can be zero. After `a * 4 <= MAX`,
/// `a` can still be huge, because a release build starts again at zero if the result is too large
/// for the type.
type Smaller<'a> = (Code<'a>, bool);

/// What happens to a value before it is compared.
#[derive(Clone, Copy, Default)]
struct Math {
    /// Something like `count * 4`, which can be too large for the type.
    grows: bool,
    /// It gets a type with 64 bits before that, as in `count as u64 * 4`.
    is_wider: bool,
}

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize + b.c`.
fn smaller_values(code: Code) -> Vec<Smaller> {
    let mut found = Vec::new();
    let mut todo = vec![(code, true, Math::default())];
    while let Some((code, is_sure, math)) = todo.pop() {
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
        let mut add = |code, is_still_sure| todo.push((code, is_sure && is_still_sure, math));
        match *code.kind() {
            _ if is_value(code) => {
                let is_sure = is_sure && !(math.grows && can_overflow(code, math.is_wider));
                found.push((code, is_sure));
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
                    "-" | "/" | ">>" => add(left, is_fixed(right)),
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

/// The names of all values that cannot be larger than some code, and whether that is sure as in
/// [`Smaller`]. With `let total = count * 4`, that is also `count` for `total`.
pub(super) fn smaller_names(code: Code) -> HashMap<Name, bool> {
    let mut names: HashMap<Name, bool> = HashMap::new();
    let mut todo = vec![(code, true)];
    while let Some((code, is_sure)) = todo.pop()
        && names.len() < MAX_NAMES
    {
        for (value, is_still_sure) in smaller_values(code) {
            let is_sure = is_sure && is_still_sure;
            let name = Name::of(value);
            if names.get(&name).is_none_or(|&before| is_sure && !before) {
                names.insert(name, is_sure);
                todo.extend(value.always_made_from().map(|by| (by, is_sure)));
            }
        }
    }
    names
}
