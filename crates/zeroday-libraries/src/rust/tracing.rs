//! `tracing`.

use zeroday_ast::{CallFact, Facts, Library, Passes, is, passes};

pub fn library() -> Library {
    Library::rust("tracing")
        .named(&["in_current_span", "instrument"], is(&[CallFact::Runs]))
        .named(
            &["event!", "span!"],
            passes(Passes::Nothing).and(is(&[CallFact::OnlyLooks])),
        )
}
