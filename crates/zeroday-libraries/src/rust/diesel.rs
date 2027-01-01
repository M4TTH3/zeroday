//! `diesel` and `diesel_async`.

use zeroday_ast::{CallFact, Facts, Library, RUN_SQL, TypeFact, does, is, returns};

pub fn library() -> Library {
    let library = Library::rust("diesel")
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
        );
    with_types(library)
}

/// Only a query that starts with a function has a type here, such as `diesel::insert_into(users)`.
/// A table is made by a macro, so nobody knows what `users` is.
///
/// With `diesel_async` the same methods give a future. That is no problem, since nobody can wait
/// for a `Result`.
fn with_types(library: Library) -> Library {
    const RESULT: &str = "Self<T> -> Result<T, diesel::result::Error>";
    library
        .alias("diesel::QueryResult", RESULT)
        .alias("diesel::prelude::QueryResult", RESULT)
        .alias("diesel::result::QueryResult", RESULT)
        .prelude("diesel::prelude::QueryResult", "diesel::QueryResult")
        // It turns "nothing found" into a `None`.
        .method(
            "Result::optional",
            returns("Self<T, diesel::result::Error> -> Result<Option<T>, diesel::result::Error>"),
        )
        .call(
            "diesel::delete",
            returns("diesel::query_builder::DeleteStatement"),
        )
        .calls(
            &["diesel"],
            &["insert_into", "insert_or_ignore_into", "replace_into"],
            returns("diesel::query_builder::IncompleteInsertStatement"),
        )
        .call(
            "diesel::select",
            returns("diesel::query_builder::SelectStatement"),
        )
        .call(
            "diesel::sql_query",
            returns("diesel::query_builder::SqlQuery"),
        )
        .call(
            "diesel::update",
            returns("diesel::query_builder::UpdateStatement"),
        )
        .methods(
            &["diesel::query_builder::..::*"],
            &["execute"],
            returns("Result<usize, diesel::result::Error>"),
        )
        .methods(
            &["diesel::query_builder::..::*"],
            &["first", "get_result"],
            returns("<Row> -> Result<Row, diesel::result::Error>"),
        )
        .methods(
            &["diesel::query_builder::..::*"],
            &["get_results", "load"],
            returns("<Row> -> Result<Vec<Row>, diesel::result::Error>"),
        )
        .methods(
            &["diesel::query_builder::..::IncompleteInsertStatement"],
            &["default_values", "values"],
            returns("diesel::query_builder::InsertStatement"),
        )
        .methods(
            &["diesel::query_builder::..::*"],
            &[
                "bind",
                "filter",
                "limit",
                "on_conflict_do_nothing",
                "order",
                "order_by",
                "returning",
                "set",
                "sql",
            ],
            returns("Self"),
        )
}
