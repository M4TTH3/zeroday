//! `libc` and `nix`.

use zeroday_ast::{Facts, Library, RUN_PROGRAM, does};

pub fn library() -> Library {
    Library::rust("unix")
        .calls(
            &["nix::unistd"],
            &["execv", "execve", "execvp", "execvpe"],
            does(RUN_PROGRAM, 0).and(does(RUN_PROGRAM, 1)),
        )
        .calls(&["libc"], &["system"], does(RUN_PROGRAM, 0))
}
