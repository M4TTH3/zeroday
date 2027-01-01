//! `sea_orm` and `sea_query`.

use zeroday_ast::{Library, RUN_SQL, does};

pub fn library() -> Library {
    Library::rust("sea_orm")
        .calls(
            &["sea_orm::Statement"],
            &["from_sql_and_values", "from_string"],
            does(RUN_SQL, 1).also_after_a_dot(),
        )
        .methods(
            &[
                "sea_orm::DatabaseConnection",
                "sea_orm::DatabaseTransaction",
            ],
            &["execute_unprepared"],
            does(RUN_SQL, 1).also_without_a_type(&["sea_orm"]),
        )
        // A text in a query that is built.
        .calls(
            &[
                "sea_orm::entity::prelude::Expr",
                "sea_orm::prelude::Expr",
                "sea_query::Expr",
                "sea_query::SimpleExpr",
            ],
            &["Custom", "cust"],
            does(RUN_SQL, 0).also_after_a_dot(),
        )
        // A text in a query that is built.
        .calls(
            &[
                "sea_orm::entity::prelude::Expr",
                "sea_orm::prelude::Expr",
                "sea_query::Expr",
                "sea_query::SimpleExpr",
            ],
            &["cust_with_expr", "cust_with_exprs", "cust_with_values"],
            does(RUN_SQL, 0),
        )
}
