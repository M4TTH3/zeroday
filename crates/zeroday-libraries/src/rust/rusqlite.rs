//! `duckdb`, `libsql`, `rusqlite`, `sqlite` and `turso`.

use zeroday_ast::{
    CallFact, Facts, Library, Passes, RUN_SQL, WRITE_FILE, also_after_a_dot, does, is, passes,
};

pub fn library() -> Library {
    Library::rust("rusqlite")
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
        )
}
