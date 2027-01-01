//! `camino_tempfile` and `tempfile`.

use zeroday_ast::{Facts, Library, WRITE_FILE, does, returns};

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
        .calls(
            &["tempfile"],
            &["tempdir", "tempdir_in"],
            returns("Result<tempfile::TempDir, std::io::Error>"),
        )
        .calls(
            &["tempfile"],
            &["tempfile", "tempfile_in"],
            returns("Result<std::fs::File, std::io::Error>"),
        )
        .methods(
            &["tempfile::Builder"],
            &["tempdir", "tempdir_in"],
            returns("Result<tempfile::TempDir, std::io::Error>"),
        )
        .methods(
            &["tempfile::Builder"],
            &["tempfile", "tempfile_in"],
            returns("Result<tempfile::NamedTempFile, std::io::Error>"),
        )
        .methods(
            &["tempfile::Builder"],
            &["append", "permissions", "prefix", "rand_bytes", "suffix"],
            returns("self"),
        )
        .methods(
            &["tempfile::NamedTempFile", "tempfile::TempDir"],
            &["path"],
            returns("&std::path::Path"),
        )
        .methods(
            &["tempfile::NamedTempFile"],
            &["as_file", "as_file_mut"],
            returns("&std::fs::File"),
        )
        .method(
            "tempfile::NamedTempFile::reopen",
            returns("Result<std::fs::File, std::io::Error>"),
        )
        .method(
            "tempfile::TempDir::close",
            returns("Result<(), std::io::Error>"),
        )
}
