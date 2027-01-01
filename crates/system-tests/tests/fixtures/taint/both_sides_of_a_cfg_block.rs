use axum::extract::Query;
use sqlx::PgPool;

fn first(p: Params) -> String {
    #[cfg(unix)]
    {
        p.name
    }
    #[cfg(not(unix))]
    {
        String::new()
    }
}

fn second(p: Params) -> String {
    #[cfg(unix)]
    {
        String::new()
    }
    #[cfg(not(unix))]
    {
        p.name
    }
}

pub async fn find_first(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&first(p)).execute(&db).await; // expect: sql-injection
}

pub async fn find_second(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&second(p)).execute(&db).await; // expect: sql-injection
}
