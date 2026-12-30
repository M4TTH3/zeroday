//! What is in a router, and which code gets the state of a server.

mod support;

use support::look;
use zeroday_flow::{Taint, call};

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
