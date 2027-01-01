//! `bb8`, `deadpool`, `mobc`, `r2d2`, `rocket_db_pools` and `rocket_sync_db_pools`.

use zeroday_ast::{Facts, Library, PackageFact};

pub fn library() -> Library {
    Library::rust("pools").packages(
        &[
            "bb8*",
            "deadpool*",
            "mobc*",
            "r2d2*",
            "rocket_db_pools*",
            "rocket_sync_db_pools*",
        ],
        PackageFact::Pool,
    )
}
