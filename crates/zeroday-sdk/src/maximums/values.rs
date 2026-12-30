//! What some code says about its own value.

use zeroday_ast::{Gives, Kind, gives};

use crate::Code;

/// The first word of methods that change what they are called on, if nobody knows the method.
const CHANGES: &[&str] = &[
    "add", "advance", "append", "drain", "extend", "fill", "insert", "next", "pop", "push", "read",
    "recv", "refill", "remove", "replace", "reserve", "resize", "seek", "set", "skip", "swap",
    "take", "truncate", "update",
];

/// Whether a method gives the number that it is called on, as `count.unwrap()` does.
pub(super) fn gives_the_number(method: &str) -> bool {
    match gives(method) {
        Some(Gives::Around | Gives::Held) => false,
        Some(_) => true,
        None => matches!(method, "get" | "to_usize" | "try_into"),
    }
}

/// Whether some code is a variable, a field or something like `header.count()`.
pub(super) fn is_value(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.created_by().is_some(),
        Kind::Field { .. } => true,
        Kind::MethodCall { args, .. } => {
            args.is_empty() && !gives_the_number(code.name()) && !gives_another(code)
        }
        _ => false,
    }
}

/// Whether a method can give something else each time, as `r.read_u32()` and `rows.next()` do.
pub(super) fn gives_another(call: Code) -> bool {
    let reads = ["get_", "next", "read", "try_"];
    let is_mutable = |param: Code| matches!(param.kind(), Kind::Param { mutable: true, .. });
    let changes_it = |function: Code| function.params().into_iter().any(is_mutable);
    can_change_by_name(call.name())
        || reads.iter().any(|start| call.name().starts_with(start))
        || call.sure_targets().into_iter().any(changes_it)
}

/// Whether the name of a method sounds as if it changes what it is called on. We cannot say that
/// of all that we do not know, because most of them only look, as `file.name()` does.
pub(super) fn can_change_by_name(method: &str) -> bool {
    let first = method.split('_').next().unwrap_or_default();
    CHANGES.contains(&first)
}

/// Whether some code never comes from data, such as `MAX * 2`.
pub(super) fn is_fixed(code: Code) -> bool {
    let is_fixed = |part: Code| match part.kind() {
        Kind::Path { .. } => part.created_by().is_none(),
        // `!0` is the largest number of all.
        Kind::Unary { op, .. } => part.text_of(*op) != "!",
        Kind::Literal(_)
        | Kind::Binary { .. }
        | Kind::Borrow { .. }
        | Kind::Cast { .. }
        | Kind::NamedType { .. } => true,
        Kind::Call { .. } => matches!(part.name(), "from" | "try_from"),
        Kind::MethodCall { .. } => gives_the_number(part.name()) && part.sure_targets().is_empty(),
        _ => false,
    };
    code.is_known_number() || code.inside().all(is_fixed)
}

/// Whether we know that a number can be less than zero, as long as nobody checks that.
pub(super) fn is_signed(value: Code) -> bool {
    has_one_of(value, &["i32", "i64", "i128", "isize"])
}

/// Whether we know that something like `count * 4` can be too large for its type, so that it
/// starts again at zero. `is_wider` says that `count` gets a type with 64 bits first.
pub(super) fn can_overflow(value: Code, is_wider: bool) -> bool {
    // Nobody has that much data. A `len` of the project can be a number that somebody sent.
    let is_length = matches!(value.name(), "capacity" | "len")
        && value.receiver().is_some()
        && value.sure_targets().is_empty();
    !is_length
        && (has_one_of(value, &["i64", "i128", "isize", "u64", "u128", "usize"])
            || !is_wider && has_one_of(value, &["i32", "u32"]))
}

/// Whether we know that a value has one of these types.
fn has_one_of(value: Code, types: &[&str]) -> bool {
    let mut from = match is_value(value) {
        true => value.always_made_from(),
        // `r.read_i32()?`
        false => Some(value),
    };
    while let Some(Kind::OrReturn { value } | Kind::Await { value }) = from.map(Code::kind) {
        from = from.map(|from| from.at(*value));
    }
    let reads_one = |from: Code| from.name().split('_').any(|word| types.contains(&word));
    from.is_some_and(reads_one) || value.type_of().is_some_and(|ty| types.contains(&&*ty.name))
}

/// Whether it is something like `count.max(0)`, `count.clamp(1, MAX)` or `count & 0xff`.
pub(super) fn is_positive(code: Code) -> bool {
    match *code.kind() {
        Kind::MethodCall { ref args, .. } if matches!(code.name(), "clamp" | "max") => args
            .first()
            .is_some_and(|&min| code.at(min).is_known_number()),
        Kind::Binary { op, .. } => code.text_of(op) == "&",
        _ => false,
    }
}
