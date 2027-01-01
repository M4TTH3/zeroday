//! `tokio_tungstenite` and `tungstenite`.

use zeroday_ast::{Facts, Library, SEND_REQUEST, does};

pub fn library() -> Library {
    Library::rust("tungstenite").calls(
        &["tokio_tungstenite", "tungstenite"],
        &[
            "connect",
            "connect_async",
            "connect_async_tls_with_config",
            "connect_async_with_config",
            "connect_with_config",
        ],
        does(SEND_REQUEST, 0),
    )
}
