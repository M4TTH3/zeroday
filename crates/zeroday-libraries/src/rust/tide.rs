//! `http_types` and `tide`.

use zeroday_ast::{Library, READ_FILE, does};

pub fn library() -> Library {
    Library::rust("tide").calls(
        &["http_types::Body", "tide::Body"],
        &["from_file"],
        does(READ_FILE, 0).also_after_a_dot(),
    )
}
