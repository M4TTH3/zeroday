use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

pub struct Download {
    path: String,
}

impl IntoResponse for Download {
    fn into_response(self) -> Response {
        std::fs::read(&self.path).into_response() // expect: path-traversal, path-traversal
    }
}

pub async fn download(Path(path): Path<String>) -> Response {
    Download { path }.into_response()
}

// The answer of a tuple is made by its last part.
pub async fn download_twice(Path(path): Path<String>) -> Response {
    (StatusCode::OK, Download { path }).into_response()
}

// These have their own way to turn into an answer. It is not the one of `Download`.
pub async fn missing(Path(name): Path<String>) -> Response {
    (StatusCode::NOT_FOUND, format!("no {name}")).into_response()
}

pub async fn show(Path(name): Path<String>) -> Response {
    Json(serde_json::json!({ "name": name })).into_response()
}
