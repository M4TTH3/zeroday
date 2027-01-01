//! Types that do a job, such as a client or a connection, though their name does not end like one.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is};

pub fn library() -> Library {
    Library::rust("clients")
        .types(
            &[
                "kube::..::Api",
                "mongodb::..::Collection",
                "mongodb::..::Database",
                "octocrab::..::Octocrab",
                "redis::..::ConnectionManager",
                "reqwest_middleware::..::ClientWithMiddleware",
                "tonic::..::Channel",
                "ureq::..::Agent",
            ],
            TypeFact::Client,
        )
        // What a pool of `deadpool` lends out.
        .types(
            &["..::deadpool::Object", "..::managed::Object"],
            TypeFact::Connection,
        )
        // It names what is in the database.
        .types(&["mongodb::..::Collection"], TypeFact::OnlyNames)
        // The answer of a database. `find_one_and_update` can give what it has just written.
        .methods(
            &[
                "deadpool_postgres::..",
                "postgres::..",
                "tokio_postgres::..",
            ],
            &[
                "query",
                "query_one",
                "query_opt",
                "query_typed",
                "simple_query",
            ],
            is(&[CallFact::Asks]),
        )
        .methods(
            &["mongodb::.."],
            &[
                "aggregate",
                "find",
                "find_one",
                "find_one_and_delete",
                "find_one_with_session",
                "find_with_session",
            ],
            is(&[CallFact::Asks]),
        )
}
