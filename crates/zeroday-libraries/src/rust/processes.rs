//! `duct`, `execute`, `process_wrap`, `run_script`, `subprocess` and `xshell`.

use zeroday_ast::{Facts, Library, READ_FILE, RUN_PROGRAM, WRITE_FILE, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("processes")
        .methods(
            &["xshell::Shell"],
            &[
                "change_dir",
                "copy_file",
                "path_exists",
                "push_dir",
                "read_binary_file",
                "read_dir",
                "read_file",
            ],
            does(READ_FILE, 1),
        )
        .methods(
            &["xshell::Shell"],
            &["create_dir", "remove_path", "write_file"],
            does(WRITE_FILE, 1),
        )
        .methods(&["xshell::Shell"], &["copy_file"], does(WRITE_FILE, 2))
        .methods(
            &["xshell::Shell"],
            &["hard_link"],
            does(WRITE_FILE, 1).and(does(WRITE_FILE, 2)),
        )
        .calls(
            &["duct"],
            &["cmd"],
            does(RUN_PROGRAM, 0).and(does(RUN_PROGRAM, 1)),
        )
        .methods(
            &["subprocess::Exec"],
            &["arg", "args", "raw_arg"],
            does(RUN_PROGRAM, 1),
        )
        .calls(
            &["subprocess::Exec"],
            &["cmd", "shell"],
            also_after_a_dot(does(RUN_PROGRAM, 0)),
        )
        .calls(
            &["subprocess::Popen"],
            &["create"],
            also_after_a_dot(does(RUN_PROGRAM, 0)),
        )
        .methods(
            &["xshell::Cmd", "xshell::Shell"],
            &["arg", "args", "cmd"],
            does(RUN_PROGRAM, 1),
        )
        .calls(
            &[
                "process_wrap::std::CommandWrap",
                "process_wrap::std::StdCommandWrap",
                "process_wrap::tokio::CommandWrap",
                "process_wrap::tokio::TokioCommandWrap",
            ],
            &["with_new"],
            does(RUN_PROGRAM, 0),
        )
        .calls(
            &["run_script"],
            &["run", "run_or_exit", "spawn"],
            does(RUN_PROGRAM, 0),
        )
        .calls(&["execute"], &["command", "shell"], does(RUN_PROGRAM, 0))
}
