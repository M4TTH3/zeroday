use axum::Json;
use axum::extract::{Query, State};
use deadpool_postgres::Pool;

pub async fn find(
    Query(p): Query<Params>, // route: sql-injection
    State(pool): State<Pool>,
) {
    let db = pool.get().await?;
    db.query(&p.command, &[]).await; // expect: sql-injection
}

/// The values go to the database apart from the command.
pub async fn add(State(pool): State<Pool>, Json(p): Json<Params>) {
    let mut db = pool.get().await?;
    let insert = db.prepare("INSERT INTO posts VALUES ($1)").await?;
    db.execute(&insert, &[&p.name]).await?;
    let count = db.prepare("SELECT count(*) FROM posts").await?;
    db.query_one(&count, &[]).await?;
}

/// This `query` is about a web page.
pub async fn ask(State(web): State<reqwest::Client>, Query(p): Query<Params>) {
    web.get("https://example.com").query(&p.name).send().await?;
}
