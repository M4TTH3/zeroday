use axum::extract::{FromRequestParts, Request};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::{MethodFilter, any, delete, get, on, post, put};
use axum::{Extension, Router};

pub struct User;

impl<S> FromRequestParts<S> for User {
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Error> {
        verify(parts)
    }
}

pub async fn login(request: Request, next: Next) -> Response {
    next.run(request).await
}

async fn load() {}

async fn mine(_: User) {}

async fn ours(Extension(_): Extension<User>) {}

async fn save(name: String) {
    sqlx::query(&format!("DELETE {name}")).execute(&db()).await; // expect: sql-injection
}

async fn upload(all: Option<Bytes>) {
    sqlx::query(&format!("DELETE {all:?}")).execute(&db()).await; // expect: sql-injection
}

fn users() -> Router {
    Router::new()
        .route("/", get(load)) // serves: GET /api/users [log, app]
        .route("/{id}", put(save).patch(load)) // serves: PUT /api/users/{id} [log, app]; PATCH /api/users/{id} [log, app]
}

pub async fn run(listener: TcpListener, app: App) {
    let admin = Router::new()
        .route("/users", post(upload)) // serves: POST /admin/users [from_fn(login), log, app] login
        .route_layer(from_fn(login))
        .fallback(load); // serves: ANY /admin/* [log, app]
    let keys = Router::new()
        .route("/keys", delete(mine)) // serves: DELETE /keys [from_fn_with_state(app, login), log, app] login User
        .layer(from_fn_with_state(app, login));
    let all = Router::new()
        .nest("/api/users", users())
        .nest("/admin", admin)
        .merge(keys)
        .route("/any", any(ours)) // serves: ANY /any [log, app] User
        .route("/on", on(MethodFilter::PUT, load)) // serves: PUT /on [log, app]
        .nest_service("/files", ServeDir::new("files")) // serves: ? /files/* [log, app]
        .layer(log)
        .route("/open", get(load)) // serves: GET /open [app]
        .with_state(app);
    axum::serve(listener, all).await;
}
