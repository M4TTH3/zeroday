//! `http_types` and `tide`.

use zeroday_ast::{Facts, Library, READ_FILE, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("tide").calls(
        &["http_types::Body", "tide::Body"],
        &["from_file"],
        also_after_a_dot(does(READ_FILE, 0)),
    )
}
