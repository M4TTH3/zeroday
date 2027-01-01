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
    if let Some(problem) = problem_of(name) {
        panic!("{problem}");
    }
}

/// Why nothing can have this name.
pub(crate) fn problem_of(name: &str) -> Option<String> {
    let first = name.split("::").next().unwrap_or(name);
    if ["self", "super", "Self"].contains(&first) {
        return Some(format!(
            "{name:?} means something else in every file. Start with crate::"
        ));
    }
    if can_be_found(name) {
        return None;
    }
    let has = |letters: &[char]| name.contains(letters);
    let hint = if has(&['<', '(', '[']) {
        "Leave out the brackets and what is in them"
    } else if has(&['*']) {
        "It is for one thing, so write down each name without a *"
    } else if has(&['.']) {
        "Write :: and not a dot"
    } else if has(&['-']) {
        "Write my_lib for a library called my-lib"
    } else {
        "It has to look like billing::Client::fetch"
    };
    Some(format!(
        "nothing in Rust can have the name {name:?}. {hint}"
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_what_rust_or_zeroday_can_write() {
        for name in [
            "load",
            "crate::db::load",
            "y/a/a::load",
            "<T>::LEN",
            "<( T , u8 )>::load",
            "(tuple)",
            "$name",
        ] {
            assert_eq!(problem_of(name), None, "{name}");
        }
    }

    #[test]
    fn a_wrong_name_says_what_to_do() {
        for (name, hint) in [
            ("super::load", "Start with crate::"),
            ("my-lib::load", "Write my_lib for a library called my-lib"),
            ("billing.Client::load", "Write :: and not a dot"),
            (
                "billing::*",
                "It is for one thing, so write down each name without a *",
            ),
            (
                "billing::Client<T>::load",
                "Leave out the brackets and what is in them",
            ),
            (
                "billing::load()",
                "Leave out the brackets and what is in them",
            ),
            ("", "It has to look like billing::Client::fetch"),
            (
                "billing::::load",
                "It has to look like billing::Client::fetch",
            ),
            ("billing load", "It has to look like billing::Client::fetch"),
        ] {
            let problem = problem_of(name).unwrap();
            assert!(problem.ends_with(&format!(". {hint}")), "{problem}");
            assert!(problem.contains(&format!("{name:?}")), "{problem}");
        }
    }
}
