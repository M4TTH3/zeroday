//! Tells a short text from a short list that can still have a lot in it.

use crate::number::NumberType;
use crate::{Code, Type};

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// Whether each item of a text or list is small, so that there is not much in it if it is short.
/// Five texts can have 1 GB each. If nobody knows the type, this says no.
pub(super) fn has_small_items(code: Code) -> bool {
    if has_characters(code, &["bytes", "char_indices", "chars"]) {
        return true;
    }
    let Some(ty) = code.type_of() else {
        return false;
    };
    let mut ty = &ty;
    for _ in 0..MAX_STEPS {
        let inside = ty.args.first();
        match (short_name(ty), inside) {
            (
                "Bytes" | "BytesMut" | "OsStr" | "OsString" | "Path" | "PathBuf" | "String" | "str",
                _,
            ) => {
                return true;
            }
            ("Arc" | "Box" | "Cow" | "Option" | "Rc" | "Result", Some(inside)) => ty = inside,
            (_, Some(item)) => return ty.args.len() == 1 && is_small(item),
            _ => return false,
        }
    }
    false
}

/// Whether this is something like `text.chars().take(9)`, with one of these methods.
pub(super) fn has_characters(code: Code, methods: &[&str]) -> bool {
    let is_kept = |code: &Code| {
        matches!(
            code.name(),
            "by_ref"
                | "enumerate"
                | "filter"
                | "peekable"
                | "rev"
                | "skip"
                | "skip_while"
                | "take"
                | "take_while"
        )
    };
    let mut before = std::iter::successors(Some(code), |code| code.receiver());
    let first = before.by_ref().take(MAX_STEPS).find(|code| !is_kept(code));
    first.is_some_and(|code| code.receiver().is_some() && methods.contains(&code.name()))
}

fn is_small(item: &Type) -> bool {
    let is_plain = |ty: &Type| {
        let name = &*ty.name;
        NumberType::named(name).is_some() || matches!(name, "bool" | "char" | "f32" | "f64")
    };
    is_plain(item) || item.name == "(tuple)" && item.args.iter().all(is_plain)
}

fn short_name(ty: &Type) -> &str {
    ty.name.rsplit("::").next().unwrap_or_default()
}
