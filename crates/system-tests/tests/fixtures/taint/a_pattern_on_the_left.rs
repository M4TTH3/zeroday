use axum::extract::Query;
use sqlx::PgPool;

struct Pair(u32, String);

struct Search {
    page: u32,
    sql: String,
}

pub async fn of_a_pair(Query(p): Query<Params>, db: PgPool) {
    let mut sql = String::new();
    Pair(_, sql) = Pair(1, p.name);
    sqlx::query(&sql).execute(&db).await; // expect: sql-injection
}

pub async fn of_a_search(Query(p): Query<Params>, db: PgPool) {
    let mut sql = String::new();
    Search { page: _, sql } = Search { page: 1, sql: p.name };
    sqlx::query(&sql).execute(&db).await; // expect: sql-injection
}

pub async fn last(Query(p): Query<Params>, db: PgPool) {
    let mut sql = String::new();
    (.., sql) = (1, 2, p.name);
    sqlx::query(&sql).execute(&db).await; // expect: sql-injection
}

// A known false alarm. Only the last one goes to the database, but the graph does not count parts from
// the end.
pub async fn not_the_second(Query(p): Query<Params>, db: PgPool) {
    let mut sql = "";
    (.., sql) = (1, p.name, "SELECT 1");
    sqlx::query(sql).execute(&db).await; // expect: sql-injection
}
