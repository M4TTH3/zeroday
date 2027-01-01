//! Code that we cannot read does something with what is in it, and nobody knows what. So the data
//! may still be in there.

use axum::extract::{Query, State};
use sqlx::PgPool;

pub async fn list(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) {
    let sort = builtin # wrap(p.sort); // route: sql-injection
    let sql = format!("SELECT * FROM posts ORDER BY {sort}"); // route: sql-injection
    sqlx::query(&sql).fetch_all(&db).await; // expect: sql-injection
}
