//! `gcp_bigquery_client`, `snowflake_api` and `worker`.

use zeroday_ast::{Facts, Library, RUN_SQL, SEND_REQUEST, also_after_a_dot, does, makes};

pub fn library() -> Library {
    Library::rust("cloud_databases")
        .calls(
            &["gcp_bigquery_client::model::query_request::QueryRequest"],
            &["new"],
            does(RUN_SQL, 0),
        )
        .methods(
            &[
                "snowflake_api::SnowflakeApi",
                "worker::D1Database",
                "worker::D1DatabaseSession",
                "worker::SqlStorage",
            ],
            &["exec", "exec_json", "exec_raw", "prepare"],
            does(RUN_SQL, 1),
        )
        .calls(
            &["worker::Request"],
            &["new", "new_with_init"],
            does(SEND_REQUEST, 0),
        )
        .calls(
            &["worker::Fetch"],
            &["Url"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .methods(&["worker::Fetcher"], &["fetch"], does(SEND_REQUEST, 1))
        .named(&["d1"], makes("worker::D1Database"))
}
