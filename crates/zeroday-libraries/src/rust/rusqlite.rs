//! `duckdb`, `libsql`, `rusqlite`, `sqlite` and `turso`.

use zeroday_ast::{
    CallFact, Facts, Library, Passes, RUN_SQL, WRITE_FILE, also_after_a_dot, does, is, passes,
    returns,
};

pub fn library() -> Library {
    let library = Library::rust("rusqlite")
        .named(
            &["params!"],
            passes(Passes::All).and(is(&[CallFact::ListsParams, CallFact::OnlyLooks])),
        )
        .named(
            &["named_params!"],
            passes(Passes::All).and(is(&[CallFact::ListsParams])),
        )
        .methods(
            &[
                "duckdb::Connection",
                "duckdb::Transaction",
                "libsql::Connection",
                "libsql::Transaction",
                "rusqlite::Connection",
                "rusqlite::Transaction",
                "turso::Connection",
                "turso::transaction::Transaction",
            ],
            &[
                "execute",
                "execute_batch",
                "execute_transactional_batch",
                "prepare",
                "prepare_cached",
                "prepare_with_flags",
                "query",
                "query_one",
                "query_row",
                "query_row_and_then",
            ],
            does(RUN_SQL, 1).also_without_a_type(&["duckdb", "libsql", "sqlite", "turso"]),
        )
        .methods(
            &["sqlite::Connection"],
            &["execute", "iterate", "prepare"],
            does(RUN_SQL, 1),
        )
        // A database in a file. Most of these make the file if it is not there.
        .calls(
            &[
                "duckdb::Connection",
                "rusqlite::Connection",
                "sqlite::Connection",
            ],
            &["open", "open_thread_safe"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        // A database in a file. Most of these make the file if it is not there.
        .calls(
            &[
                "duckdb::Connection",
                "rusqlite::Connection",
                "sqlite::Connection",
            ],
            &["open_with_flags", "open_with_flags_and_vfs"],
            does(WRITE_FILE, 0),
        )
        .calls(&["sqlite"], &["open"], does(WRITE_FILE, 0))
        .calls(
            &["libsql::Builder"],
            &["new_local", "new_local_replica"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .calls(
            &["libsql::Builder"],
            &["new_remote_replica", "new_synced_database"],
            does(WRITE_FILE, 0),
        )
        .named(
            &[
                "query_and_then",
                "query_map",
                "query_row",
                "query_row_and_then",
            ],
            passes(Passes::Closure).and(is(&[CallFact::Rows])),
        );
    with_types(library)
}

/// Only for `rusqlite` itself, and mostly to know its errors.
fn with_types(library: Library) -> Library {
    // The other two can do all that a connection can.
    let connections = [
        "rusqlite::..::Connection",
        "rusqlite::..::Savepoint",
        "rusqlite::..::Transaction",
    ];
    let statements = ["rusqlite::..::CachedStatement", "rusqlite::..::Statement"];
    library
        // In `rusqlite::Result<User, Bad>`, somebody chose the error.
        .alias("rusqlite::Result", "Self<T, E> -> Result<T, E>")
        .alias("rusqlite::Result", "Self<T> -> Result<T, rusqlite::Error>")
        // It turns "nothing found" into a `None`.
        .method(
            "Result::optional",
            returns("Self<T, rusqlite::Error> -> Result<Option<T>, rusqlite::Error>"),
        )
        .calls(
            &["rusqlite::Connection"],
            &["open*"],
            returns("Result<Self, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["execute"],
            returns("Result<usize, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["busy_timeout", "execute_batch", "pragma_update"],
            returns("Result<(), rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["pragma_query_value", "query_row"],
            returns("Result<_, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["prepare"],
            returns("Result<rusqlite::Statement, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["prepare_cached"],
            returns("Result<rusqlite::CachedStatement, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &["savepoint"],
            returns("Result<rusqlite::Savepoint, rusqlite::Error>"),
        )
        .methods(
            &connections,
            &[
                "transaction",
                "transaction_with_behavior",
                "unchecked_transaction",
            ],
            returns("Result<rusqlite::Transaction, rusqlite::Error>"),
        )
        .methods(
            &connections[1..],
            &["commit", "finish", "rollback"],
            returns("Result<(), rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["execute"],
            returns("Result<usize, rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["exists"],
            returns("Result<bool, rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["insert"],
            returns("Result<i64, rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["query"],
            returns("Result<rusqlite::Rows, rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["query_map"],
            returns("Result<Iterator<Result<_, rusqlite::Error>>, rusqlite::Error>"),
        )
        .methods(
            &statements,
            &["query_row"],
            returns("Result<_, rusqlite::Error>"),
        )
        // Many write `row.get::<_, String>(0)`, and only the second type is the one of the value.
        .methods(
            &["rusqlite::..::Row"],
            &["get"],
            returns("Result<_, rusqlite::Error>"),
        )
        .methods(
            &["rusqlite::..::Rows"],
            &["next"],
            returns("Result<Option<&rusqlite::Row>, rusqlite::Error>"),
        )
}
