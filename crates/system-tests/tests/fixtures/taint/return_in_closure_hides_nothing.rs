use axum::extract::Query;

pub async fn count(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    let sizes = p.words.iter().map(|word| {
        if word.is_empty() {
            return 0;
        }
        word.len()
    });
    let total: usize = sizes.sum();
    sqlx::query(&format!("SELECT '{}', {total}", p.name)).execute(&db).await; // expect: sql-injection
    Ok(())
}
