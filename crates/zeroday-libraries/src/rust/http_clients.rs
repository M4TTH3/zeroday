//! `attohttpc`, `awc`, `curl`, `ehttp`, `eventsource_client`, `minreq`, `octocrab`, `spin_sdk`,
//! `surf` and `ureq`.

use zeroday_ast::{
    Facts, Library, PackageFact, RUN_SQL, SEND_REQUEST, also_after_a_dot, does, makes,
};

pub fn library() -> Library {
    Library::rust("http_clients")
        .methods(
            &[
                "spin_sdk::mysql::Connection",
                "spin_sdk::pg3::Connection",
                "spin_sdk::pg4::Connection",
                "spin_sdk::pg::Connection",
                "spin_sdk::sqlite3::Connection",
                "spin_sdk::sqlite::Connection",
            ],
            &["execute", "query"],
            does(RUN_SQL, 1),
        )
        // Not every client has all of these.
        .calls(
            &["attohttpc", "minreq", "surf", "ureq"],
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
                "attohttpc::Session",
                "awc::Client",
                "awc::ClientBuilder",
                "surf::Client",
                "ureq::Agent",
                "ureq::AgentBuilder",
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
                "awc::Client",
                "surf::Client",
                "ureq::Agent",
                "ureq::AgentBuilder",
            ],
            &["request", "request_url"],
            does(SEND_REQUEST, 2),
        )
        .calls(
            &["ureq"],
            &["request", "request_url"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &[
                "attohttpc::RequestBuilder",
                "minreq::Request",
                "surf::Request",
                "surf::RequestBuilder",
            ],
            &["new"],
            does(SEND_REQUEST, 1),
        )
        .methods(
            &["curl::easy::Easy", "curl::easy::Easy2"],
            &["url"],
            does(SEND_REQUEST, 1),
        )
        .methods(
            &["spin_sdk::http::RequestBuilder"],
            &["uri"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &[
                "ehttp::Request",
                "spin_sdk::http::Request",
                "spin_sdk::http::RequestBuilder",
            ],
            &["new"],
            does(SEND_REQUEST, 1),
        )
        .calls(
            &["ehttp::Request"],
            &["get", "head", "post"],
            does(SEND_REQUEST, 0),
        )
        .calls(
            &["eventsource_client::ClientBuilder"],
            &["for_url"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .calls(&["surf"], &["client"], makes("surf::Client"))
        .calls(&["ureq"], &["agent"], makes("ureq::Agent"))
        .calls(&["ureq"], &["builder"], makes("ureq::AgentBuilder"))
        .packages(&["awc*"], PackageFact::OtherClient)
        .packages(&["octocrab*"], PackageFact::OtherClient)
        .packages(&["surf*"], PackageFact::OtherClient)
        .packages(&["ureq*"], PackageFact::OtherClient)
}
