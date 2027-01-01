//! `anyhow`, `eyre`, `miette` and others that only make errors.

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
        .named(
            &["anyhow!"],
            passes(Passes::Nothing).and(is(&[
                CallFact::MakesError,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
                CallFact::ShowsInputs,
            ])),
        )
        .named(
            &["eyre!"],
            passes(Passes::Nothing).and(is(&[CallFact::MakesError, CallFact::RunsInputs])),
        )
        .named(&["format_err!"], is(&[CallFact::MakesError]))
        .named(&["miette!"], is(&[CallFact::RunsInputs]))
        // It could stand for a `return Err(..)`, but then a route would not show this line.
        .named(
            &["bail!"],
            passes(Passes::Nothing).and(is(&[
                CallFact::Fails,
                CallFact::MakesError,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
                CallFact::ShowsInputs,
            ])),
        )
        .named(
            &["ensure!"],
            passes(Passes::Nothing).and(is(&[
                CallFact::MakesError,
                CallFact::OnlyLooks,
                CallFact::ShowsInputs,
            ])),
        )
        .macro_anywhere(
            "ensure!($ok, $message..)",
            "if !$ok { return Err($message); }",
            None,
        )
}
