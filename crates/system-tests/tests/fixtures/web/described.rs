//! The address is in an attribute that is also for the docs.

use poem_openapi::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub struct Api;

#[OpenApi]
impl Api {
    #[oai(path = "/hello", method = "get")]
    async fn hello(&self) {} // serves: GET /hello unserved
}

#[utoipa::path(get, path = "/users")]
async fn users() {}

#[utoipa::path(method(put, patch), path = "/save")]
async fn save() {}

pub fn all() {
    let all = OpenApiRouter::new().routes(routes!(users)).routes(routes!(save)); // serves: GET /users; PUT /save; PATCH /save
    axum::serve(listener, all);
}
