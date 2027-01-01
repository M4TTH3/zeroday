//! `imap`, `lettre`, `rumqttc`, `rust_socketio`, `tokio_socks` and `tonic`.

use zeroday_ast::{Library, SEND_DATA, does};

pub fn library() -> Library {
    Library::rust("messages")
        .calls(
            &["tonic::transport::Channel", "tonic::transport::Endpoint"],
            &["from_shared"],
            does(SEND_DATA, 0).also_after_a_dot(),
        )
        .calls(
            &["tonic::transport::Channel", "tonic::transport::Endpoint"],
            &["new"],
            does(SEND_DATA, 0),
        )
        .calls(
            &[
                "rust_socketio::ClientBuilder",
                "rust_socketio::asynchronous::ClientBuilder",
            ],
            &["new"],
            does(SEND_DATA, 0),
        )
        .calls(
            &[
                "lettre::AsyncSmtpTransport",
                "lettre::SmtpTransport",
                "lettre::transport::smtp::AsyncSmtpTransport",
                "lettre::transport::smtp::SmtpTransport",
            ],
            &["builder_dangerous", "from_url", "relay", "starttls_relay"],
            does(SEND_DATA, 0).also_after_a_dot(),
        )
        .calls(
            &["imap"],
            &["connect", "connect_starttls"],
            does(SEND_DATA, 0),
        )
        .calls(
            &["rumqttc::MqttOptions"],
            &["parse_url"],
            does(SEND_DATA, 0).also_after_a_dot(),
        )
        .calls(&["rumqttc::MqttOptions"], &["new"], does(SEND_DATA, 1))
        .calls(
            &[
                "tokio_socks::tcp::Socks4Stream",
                "tokio_socks::tcp::Socks5Stream",
            ],
            &["connect"],
            does(SEND_DATA, 1).also_after_a_dot(),
        )
}
