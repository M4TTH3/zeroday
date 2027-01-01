//! `axum`, `http`, `hyper`, `hyper_util` and `isahc`.

use zeroday_ast::{Facts, Library, PackageFact, SEND_DATA, does};

pub fn library() -> Library {
    Library::rust("hyper")
        // Not every client has all of these.
        .methods(
            &[
                "hyper::Client",
                "hyper::client::Client",
                "hyper_util::client::legacy::Client",
                "isahc::HttpClient",
                "isahc::HttpClientBuilder",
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
            does(SEND_DATA, 1),
        )
        // Not every client has all of these.
        .calls(
            &["isahc"],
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
            does(SEND_DATA, 0),
        )
        .methods(
            &[
                "http::Request",
                "http::request::Builder",
                "hyper::Request",
                "isahc::Request",
            ],
            &["uri"],
            does(SEND_DATA, 1),
        )
        .methods(
            &["axum::extract::Request"],
            &["uri_mut", "url_mut"],
            does(SEND_DATA, 1),
        )
        .methods(
            &["http::Request", "hyper::Request"],
            &["uri_mut"],
            does(SEND_DATA, 1),
        )
        .calls(
            &["http::Request", "hyper::Request"],
            &["url_mut"],
            does(SEND_DATA, 0),
        )
        .calls(
            &["http::Request", "hyper::Request", "isahc::Request"],
            &[
                "connect", "delete", "get", "head", "options", "patch", "post", "put", "trace",
            ],
            does(SEND_DATA, 0),
        )
        .packages(&["hyper*"], PackageFact::OtherClient)
        .packages(&["isahc*"], PackageFact::OtherClient)
}
