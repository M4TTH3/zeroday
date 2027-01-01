//! `rand` and `getrandom`.

use zeroday_ast::{CallFact, Facts, Library, is};

pub fn library() -> Library {
    Library::rust("random")
        .named(
            &["try_fill"],
            is(&[CallFact::CanLeaveOld, CallFact::NeedsList]),
        )
        .named(&["try_fill_bytes"], is(&[CallFact::CanLeaveOld]))
        .named_with(
            2,
            &["fill_bytes", "try_fill", "try_fill_bytes"],
            is(&[CallFact::WritesOverInput]),
        )
        // These have nothing but the list.
        .calls(
            &["getrandom"],
            &["fill", "getrandom"],
            is(&[CallFact::WritesOverInput, CallFact::CanLeaveOld]),
        )
        .call("rand::fill", is(&[CallFact::WritesOverInput]))
}
