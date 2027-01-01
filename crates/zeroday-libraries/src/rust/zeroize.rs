//! `zeroize`.

use zeroday_ast::{CallFact, Facts, Library, is};

pub fn library() -> Library {
    Library::rust("zeroize").named_with(1, &["zeroize"], is(&[CallFact::WritesOverIt]))
}
