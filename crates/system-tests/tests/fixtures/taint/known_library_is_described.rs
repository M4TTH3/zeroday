use axum::extract::Query;
use rusqlite::Connection;

pub fn run(Query(p): Query<Params>, db: &Connection) {
    db.execute(&p.name, []); // expect: sql-injection
    db.execute("DELETE FROM users WHERE name = ?1", [&p.name]);
    sqlx::raw_sql(&p.sort); // expect: sql-injection
}
