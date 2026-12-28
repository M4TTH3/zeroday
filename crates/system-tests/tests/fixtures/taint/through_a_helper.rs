use axum::extract::Query;

pub async fn search(
    Query(p): Query<Params>, // route: sql-injection
    db: PgPool,
) {
    let filter = like("title", &p.term); // route: sql-injection
    let q = format!("SELECT * FROM posts WHERE {filter}"); // route: sql-injection
    sqlx::query(&q).execute(&db).await; // expect: sql-injection
    let column = known_column(&p.sort);
    sqlx::query(&format!("SELECT {column} FROM posts")).execute(&db).await;
}

fn like(
    column: &str,
    term: &str, // route: sql-injection
) -> String {
    format!("{column} LIKE '%{term}%'") // route: sql-injection
}

fn known_column(name: &str) -> &'static str {
    if name == "title" { "title" } else { "id" }
}
