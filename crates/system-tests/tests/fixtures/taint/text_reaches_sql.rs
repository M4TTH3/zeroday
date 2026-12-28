use axum::extract::{Query, State};

pub async fn search(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) -> Result<Vec<Row>, Error> {
    let name = p.name.trim(); // route: sql-injection
    let q = format!("SELECT * FROM users WHERE name = '{name}'"); // route: sql-injection
    sqlx::query(&q).fetch_all(&db).await // expect: sql-injection
}

pub async fn search_safely(Query(p): Query<Params>, db: PgPool) -> Result<Vec<Row>, Error> {
    let q = "SELECT * FROM users WHERE name = $1";
    sqlx::query(q).bind(p.name).fetch_all(&db).await
}
