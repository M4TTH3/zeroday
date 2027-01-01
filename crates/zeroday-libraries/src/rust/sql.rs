//! Commands for a database, by names that many libraries share.

use zeroday_ast::{CallFact, Facts, Library, Passes, is, passes};

pub fn library() -> Library {
    Library::rust("sql")
        .named(&["query_async"], passes(Passes::Nothing))
        .named(&["bind"], passes(Passes::First))
        .named(
            &[
                "from_sql_and_values",
                "from_string",
                "prep",
                "query",
                "query_as",
                "query_as_with",
                "query_scalar",
                "query_scalar_with",
                "query_with",
                "raw_sql",
                "sql_query",
            ],
            is(&[CallFact::Command]),
        )
}
