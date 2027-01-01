//! Rules about the endpoints of a web server, as a user would write them.

use std::collections::HashMap;

use zeroday::check;
use zeroday::sdk::{Findings, Plugin, ProjectCx, UNKNOWN};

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
            if endpoint.path().contains(UNKNOWN) {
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

const USERS: &str = "use axum::{Router, extract::*, routing::{self, get, post, delete}}; use crate::auth::{self, *};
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
        // So does one of your methods.
        (
            0,
            r#"trait Verbs { fn post<H>(self, path: &str, run: H) -> Self; }
               impl Verbs for Router { fn post<H>(self, path: &str, run: H) -> Self { self.route(path, routing::post(run).layer(axum::middleware::from_fn(require_login))) } }
               pub fn router() -> Router { Router::new().post("/a", add).post("/b", add) }"#,
        ),
        (
            1,
            r#"struct App(Router); impl App { fn post<H>(self, path: &str, run: H) -> Self { Self(self.0.route(path, routing::post(run))) } }
               pub fn router() -> Router { App(Router::new()).post("/a", add).0 }"#,
        ),
        // Your own function around the `post` of axum.
        (
            1,
            r#"fn write<H>(run: H) -> MethodRouter { post(run) } pub fn router() -> Router { Router::new().route("/a", write(add)) }"#,
        ),
        (
            0,
            r#"fn write<H>(run: H) -> MethodRouter { post(run).layer(axum::middleware::from_fn(require_login)) }
               pub fn router() -> Router { Router::new().route("/a", write(add)).route("/b", write(sent)) }"#,
        ),
        // A verb of your own, with something about who may use it.
        (
            1,
            r#"pub struct Verb { inner: MethodRouter, open: bool } impl From<MethodRouter> for Verb { fn from(inner: MethodRouter) -> Self { Self { inner, open: false } } }
               macro_rules! verb { ($name:ident, $axum:ident) => { pub fn $name<H>(run: H) -> Verb { Verb { inner: axum::routing::$axum(run), open: false } } } } verb!(write, post); verb!(erase, delete);
               struct Gate(Router); impl Gate { fn route(self, path: &str, verb: impl Into<Verb>) -> Self { let Verb { inner, open } = verb.into(); Gate(self.0.route(path, inner)) } }
               pub fn router() -> Router { Gate(Router::new()).route("/a", write(add)).route("/{id}", erase(remove)).route("/b", get(list)).0 }"#,
        ),
        // This one sends something.
        (
            0,
            r#"struct Client(Http); impl Client { fn post<F>(&self, path: &str, done: F) { self.0.send(path, done) } }
               pub fn router() -> Router { let c = Client::new(); c.post("/a", add); Router::new() }"#,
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

/// Only what keeps others out counts as a login.
#[test]
fn inputs_with_a_login() {
    let is_login = |types: &str| {
        let code = format!(
            "use axum::{{Router, extract::*, routing::post}}; pub struct User; struct Known(User); type Alias = User;
             async fn save({types}) {{}} async fn main() {{ axum::serve(l, Router::new().route(\"/\", post(save))).await; }}"
        );
        let has_input = |cx: &ProjectCx| cx.endpoints()[0].has_input("crate::User");
        let rule = Asks(has_input);
        check(rule).file("src/main.rs", &code).run().len() == 1
    };
    for types in [
        "user: User",
        "Path(id): Path<u32>, user: crate::User",
        "user: &User",
        "Extension(user): Extension<User>",
        "user: Extension<Arc<User>>",
        "user: web::ReqData<User>",
        "(user, new): (User, Json<New>)",
        "#[cfg(test)] id: Id, user: User",
    ] {
        assert!(is_login(types), "{types}");
    }
    for types in [
        "",
        "user: Option<User>",
        "user: Result<User, Error>",
        "#[cfg(feature = \"auth\")] user: User",
        "id: Id, #[cfg(not(test))] Extension(user): Extension<User>",
        "Json(user): Json<User>",
        "ValidJson(user): ValidJson<User>",
        "State(users): State<Repo<User>>",
        "State(user): State<User>",
        "users: web::Data<Repo<User>>",
        "Extension(users): Extension<Arc<Repo<User>>>",
        "Extension(user): Extension<Option<User>>",
        "find: Box<dyn Fn() -> User>",
        "user: impl Into<User>",
        "user: Vec<User>",
        "user: other::User",
        // Then the rule can ask for `Known`.
        "user: Known",
    ] {
        assert!(!is_login(types), "{types}");
    }
}

/// The login has to be there for every request, and not only as data.
#[test]
fn layers_with_a_login() {
    let is_login = |layer: &str| {
        let code = format!(
            "use axum::{{Router, extract::*, routing::post, middleware::*}}; use tower::ServiceBuilder; pub struct Auth;
             impl Auth {{ pub fn new() -> Self {{ Auth }} pub fn optional() -> Self {{ Auth }} }}
             pub async fn auth(r: Request, next: Next) -> Response {{ next.run(r).await }} async fn log(r: Request, next: Next) -> Response {{ next.run(r).await }}
             macro_rules! open {{ ($r:ident, $n:ident) => {{ if is_open(&$r) {{ return $n.run($r).await; }} }} }} macro_rules! say {{ ($r:ident) => {{ log(&$r) }} }}
             fn made() -> Auth {{ Auth::new() }} fn both() -> Stack {{ Stack::new(from_fn(auth), Auth) }}
             async fn main() {{ let kept = Auth::new(); let layer = from_fn(auth);
             #[cfg(debug_assertions)] let by_build = from_fn(log); #[cfg(not(debug_assertions))] let by_build = from_fn(auth);
             let in_release = from_fn(log); #[cfg(not(debug_assertions))] let in_release = from_fn(auth);
             let guard = from_fn(|r: Request, n: Next| async move {{ match r.uri().path() {{ \"/a\" => return n.run(r).await, _ => {{}} }} auth(r, n).await }}); let app = Router::new().route(\"/\", post(save)){layer}; axum::serve(l, app).await; }}"
        );
        let is_behind = |cx: &ProjectCx| {
            let endpoint = cx.endpoints()[0];
            endpoint.is_behind("crate::auth") || endpoint.is_behind("crate::Auth")
        };
        let rule = Asks(is_behind);
        check(rule).file("src/main.rs", &code).run().len() == 1
    };
    for layer in [
        ".layer(from_fn(auth))",
        ".layer(axum::middleware::from_fn(auth))",
        ".layer(from_fn_with_state(state, auth))",
        ".layer(from_fn(|r, next| auth(r, next)))",
        ".layer(from_fn(|r: Request, n: Next| async move { auth(r, n).await }))",
        ".layer(from_fn(move |r, n| { let state = state.clone(); async move { log(); auth(r, n).await } }))",
        ".layer(from_fn(|r: Request, n: Next| async move { if is_bad(&r) { return Err(E); } auth(r, n).await }))",
        ".layer(from_fn(|r: Request, n: Next| async move { let all = r.iter().map(|x| { return x; }); auth(r, n).await }))",
        ".layer(from_fn(|r: Request, n: Next| async move { say!(r); auth(r, n).await }))",
        ".layer(from_extractor::<Auth>())",
        ".layer(from_extractor_with_state::<Auth, _>(state))",
        ".layer(Auth::new())",
        ".layer(Auth)",
        ".layer(kept)",
        ".layer(kept.clone())",
        ".layer(layer)",
        ".layer(made())",
        ".layer(both())",
        ".layer(Arc::new(Auth::new()))",
        ".layer(lib::Authenticated::with(auth))",
        ".layer(ServiceBuilder::new().layer(from_fn(auth)).timeout(ten).layer(TraceLayer::new()))",
        ".layer((Trace::new(), from_fn(auth)))",
    ] {
        assert!(is_login(layer), "{layer}");
    }
    for layer in [
        "",
        ".layer(from_fn(log))",
        // Only data.
        ".with_state(Auth::new())",
        ".with_state(kept)",
        ".layer(Extension(kept.clone()))",
        ".layer(axum::Extension(Arc::new(Auth::new())))",
        ".layer(AddExtensionLayer::new(kept))",
        ".layer(from_fn_with_state(kept.clone(), log))",
        ".layer(from_fn_with_state(Auth::new(), log))",
        // Some requests go past it.
        ".layer(from_fn(|r: Request, n: Next| async move { if r.uri().path() == \"/a\" { return n.run(r).await; } auth(r, n).await }))",
        ".layer(from_fn(|r: Request, n: Next| async move { let Some(u) = user(&r) else { return n.run(r).await }; auth(r, n).await }))",
        ".layer(from_fn(|r: Request, n: Next| async move { match user(&r) { Some(_) => n.run(r).await, None => auth(r, n).await } }))",
        ".layer(from_fn(|r: Request, n: Next| async move { 'a: { if ok(&r) { break 'a n.run(r).await; } auth(r, n).await } }))",
        ".layer(from_fn(|r: Request, n: Next| { if ok(&r) { return n.run(r); } auth(r, n) }))",
        ".layer(guard)",
        // One build does not have it.
        ".layer(by_build)",
        ".layer(in_release)",
        ".layer(ServiceBuilder::new().layer(in_release.clone()))",
        "; #[cfg(unix)] let app = app.layer(from_fn(auth)); let app = app",
        ".layer(from_fn(|r: Request, n: Next| async move { open!(r, n); auth(r, n).await }))",
        // Not always.
        ".layer(lib::Unless::new(\"/x\", from_fn(auth)))",
        ".layer(from_fn(auth).unless(\"/x\"))",
        ".layer(Auth::new().skip(\"/x\"))",
        ".layer(Auth::optional())",
        ".layer(option_layer(from_fn(auth)))",
        ".layer(tower::util::option_layer(Some(from_fn(auth))))",
        ".layer(on.then(|| from_fn(auth)))",
        ".layer(Condition::new(on, Auth::new()))",
        ".layer(ServiceBuilder::new().option_layer(on.then_some(from_fn(auth))))",
        ".layer(ServiceBuilder::new().layer(Extension(kept)))",
    ] {
        assert!(!is_login(layer), "{layer}");
    }
}

/// Reports the first line if something is so.
struct Asks<F>(F);

impl<F: Fn(&ProjectCx) -> bool + Send + Sync + 'static> Plugin for Asks<F> {
    fn id(&self) -> &'static str {
        "asks"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        if (self.0)(cx) {
            out.report(cx.endpoints()[0].code(), "yes");
        }
    }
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
    // Actix can tell the first two apart by the text around the name, and the next two by the rule.
    for (count, one, other) in [
        (0, "/f/{name}.json", "/f/{name}.xml"),
        (0, "/u/{id:[0-9]+}", "/u/{name:[a-z]+}"),
        (1, "/u/{id:[^/]+}/a", "/u/{name:[^/]+}/a"),
        (1, "/v{x}", "/v{y}"),
    ] {
        let code = format!(
            r#"use actix_web::{{App, HttpServer, web}}; async fn a() {{}} async fn b() {{}} fn main() {{
                HttpServer::new(|| App::new().route("{one}", web::get().to(a)).route("{other}", web::get().to(b))); }}"#
        );
        check(UsedTwice).file("src/main.rs", &code).finds(count);
    }
}

/// A typo finds nothing, and that looks like a bug of the project, or like none.
#[test]
fn a_wrong_name_is_a_problem() {
    let app = "use axum::{Router, routing::post}; pub struct User; fn login() {} async fn save() {}
        async fn main() { axum::serve(l, Router::new().route(\"/\", post(save))).await; }";
    let problems = |rule: fn(&ProjectCx) -> bool| {
        let check = check(Asks(rule)).file("src/main.rs", app);
        check.problems()
    };
    let layer = problems(|cx| cx.endpoints()[0].is_behind("crate::lgoin"));
    let input = problems(|cx| cx.endpoints()[0].has_input("crate::Usre"));
    assert!(
        layer[0].starts_with("is_behind(\"crate::lgoin\")"),
        "{layer:?}"
    );
    assert!(
        input[0].starts_with("has_input(\"crate::Usre\")"),
        "{input:?}"
    );
    let right = problems(|cx| {
        let one = cx.endpoints()[0];
        one.is_behind("crate::login") || one.has_input("crate::User") || one.has_input("lib::Usre")
    });
    assert!(right.is_empty(), "{right:?}");
}
