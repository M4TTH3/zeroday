//! Types where every method gives the same value back. Many others have a name such as `Request`
//! or `Config`, so these have their full names.

use zeroday_ast::{Facts, Library, TypeFact};

pub fn library() -> Library {
    Library::rust("builders").types(
        &[
            "csv::ReaderBuilder",
            "csv::WriterBuilder",
            "git2::build::RepoBuilder",
            "heed::EnvOpenOptions",
            "http::Request",
            "http::request::Builder",
            "hyper::Request",
            "ignore::WalkBuilder",
            "image::DynamicImage",
            "isahc::Request",
            "openssh::OwningCommand",
            "openssh::SessionBuilder",
            "portable_pty::CommandBuilder",
            "redb::Builder",
            "sled::Config",
            "sqlx::sqlite::SqliteConnectOptions",
            "subprocess::Exec",
            "xshell::Cmd",
        ],
        TypeFact::Builder,
    )
}
