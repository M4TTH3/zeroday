//! `expectrl` and `rexpect`.

use zeroday_ast::{Facts, Library, RUN_PROGRAM, does};

pub fn library() -> Library {
    Library::rust("expect").calls(
        &["expectrl", "rexpect", "rexpect::session"],
        &["spawn"],
        does(RUN_PROGRAM, 0),
    )
}
