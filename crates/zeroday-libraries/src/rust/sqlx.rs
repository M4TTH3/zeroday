//! `sqlx`.

use zeroday_ast::{Facts, Library, RUN_SQL, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("sqlx")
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
}
