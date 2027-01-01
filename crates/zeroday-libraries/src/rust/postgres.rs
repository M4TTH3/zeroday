//! `deadpool_postgres`, `postgres` and `tokio_postgres`.

use zeroday_ast::{Facts, Library, RUN_SQL, does, returns};

pub fn library() -> Library {
    let library = Library::rust("postgres").methods(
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
    );
    with_types(library)
}

/// Only for `tokio_postgres`, and mostly to know its errors.
fn with_types(library: Library) -> Library {
    // The connection does its work apart from the client, so there are two.
    const CONNECTED: &str = "Future<Result<(tokio_postgres::Client, tokio_postgres::Connection), tokio_postgres::Error>>";
    let clients = [
        "tokio_postgres::..::Client",
        "tokio_postgres::..::Transaction",
    ];
    library
        .call("tokio_postgres::connect", returns(CONNECTED))
        .methods(
            &["tokio_postgres::..::Config"],
            &["connect"],
            returns(CONNECTED),
        )
        .methods(
            &["tokio_postgres::..::Row"],
            &["try_get"],
            returns("Result<_, tokio_postgres::Error>"),
        )
        .methods(
            &["tokio_postgres::..::Transaction"],
            &["commit", "rollback"],
            returns("Future<Result<(), tokio_postgres::Error>>"),
        )
        .methods(
            &["tokio_postgres::..::Transaction"],
            &["savepoint"],
            returns("Future<Result<tokio_postgres::Transaction, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["batch_execute"],
            returns("Future<Result<(), tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["execute", "execute_raw", "execute_typed"],
            returns("Future<Result<u64, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["prepare", "prepare_typed"],
            returns("Future<Result<tokio_postgres::Statement, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["query", "query_typed"],
            returns("Future<Result<Vec<tokio_postgres::Row>, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["query_one"],
            returns("Future<Result<tokio_postgres::Row, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["query_opt"],
            returns("Future<Result<Option<tokio_postgres::Row>, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["query_raw"],
            returns("Future<Result<tokio_postgres::RowStream, tokio_postgres::Error>>"),
        )
        .methods(
            &clients,
            &["simple_query"],
            returns(
                "Future<Result<Vec<tokio_postgres::SimpleQueryMessage>, tokio_postgres::Error>>",
            ),
        )
        .methods(
            &clients,
            &["transaction"],
            returns("Future<Result<tokio_postgres::Transaction, tokio_postgres::Error>>"),
        )
}
