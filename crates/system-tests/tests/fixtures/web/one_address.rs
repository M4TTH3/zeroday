//! What `load` answers goes to the visitor, and not to the `save` that is at the same address.

use axum::Router;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, any, connect, delete, get, head, on, options, patch, post, put, trace};

pub struct App {
    table: String,
}

async fn load(Path(name): Path<String>) -> Response {
    name.into_response()
}

async fn save(State(app): State<App>) {
    sqlx::query(&format!("SELECT {}", app.table)).execute(&db()).await;
}

async fn find(Path(name): Path<String>) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/find/{name}", get(find))
        .route("/any/{name}", any(load).post(save))
        .route("/connect/{name}", connect(load).post(save))
        .route("/delete/{name}", delete(load).post(save))
        .route("/get/{name}", get(load).post(save))
        .route("/head/{name}", head(load).post(save))
        .route("/options/{name}", options(load).post(save))
        .route("/patch/{name}", patch(load).post(save))
        .route("/post/{name}", post(load).post(save))
        .route("/put/{name}", put(load).post(save))
        .route("/trace/{name}", trace(load).post(save))
        .route("/on/{name}", on(MethodFilter::GET, load).post(save))
        .with_state(app)
}
