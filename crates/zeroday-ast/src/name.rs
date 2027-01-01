//! The names that somebody writes in a rule or a library file.

/// What [`Type::name`](crate::Type) is for a type that has no name in Rust.
const UNNAMED: &[&str] = &[
    crate::TUPLE,
    crate::LIST,
    crate::POINTER,
    crate::UNKNOWN_ERROR,
];

/// Stops at a name that would never be found.
///
/// Every name that zeroday gives itself is fine. That can be `y/a/a::load` for the second package
/// called `a`, `<T>::LEN`, `(tuple)`, or the `$name` in a macro.
///
/// # Panics
///
/// If nothing can have this name.
#[track_caller]
pub fn check_name(name: &str) {
    let first = name.split("::").next().unwrap_or(name);
    assert!(
        !["self", "super", "Self"].contains(&first),
        "{name:?} means something else in every file. Start with crate::"
    );
    assert!(
        can_be_found(name),
        "nothing in Rust can have the name {name:?}. Write my_lib for a library called my-lib"
    );
}

fn can_be_found(name: &str) -> bool {
    let is_allowed = |letter: char| letter.is_alphanumeric() || letter == '_';
    let is_word = |word: &str| {
        let word = word.strip_prefix('$').unwrap_or(word);
        !word.is_empty() && word.chars().all(is_allowed)
    };
    // The folder of a package goes first, and it can have any name.
    let first = name.split("::").next().unwrap_or(name);
    let name = match first.rsplit_once('/') {
        Some((folder, own)) if !folder.is_empty() => &name[first.len() - own.len()..],
        _ => name,
    };
    // An `impl` for `(T, u8)` is for something without a name, so there is `<( T , u8 )>::load`.
    let unnamed = match name.strip_prefix('<') {
        Some(ty) if !ty.contains(" as ") => ty.rsplit_once('>'),
        _ => UNNAMED
            .iter()
            .find_map(|ty| Some((*ty, name.strip_prefix(ty)?))),
    };
    match unnamed {
        Some(("", _)) => false,
        Some((_, "")) => true,
        Some((_, after)) => after
            .strip_prefix("::")
            .is_some_and(|rest| rest.split("::").all(is_word)),
        None => name.split("::").all(is_word),
    }
}
