use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) {
    let mut order = p.sort;
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {order}")).execute(&db).await; // expect: sql-injection
    order = String::from("id");
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {order}")).execute(&db).await;
}
