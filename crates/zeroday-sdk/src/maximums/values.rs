//! What some code says about its own value.

use zeroday_ast::Kind;

use crate::Code;

/// Methods that give the number that they are called on.
pub(super) const SAME: &[&str] = &[
    "clone",
    "context",
    "expect",
    "get",
    "into",
    "map_err",
    "ok",
    "ok_or",
    "ok_or_else",
    "to_owned",
    "to_usize",
    "try_into",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "with_context",
];

/// Whether some code is a variable, a field or something like `header.count()`.
pub(super) fn is_value(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.created_by().is_some(),
        Kind::Field { .. } => true,
        Kind::MethodCall { args, .. } => args.is_empty() && !gives_another(code),
        _ => false,
    }
}

/// Whether a method can give another number each time, such as `r.read_u32()`, or if
/// it is about the number that it is called on.
fn gives_another(call: Code) -> bool {
    let reads = ["get_", "next", "read", "try_"];
    let is_mutable = |param: Code| matches!(param.kind(), Kind::Param { mutable: true, .. });
    let changes_it = |function: Code| function.params().into_iter().any(is_mutable);
    SAME.contains(&call.name())
        || reads.iter().any(|start| call.name().starts_with(start))
        || call.sure_targets().into_iter().any(changes_it)
}

/// Whether some code never comes from data, such as `MAX * 2`.
pub(super) fn is_fixed(code: Code) -> bool {
    let is_fixed = |part: Code| match part.kind() {
        Kind::Path { .. } => part.created_by().is_none(),
        Kind::Literal(_)
        | Kind::Binary { .. }
        | Kind::Borrow { .. }
        | Kind::Cast { .. }
        | Kind::NamedType { .. }
        | Kind::Unary { .. } => true,
        Kind::Call { .. } => matches!(part.name(), "from" | "try_from"),
        Kind::MethodCall { .. } => SAME.contains(&part.name()) && part.sure_targets().is_empty(),
        _ => false,
    };
    code.number().is_some() || code.inside().all(is_fixed)
}

/// Whether we know that a number can be less than zero, as long as nobody checks that.
pub(super) fn is_signed(value: Code) -> bool {
    let mut from = match is_value(value) {
        true => value.made_from(),
        // `r.read_i32()?`
        false => Some(value),
    };
    while let Some(Kind::OrReturn { value } | Kind::Await { value }) = from.map(Code::kind) {
        from = from.map(|from| from.at(*value));
    }
    let has_sign = |name: &str| ["i32", "i64", "i128", "isize"].contains(&name);
    let reads_one = |from: Code| from.name().split('_').any(has_sign);
    from.is_some_and(reads_one) || value.type_of().is_some_and(|ty| has_sign(&ty.name))
}

/// Whether it is something like `count.max(0)`, `count.clamp(1, MAX)` or `count & 0xff`.
pub(super) fn is_positive(code: Code) -> bool {
    match *code.kind() {
        Kind::MethodCall { ref args, .. } if matches!(code.name(), "clamp" | "max") => args
            .first()
            .is_some_and(|&min| code.at(min).number().is_some()),
        Kind::Binary { op, .. } => code.text_of(op) == "&",
        _ => false,
    }
}
