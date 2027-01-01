//! `datafusion`, `polars` and `polars_sql`.

use zeroday_ast::{Facts, Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("polars")
        .methods(
            &[
                "datafusion::execution::context::SessionContext",
                "datafusion::prelude::SessionContext",
            ],
            &["sql", "sql_with_options"],
            does(RUN_SQL, 1),
        )
        .calls(
            &["polars::sql", "polars_sql"],
            &["sql_expr"],
            does(RUN_SQL, 0),
        )
        .methods(
            &["polars::sql::SQLContext", "polars_sql::SQLContext"],
            &["execute"],
            does(RUN_SQL, 1),
        )
}
