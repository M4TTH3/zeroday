//! What the library `arc_swap` does. An `ArcSwap<Settings>` holds an `Arc<Settings>`, and a server
//! can put in a new one while others still use the old one.

use crate::ty::Type;

/// What `load()` gives. It stands for the value, as a `&` does.
const GUARD: &str = "arc_swap::Guard";

/// Whether a type is one of `arc_swap`, by its last name.
pub fn is_swap(name: &str) -> bool {
    matches!(name, "ArcSwap" | "ArcSwapAny" | "ArcSwapOption")
}

pub(crate) fn is_guard(ty: &Type) -> bool {
    ty.name == GUARD
}

/// What a method gives. `None` if the `owner` is another type, or if nobody knows.
pub(crate) fn of_method(owner: &Type, method: &str) -> Option<Type> {
    let held = held_by(owner)?;
    match method {
        "load" => Some(Type::new(GUARD, vec![held])),
        "into_inner" | "load_full" | "swap" => Some(held),
        _ => None,
    }
}

/// What is in one of them, such as an `Arc<Settings>`.
fn held_by(owner: &Type) -> Option<Type> {
    let first = || owner.args.first().cloned();
    let arc = || first().map(|ty| Type::new("std::sync::Arc", vec![ty]));
    match () {
        () if owner.is_one_of(&["ArcSwap"]) => arc(),
        () if owner.is_one_of(&["ArcSwapOption"]) => {
            arc().map(|arc| Type::new("Option", vec![arc]))
        }
        () if owner.is_one_of(&["ArcSwapAny"]) => first(),
        () => None,
    }
}

/// What something like `ArcSwap::from_pointee(settings)` or `ArcSwap::new(arc)` gives. `given` is
/// the type of the input.
pub(crate) fn made(owner: &str, function: &str, given: Type) -> Option<Type> {
    let inside = |ty: Type, outer: &str| match ty.is_one_of(&[outer]) {
        true => ty.args.into_iter().next(),
        false => None,
    };
    let is = |name: &str| Type::plain(owner).is_one_of(&[name]);
    let held = match function {
        "from_pointee" if is("ArcSwap") => given,
        // It takes a `Settings` or an `Option<Settings>`.
        "from_pointee" if is("ArcSwapOption") => match given.is_one_of(&["Option"]) {
            true => inside(given, "Option")?,
            false => given,
        },
        "from" | "new" if is("ArcSwap") => inside(given, "Arc")?,
        "from" | "new" if is("ArcSwapOption") => inside(inside(given, "Option")?, "Arc")?,
        "from" | "new" if is("ArcSwapAny") => given,
        _ => return None,
    };
    Some(Type::new(owner, vec![held])).filter(|ty| ty.args[0].is_known())
}
