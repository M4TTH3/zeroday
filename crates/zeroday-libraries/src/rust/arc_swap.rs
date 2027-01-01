//! A value that one thread changes while others still use the old one.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is, returns};

pub fn library() -> Library {
    Library::rust("arc_swap")
        .named(&["compare_and_swap", "rcu"], is(&[CallFact::FillsShared]))
        .opened_by(
            &["ArcSwap", "ArcSwapAny", "ArcSwapOption"],
            &["load", "load_full", "rcu", "store", "swap"],
        )
        .types(
            &["ArcSwap", "ArcSwapAny", "ArcSwapOption"],
            TypeFact::Shares,
        )
        // `From` and `new` only put the value in there.
        .calls(
            &[
                "arc_swap::ArcSwap",
                "arc_swap::ArcSwapAny",
                "arc_swap::ArcSwapOption",
            ],
            &["from", "from_pointee", "new"],
            is(&[CallFact::SameFields]),
        )
        .methods(
            &["..::ArcSwap"],
            &["load"],
            returns("Self<T> -> arc_swap::Guard<std::sync::Arc<T>>"),
        )
        .methods(
            &["..::ArcSwap"],
            &["into_inner", "load_full", "swap"],
            returns("Self<T> -> std::sync::Arc<T>"),
        )
        .calls(
            &["..::ArcSwap"],
            &["from_pointee"],
            returns("(T) -> Self<T>"),
        )
        .calls(
            &["..::ArcSwap"],
            &["from", "new"],
            returns("(Arc<T>) -> Self<T>"),
        )
        .methods(
            &["..::ArcSwapOption"],
            &["load"],
            returns("Self<T> -> arc_swap::Guard<Option<std::sync::Arc<T>>>"),
        )
        .methods(
            &["..::ArcSwapOption"],
            &["into_inner", "load_full", "swap"],
            returns("Self<T> -> Option<std::sync::Arc<T>>"),
        )
        // It takes a `Settings` or an `Option<Settings>`.
        .calls(
            &["..::ArcSwapOption"],
            &["from_pointee"],
            returns("(Option<T>) -> Self<T>"),
        )
        .calls(
            &["..::ArcSwapOption"],
            &["from_pointee"],
            returns("(T) -> Self<T>"),
        )
        .calls(
            &["..::ArcSwapOption"],
            &["from", "new"],
            returns("(Option<Arc<T>>) -> Self<T>"),
        )
        .methods(
            &["..::ArcSwapAny"],
            &["load"],
            returns("Self<T> -> arc_swap::Guard<T>"),
        )
        .methods(
            &["..::ArcSwapAny"],
            &["into_inner", "load_full", "swap"],
            returns("Self<T> -> T"),
        )
        .calls(
            &["..::ArcSwapAny"],
            &["from", "new"],
            returns("(T) -> Self<T>"),
        )
}
