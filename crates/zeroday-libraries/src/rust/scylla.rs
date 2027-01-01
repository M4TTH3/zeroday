//! `scylla`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("scylla")
        .methods(
            &[
                "scylla::LegacySession",
                "scylla::Session",
                "scylla::client::session::Session",
                "scylla::transport::session::Session",
            ],
            &[
                "prepare",
                "query",
                "query_iter",
                "query_paged",
                "query_single_page",
                "query_unpaged",
            ],
            does(RUN_SQL, 1).also_without_a_type(&["scylla"]),
        )
        // Those of a `Session` get a statement that is prepared.
        .methods(
            &[
                "scylla::CachingSession",
                "scylla::client::caching_session::CachingSession",
            ],
            &[
                "add_prepared_statement",
                "execute",
                "execute_iter",
                "execute_single_page",
                "execute_unpaged",
            ],
            does(RUN_SQL, 1),
        )
        .methods(
            &["scylla::batch::Batch", "scylla::statement::batch::Batch"],
            &["append_statement"],
            does(RUN_SQL, 1),
        )
}
