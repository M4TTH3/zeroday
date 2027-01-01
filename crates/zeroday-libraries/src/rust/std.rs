//! The files, programs and connections of Rust itself, and of the libraries with the same
//! functions.

use zeroday_ast::{Library, READ_FILE, RUN_PROGRAM, SEND_DATA, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("std")
        .calls(
            &[
                "async_fs",
                "async_std::fs",
                "fs_err",
                "fs_err::tokio",
                "smol::fs",
                "std::fs",
                "tokio::fs",
            ],
            &[
                "exists",
                "metadata",
                "read",
                "read_dir",
                "read_link",
                "read_to_string",
                "symlink_metadata",
                "try_exists",
            ],
            does(READ_FILE, 0),
        )
        .calls(
            &[
                "async_fs",
                "async_std::fs",
                "fs_err",
                "fs_err::tokio",
                "smol::fs",
                "std::fs",
                "tokio::fs",
            ],
            &[
                "create_dir",
                "create_dir_all",
                "remove_dir",
                "remove_dir_all",
                "remove_file",
                "set_permissions",
                "write",
            ],
            does(WRITE_FILE, 0),
        )
        .calls(
            &[
                "async_fs",
                "async_std::fs",
                "fs_err",
                "fs_err::tokio",
                "smol::fs",
                "std::fs",
                "tokio::fs",
            ],
            &["copy"],
            does(READ_FILE, 0),
        )
        .calls(
            &[
                "async_fs",
                "async_std::fs",
                "fs_err",
                "fs_err::tokio",
                "smol::fs",
                "std::fs",
                "tokio::fs",
            ],
            &["copy"],
            does(WRITE_FILE, 1),
        )
        .calls(
            &[
                "async_fs",
                "async_fs::unix",
                "async_fs::windows",
                "async_std::fs",
                "fs_err",
                "fs_err::os::unix::fs",
                "fs_err::tokio",
                "smol::fs",
                "std::fs",
                "std::os::unix::fs",
                "std::os::windows::fs",
                "tokio::fs",
            ],
            &[
                "hard_link",
                "rename",
                "soft_link",
                "symlink",
                "symlink_dir",
                "symlink_file",
            ],
            does(WRITE_FILE, 0).and_does(WRITE_FILE, 1),
        )
        .calls(
            &[
                "async_fs::File",
                "async_std::fs::File",
                "fs_err::File",
                "fs_err::tokio::File",
                "smol::fs::File",
                "std::fs::File",
                "tokio::fs::File",
            ],
            &["open", "open_buffered"],
            does(READ_FILE, 0).also_after_a_dot(),
        )
        .calls(
            &[
                "async_fs::File",
                "async_std::fs::File",
                "fs_err::File",
                "fs_err::tokio::File",
                "smol::fs::File",
                "std::fs::File",
                "tokio::fs::File",
            ],
            &["create", "create_buffered", "create_new"],
            does(WRITE_FILE, 0).also_after_a_dot(),
        )
        .methods(
            &[
                "async_fs::DirBuilder",
                "async_std::fs::DirBuilder",
                "fs_err::tokio::DirBuilder",
                "smol::fs::DirBuilder",
                "std::fs::DirBuilder",
                "tokio::fs::DirBuilder",
            ],
            &["create"],
            does(WRITE_FILE, 1),
        )
        .methods(
            &[
                "async_fs::OpenOptions",
                "async_std::fs::OpenOptions",
                "fs_err::OpenOptions",
                "fs_err::tokio::OpenOptions",
                "smol::fs::OpenOptions",
                "std::fs::OpenOptions",
                "tokio::fs::OpenOptions",
            ],
            &["open"],
            does(WRITE_FILE, 1),
        )
        .methods(
            &[
                "async_process::Command",
                "async_std::process::Command",
                "smol::process::Command",
                "std::process::Command",
                "tokio::process::Command",
            ],
            &["arg", "args", "raw_arg"],
            does(RUN_PROGRAM, 1),
        )
        .calls(
            &[
                "async_process::Command",
                "async_std::process::Command",
                "smol::process::Command",
                "std::process::Command",
                "tokio::process::Command",
            ],
            &["new"],
            does(RUN_PROGRAM, 0),
        )
        .calls(
            &[
                "async_net::TcpStream",
                "async_std::net::TcpStream",
                "smol::net::TcpStream",
                "std::net::TcpStream",
                "tokio::net::TcpStream",
            ],
            &["connect"],
            does(SEND_DATA, 0).also_after_a_dot(),
        )
        .calls(
            &[
                "async_net::TcpStream",
                "async_std::net::TcpStream",
                "smol::net::TcpStream",
                "std::net::TcpStream",
                "tokio::net::TcpSocket",
                "tokio::net::TcpStream",
            ],
            &["connect_timeout"],
            does(SEND_DATA, 0),
        )
        .methods(&["tokio::net::TcpSocket"], &["connect"], does(SEND_DATA, 1))
}
