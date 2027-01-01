//! `ftp` and `suppaftp`.

use zeroday_ast::{Facts, Library, SEND_REQUEST, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("ftp")
        .calls(
            &[
                "ftp::FtpStream",
                "suppaftp::AsyncFtpStream",
                "suppaftp::AsyncNativeTlsFtpStream",
                "suppaftp::AsyncRustlsFtpStream",
                "suppaftp::FtpStream",
                "suppaftp::ImplFtpStream",
                "suppaftp::NativeTlsFtpStream",
                "suppaftp::RustlsFtpStream",
                "suppaftp::smol::AsyncFtpStream",
                "suppaftp::smol::AsyncNativeTlsFtpStream",
                "suppaftp::smol::AsyncRustlsFtpStream",
                "suppaftp::smol::ImplAsyncFtpStream",
                "suppaftp::tokio::AsyncFtpStream",
                "suppaftp::tokio::AsyncNativeTlsFtpStream",
                "suppaftp::tokio::AsyncRustlsFtpStream",
                "suppaftp::tokio::ImplAsyncFtpStream",
            ],
            &["connect"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .calls(
            &[
                "ftp::FtpStream",
                "suppaftp::AsyncFtpStream",
                "suppaftp::AsyncNativeTlsFtpStream",
                "suppaftp::AsyncRustlsFtpStream",
                "suppaftp::FtpStream",
                "suppaftp::ImplFtpStream",
                "suppaftp::NativeTlsFtpStream",
                "suppaftp::RustlsFtpStream",
                "suppaftp::smol::AsyncFtpStream",
                "suppaftp::smol::AsyncNativeTlsFtpStream",
                "suppaftp::smol::AsyncRustlsFtpStream",
                "suppaftp::smol::ImplAsyncFtpStream",
                "suppaftp::tokio::AsyncFtpStream",
                "suppaftp::tokio::AsyncNativeTlsFtpStream",
                "suppaftp::tokio::AsyncRustlsFtpStream",
                "suppaftp::tokio::ImplAsyncFtpStream",
            ],
            &["connect_secure_implicit", "connect_timeout"],
            does(SEND_REQUEST, 0),
        )
}
