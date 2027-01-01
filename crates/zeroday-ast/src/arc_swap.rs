//! Which types are from the library `arc_swap`, for code that has a type but no library files. What
//! their methods give is in those.

use crate::ty::Type;

/// Whether a type is one of `arc_swap`, by its last name.
pub fn is_swap(name: &str) -> bool {
    matches!(name, "ArcSwap" | "ArcSwapAny" | "ArcSwapOption")
}

/// Whether this is what `load()` gives. It stands for the value, as a `&` does.
pub(crate) fn is_guard(ty: &Type) -> bool {
    ty.name == "arc_swap::Guard"
}
