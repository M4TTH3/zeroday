use axum::extract::Query;

const COLUMNS: [&str; 2] = ["id", "title"];

pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if with_option(&p.one).is_none() {
        return Ok(());
    }
    sqlx::query(&format!("SELECT {} FROM posts", p.one)).execute(&db).await?;
    if !with_a_label(&p.two) {
        return Ok(());
    }
    sqlx::query(&format!("SELECT {} FROM posts", p.two)).execute(&db).await?;
    with_result(&p.three)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.three)).execute(&db).await?;
    sqlx::query(&p.four).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn with_option(name: &str) -> Option<&str> {
    if COLUMNS.contains(&name) { Option::Some(name) } else { Option::None }
}

fn with_result(name: &str) -> Result<(), Error> {
    if COLUMNS.contains(&name) { Result::Ok(()) } else { Result::Err(Error::BadColumn) }
}

fn with_a_label(name: &str) -> bool {
    'check: {
        if !COLUMNS.contains(&name) {
            return false;
        }
        true
    }
}
