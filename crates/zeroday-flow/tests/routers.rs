//! What is in a router, and which code gets the state of a server.

mod support;

use support::look;
use zeroday_ast::Project;
use zeroday_flow::{Options, Taint, call, find_routes};

/// Whether something from `secret()` gets to `sink(..)`.
#[track_caller]
fn each_has(count: usize, codes: &[&str]) {
    let taint = Taint::new()
        .source(call("secret"))
        .sink(call("sink").arg(0));
    for code in codes {
        let code =
            format!("use axum::{{Router, extract::State, middleware, routing::get}}; {code}");
        assert_eq!(look(&taint, &code).routes.len(), count, "{code}");
    }
}

#[test]
fn a_router_in_a_router() {
    each_has(
        1,
        &[
            "fn f() { sink(Router::new().merge(secret())); }",
            "fn f() { sink(Router::new().nest(\"/a\", secret())); }",
            "fn f() { let app = Router::new().nest_service(\"/a\", secret()).layer(x); sink(app); }",
            "fn f() { sink(Router::new().route_service(\"/a\", secret())); }",
            "fn f() { sink(Router::new().fallback_service(secret())); }",
            "fn all() -> Router { secret() } fn f() { let mut app = Router::new(); app = app.merge(all()); sink(app); }",
        ],
    );
    each_has(
        0,
        &[
            // The address is only a text in it.
            "fn f() { sink(Router::new().nest(secret(), other())); }",
            // What a function answers goes to the visitor.
            "async fn load() -> String { secret() } fn f() { sink(Router::new().merge(Router::new().route(\"/\", get(load)))); }",
            "async fn load() -> String { secret() } fn f() { sink(Router::new().fallback(load)); }",
        ],
    );
}

/// Only `State(app)` is the state, and the request is from the visitor.
#[test]
fn the_state_of_a_middleware() {
    let code = |function: &str, body: &str| {
        format!(
            "async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {{ {body} }}
            fn f() -> Router {{ Router::new().layer(middleware::{function}(secret(), guard)) }}"
        )
    };
    each_has(1, &[&code("from_fn_with_state", "sink(app);")]);
    // Another name for the type.
    let renamed = |alias: &str| {
        let code = code("from_fn_with_state", "sink(app);");
        format!("{alias} {}", code.replace("app): State<App>", "app): St"))
    };
    each_has(
        1,
        &[
            &renamed("type St = State<App>;"),
            &renamed("type St = axum::extract::State<App>;"),
            &renamed("type Other = State<App>; type St = Other;"),
            &renamed("use axum::extract::State as St;"),
            &renamed("use axum::extract::{Request, State as St};"),
            &renamed("use axum::{Form, extract::State as St};"),
            &renamed("mod t { pub use axum::extract::State as St; } use t::St;"),
            &renamed("mod t { pub type St = axum::extract::State<super::App>; } use t::St;"),
        ],
    );
    each_has(0, &[&renamed("type St = Json<App>;")]);
    // This one has the right name and is something else.
    let other = code("from_fn_with_state", "sink(app);");
    let other = format!("mod m {{ use axum::{{Router, middleware, Json as State}}; {other} }}");
    each_has(0, &[&other]);
    // The name can be from another file.
    for (count, alias) in [(1, "State<App>"), (0, "Json<App>")] {
        let types = format!("use axum::{{Json, extract::State}}; pub type St = {alias};");
        let code = code("from_fn_with_state", "sink(app);").replace("app): State<App>", "app): St");
        let code =
            format!("mod types; use crate::types::St; use axum::{{Router, middleware}}; {code}");
        let read = |path: &str, code| (path.to_owned(), zeroday_rust::read(code));
        let files = vec![read("src/lib.rs", code), read("src/types.rs", types)];
        let taint = Taint::new()
            .source(call("secret"))
            .sink(call("sink").arg(0));
        let found = find_routes(
            &Project::new(files, Vec::new(), zeroday_libraries::known()),
            &taint,
            Options::default(),
        );
        assert_eq!(found.routes.len(), count, "{alias}");
    }
    each_has(
        0,
        &[
            &code("from_fn_with_state", "sink(request);"),
            &code("map_request_with_state", "sink(next);"),
            "fn f() -> Router { Router::new().layer(middleware::from_fn_with_state(secret(), |State(app): State<App>, request: Request| async { sink(request) })) }",
        ],
    );
    // Any other function can give everything to it.
    each_has(1, &[&code("own", "sink(request);")]);
}

/// The fields of a state stay apart, as they do after `with_state(app)`.
#[test]
fn a_field_of_the_state() {
    let code = |given: &str, layer: &str, state: &str, body: &str| {
        format!(
            "struct App {{ name: String, token: String }}
            fn f() -> Router {{ let app = {given}; Router::new().layer(middleware::{layer}) }}
            async fn guard(State(app): State<{state}>, request: Request, next: Next) -> Response {{ {body} }}"
        )
    };
    let own = "App { name: other(), token: secret() }";
    let shared = "Arc::new(App { name: other(), token: secret() })";
    let named = "from_fn_with_state(app.clone(), guard)";
    let closure = "from_fn_with_state(app, |State(app): State<App>, request: Request, next: Next| async move { sink(&app.token); next.run(request).await })";
    each_has(
        1,
        &[
            &code(own, named, "App", "sink(&app.token);"),
            &code(shared, named, "Arc<App>", "sink(&app.token);"),
            &code(
                own,
                "map_request_with_state(app, guard)",
                "App",
                "sink(app.token);",
            ),
            &code(own, named, "App", "sink(app);"),
            &code("secret()", named, "App", "sink(&app.name);"),
            &code(own, closure, "App", ""),
        ],
    );
    each_has(
        0,
        &[
            &code(own, named, "App", "sink(&app.name);"),
            &code(shared, named, "Arc<App>", "sink(&app.name);"),
            &code(
                own,
                "map_request_with_state(app, guard)",
                "App",
                "sink(app.name);",
            ),
            &code(own, &closure.replace("token", "name"), "App", ""),
        ],
    );
}

/// With `FromRef`, a middleware can take a part of the state. Nobody says which field that is.
#[test]
fn a_part_of_the_state() {
    let code = |more: &str, given: &str, body: &str| {
        format!(
            "struct App {{ db: Db, name: String }} struct Db {{ url: String }} {more}
            async fn guard(State(db): State<Db>, request: Request) {{ {body} }}
            fn f() {{ let app = App {{ db: Db {{ url: secret() }}, name: other() }};
                Router::new().layer(middleware::{given}); }}"
        )
    };
    let named = "from_fn_with_state(app.clone(), guard)";
    let closure = "from_fn_with_state(app, |State(db): State<Db>, request: Request| async move { sink(&db.url) })";
    let own = "impl FromRef<App> for Db { fn from_ref(app: &App) -> Db { app.db.clone() } }";
    each_has(
        1,
        &[
            &code("", named, "sink(&db.url);"),
            &code(own, named, "sink(&db.url);"),
            &code("", closure, ""),
            // The whole of it has it too.
            &code("", named, "sink(db);"),
        ],
    );
    each_has(0, &[&code("", named, "sink(request);")]);
}
