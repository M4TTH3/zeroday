use axum::extract::{Path, State};
use diesel_async::AsyncPgConnection;
use diesel_async::pooled_connection::deadpool::Object;

type Conn = Object<AsyncPgConnection>;

// The name goes to the database, and not into the connection.
pub async fn rename(Path(name): Path<String>, State(log): State<Log>) {
    let mut conn = connect();
    diesel_async::RunQueryDsl::execute(diesel::update(users).set(name), &mut conn).await;
    sqlx::query(conn.last_query()).execute(&log.db).await;
}

// A connection is no text, whatever it was made from.
pub async fn count(Path(tenant): Path<String>, State(log): State<Log>) {
    let mut conn = open(tenant);
    save_count(&mut conn, &log).await;
}

async fn save_count(conn: &mut Conn, log: &Log) {
    sqlx::query(conn).execute(&log.db).await;
}

pub async fn find(Path(name): Path<String>) { // route: sql-injection
    let mut conn = connect();
    let query = diesel::sql_query(format!("SELECT * FROM users WHERE name = '{name}'")); // expect: sql-injection
    diesel_async::RunQueryDsl::execute(query, &mut conn).await;
}
