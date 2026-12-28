use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !["id", "score"].contains(&p.sort.as_str()) {
        return Err(Error::BadSort);
    }
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).execute(&db).await; // expect: sql-list dismissed
    Ok(())
}
