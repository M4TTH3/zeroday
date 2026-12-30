//! Checks that a rule is not told about a login that is only sometimes there.

mod support;

use support::run_once;
use zeroday::sdk::{Findings, ProjectCx};

/// Checks whether the only endpoint has a `User` as an input, and `require_login` around it.
#[track_caller]
fn finds(code: &str, expected: &str) {
    let rule = |cx: ProjectCx, out: &mut Findings| {
        for one in cx.endpoints() {
            let input = one.has_input("crate::User");
            let layer = one.is_behind("crate::require_login");
            out.report(one.code(), format!("{one}: {input} {layer}"));
        }
    };
    let code = format!("pub struct User; fn require_login() {{}} fn log() {{}} {code}");
    let found = run_once(&[("src/main.rs", &code)], rule);
    let found: Vec<_> = found.iter().map(|one| one.message()).collect();
    assert_eq!(found, [expected], "{code}");
}

#[test]
fn every_function_that_can_answer_needs_the_input() {
    let start = "async fn safe(user: User) {} async fn open() {}
        #[cfg(unix)] async fn some(user: User) {} #[cfg(not(unix))] async fn some() {}
        #[cfg(unix)] async fn all(user: User) {} #[cfg(not(unix))] async fn all(id: u8, user: User) {}";
    for (route, expected) in [
        (
            "route(\"/a\", axum::routing::post(safe))",
            "POST /a: true false",
        ),
        (
            "route(\"/a\", axum::routing::post(open))",
            "POST /a: false false",
        ),
        (
            "route(\"/a\", axum::routing::post(all))",
            "POST /a: true false",
        ),
        (
            "route(\"/a\", axum::routing::post(some))",
            "POST /a: false false",
        ),
        // We do not know who answers.
        (
            "route(\"/a\", axum::routing::post(lib::answer))",
            "POST /a: false false",
        ),
        (
            "route(\"/a\", axum::routing::post(if x { safe } else { open }))",
            "POST /a: false false",
        ),
        (
            "nest_service(\"/a\", lib::Service::new())",
            "? /a/*: false false",
        ),
    ] {
        let code = format!(
            "{start} async fn main() {{ let app = axum::Router::new().{route}; axum::serve(listener, app).await; }}"
        );
        finds(&code, expected);
    }
}

#[test]
fn an_attribute_can_have_a_layer() {
    let server =
        "async fn main() { HttpServer::new(|| App::new().service(a)).bind(x).run().await; }";
    for (attribute, expected) in [
        ("#[post(\"/a\")]", "POST /a: false false"),
        (
            "#[post(\"/a\", wrap = \"require_login\")]",
            "POST /a: false true",
        ),
        (
            "#[post(\"/a\", wrap = \"crate::require_login\")]",
            "POST /a: false true",
        ),
        ("#[post(\"/a\", wrap = \"log\")]", "POST /a: false false"),
    ] {
        let start = "use actix_web::{App, HttpServer, post};";
        finds(
            &format!("{start} {attribute} async fn a() {{}} {server}"),
            expected,
        );
    }
}

#[test]
fn a_function_can_give_a_layer() {
    let always = "fn login() -> Login { from_fn(crate::require_login) }";
    let sometimes = "fn login() -> Login { if x() { return from_fn(crate::log); } from_fn(crate::require_login) }";
    for (login, expected) in [
        (always, "POST /a: false true"),
        (sometimes, "POST /a: false false"),
    ] {
        let code = format!(
            "use axum::{{Router, middleware::from_fn, routing::post}}; {login} async fn a() {{}}
             async fn main() {{ let app = Router::new().route(\"/a\", post(a)).layer(login()); axum::serve(listener, app).await; }}"
        );
        finds(&code, expected);
    }
}
