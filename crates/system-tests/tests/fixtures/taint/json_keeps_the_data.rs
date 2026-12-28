use axum::Json;
use axum::extract::{Query, State};
use serde_json::{Value, json};
use sqlx::PgPool;

/// The data goes into an object and out again.
pub async fn sort(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) {
    let search = json!({ "page": 1, "order": { "by": p.sort } }); // route: sql-injection
    let sql = format!("SELECT * FROM users ORDER BY {}", search["order"]["by"]); // route: sql-injection
    sqlx::query(&sql).fetch_all(&db).await?; // expect: sql-injection
}

/// The mistake itself is in the object.
pub async fn find(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) -> Json<Value> {
    let sql = format!("SELECT * FROM users WHERE name = '{}'", p.name); // route: sql-injection
    Json(json!({
        "error": null,
        "result": {
            "users": sqlx::query(&sql).fetch_all(&db).await?, // expect: sql-injection
        },
    }))
}
