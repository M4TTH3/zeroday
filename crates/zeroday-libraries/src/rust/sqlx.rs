//! `sqlx`.

use zeroday_ast::{
    CallFact, Facts, Library, Passes, RUN_SQL, WRITE_FILE, does, is, passes, returns,
};

pub fn library() -> Library {
    let library = Library::rust("sqlx")
        .calls(
            &["sqlx"],
            &[
                "query",
                "query_as",
                "query_as_with",
                "query_scalar",
                "query_scalar_with",
                "query_with",
                "raw_sql",
            ],
            does(RUN_SQL, 0),
        )
        .methods(
            &["sqlx::QueryBuilder"],
            &["push", "with_arguments"],
            does(RUN_SQL, 1),
        )
        .calls(&["sqlx::QueryBuilder"], &["new"], does(RUN_SQL, 0))
        .methods(
            &[
                "sqlx::AnyConnection",
                "sqlx::AnyPool",
                "sqlx::MySqlConnection",
                "sqlx::MySqlPool",
                "sqlx::PgConnection",
                "sqlx::PgPool",
                "sqlx::Pool",
                "sqlx::SqliteConnection",
                "sqlx::SqlitePool",
                "sqlx::Transaction",
            ],
            &[
                "describe",
                "execute",
                "execute_many",
                "fetch",
                "fetch_all",
                "fetch_many",
                "fetch_one",
                "fetch_optional",
                "prepare",
            ],
            does(RUN_SQL, 1).also_without_a_type(&["sqlx"]),
        )
        .methods(
            &["sqlx::sqlite::SqliteConnectOptions"],
            &["filename"],
            does(WRITE_FILE, 1),
        )
        // The command has to be a text in the code.
        .named(
            &["query!", "query_as!", "query_scalar!"],
            passes(Passes::Nothing).and(is(&[CallFact::OnlyLooks, CallFact::RunsInputs])),
        )
        .named(&["query_file!", "query_file_as!"], passes(Passes::Nothing));
    with_types(library)
}

fn with_types(library: Library) -> Library {
    // These already know the type of a row.
    let queries = [
        "sqlx::query::Map",
        "sqlx::query::Query",
        "sqlx::query::QueryAs",
        "sqlx::query::QueryScalar",
    ];
    let pools = [
        "sqlx::..::AnyPool",
        "sqlx::..::MySqlPool",
        "sqlx::..::PgPool",
        "sqlx::..::Pool",
        "sqlx::..::SqlitePool",
    ];
    library
        .calls(
            &["sqlx"],
            &["query", "query_with"],
            returns("sqlx::query::Query"),
        )
        // The first type is the database.
        .calls(
            &["sqlx"],
            &["query_as", "query_as_with"],
            returns("<_, Row> -> sqlx::query::QueryAs<Row>"),
        )
        .calls(
            &["sqlx"],
            &["query_scalar", "query_scalar_with"],
            returns("<_, Value> -> sqlx::query::QueryScalar<Value>"),
        )
        .calls(
            &["sqlx"],
            &["query_as!", "query_file_as!"],
            returns("<Row> -> sqlx::query::Map<Row>"),
        )
        .calls(
            &["sqlx"],
            &[
                "query!",
                "query_file!",
                "query_file_scalar!",
                "query_scalar!",
            ],
            returns("sqlx::query::Map<_>"),
        )
        .methods(&queries[1..], &["bind", "persistent"], returns("Self"))
        .methods(
            &queries[..2],
            &["execute"],
            returns("Future<Result<_, sqlx::Error>>"),
        )
        .methods(
            &queries,
            &["fetch_all"],
            returns("Self<Row> -> Future<Result<Vec<Row>, sqlx::Error>>"),
        )
        .methods(
            &queries,
            &["fetch_one"],
            returns("Self<Row> -> Future<Result<Row, sqlx::Error>>"),
        )
        .methods(
            &queries,
            &["fetch_optional"],
            returns("Self<Row> -> Future<Result<Option<Row>, sqlx::Error>>"),
        )
        // For a plain `query` the row depends on the database.
        .methods(
            &queries,
            &["fetch_all"],
            returns("Future<Result<Vec<_>, sqlx::Error>>"),
        )
        .methods(
            &queries,
            &["fetch_one"],
            returns("Future<Result<_, sqlx::Error>>"),
        )
        .methods(
            &queries,
            &["fetch_optional"],
            returns("Future<Result<Option<_>, sqlx::Error>>"),
        )
        .methods(
            &pools,
            &["begin"],
            returns("Future<Result<sqlx::Transaction, sqlx::Error>>"),
        )
        .methods(
            &pools,
            &["acquire"],
            returns("Future<Result<sqlx::pool::PoolConnection, sqlx::Error>>"),
        )
        .methods(
            &["sqlx::..::Transaction"],
            &["begin"],
            returns("Future<Result<sqlx::Transaction, sqlx::Error>>"),
        )
        .methods(
            &["sqlx::..::Transaction"],
            &["commit", "rollback"],
            returns("Future<Result<(), sqlx::Error>>"),
        )
}
