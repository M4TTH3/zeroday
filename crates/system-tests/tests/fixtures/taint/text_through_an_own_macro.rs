use axum::extract::Query;
use sqlx::PgPool;

macro_rules! answer {
    ($text:expr) => {
        return $text
    };
}

fn words(p: Params) -> String { // route: sql-injection
    answer!(p.words) // route: sql-injection
}

pub async fn find(Query(p): Query<Params>, db: PgPool) { // route: sql-injection
    let words = words(p); // route: sql-injection
    sqlx::query(&words).execute(&db).await; // expect: sql-injection
}
