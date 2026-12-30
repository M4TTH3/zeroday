use axum::Router;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

pub struct App {
    folder: String,
}

// The visitor gets the name back. It does not go to `save` or `remove`.
async fn load(Path(name): Path<String>) -> Response {
    name.into_response()
}

async fn save(State(app): State<App>) {
    std::fs::read(&app.folder);
}

async fn remove(
    State(app): State<App>,
    Path(name): Path<String>, // route: path-traversal
) {
    std::fs::remove_file(format!("{}/{name}", app.folder)); // expect: path-traversal
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/files/{name}", get(load).post(save).delete(remove))
        .with_state(app)
}
