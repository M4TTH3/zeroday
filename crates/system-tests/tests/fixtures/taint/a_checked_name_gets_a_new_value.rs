use axum::extract::Query;
use sqlx::PgPool;

const COLUMNS: [&str; 2] = ["id", "title"];

fn is_known(name: &str) -> bool {
    COLUMNS.contains(&name)
}

// The first name is fine, so the route has to show the second one.
pub async fn list(
    Query(p): Query<Params>, // route: sql-injection
    db: PgPool,
) {
    let mut name = p.column;
    let ok = is_known(&name);
    if p.is_long {
        name = p.order; // route: sql-injection
    }
    if ok {
        sqlx::query(&name).execute(&db).await; // expect: sql-injection
    }
}
