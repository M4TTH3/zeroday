use axum::extract::Query;

const COLUMNS: [&str; 2] = ["id", "title"];

pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !is_column(&p.sort) {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {}", p.sort)).execute(&db).await?;
    check_table(&p.table)?;
    sqlx::query(&format!("SELECT * FROM {}", p.table)).execute(&db).await?;
    check_length(&p.name)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.name)).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn is_column(name: &str) -> bool {
    !name.is_empty() && COLUMNS.contains(&name)
}

fn check_table(name: &str) -> Result<(), Error> {
    match name {
        "posts" | "drafts" => Ok(()),
        _ => Err(Error::BadTable),
    }
}

// It only looks at the list if the name is long.
fn check_length(name: &str) -> Result<(), Error> {
    if name.len() < 9 {
        return Ok(());
    }
    if COLUMNS.contains(&name) { Ok(()) } else { Err(Error::BadColumn) }
}
