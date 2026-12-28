use axum::extract::{Path, Query};

pub async fn by_id(Path(id): Path<u64>, db: PgPool) {
    sqlx::query(&format!("SELECT * FROM users WHERE id = {id}")).execute(&db).await;
}

pub async fn page(Query(p): Query<Params>, db: PgPool) {
    let page = p.page.parse::<u32>().unwrap_or(0);
    let size: u32 = p.size.parse().unwrap_or(20);
    let q = format!("SELECT * FROM posts LIMIT {size} OFFSET {}", page * size);
    sqlx::query(&q).execute(&db).await;
    let unread = format!("SELECT * FROM posts OFFSET {}", p.page);
    sqlx::query(&unread).execute(&db).await; // expect: sql-injection
}
