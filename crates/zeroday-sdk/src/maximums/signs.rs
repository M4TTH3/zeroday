//! Follows a number that can be `-1` to something like `count as usize`, where it is huge.

use std::collections::HashSet;

use zeroday_ast::{Gives, Kind, gives};

use super::values::is_positive;
use crate::{Code, ProjectCx};

/// So that strange code does not take forever. A number that gets to more places is not safe.
const MAX_PLACES: usize = 1000;

/// Methods that give a number with the same sign, or that can. Those that give the same number
/// are in the table of [`gives`].
const KEEPS_SIGN: &[&str] = &[
    "clamp",
    "div_euclid",
    "filter",
    "get",
    "max",
    "min",
    "or",
    "or_else",
    "pow",
    "signum",
    "take",
    "to_i128",
    "to_i16",
    "to_i32",
    "to_i64",
    "to_isize",
];

/// Methods where a number below zero does no harm. They compare it, show it, count its bits, or
/// fail for it. All others that we do not know can do anything.
const HARMLESS: &[&str] = &[
    "cmp",
    "count_ones",
    "count_zeros",
    "eq",
    "err",
    "fmt",
    "ge",
    "gt",
    "hash",
    "ilog",
    "ilog10",
    "ilog2",
    "isqrt",
    "le",
    "leading_zeros",
    "lt",
    "ne",
    "partial_cmp",
    "rem_euclid",
    "serialize",
    "to_be_bytes",
    "to_f32",
    "to_f64",
    "to_le_bytes",
    "to_ne_bytes",
    "to_string",
    "to_u128",
    "to_u16",
    "to_u32",
    "to_u64",
    "to_u8",
    "to_usize",
    "trailing_zeros",
    "try_into",
];

/// Methods that give the number to a closure, and what that gives comes out of the method.
const WITH_CLOSURE: &[&str] = &[
    "and_then",
    "is_none_or",
    "is_some_and",
    "map",
    "map_or",
    "map_or_else",
];

/// Whether a number can lose its sign after this. It is followed through variables and
/// functions of the project, but not through libraries. If it goes into a list or a struct,
/// this says yes.
pub(super) fn can_become_huge(cx: &ProjectCx, number: Code) -> bool {
    let mut seen = HashSet::new();
    let mut todo = vec![number];
    while let Some(code) = todo.pop() {
        if !seen.insert(code) {
            continue;
        }
        match next(cx, code) {
            Next::Goes(places) if seen.len() < MAX_PLACES => todo.extend(places),
            Next::Goes(_) | Next::Unclear | Next::LosesSign => return true,
            Next::Ends => {}
        }
    }
    false
}

/// What happens to a number next.
enum Next<'a> {
    Goes(Vec<Code<'a>>),
    Unclear,
    LosesSign,
    /// It is only compared or shown, it is an input of a library, or it is not below zero.
    Ends,
}

fn next<'a>(cx: &ProjectCx<'a>, code: Code<'a>) -> Next<'a> {
    let Some(parent) = code.parent() else {
        return Next::Ends;
    };
    let is_it = |node| parent.at(node) == code;
    match *parent.kind() {
        Kind::Cast { ty, .. } => match parent.at(ty).name() {
            "u32" | "u64" | "u128" | "usize" => Next::LosesSign,
            "i8" | "i16" | "i32" | "i64" | "i128" | "isize" => Next::Goes(vec![parent]),
            "bool" | "f32" | "f64" | "u8" | "u16" => Next::Ends,
            _ => Next::Unclear,
        },
        Kind::Binary { op, .. } => match parent.text_of(op) {
            "+" | "-" | "*" | "/" | "%" | "|" | "^" | "<<" | ">>" => Next::Goes(vec![parent]),
            _ => Next::Ends,
        },
        Kind::If { condition, .. } if is_it(condition) => Next::Ends,
        Kind::Match { on, .. } if is_it(on) => Next::Goes(uses_of_parts(parent)),
        Kind::Arm { guard, .. } if guard.is_some_and(is_it) => Next::Ends,
        Kind::Block { value, .. } if !value.is_some_and(is_it) => Next::Ends,
        Kind::Unary { .. }
        | Kind::Borrow { .. }
        | Kind::OrReturn { .. }
        | Kind::Await { .. }
        | Kind::Block { .. }
        | Kind::If { .. }
        | Kind::Arm { .. }
        | Kind::Match { .. } => Next::Goes(vec![parent]),
        Kind::Let { .. } | Kind::LetCondition { .. } => Next::Goes(parent.variable_uses()),
        Kind::Assign { target, .. } => match parent.at(target).kind() {
            Kind::Path { .. } => Next::Goes(parent.at(target).variable_uses()),
            _ => Next::Unclear,
        },
        Kind::Return { .. } => parent.function().map_or(Next::Unclear, |function| {
            Next::Goes(cx.possible_callers(function))
        }),
        Kind::Function { .. } => Next::Goes(cx.possible_callers(parent)),
        Kind::Call { .. } | Kind::MethodCall { .. } => next_after_call(code, parent),
        // `limit.map(|limit| limit.min(100))`
        Kind::Closure { .. } => match parent.parent() {
            Some(call) if matches!(call.kind(), Kind::MethodCall { .. }) => Next::Goes(vec![call]),
            _ => Next::Unclear,
        },
        Kind::Named { .. } | Kind::New { .. } | Kind::List { .. } | Kind::Repeat { .. } => {
            Next::Unclear
        }
        _ => Next::Ends,
    }
}

fn next_after_call<'a>(code: Code<'a>, call: Code<'a>) -> Next<'a> {
    let functions = call.sure_targets();
    let args = call.receiver().into_iter().chain(call.args());
    let Some(number) = args.into_iter().position(|arg| arg == code) else {
        return Next::Ends;
    };
    if !functions.is_empty() {
        let inputs = functions.into_iter();
        let inputs = inputs.filter_map(|function| function.params().get(number).copied());
        return Next::Goes(inputs.flat_map(Code::variable_uses).collect());
    }
    let name = call.name();
    if is_positive(call) {
        return Next::Ends;
    }
    if call.receiver() != Some(code) {
        return next_after_input(call);
    }
    let is_arithmetic = ["checked_", "saturating_", "strict_", "wrapping_"]
        .iter()
        .any(|start| name.starts_with(start));
    match name {
        "abs" | "abs_diff" | "cast_unsigned" | "unsigned_abs" => Next::LosesSign,
        _ if WITH_CLOSURE.contains(&name) => next_in_closure(call),
        _ if HARMLESS.contains(&name) || name.starts_with("is_") => Next::Ends,
        _ if is_arithmetic || KEEPS_SIGN.contains(&name) => Next::Goes(vec![call]),
        _ if gives(name).is_some_and(|gives| gives != Gives::Around) => Next::Goes(vec![call]),
        _ => Next::Unclear,
    }
}

/// What a function that we cannot read does with a number that it gets.
fn next_after_input(call: Code<'_>) -> Next<'_> {
    let name = call.name();
    let is_method = call.receiver().is_some();
    match name {
        "Ok" | "Some" if !is_method => Next::Goes(vec![call]),
        // `Page(count)`
        _ if !is_method && name.starts_with(char::is_uppercase) => Next::Unclear,
        // `other.min(count)`, `cmp::min(count, 100)` and `limit.unwrap_or(count)`
        _ if KEEPS_SIGN.contains(&name) => Next::Goes(vec![call]),
        _ if gives(name) == Some(Gives::InsideOr) => Next::Goes(vec![call]),
        // `i64::from(count)`, but `u64::try_from(count)` fails below zero.
        "from" | "try_from" if !is_method && has_sign(call.text()) => Next::Goes(vec![call]),
        _ => Next::Ends,
    }
}

/// Whether a call such as `i64::from(count)` starts with a type that can be below zero.
fn has_sign(call: &str) -> bool {
    let ty = call.split("::").next().unwrap_or_default();
    matches!(ty, "i8" | "i16" | "i32" | "i64" | "i128" | "isize")
}

/// The places where the closure in `count.map(|count| ..)` uses its input.
fn next_in_closure(call: Code<'_>) -> Next<'_> {
    let closure = call.args().into_iter().next_back();
    let closure = closure.filter(|code| matches!(code.kind(), Kind::Closure { .. }));
    closure.map_or(Next::Unclear, |closure| {
        let inputs = closure.params().into_iter();
        Next::Goes(inputs.flat_map(Code::variable_uses).collect())
    })
}

/// Where the variables are used that the arms of a `match` create.
fn uses_of_parts(code: Code<'_>) -> Vec<Code<'_>> {
    let Kind::Match { arms, .. } = code.kind() else {
        return Vec::new();
    };
    let arms = arms.iter().map(|&arm| code.at(arm));
    arms.flat_map(Code::variable_uses).collect()
}
