//! What some code says about its own value.

use zeroday_ast::{Gives, Kind, Type, can_change_by_name, gives};

use crate::Code;
use crate::number::NumberType;
use crate::sources::Question;

/// Whether a method gives the number that it is called on, as `count.unwrap()` does.
pub(super) fn gives_the_number(method: &str) -> bool {
    match gives(method) {
        Some(Gives::Around | Gives::Held) => false,
        Some(_) => true,
        None => matches!(method, "get" | "to_usize" | "try_into"),
    }
}

/// What a method such as `unwrap_or` gives if the number is missing. The inner one is `None` if
/// nobody knows how large that is. For a plain value like `page.size`, a missing number does no
/// harm, since nobody can use it. So then this is `None`, as for all other methods.
pub(super) fn fallback(call: Code) -> Option<Option<u128>> {
    let is_plain = |value: Code| is_value(value.unwrapped());
    if gives(call.name()) != Some(Gives::InsideOr) || call.receiver().is_none_or(is_plain) {
        return None;
    }
    let number = match call.name() {
        "unwrap_or" => call.arg(0).and_then(Code::number),
        "unwrap_or_default" => Some(0),
        _ => None,
    };
    Some(number)
}

/// Whether some code is a variable, a field or something like `header.count()`.
pub(super) fn is_value(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.created_by().is_some() || code.is_generic(),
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
    let changes_it = |function: Code| function.params().into_iter().any(Code::is_mutable_input);
    // It takes time to find out where a call goes.
    let find = || call.sure_targets().into_iter().any(changes_it);
    can_change_by_name(call.name())
        || reads.iter().any(|start| call.name().starts_with(start))
        || call
            .sources()
            .answer(call.place, Question::GivesAnother, find)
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
    NumberType::of(value).is_some_and(NumberType::is_signed)
}

/// Whether we know that a number is never less than zero, because of its type.
pub(crate) fn is_unsigned(value: Code) -> bool {
    is_length(value) || NumberType::of(value).is_some_and(|ty| !ty.is_signed())
}

/// Whether a number is surely not less than zero, whatever it is. That is also so for
/// `i64::from(count)` with a `u32`.
pub(super) fn is_never_negative(value: Code) -> bool {
    /// So that strange code does not take forever.
    const MAX_CASTS: usize = 9;

    let mut code = value;
    for _ in 0..MAX_CASTS {
        if is_positive(code) || is_unsigned(code) || code.is_known_number() {
            return true;
        }
        let inside = match *code.kind() {
            Kind::Cast { value, .. } => code.at(value),
            Kind::Call { ref args, .. } if code.name() == "from" && args.len() == 1 => {
                code.at(args[0])
            }
            _ => return false,
        };
        // `u64::MAX as i64` is `-1`.
        let types = [inside, code].map(NumberType::of);
        if !matches!(types, [Some(from), Some(to)] if from.always_fits(to)) {
            return false;
        }
        code = inside;
    }
    false
}

/// Whether we know that something like `count * 4` can be too large for its type, so that it
/// starts again at zero. `is_wider` says that `count` gets a type with 64 bits first.
pub(super) fn can_overflow(value: Code, is_wider: bool) -> bool {
    let is_too_small = |ty: NumberType| !is_wider || ty.is_wide();
    !is_length(value.without_casts())
        && !was_smaller(value)
        && NumberType::of(value).is_some_and(is_too_small)
}

/// Whether it is the `i` of `let i = n as usize`, where `n` has a type with at most 32 bits. Then
/// `i * 4` still fits. A number with a sign can be less than zero, and gets very large.
fn was_smaller(value: Code) -> bool {
    /// Nobody gives one number more names than this.
    const MAX_STEPS: usize = 4;

    let is_wide = |ty: Type| matches!(&*ty.name, "u64" | "u128" | "usize");
    let mut value = value;
    for _ in 0..MAX_STEPS {
        let from = made_from(value).filter(|_| value.type_of().is_some_and(is_wide));
        let Some(inner) = from.and_then(in_another_type) else {
            return false;
        };
        if NumberType::of(inner).is_some_and(|ty| !ty.is_signed() && !ty.is_wide()) {
            return true;
        }
        value = inner;
    }
    false
}

/// The `n` in `n as u64`, `u64::from(n)` and `u64::try_from(n)`.
fn in_another_type(code: Code<'_>) -> Option<Code<'_>> {
    match *code.kind() {
        Kind::Cast { value, .. } => Some(code.at(value)),
        Kind::Call { ref args, .. } => {
            let is_it = matches!(code.name(), "from" | "try_from");
            let [arg] = args[..] else { return None };
            (is_it && code.sure_targets().is_empty()).then(|| code.at(arg))
        }
        Kind::MethodCall { receiver, .. } => {
            matches!(code.name(), "into" | "try_into").then(|| code.at(receiver))
        }
        _ => None,
    }
}

/// Where a value is from, without the `?` or `unwrap` after it.
fn made_from(value: Code<'_>) -> Option<Code<'_>> {
    let mut from = match is_value(value) {
        true => value.always_made_from()?,
        false => value,
    };
    loop {
        from = match *from.kind() {
            Kind::OrReturn { value } | Kind::Await { value } => from.at(value),
            Kind::MethodCall { receiver, .. } if gives(from.name()) == Some(Gives::Inside) => {
                from.at(receiver)
            }
            _ => return Some(from),
        };
    }
}

/// Whether it is something like `names.len()`. Nobody has so much data that this gets too large.
/// A `len` of the project can be a number that somebody sent.
pub(super) fn is_length(value: Code) -> bool {
    value.name() == "capacity" && value.receiver().is_some() && value.sure_targets().is_empty()
        || parts_of_length(value) > 0
}

/// How many parts at the end of `page.name.len()` have to go for the text or list with this
/// length. 0 if it is no length.
pub(super) fn parts_of_length(value: Code) -> usize {
    let of = value.receiver().map(Code::name);
    let parts = match (value.name(), of) {
        ("len", Some(_)) => 1,
        ("count", Some("bytes" | "chars" | "iter")) => 2,
        _ => 0,
    };
    let is_own = || !value.sure_targets().is_empty();
    if parts > 0 && is_own() { 0 } else { parts }
}

/// Whether it is something like `count.max(0)`, `count.clamp(1, MAX)`, `count.rem_euclid(8)` or
/// `count & 0xff`.
pub(super) fn is_positive(code: Code) -> bool {
    match *code.kind() {
        Kind::MethodCall { ref args, .. } if matches!(code.name(), "clamp" | "max") => args
            .first()
            .is_some_and(|&min| code.at(min).is_known_number()),
        Kind::MethodCall { .. } => code.name().ends_with("rem_euclid"),
        Kind::Binary { op, left, right } => {
            let is_known = |side| code.at(side).is_known_number();
            code.text_of(op) == "&" && [left, right].into_iter().any(is_known)
        }
        _ => false,
    }
}
