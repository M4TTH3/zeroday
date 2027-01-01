//! `tracing`.

use zeroday_ast::{CallFact, Facts, Library, is};

pub fn library() -> Library {
    Library::rust("tracing").named(&["in_current_span", "instrument"], is(&[CallFact::Runs]))
}
