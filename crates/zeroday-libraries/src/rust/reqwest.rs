//! `reqwest`, `reqwest_eventsource`, `reqwest_middleware`, `rquest` and `wreq`.

use zeroday_ast::{
    Facts, Library, PackageFact, READ_FILE, SEND_REQUEST, also_after_a_dot, does, returns,
};

pub fn library() -> Library {
    let library = Library::rust("reqwest")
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
        .packages(&["reqwest*"], PackageFact::OtherClient);
    with_answers(with_requests(library))
}

/// The types up to the request. Both clients have the same, each in its own module.
fn with_requests(library: Library) -> Library {
    let clients = ["reqwest::Client", "reqwest::blocking::Client"];
    let builders = ["reqwest::ClientBuilder", "reqwest::blocking::ClientBuilder"];
    let requests = [
        "reqwest::RequestBuilder",
        "reqwest::blocking::RequestBuilder",
    ];
    library
        .calls(&clients, &["builder"], returns("self::ClientBuilder"))
        .methods(
            &clients,
            &["delete", "get", "head", "patch", "post", "put", "request"],
            returns("self::RequestBuilder"),
        )
        .methods(
            &builders,
            &["build"],
            returns("Result<self::Client, reqwest::Error>"),
        )
        // All others are settings.
        .methods(&builders, &["*"], returns("Self"))
        .methods(
            &requests,
            &["build"],
            returns("Result<self::Request, reqwest::Error>"),
        )
        .methods(&requests, &["try_clone"], returns("Option<Self>"))
        .methods(
            &requests,
            &[
                "basic_auth",
                "bearer_auth",
                "body",
                "form",
                "header",
                "headers",
                "json",
                "multipart",
                "query",
                "timeout",
                "version",
            ],
            returns("Self"),
        )
}

/// The types from the answer on. Without `blocking`, somebody has to wait for it.
fn with_answers(library: Library) -> Library {
    let both = ["reqwest::Response", "reqwest::blocking::Response"];
    library
        .call(
            "reqwest::get",
            returns("Future<Result<reqwest::Response, reqwest::Error>>"),
        )
        .call(
            "reqwest::blocking::get",
            returns("Result<reqwest::blocking::Response, reqwest::Error>"),
        )
        .method(
            "reqwest::Client::execute",
            returns("Future<Result<reqwest::Response, reqwest::Error>>"),
        )
        .method(
            "reqwest::RequestBuilder::send",
            returns("Future<Result<reqwest::Response, reqwest::Error>>"),
        )
        .method(
            "reqwest::blocking::Client::execute",
            returns("Result<reqwest::blocking::Response, reqwest::Error>"),
        )
        .method(
            "reqwest::blocking::RequestBuilder::send",
            returns("Result<reqwest::blocking::Response, reqwest::Error>"),
        )
        .methods(&both, &["status"], returns("reqwest::StatusCode"))
        .methods(&both, &["headers"], returns("&reqwest::header::HeaderMap"))
        .methods(&both, &["url"], returns("&reqwest::Url"))
        .methods(&both, &["content_length"], returns("Option<u64>"))
        .methods(
            &both,
            &["error_for_status"],
            returns("Result<Self, reqwest::Error>"),
        )
        .methods(
            &both,
            &["error_for_status_ref"],
            returns("Result<&Self, reqwest::Error>"),
        )
        .method(
            "reqwest::Response::bytes",
            returns("Future<Result<bytes::Bytes, reqwest::Error>>"),
        )
        .method(
            "reqwest::Response::chunk",
            returns("Future<Result<Option<bytes::Bytes>, reqwest::Error>>"),
        )
        .method(
            "reqwest::Response::json",
            returns("<T> -> Future<Result<T, reqwest::Error>>"),
        )
        .methods(
            &["reqwest::Response"],
            &["text", "text_with_charset"],
            returns("Future<Result<String, reqwest::Error>>"),
        )
        .method(
            "reqwest::blocking::Response::bytes",
            returns("Result<bytes::Bytes, reqwest::Error>"),
        )
        .method(
            "reqwest::blocking::Response::chunk",
            returns("Result<Option<bytes::Bytes>, reqwest::Error>"),
        )
        .method(
            "reqwest::blocking::Response::json",
            returns("<T> -> Result<T, reqwest::Error>"),
        )
        .methods(
            &["reqwest::blocking::Response"],
            &["text", "text_with_charset"],
            returns("Result<String, reqwest::Error>"),
        )
}
