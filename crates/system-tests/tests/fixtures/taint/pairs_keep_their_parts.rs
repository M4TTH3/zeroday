use axum::extract::Query;

pub async fn save(Query(p): Query<Params>, db: PgPool) {
    for (number, name) in p.names.iter().enumerate() {
        sqlx::query(&format!("DROP TABLE t{number}")).execute(&db).await;
        sqlx::query(&format!("DROP TABLE {name}")).execute(&db).await; // expect: sql-injection
    }
    for (column, value) in ["id", "title"].iter().zip(p.values.iter()) {
        sqlx::query(&format!("DROP INDEX {column}")).execute(&db).await;
        sqlx::query(&format!("DROP INDEX {value}")).execute(&db).await; // expect: sql-injection
    }
}
