use axum::extract::Query;
use sqlx::PgPool;

// In other builds, `found` stays a pair.
pub async fn find(Query(p): Query<Params>, db: PgPool) {
    let found = (1, p.name);
    #[cfg(feature = "search")]
    let (found, sql) = found;
    #[cfg(feature = "search")]
    sqlx::query(&sql).bind(found).execute(&db).await; // expect: sql-injection
}
