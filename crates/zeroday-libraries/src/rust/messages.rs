//! `imap`, `lettre`, `rumqttc`, `rust_socketio`, `tokio_socks` and `tonic`.

use zeroday_ast::{Facts, Library, SEND_REQUEST, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("messages")
        .calls(
            &["tonic::transport::Channel", "tonic::transport::Endpoint"],
            &["from_shared"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .calls(
            &["tonic::transport::Channel", "tonic::transport::Endpoint"],
            &["new"],
            does(SEND_REQUEST, 0),
        )
        .calls(
            &[
                "rust_socketio::ClientBuilder",
                "rust_socketio::asynchronous::ClientBuilder",
            ],
            &["new"],
            does(SEND_REQUEST, 0),
        )
        .calls(
            &[
                "lettre::AsyncSmtpTransport",
                "lettre::SmtpTransport",
                "lettre::transport::smtp::AsyncSmtpTransport",
                "lettre::transport::smtp::SmtpTransport",
            ],
            &["builder_dangerous", "from_url", "relay", "starttls_relay"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .calls(
            &["imap"],
            &["connect", "connect_starttls"],
            does(SEND_REQUEST, 0),
        )
        .calls(
            &["rumqttc::MqttOptions"],
            &["parse_url"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .calls(&["rumqttc::MqttOptions"], &["new"], does(SEND_REQUEST, 1))
        .calls(
            &[
                "tokio_socks::tcp::Socks4Stream",
                "tokio_socks::tcp::Socks5Stream",
            ],
            &["connect"],
            also_after_a_dot(does(SEND_REQUEST, 1)),
        )
}
