use axum::extract::{Query, State};
use sqlx::PgPool;

macro_rules! run {
    ($($part:tt)*) => {};
}

/// The type of a parameter looks like a key.
pub fn routes(db: PgPool) {
    route!(path: "/sort", |req: HttpRequest| { // route: sql-injection
        let sql = format!("SELECT * FROM users ORDER BY {}", req.query_string()); // route: sql-injection
        sqlx::query(&sql).fetch_all(&db) // expect: sql-injection
    });
}

/// The first text is not the one with the names in it.
pub async fn sort(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) {
    let sort = p.sort; // route: sql-injection
    let sql = run! { db: &db, tag: "users", "SELECT * FROM users ORDER BY {sort}" }; // route: sql-injection
    sqlx::query(&sql).fetch_all(&db).await?; // expect: sql-injection
}
