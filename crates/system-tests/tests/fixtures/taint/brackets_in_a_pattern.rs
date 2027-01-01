use axum::extract::Query;
use sqlx::PgPool;

struct Search {
    table: &'static str,
    name: String,
}

enum Order {
    By(u32, String),
    Random(u32, String),
}

pub async fn by_name(Query(p): Query<Params>, db: PgPool) {
    let all = [Search { table: "a", name: p.first }, Search { table: "b", name: p.second }];
    let [_, rest @ ..] = &all;
    sqlx::query(&rest[0].name).execute(&db).await; // expect: sql-injection
    sqlx::query(&all[1..][0].name).execute(&db).await; // expect: sql-injection
}

// The table is not from the visitor.
pub async fn by_table(Query(p): Query<Params>, db: PgPool) {
    let all = [Search { table: "a", name: p.first }, Search { table: "b", name: p.second }];
    let [_, rest @ ..] = &all;
    sqlx::query(rest[0].table).execute(&db).await;
    sqlx::query(all[1..][0].table).execute(&db).await;
}

pub async fn in_order(Query(p): Query<Params>, db: PgPool) {
    match Order::By(1, p.name) {
        (Order::By(page, sql) | Order::Random(page, sql)) => {
            sqlx::query(&sql).bind(page).execute(&db).await; // expect: sql-injection
        }
    }
}
