//! The package `http`, which servers and clients share.

use zeroday_ast::{CallFact, Facts, Library, Passes, TypeFact, is, passes};

/// The types with functions that make a request.
const NEW: &[&str] = &[
    "axum::..::Request",
    "http::..::Request",
    "hyper::..::Request",
    "..::http::..::Request",
    "axum::..::request::Builder",
    "http::..::request::Builder",
    "hyper::..::request::Builder",
    "..::http::..::request::Builder",
];

pub fn library() -> Library {
    Library::rust("http")
        .types(
            &[
                "axum::..",
                "http::..",
                "hyper::..",
                "..::http::..",
                "tonic::..::Uri",
            ],
            TypeFact::OfHttp,
        )
        .types(&["Uri"], TypeFact::HttpAddress)
        .types(&["HeaderMap"], TypeFact::ForBoth)
        .types(&["Request"], TypeFact::ByItsBody)
        .types(
            &["Empty", "Full", "reqwest::..::Body"],
            TypeFact::ClientBody,
        )
        .types(&["Bytes", "String", "Vec", "str"], TypeFact::WholeBody)
        // A new request, and one out of the first argument.
        .calls(
            NEW,
            &[
                "builder", "connect", "default", "delete", "get", "head", "new", "options",
                "patch", "post", "put", "trace",
            ],
            is(&[CallFact::NewRequest]),
        )
        .calls(
            NEW,
            &["from", "from_parts", "try_from"],
            passes(Passes::First).and(is(&[CallFact::NewRequest])),
        )
        // The headers and the path are still there.
        .methods(
            &[
                "axum::..::Request",
                "http::..::Request",
                "hyper::..::Request",
                "..::http::..::Request",
                "axum::..::Response",
                "http::..::Response",
                "hyper::..::Response",
                "..::http::..::Response",
                "tonic::..::Request",
                "tonic::..::Response",
            ],
            &["map"],
            passes(Passes::All),
        )
}
