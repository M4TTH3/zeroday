use axum::extract::Query;

pub async fn first_word(Query(p): Query<Params>, db: PgPool) {
    let mut word = "none";
    for next in p.words.split(',') {
        if !next.is_empty() {
            word = next;
            break;
        }
    }
    sqlx::query(&format!("SELECT '{word}'")).execute(&db).await; // expect: sql-injection
}
