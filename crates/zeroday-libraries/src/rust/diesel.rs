//! `diesel` and `diesel_async`.

use zeroday_ast::{CallFact, Facts, Library, RUN_SQL, TypeFact, does, is};

pub fn library() -> Library {
    Library::rust("diesel")
        .calls(
            &["diesel", "diesel::dsl", "diesel_async"],
            &["sql", "sql_query"],
            does(RUN_SQL, 0),
        )
        .methods(
            &[
                "diesel::MysqlConnection",
                "diesel::PgConnection",
                "diesel::SqliteConnection",
                "diesel_async::AsyncMysqlConnection",
                "diesel_async::AsyncPgConnection",
            ],
            &["batch_execute"],
            does(RUN_SQL, 1).also_without_a_type(&["diesel"]),
        )
        .calls(
            &["", "diesel::.."],
            &[
                "delete",
                "insert_into",
                "insert_or_ignore_into",
                "replace_into",
                "select",
                "update",
            ],
            is(&[CallFact::StartsQuery]),
        )
        // These get only the connection, as in `users.load(&mut db)`.
        .named(
            &[
                "execute",
                "first",
                "get_result",
                "get_results",
                "load",
                "load_iter",
            ],
            is(&[CallFact::RunsOn]),
        )
        .types(
            &["diesel::..::RunQueryDsl", "diesel_async::..::RunQueryDsl"],
            TypeFact::RunsQueries,
        )
}
