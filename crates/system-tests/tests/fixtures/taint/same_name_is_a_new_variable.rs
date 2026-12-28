use axum::extract::Query;

pub async fn list(Query(p): Query<Params>, db: PgPool) {
    let name = p.name;
    {
        let name = "id";
        sqlx::query(&format!("SELECT {name} FROM posts")).execute(&db).await;
    }
    sqlx::query(&format!("SELECT {name} FROM posts")).execute(&db).await; // expect: sql-injection
}
