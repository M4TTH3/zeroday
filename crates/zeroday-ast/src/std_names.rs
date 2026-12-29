//! Other ways to name something of the standard library.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

/// What every file can use without an import.
const ALWAYS_THERE: &[&str] = &[
    "std::borrow::ToOwned",
    "std::boxed::Box",
    "std::clone::Clone",
    "std::cmp::Eq",
    "std::cmp::Ord",
    "std::cmp::PartialEq",
    "std::cmp::PartialOrd",
    "std::convert::AsMut",
    "std::convert::AsRef",
    "std::convert::From",
    "std::convert::Into",
    "std::convert::TryFrom",
    "std::convert::TryInto",
    "std::default::Default",
    "std::iter::DoubleEndedIterator",
    "std::iter::ExactSizeIterator",
    "std::iter::Extend",
    "std::iter::FromIterator",
    "std::iter::IntoIterator",
    "std::iter::Iterator",
    "std::marker::Copy",
    "std::marker::Send",
    "std::marker::Sized",
    "std::marker::Sync",
    "std::marker::Unpin",
    "std::mem::align_of",
    "std::mem::align_of_val",
    "std::mem::drop",
    "std::mem::size_of",
    "std::mem::size_of_val",
    "std::ops::Drop",
    "std::ops::Fn",
    "std::ops::FnMut",
    "std::ops::FnOnce",
    "std::option::Option",
    "std::option::Option::None",
    "std::option::Option::Some",
    "std::result::Result",
    "std::result::Result::Err",
    "std::result::Result::Ok",
    "std::string::String",
    "std::string::ToString",
    "std::vec::Vec",
];

/// Macros that every file can use. A few have the name of a module too.
const MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "include",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "thread_local",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

static BY_NAME: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let names = ALWAYS_THERE.iter();
    names
        .map(|&full| (full.rsplit("::").next().unwrap_or(full), full))
        .collect()
});

/// The usual name of something, such as `std::mem::swap` for `core::mem::swap`
/// and `std::boxed::Box::new` for `Box::new`.
pub fn usual(full_name: &str) -> Cow<'_, str> {
    let end = full_name.find("::").unwrap_or(full_name.len());
    let (first, rest) = full_name.split_at(end);
    match BY_NAME.get(first) {
        Some(name) => format!("{name}{rest}").into(),
        None => without_core(full_name),
    }
}

/// Whether every file can use this without an import, such as `Some` or `assert!`.
pub fn is_always_there(name: &str) -> bool {
    match name.strip_suffix('!') {
        Some(name) => MACROS.contains(&name),
        None => BY_NAME.contains_key(name),
    }
}

/// Whether a name is `wanted`, which starts with `std::`.
pub fn is_same(full_name: &str, wanted: &str) -> bool {
    let is_macro =
        || MACROS.contains(&full_name) && wanted.strip_prefix("std::") == Some(full_name);
    usual(full_name) == wanted || is_macro()
}

/// Writes `std` in place of `core` and `alloc`, which have a part of it.
pub fn without_core(name: &str) -> Cow<'_, str> {
    let rest = name.strip_prefix("core::");
    match rest.or_else(|| name.strip_prefix("alloc::")) {
        Some(rest) => format!("std::{rest}").into(),
        None => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_standard_library_are_the_same() {
        for (name, expected) in [
            ("core::mem::swap", "std::mem::swap"),
            ("alloc::rc::Rc", "std::rc::Rc"),
            ("Box::leak", "std::boxed::Box::leak"),
            ("drop", "std::mem::drop"),
            ("my_app::Box", "my_app::Box"),
            ("std::fs::read", "std::fs::read"),
        ] {
            assert_eq!(usual(name), expected);
        }
        assert!(is_same("println", "std::println"));
        assert!(!is_same("println", "std::print"));
    }
}
