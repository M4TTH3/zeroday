//! `cdrs_tokio`, `neo4rs`, `odbc_api`, `oracle`, `rbatis`, `surrealdb` and `tiberius`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("other_databases")
        .methods(
            &["tiberius::Client"],
            &["execute", "query", "simple_query"],
            does(RUN_SQL, 1).also_without_a_type(&["tiberius"]),
        )
        .calls(&["tiberius::Query"], &["new"], does(RUN_SQL, 0))
        .methods(
            &["cdrs_tokio::cluster::session::Session"],
            &[
                "prepare",
                "prepare_raw",
                "query",
                "query_with_params",
                "query_with_values",
            ],
            does(RUN_SQL, 1),
        )
        .methods(
            &["odbc_api::Connection", "odbc_api::Preallocated"],
            &[
                "execute",
                "execute_polling",
                "into_cursor",
                "into_prepared",
                "prepare",
            ],
            does(RUN_SQL, 1).also_without_a_type(&["odbc_api"]),
        )
        .methods(
            &["oracle::Connection"],
            &[
                "batch",
                "execute",
                "execute_named",
                "query",
                "query_as",
                "query_as_named",
                "query_named",
                "query_row",
                "query_row_as",
                "query_row_as_named",
                "query_row_named",
                "statement",
            ],
            does(RUN_SQL, 1),
        )
        .methods(
            &[
                "rbatis::RBatis",
                "rbatis::RBatisConnExecutor",
                "rbatis::RBatisTxExecutor",
                "rbatis::RBatisTxExecutorGuard",
                "rbatis::executor::RBatisConnExecutor",
                "rbatis::executor::RBatisTxExecutor",
                "rbatis::executor::RBatisTxExecutorGuard",
            ],
            &["exec", "exec_decode", "query", "query_decode"],
            does(RUN_SQL, 1),
        )
        .calls(&["neo4rs"], &["query"], does(RUN_SQL, 0))
        .calls(&["neo4rs::Query"], &["new"], does(RUN_SQL, 0))
        .methods(
            &[
                "surrealdb::Surreal",
                "surrealdb::method::Query",
                "surrealdb::method::Transaction",
            ],
            &["query"],
            does(RUN_SQL, 1),
        )
}
