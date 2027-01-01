//! `clickhouse`, `clickhouse_rs` and `klickhouse`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("clickhouse")
        .methods(
            &["clickhouse::Client"],
            &["insert_native", "query", "query_raw"],
            does(RUN_SQL, 1).also_without_a_type(&["clickhouse"]),
        )
        .methods(
            &["clickhouse_rs::ClientHandle", "klickhouse::Client"],
            &[
                "execute",
                "insert_native",
                "insert_native_block",
                "query",
                "query_collect",
                "query_one",
                "query_opt",
                "query_raw",
            ],
            does(RUN_SQL, 1).also_without_a_type(&["clickhouse_rs", "klickhouse"]),
        )
}
