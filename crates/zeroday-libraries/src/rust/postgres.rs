//! `deadpool_postgres`, `postgres` and `tokio_postgres`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("postgres").methods(
        &[
            "deadpool_postgres::Client",
            "deadpool_postgres::Transaction",
            "postgres::Client",
            "postgres::Transaction",
            "tokio_postgres::Client",
            "tokio_postgres::Transaction",
        ],
        &[
            "batch_execute",
            "execute",
            "execute_raw",
            "prepare",
            "prepare_cached",
            "prepare_typed",
            "query",
            "query_one",
            "query_opt",
            "query_raw",
            "query_typed",
            "query_typed_raw",
            "simple_query",
            "simple_query_raw",
        ],
        does(RUN_SQL, 1).also_without_a_type(&["postgres"]),
    )
}
