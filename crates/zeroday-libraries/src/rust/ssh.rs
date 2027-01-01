//! `openssh`, `russh` and `ssh2`.

use zeroday_ast::{Facts, Library, RUN_PROGRAM, SEND_REQUEST, also_after_a_dot, does, makes};

pub fn library() -> Library {
    Library::rust("ssh")
        .methods(
            &["openssh::OwningCommand"],
            &["arg", "args", "raw_arg", "raw_args"],
            does(RUN_PROGRAM, 1),
        )
        .calls(
            &["openssh::OwningCommand"],
            &["from_argv"],
            also_after_a_dot(does(RUN_PROGRAM, 0)),
        )
        .calls(&["openssh::OwningCommand"], &["new"], does(RUN_PROGRAM, 0))
        // On another computer, or in a container.
        .methods(
            &["openssh::Session"],
            &[
                "arc_command",
                "arc_raw_command",
                "command",
                "raw_command",
                "shell",
            ],
            does(RUN_PROGRAM, 1),
        )
        // On another computer, or in a container.
        .methods(
            &["openssh::Session"],
            &["to_command", "to_raw_command"],
            does(RUN_PROGRAM, 2),
        )
        .methods(&["ssh2::Channel"], &["exec"], does(RUN_PROGRAM, 1))
        .methods(
            &["russh::Channel", "russh::ChannelWriteHalf"],
            &["exec"],
            does(RUN_PROGRAM, 2),
        )
        .calls(
            &["openssh::Session"],
            &["connect", "connect_mux"],
            does(SEND_REQUEST, 0),
        )
        .methods(
            &["openssh::SessionBuilder"],
            &["connect", "connect_mux"],
            does(SEND_REQUEST, 1),
        )
        .calls(&["russh::client"], &["connect"], does(SEND_REQUEST, 1))
        .named(&["channel_open_session"], makes("russh::Channel"))
        .named(&["channel_session"], makes("ssh2::Channel"))
}
