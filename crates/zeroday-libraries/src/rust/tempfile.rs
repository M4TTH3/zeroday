//! `camino_tempfile` and `tempfile`.

use zeroday_ast::{Facts, Library, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("tempfile")
        // Not `new_in(folder)`, because that file has a random name and is deleted again.
        .methods(
            &[
                "camino_tempfile::NamedUtf8TempFile",
                "camino_tempfile::Utf8TempPath",
                "tempfile::NamedTempFile",
                "tempfile::TempPath",
            ],
            &["persist", "persist_noclobber"],
            does(WRITE_FILE, 1),
        )
}
