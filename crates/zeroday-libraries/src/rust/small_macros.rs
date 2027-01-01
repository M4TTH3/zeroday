//! Macros of small packages that have little else, and of packages that are only known here for their
//! macros.

use zeroday_ast::{CallFact, Facts, Library, Passes, is, passes};

pub fn library() -> Library {
    let looks = || is(&[CallFact::OnlyLooks]);
    Library::rust("small_macros")
        // `maplit`, `indexmap` and `cfg_if`.
        .named(
            &["btreemap!", "cfg_if!", "hashmap!", "indexmap!"],
            is(&[CallFact::RunsInputs]),
        )
        .named(
            &["hashset!"],
            is(&[CallFact::ListsInputs, CallFact::RunsInputs]),
        )
        // `phf`
        .named(&["phf_set!"], is(&[CallFact::ListsInputs]))
        .named(
            &["smallvec!"],
            is(&[
                CallFact::KeepsInputs,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
            ]),
        )
        // `indoc`
        .named(&["formatdoc!"], looks().and(is(&[CallFact::RunsInputs])))
        // `log`
        .named(
            &["debug!", "error!", "info!", "trace!", "warn!"],
            passes(Passes::Nothing)
                .and(looks())
                .and(is(&[CallFact::ShowsInputs])),
        )
        .named(&["log!"], passes(Passes::Nothing).and(looks()))
        // `metrics`, and macros that make a text or a page.
        .named(
            &[
                "context!",
                "counter!",
                "doc!",
                "gauge!",
                "histogram!",
                "html!",
            ],
            looks(),
        )
}
