//! A value that one thread changes while others still use the old one.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is};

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
}
