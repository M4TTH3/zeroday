use axum::extract::Query;
use sqlx::PgPool;

// It only runs if the check fails, but a visitor can make that happen.
pub async fn check(Query(p): Query<Params>, db: PgPool) {
    assert_eq!(p.count, 1, "{:?}", sqlx::query(&p.name).execute(&db).await); // expect: sql-injection
}
