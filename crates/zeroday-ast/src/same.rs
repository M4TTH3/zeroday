//! Which methods give the value that they are called on, maybe in another form.
//!
//! Many questions need this, and each looks through other methods. After `x.unwrap_or(y)`, the
//! value can still be `x`, but it does not have to be. So this is one table with what a method
//! does, and each question says which of that it means.

use crate::{File, Kind, NodeId};

/// What a method gives, by the value that it is called on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gives {
    /// The same value or a copy, maybe as another type, as `clone`, `as_str` and `into` do.
    Same,
    /// What is in an `Option` or a `Result`. If there is nothing, the code stops, as in `unwrap`.
    Inside,
    /// What is in an `Option` or a `Result`, or another value, as `unwrap_or` does.
    InsideOr,
    /// An `Option` or a `Result` with the same value in it, and maybe with another error, as
    /// `map_err`, `context` and `ok` do.
    OtherError,
    /// The same value in a `Result` in an `Option`, where it was the other way around. So an `Ok`
    /// does not say that there is a value, because it can be an `Ok(None)`.
    Swapped,
    /// Exactly what it was called on. A closure looks at it on the way, as in `inspect`.
    Itself,
    /// Something new around the value that works like it, as in `future.boxed()`.
    Around,
    /// What a type such as `Mutex` or `Json` holds, as `into_inner` does.
    Held,
}

/// What a method gives, by its name. `None` for all others, which can give anything.
pub fn gives(method: &str) -> Option<Gives> {
    Some(match method {
        "as_bytes" | "as_deref" | "as_deref_mut" | "as_mut" | "as_mut_slice" | "as_mut_str"
        | "as_os_str" | "as_path" | "as_ref" | "as_slice" | "as_str" | "borrow" | "by_ref"
        | "clone" | "cloned" | "copied" | "deref" | "deref_mut" | "into" | "into_boxed_path"
        | "into_boxed_slice" | "into_boxed_str" | "into_bytes" | "into_os_string"
        | "into_owned" | "into_string" | "to_os_string" | "to_owned" | "to_path_buf" | "to_str"
        | "to_string" | "to_string_lossy" | "to_vec" => Gives::Same,
        "expect" | "unwrap" | "unwrap_unchecked" => Gives::Inside,
        "unwrap_or" | "unwrap_or_default" | "unwrap_or_else" => Gives::InsideOr,
        "context" | "map_err" | "ok" | "ok_or" | "ok_or_else" | "with_context" | "wrap_err"
        | "wrap_err_with" => Gives::OtherError,
        "transpose" => Gives::Swapped,
        "inspect" | "inspect_err" => Gives::Itself,
        "boxed"
        | "boxed_local"
        | "fuse"
        | "in_current_span"
        | "instrument"
        | "with_current_subscriber"
        | "with_subscriber" => Gives::Around,
        "into_inner" => Gives::Held,
        _ => return None,
    })
}

/// Whether a name such as `None` is a variant of something other than an `Option` or a `Result`, as
/// in `Level::None`.
pub fn is_of_other_enum(file: &File, name: NodeId) -> bool {
    let is_other = |owner: &str| {
        let is_usual = owner.ends_with("Option") || owner.ends_with("Result");
        owner.starts_with(char::is_uppercase) && !is_usual
    };
    let owner_in = |name: &str| {
        let owner = name.rsplit("::").nth(1);
        owner.is_some_and(|owner| is_other(owner.trim()))
    };
    let names = file.names.globals(name);
    match (names, file.tree.kind(name)) {
        ([], Kind::Path { .. } | Kind::NamedType { .. }) => {
            owner_in(file.tree.text(file.tree.node(name).span))
        }
        (names, _) => names.iter().any(|name| owner_in(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_a_method_gives() {
        for (method, expected) in [
            ("as_str", Some(Gives::Same)),
            ("clone", Some(Gives::Same)),
            ("unwrap", Some(Gives::Inside)),
            ("unwrap_or_default", Some(Gives::InsideOr)),
            ("context", Some(Gives::OtherError)),
            ("wrap_err", Some(Gives::OtherError)),
            ("ok", Some(Gives::OtherError)),
            ("transpose", Some(Gives::Swapped)),
            ("inspect_err", Some(Gives::Itself)),
            ("boxed", Some(Gives::Around)),
            ("with_subscriber", Some(Gives::Around)),
            ("into_inner", Some(Gives::Held)),
            // These give something else, or nobody knows them.
            ("len", None),
            ("map", None),
            ("err", None),
            ("trim", None),
            ("frobnicate", None),
        ] {
            assert_eq!(gives(method), expected, "{method}");
        }
    }
}
