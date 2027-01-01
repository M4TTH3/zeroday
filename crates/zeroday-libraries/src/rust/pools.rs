//! `bb8`, `deadpool`, `mobc`, `r2d2`, `rocket_db_pools` and `rocket_sync_db_pools`.

use zeroday_ast::{About, Library};

pub fn library() -> Library {
    Library::rust("pools")
        .packages("bb8", About::Pool)
        .packages("deadpool", About::Pool)
        .packages("mobc", About::Pool)
        .packages("r2d2", About::Pool)
        .packages("rocket_db_pools", About::Pool)
        .packages("rocket_sync_db_pools", About::Pool)
}
