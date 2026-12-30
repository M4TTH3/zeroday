//! Rules about the endpoints of a web server, as a user would write them.

use std::collections::HashMap;

use zeroday::check;
use zeroday::sdk::{Findings, Plugin, ProjectCx};

/// Everything that can change something needs a login: an input with the user, or a layer.
struct NeedsLogin;

impl Plugin for NeedsLogin {
    fn id(&self) -> &'static str {
        "needs-login"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for endpoint in cx.endpoints() {
            let has_login = endpoint.has_input("crate::auth::User")
                || endpoint.is_behind("crate::auth::require_login")
                || endpoint.is_behind("crate::auth::User");
            if !endpoint.method().only_reads() && !has_login {
                out.report(endpoint.code(), format!("anybody can call {endpoint}"));
            }
        }
    }
}

/// Two functions for the same address. Only one of them can answer.
struct UsedTwice;

impl Plugin for UsedTwice {
    fn id(&self) -> &'static str {
        "used-twice"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut seen = HashMap::new();
        for endpoint in cx.endpoints() {
            if endpoint.path().contains("{?}") {
                continue;
            }
            let address = (endpoint.server(), endpoint.method(), endpoint.pattern());
            if let Some(first) = seen.insert(address, endpoint) {
                out.report(endpoint.code(), format!("{first} has the same address"));
            }
        }
    }
}

const AUTH: &str = "pub struct User; pub async fn require_login(r: Request, next: Next) -> Response { next.run(r).await }
    pub async fn log(r: Request, next: Next) -> Response { next.run(r).await }
    pub fn protect(app: Router<App>) -> Router<App> { app.route_layer(axum::middleware::from_fn(require_login)) }";

const USERS: &str = "use axum::{Router, extract::*, routing::{get, post, delete}}; use crate::auth::{self, *};
    pub async fn list() {} pub async fn add(Json(user): Json<New>) {} pub async fn remove(user: User, Path(id): Path<u64>) {}
    pub async fn maybe(user: Option<User>) {} pub async fn sent(Json(user): Json<User>) {}
    pub async fn known(Extension(user): Extension<User>) {} pub async fn both(user: Result<User, Error>, other: &User) {}";

#[track_caller]
fn logins(cases: &[(usize, &str)]) {
    for (count, code) in cases {
        let main = "mod auth; mod users; #[tokio::main] async fn main() { axum::serve(listener, users::router()).await.unwrap(); }";
        let users = format!("{USERS} {code}");
        println!("{code}");
        check(NeedsLogin)
            .file("src/main.rs", main)
            .file("src/auth.rs", AUTH)
            .file("src/users.rs", &users)
            .finds(*count);
    }
}

#[test]
fn what_changes_something_needs_a_login() {
    logins(&[
        // Nobody asks who it is.
        (
            1,
            r#"pub fn router() -> Router { Router::new().route("/", get(list).post(add)) }"#,
        ),
        // The input is a login.
        (
            0,
            r#"pub fn router() -> Router { Router::new().route("/{id}", delete(remove)) }"#,
        ),
        (
            1,
            r#"pub fn router() -> Router { Router::new().route("/{id}", delete(maybe)) }"#,
        ),
        // Anybody can send a user.
        (
            3,
            r#"pub fn router() -> Router { Router::new().route("/", post(sent).put(known).patch(both)).route("/x", post(sent)).route("/y", post(|user: Option<User>| async {})) }"#,
        ),
        (
            0,
            r#"pub fn router() -> Router { Router::new().route("/", post(add)).layer(axum::middleware::from_extractor::<User>()) }"#,
        ),
        // The layer is before the route, so it is not around it.
        (
            1,
            r#"pub fn router() -> Router { Router::new().layer(axum::middleware::from_fn(auth::require_login)).route("/", post(add)) }"#,
        ),
        (
            0,
            r#"pub fn router() -> Router { Router::new().route("/", post(add)).layer(axum::middleware::from_fn(auth::require_login)) }"#,
        ),
        // The wrong layer.
        (
            1,
            r#"pub fn router() -> Router { Router::new().route("/", post(add)).layer(axum::middleware::from_fn(auth::log)) }"#,
        ),
        // One of your functions adds it.
        (
            0,
            r#"pub fn router() -> Router { auth::protect(Router::new().route("/", post(add))) }"#,
        ),
        // It is around everything that is nested or merged.
        (
            0,
            r#"pub fn router() -> Router { let inner = Router::new().route("/", post(add)); Router::new().nest("/users", inner).layer(axum::middleware::from_fn(require_login)) }"#,
        ),
        (
            1,
            r#"pub fn router() -> Router { let open = Router::new().route("/a", post(add)); auth::protect(Router::new().route("/b", post(add))).merge(open) }"#,
        ),
        // Through a variable, and in a `ServiceBuilder`.
        (
            0,
            r#"pub fn router() -> Router { let login = axum::middleware::from_fn(require_login); Router::new().route("/", post(add)).layer(ServiceBuilder::new().layer(trace).layer(login)) }"#,
        ),
        // Not always there.
        (
            1,
            r#"pub fn router() -> Router { let login = axum::middleware::from_fn(require_login); Router::new().route("/", post(add)).layer(option_layer(config.login.then_some(login))) }"#,
        ),
        (
            1,
            r#"pub fn router() -> Router { let app = Router::new().route("/", post(add)); if cfg!(test) { app } else { auth::protect(app) } }"#,
        ),
        // The same routes are used twice, once without the login.
        (
            1,
            r#"pub fn router() -> Router { Router::new().nest("/a", auth::protect(all())).nest("/b", all()) } fn all() -> Router { Router::new().route("/", post(add)) }"#,
        ),
        // A function that a macro makes.
        (
            1,
            r#"macro_rules! adds { ($name:ident) => { pub async fn create(Json(user): Json<$name>) {} } } mod made { adds!(New); } pub fn router() -> Router { Router::new().route("/", post(made::create)) }"#,
        ),
        // A route in test code.
        (
            0,
            r#"pub fn router() -> Router { Router::new() } #[cfg(test)] mod tests { fn router() -> Router { Router::new().route("/", post(super::add)) } }"#,
        ),
    ]);
}

#[test]
fn no_address_is_used_twice() {
    let start = "use axum::{Router, routing::get}; async fn a() {} async fn b() {}";
    for (count, code) in [
        (
            1,
            r#"Router::new().route("/x/{id}", get(a)).merge(Router::new().route("/x/{name}", get(b)))"#,
        ),
        (
            1,
            r#"Router::new().route("/api/x", get(a)).nest("/api", Router::new().route("/x", get(b)))"#,
        ),
        (
            0,
            r#"Router::new().route("/x", get(a).post(b)).route("/y", get(b))"#,
        ),
        (
            0,
            r#"Router::new().route(&format!("/{}", one()), get(a)).route(&format!("/{}", two()), get(b))"#,
        ),
    ] {
        println!("{code}");
        let code = format!("{start} async fn main() {{ axum::serve(listener, {code}).await; }}");
        check(UsedTwice).file("src/main.rs", &code).finds(count);
    }
}
