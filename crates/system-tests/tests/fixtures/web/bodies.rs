//! These inputs hold what a visitor sent, and others do not.

use axum::Router;
use axum::routing::post;

async fn take_body(one: Body) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_bytes(one: Bytes) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_hash_map(one: HashMap) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_path_buf(one: PathBuf) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_string(one: String) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_vec(one: Vec) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await; // expect: sql-injection
}

async fn take_config(one: Config) {
    sqlx::query(&format!("DELETE {one:?}")).execute(&db()).await;
}

pub fn all() -> Router {
    Router::new()
        .route("/body", post(take_body))
        .route("/bytes", post(take_bytes))
        .route("/hash_map", post(take_hash_map))
        .route("/path_buf", post(take_path_buf))
        .route("/string", post(take_string))
        .route("/vec", post(take_vec))
        .route("/config", post(take_config))
}
