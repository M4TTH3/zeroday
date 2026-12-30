//! Which numbers have a maximum because another one has it.

use std::collections::HashMap;

use zeroday_ast::Kind;

use super::names::Name;
use super::values::{SAME, is_fixed, is_value};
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
/// depends on `b` too, and after `a * b <= MAX`, one of them can be zero.
type Smaller<'a> = (Code<'a>, bool);

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize + b.c`.
fn smaller_values(code: Code) -> Vec<Smaller> {
    let mut found = Vec::new();
    let mut todo = vec![(code, true)];
    while let Some((code, is_sure)) = todo.pop() {
        let mut add = |code, is_still_sure| todo.push((code, is_sure && is_still_sure));
        match *code.kind() {
            _ if is_value(code) => found.push((code, is_sure)),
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
                    _ if SAME.contains(&code.name()) => add(receiver, true),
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
                todo.extend(value.made_from().map(|by| (by, is_sure)));
            }
        }
    }
    names
}
