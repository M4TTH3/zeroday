use axum::extract::Query;
use redis::RedisResult;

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

// Nobody knows what is in the `Err` of this type.
pub async fn show(Query(p): Query<Params>, db: PgPool) {
    if let RedisResult::Err(text) = ask(&p.one) {
        sqlx::query(&text.to_string()).execute(&db).await.ok(); // expect: sql-injection
    }
}

fn ask(name: &str) -> RedisResult<String> {
    other::ask(name)
}
