//! `reqwest`, `reqwest_eventsource`, `reqwest_middleware`, `rquest` and `wreq`.

use zeroday_ast::{Facts, Library, PackageFact, READ_FILE, SEND_REQUEST, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("reqwest")
        // This sends the file to another server.
        .calls(
            &[
                "reqwest::blocking::multipart::Part",
                "reqwest::multipart::Part",
            ],
            &["file"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .methods(
            &[
                "reqwest::blocking::multipart::Form",
                "reqwest::multipart::Form",
            ],
            &["file"],
            does(READ_FILE, 2),
        )
        // Not every client has all of these.
        .calls(
            &["reqwest", "reqwest::blocking", "rquest", "wreq"],
            &[
                "connect",
                "delete",
                "delete_async",
                "get",
                "get_async",
                "head",
                "head_async",
                "options",
                "patch",
                "post",
                "post_async",
                "put",
                "put_async",
                "request_from",
                "trace",
                "websocket",
                "ws",
            ],
            does(SEND_REQUEST, 0),
        )
        // Not every client has all of these.
        .methods(
            &[
                "reqwest::Client",
                "reqwest::ClientBuilder",
                "reqwest::blocking::Client",
                "reqwest::blocking::ClientBuilder",
                "reqwest_middleware::ClientBuilder",
                "reqwest_middleware::ClientWithMiddleware",
                "rquest::Client",
                "wreq::Client",
            ],
            &[
                "connect",
                "delete",
                "delete_async",
                "get",
                "get_async",
                "head",
                "head_async",
                "options",
                "patch",
                "post",
                "post_async",
                "put",
                "put_async",
                "request_from",
                "trace",
                "websocket",
                "ws",
            ],
            does(SEND_REQUEST, 1),
        )
        .methods(
            &[
                "reqwest::Client",
                "reqwest::ClientBuilder",
                "reqwest::blocking::Client",
                "reqwest::blocking::ClientBuilder",
                "reqwest_middleware::ClientBuilder",
                "reqwest_middleware::ClientWithMiddleware",
                "rquest::Client",
                "wreq::Client",
            ],
            &["request", "request_url"],
            does(SEND_REQUEST, 2),
        )
        .calls(
            &["rquest", "wreq"],
            &["request", "request_url"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &["reqwest::Request", "reqwest::blocking::Request"],
            &["new"],
            does(SEND_REQUEST, 1),
        )
        .methods(
            &["reqwest::Request"],
            &["uri_mut", "url_mut"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &["rquest::Request", "wreq::Request"],
            &["new"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &["reqwest_eventsource::EventSource"],
            &["get", "head", "post"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .packages(&["reqwest*"], PackageFact::OtherClient)
}
