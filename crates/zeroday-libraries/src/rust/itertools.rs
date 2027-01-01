//! `itertools`.

use zeroday_ast::{Facts, Library, OfResult, Passes, of_result, passes};

pub fn library() -> Library {
    Library::rust("itertools")
        .named(&["find_position"], passes(Passes::All))
        .named(
            &["flatten_ok"],
            passes(Passes::All).and(of_result(OfResult::Data)),
        )
}
