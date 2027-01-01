//! `anyhow` and `eyre`.

use zeroday_ast::{CallFact, Facts, Library, OfResult, Passes, is, of_result, passes};

pub fn library() -> Library {
    Library::rust("errors")
        .named(
            &["context"],
            passes(Passes::First)
                .and(of_result(OfResult::AddsError))
                .and(is(&[
                    CallFact::GivesItself,
                    CallFact::SameFields,
                    CallFact::SameParts,
                ])),
        )
        .named(
            &["with_context", "wrap_err", "wrap_err_with"],
            passes(Passes::First)
                .and(of_result(OfResult::AddsError))
                .and(is(&[CallFact::GivesItself, CallFact::SameFields])),
        )
}
