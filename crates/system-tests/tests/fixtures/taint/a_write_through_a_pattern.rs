use axum::extract::Query;
use sqlx::PgPool;

pub async fn through_some(Query(p): Query<Params>, db: PgPool) {
    let mut sql = Some(String::new());
    if let Some(text) = &mut sql {
        *text = p.name;
    }
    sqlx::query(&sql.unwrap()).execute(&db).await; // expect: sql-injection
}

pub async fn through_a_name(Query(p): Query<Params>, db: PgPool) {
    let mut search = Search { sql: "SELECT 1" };
    match &mut search {
        found => found.sql = &p.name,
    }
    sqlx::query(search.sql).execute(&db).await; // expect: sql-injection
}

#[derive(Clone, Copy)]
struct Search<'a> {
    sql: &'a str,
}

// A known false alarm. Only the copy changes, but we do not know yet that `*` makes one.
pub async fn into_a_copy(Query(p): Query<Params>, db: PgPool) {
    let mut search = Search { sql: "SELECT 1" };
    let found = &mut search;
    let mut copy = *found;
    copy.sql = &p.name;
    sqlx::query(search.sql).execute(&db).await; // expect: sql-injection
}
