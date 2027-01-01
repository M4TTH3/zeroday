//! `diesel` and `diesel_async`.

use zeroday_ast::{Library, RUN_SQL, does};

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
}
