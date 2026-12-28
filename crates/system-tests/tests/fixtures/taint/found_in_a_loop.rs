use axum::extract::Query;

/// The second round uses what the first one left behind.
pub async fn run_all(Query(p): Query<Params>, db: PgPool) {
    let mut q = String::from("SELECT 1");
    for word in p.words.split(',') {
        sqlx::query(&q).execute(&db).await; // expect: sql-injection
        q = format!("SELECT '{word}'");
    }
}
