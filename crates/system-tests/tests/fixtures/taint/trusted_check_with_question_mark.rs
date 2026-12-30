use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    sqlx::query(&format!("SELECT {} FROM posts", p.sort)).execute(&db).await; // expect: sql-check
    is_allowed(&p.sort)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.sort)).execute(&db).await;
    Ok(())
}

fn is_allowed(column: &str) -> Result<(), Error> {
    match columns_of_the_table().contains(&column) {
        true => Ok(()),
        false => Err(Error::BadColumn),
    }
}
