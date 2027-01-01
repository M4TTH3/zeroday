//! `portable_pty` and `pty_process`.

use zeroday_ast::{Facts, Library, RUN_PROGRAM, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("terminals")
        .methods(
            &[
                "portable_pty::CommandBuilder",
                "pty_process::Command",
                "pty_process::blocking::Command",
            ],
            &["arg", "args", "raw_arg", "raw_args"],
            does(RUN_PROGRAM, 1),
        )
        .calls(
            &[
                "portable_pty::CommandBuilder",
                "pty_process::Command",
                "pty_process::blocking::Command",
            ],
            &["from_argv"],
            also_after_a_dot(does(RUN_PROGRAM, 0)),
        )
        .calls(
            &[
                "portable_pty::CommandBuilder",
                "pty_process::Command",
                "pty_process::blocking::Command",
            ],
            &["new"],
            does(RUN_PROGRAM, 0),
        )
}
