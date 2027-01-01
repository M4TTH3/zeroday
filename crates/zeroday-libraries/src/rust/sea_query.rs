//! `sea-query` and `sql-builder`, which put a query together.

use zeroday_ast::{Facts, Library, Passes, passes};

pub fn library() -> Library {
    Library::rust("sea_query")
        .named(
            &["bind_name", "bind_names", "bind_nums", "binds"],
            passes(Passes::First),
        )
        .named(
            &[
                "and_where_in_quoted",
                "and_where_like",
                "and_where_like_any",
                "and_where_like_left",
                "and_where_like_right",
                "and_where_not_in_quoted",
                "and_where_not_like",
                "and_where_not_like_any",
                "and_where_not_like_left",
                "and_where_not_like_right",
                "or_where_like",
                "or_where_like_any",
                "or_where_like_left",
                "or_where_like_right",
                "or_where_not_like",
                "or_where_not_like_any",
                "or_where_not_like_left",
                "or_where_not_like_right",
                "set_str",
            ],
            passes(Passes::FirstTwo),
        )
}
