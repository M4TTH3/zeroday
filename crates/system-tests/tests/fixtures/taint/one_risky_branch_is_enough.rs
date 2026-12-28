use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) {
    let order = if p.sort.is_empty() { "id" } else { &p.sort };
    let q = format!("SELECT * FROM posts ORDER BY {order}");
    sqlx::query(&q).execute(&db).await; // expect: sql-injection

    let order = match p.sort.as_str() {
        "new" => "created_at",
        _ => "id",
    };
    let q = format!("SELECT * FROM posts ORDER BY {order}");
    sqlx::query(&q).execute(&db).await;
}
