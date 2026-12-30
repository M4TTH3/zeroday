use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) {
    if is_allowed(&p.sort) {
        sqlx::query(&format!("SELECT {} FROM posts", p.sort)).execute(&db).await;
        sqlx::query(&format!("SELECT {} FROM posts", p.name)).execute(&db).await; // expect: sql-check
    }
    sqlx::query(&format!("SELECT {} FROM posts", p.sort)).execute(&db).await; // expect: sql-check
}

fn is_allowed(column: &str) -> bool {
    columns_of_the_table().contains(&column)
}
