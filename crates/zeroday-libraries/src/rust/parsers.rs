//! `nom`.

use zeroday_ast::{Facts, Library, TypeFact};

pub fn library() -> Library {
    Library::rust("parsers").types(&["IResult"], TypeFact::WithRest)
}
