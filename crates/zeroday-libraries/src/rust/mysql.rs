//! `mysql` and `mysql_async`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("mysql").methods(
        &[
            "mysql::Conn",
            "mysql::PooledConn",
            "mysql::Transaction",
            "mysql_async::Conn",
            "mysql_async::Transaction",
        ],
        &[
            "exec",
            "exec_drop",
            "exec_first",
            "exec_iter",
            "exec_map",
            "prep",
            "query",
            "query_drop",
            "query_first",
            "query_first_opt",
            "query_fold",
            "query_fold_opt",
            "query_iter",
            "query_map",
            "query_map_opt",
            "query_opt",
        ],
        does(RUN_SQL, 1).also_without_a_type(&["mysql"]),
    )
}
