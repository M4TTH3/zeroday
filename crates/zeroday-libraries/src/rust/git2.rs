//! `git2`.

use zeroday_ast::{Facts, Library, READ_FILE, SEND_REQUEST, WRITE_FILE, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("git2")
        .calls(
            &["git2::Repository"],
            &["discover", "open", "open_bare"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .calls(&["git2::Repository"], &["open_ext"], does(READ_FILE, 0))
        .calls(
            &["git2::Repository"],
            &["init", "init_bare"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .calls(&["git2::Repository"], &["init_opts"], does(WRITE_FILE, 0))
        .calls(
            &["git2::Repository"],
            &["clone", "clone_recurse"],
            does(WRITE_FILE, 1),
        )
        .methods(
            &["git2::build::RepoBuilder"],
            &["clone", "clone_recurse"],
            does(WRITE_FILE, 2),
        )
        .methods(
            &["git2::Repository"],
            &["remote_anonymous"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &["git2::Repository"],
            &["clone", "clone_recurse"],
            does(SEND_REQUEST, 0),
        )
        .methods(
            &["git2::build::RepoBuilder"],
            &["clone", "clone_recurse", "remote_anonymous"],
            does(SEND_REQUEST, 1),
        )
        .methods(&["git2::Repository"], &["remote"], does(SEND_REQUEST, 2))
}
