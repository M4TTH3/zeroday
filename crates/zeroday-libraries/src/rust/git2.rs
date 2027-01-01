//! `git2`.

use zeroday_ast::{Library, READ_FILE, SEND_DATA, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("git2")
        .calls(
            &["git2::Repository"],
            &["discover", "open", "open_bare"],
            does(READ_FILE, 0).also_after_a_dot(),
        )
        .calls(&["git2::Repository"], &["open_ext"], does(READ_FILE, 0))
        .calls(
            &["git2::Repository"],
            &["init", "init_bare"],
            does(WRITE_FILE, 0).also_after_a_dot(),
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
            does(SEND_DATA, 1),
        )
        .calls(
            &["git2::Repository"],
            &["clone", "clone_recurse"],
            does(SEND_DATA, 0),
        )
        .methods(
            &["git2::build::RepoBuilder"],
            &["clone", "clone_recurse", "remote_anonymous"],
            does(SEND_DATA, 1),
        )
        .methods(&["git2::Repository"], &["remote"], does(SEND_DATA, 2))
}
