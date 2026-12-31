//! Checks what a rule can find out about the status of an answer.

mod support;

use zeroday::sdk::{Endpoint, Exit, FileCx, Findings, ProjectCx};

/// How each way out of `load` answers: the statuses, or `?`, and `no` if it does not end well.
fn exits(code: &str) -> Vec<String> {
    let rule = |cx: FileCx, out: &mut Findings| {
        for function in cx
            .functions()
            .into_iter()
            .filter(|code| code.name() == "load")
        {
            for exit in function.exits_without(|_| false) {
                out.report(exit.code, show(&exit));
            }
        }
    };
    support::messages(&[("src/lib.rs", code)], rule)
}

fn show(exit: &Exit) -> String {
    let statuses = exit.possible_statuses().map_or("?".to_owned(), |all| {
        let all: Vec<String> = all.iter().map(u16::to_string).collect();
        all.join("|")
    });
    let end = if exit.ends_well() { "" } else { " no" };
    format!("{statuses}{end}")
}

#[track_caller]
fn check(start: &str, cases: &[(&str, &[&str])]) {
    for (code, expected) in cases {
        // Without a function, it is what `load` does.
        let code = match code.contains("fn load") {
            true => format!("{start} {code}"),
            false => format!("{start} async fn load(x: X) -> Response {{ {code} }}"),
        };
        assert_eq!(exits(&code), *expected, "{code}");
    }
}

#[test]
fn answers_of_axum() {
    let start = "use axum::{Json, http::{self, StatusCode}, response::{IntoResponse, Response}};
        const GONE: StatusCode = StatusCode::GONE; const NO: (StatusCode, &str) = (StatusCode::FORBIDDEN, \"no\");";
    check(
        start,
        &[
            ("StatusCode::OK.into_response()", &["200"]),
            ("StatusCode::NOT_FOUND.into_response()", &["404 no"]),
            ("StatusCode::NOT_FOUND", &["404 no"]),
            ("http::StatusCode::IM_A_TEAPOT.into()", &["418 no"]),
            (
                "(StatusCode::BAD_REQUEST, \"no\").into_response()",
                &["400 no"],
            ),
            (
                "(StatusCode::CREATED, [(\"a\", \"b\")], Json(x)).into_response()",
                &["201"],
            ),
            ("GONE.into_response()", &["410 no"]),
            ("NO.into_response()", &["403 no"]),
            (
                "StatusCode::from_u16(409).unwrap().into_response()",
                &["409 no"],
            ),
            (
                "StatusCode::from_u16(x.code).unwrap().into_response()",
                &["?"],
            ),
            // Nobody says a status, or not all of them.
            ("Json(x).into_response()", &["?"]),
            ("x.answer()", &["?"]),
            ("(x.status, \"a\").into_response()", &["?"]),
            ("save();", &["?"]),
            (
                "Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap()",
                &["404 no"],
            ),
            (
                "Response::builder().status(500).header(A, B).body(x.into()).unwrap()",
                &["500 no"],
            ),
            (
                "Response::builder().header(A, B).body(x).unwrap()",
                &["200"],
            ),
            ("Response::new(Body::empty())", &["200"]),
            // Each way out.
            (
                "if x { return StatusCode::BAD_REQUEST.into_response(); } audit(); StatusCode::OK.into_response()",
                &["400 no", "200"],
            ),
            (
                "match x { A => StatusCode::NOT_FOUND, B => { log(); StatusCode::OK } C => return (StatusCode::CONFLICT, \"\") }.into_response()",
                &["409 no", "200|404"],
            ),
            (
                "match x { A => StatusCode::NOT_FOUND, B => StatusCode::OK }",
                &["404 no", "200"],
            ),
            // A variable. This one can change.
            (
                "let status = if x { StatusCode::NOT_FOUND } else { StatusCode::BAD_GATEWAY }; let all = (status, \"no\").into_response(); all",
                &["404|502 no"],
            ),
            (
                "let status = match x { A => StatusCode::NOT_FOUND, _ => panic!() }; status.into_response()",
                &["? no", "404 no"],
            ),
            (
                "let mut status = StatusCode::NOT_FOUND; if x { status = StatusCode::OK; } status.into_response()",
                &["?"],
            ),
            (
                "let mut all = Response::new(x); *all.status_mut() = StatusCode::NOT_FOUND; all",
                &["?"],
            ),
            // The second one is only the text of the answer.
            ("(StatusCode::OK, StatusCode::NOT_FOUND)", &["200"]),
            (
                "let status: StatusCode = x.status; (status, StatusCode::NOT_FOUND)",
                &["?"],
            ),
        ],
    );
}

#[test]
fn answers_in_a_result() {
    check(
        "use axum::http::StatusCode;",
        &[
            ("Ok(StatusCode::NO_CONTENT)", &["204"]),
            ("Ok(StatusCode::NOT_FOUND.into_response())", &["404 no"]),
            ("Err(StatusCode::NOT_FOUND)", &["404 no"]),
            ("return Err((StatusCode::NOT_FOUND, x.text()))", &["404 no"]),
            ("Err(AppError::NotFound)", &["? no"]),
            ("bail!(\"no\")", &["? no"]),
            ("panic!(\"no\")", &["? no"]),
            (
                "find(x).ok_or(StatusCode::NOT_FOUND)?; Ok(StatusCode::OK)",
                &["404 no", "200"],
            ),
            (
                "find(x).map_err(|e| { log(e); (StatusCode::BAD_GATEWAY, \"no\") })?; Ok(StatusCode::OK)",
                &["502 no", "200"],
            ),
            (
                "find(x).map_err(AppError::from)?; Ok(Json(x))",
                &["? no", "?"],
            ),
            ("find(x)?; Ok(Json(x))", &["? no", "?"]),
            // Without a `?`, it can also be a good answer.
            ("find(x).ok_or(StatusCode::NOT_FOUND)", &["?"]),
            ("find(x).map_err(|_| StatusCode::NOT_FOUND)", &["?"]),
            ("find(x).unwrap_or(StatusCode::NOT_FOUND)", &["?"]),
            ("Some(StatusCode::OK).ok_or(StatusCode::NOT_FOUND)", &["?"]),
            (
                "Ok(StatusCode::OK).map_err(|_| StatusCode::NOT_FOUND)",
                &["200|404"],
            ),
        ],
    );
}

#[test]
fn answers_of_other_frameworks() {
    let actix = "use actix_web::{HttpResponse, HttpResponseBuilder, error, http::StatusCode, web};";
    check(
        actix,
        &[
            ("HttpResponse::NotFound().finish()", &["404 no"]),
            ("HttpResponse::Ok().content_type(\"a\").json(x)", &["200"]),
            ("HttpResponse::UriTooLong().body(\"no\")", &["414 no"]),
            (
                "Ok(HttpResponse::build(StatusCode::CONFLICT).json(x))",
                &["409 no"],
            ),
            ("HttpResponse::new(StatusCode::CONFLICT)", &["409 no"]),
            (
                "HttpResponse::Ok().status(StatusCode::CONFLICT).finish()",
                &["409 no"],
            ),
            ("(\"no\", StatusCode::CONFLICT)", &["409 no"]),
            ("(x.text(), StatusCode::CONFLICT)", &["409 no"]),
            // This one can change.
            (
                "let b = &mut HttpResponse::NotFound(); b.status(StatusCode::OK); b.finish()",
                &["?"],
            ),
            (
                "let a = &mut HttpResponse::NotFound(); let b = a; b.status(StatusCode::OK); a.finish()",
                &["?"],
            ),
            ("let b = &HttpResponse::NotFound(); b.finish()", &["404 no"]),
            ("let b = HttpResponse::NotFound(); b.finish()", &["404 no"]),
            ("Err(error::ErrorForbidden(\"no\"))", &["403 no"]),
            ("return Err(error::ErrorTeapot(\"no\").into())", &["? no"]),
            ("HttpResponse::from_error(x)", &["?"]),
            ("web::Json(x)", &["?"]),
        ],
    );
    check(
        "use rocket::{http::Status, response::status};",
        &[
            ("Status::NotFound", &["404 no"]),
            ("(Status::Created, \"a\")", &["201"]),
            ("status::BadRequest(\"no\")", &["400 no"]),
            ("status::Custom(Status::ImATeapot, \"no\")", &["418 no"]),
            ("Err(Status::new(503))", &["503 no"]),
        ],
    );
    check(
        "",
        &[
            (
                "warp::reply::with_status(x, warp::http::StatusCode::NOT_FOUND)",
                &["404 no"],
            ),
            (
                "\"no\".with_status(poem::http::StatusCode::NOT_FOUND)",
                &["404 no"],
            ),
            (
                "Err(poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))",
                &["404 no"],
            ),
            ("Err(salvo::http::StatusError::not_found())", &["404 no"]),
            // This is no web server, and that is no status of one.
            ("Err(tonic::Status::not_found(\"no\"))", &["? no"]),
            ("lib::Status::NotFound", &["?"]),
        ],
    );
}

/// Only what the project itself says about its functions counts.
#[test]
fn answers_of_your_own_functions() {
    let start = "use axum::{Json, http::StatusCode, response::{IntoResponse, Response}};";
    check(
        start,
        &[
            (
                "async fn load() -> Response { if x { return refuse(\"a\"); } done().await }
                 fn refuse(text: &str) -> Response { (StatusCode::BAD_REQUEST, text).into_response() }
                 async fn done() -> Response { StatusCode::OK.into_response() }",
                &["400 no", "200"],
            ),
            (
                "fn load() -> Response { refuse(1) }
                 fn refuse(n: u8) -> Response { if n > 1 { return refuse(n - 1); } StatusCode::BAD_REQUEST.into_response() }",
                &["400 no"],
            ),
            (
                "fn load() -> Response { either(1) }
                 fn either(n: u8) -> Response { if n > 1 { return Json(n).into_response(); } StatusCode::BAD_REQUEST.into_response() }",
                &["?"],
            ),
            // An `Err` that somebody else made.
            (
                "fn load() -> Result<Json<u8>, AppError> { if x { return refuse(); } Ok(Json(1)) }
                 fn refuse<T>() -> Result<T, AppError> { log(); Err(AppError::No) }",
                &["? no", "?"],
            ),
            (
                "fn load() -> Result<Json<u8>, StatusCode> { check()?; Ok(Json(1)) }
                 fn check() -> Result<(), StatusCode> { if x { return Err(StatusCode::UNAUTHORIZED); } Ok(()) }",
                &["401 no", "?"],
            ),
            // One of the two says nothing about its answer.
            (
                "fn load() -> Result<Json<u8>, AppError> { check()?; Ok(Json(1)) }
                 fn check() -> Result<(), AppError> { if x { return Err(AppError::No); } Err(StatusCode::CONFLICT) }",
                &["? no", "?"],
            ),
            // The `Ok` of the other one.
            (
                "fn load() -> Result<StatusCode, AppError> { Ok(make()?) }
                 fn make() -> Result<StatusCode, AppError> { if x { return Err(AppError::No); } Ok(StatusCode::CREATED) }",
                &["? no", "201"],
            ),
            // The error knows its answer.
            (
                "fn load() -> Response { AppError::No.into_response() } enum AppError { No, Gone }
                 impl IntoResponse for AppError { fn into_response(self) -> Response {
                     match self { Self::No => StatusCode::NOT_FOUND, Self::Gone => StatusCode::GONE }.into_response() } }",
                &["404|410 no"],
            ),
            // That one is not for a `Json`, or for a status.
            (
                "fn load() -> Response { if x { return StatusCode::OK.into_response(); } Json(1).into_response() } enum AppError { No }
                 impl IntoResponse for AppError { fn into_response(self) -> Response { StatusCode::NOT_FOUND.into_response() } }",
                &["200", "?"],
            ),
            // Your own type with the same name.
            (
                "mod own { pub struct StatusCode; impl StatusCode { pub const NOT_FOUND: u8 = 1; } }
                 fn load() -> u8 { own::StatusCode::NOT_FOUND }",
                &["?"],
            ),
            (
                "fn load() -> Vec<u8> { a().status(b()).go() }",
                &["?"],
            ),
        ],
    );
}

/// The rule from the docs: a handler that answers well has written into the log.
#[test]
fn only_a_good_answer_needs_a_log() {
    let find = |code: &str| {
        let rule = |cx: ProjectCx, out: &mut Findings| {
            for handler in cx.endpoints().into_iter().flat_map(Endpoint::handlers) {
                let mut exits = handler.exits_without(|code| code.is_call_to("crate::audit"));
                exits.retain(Exit::ends_well);
                for exit in exits {
                    out.report(exit.code, "nothing in the log");
                }
            }
        };
        let code = format!(
            "use axum::{{Router, http::StatusCode, response::{{IntoResponse, Response}}, routing::get}}; fn audit() {{}}
             pub fn app() -> Router {{ Router::new().route(\"/\", get(load)) }} async fn load(x: X) -> Response {{ {code} }}"
        );
        support::run_once(&[("src/lib.rs", &code)], rule).len()
    };
    let refuses = "if x.id < 0 { return StatusCode::BAD_REQUEST.into_response(); }";
    let done = "StatusCode::OK.into_response()";
    assert_eq!(find(&format!("{refuses} audit(); {done}")), 0);
    assert_eq!(find(&format!("{refuses} {done}")), 1);
    assert_eq!(
        find(&format!("if x.id < 0 {{ return {done}; }} audit(); {done}")),
        1
    );
}

/// Long functions, and ones that are nested deeply, take no time.
#[test]
fn large_answers() {
    let arms = "1 => StatusCode::NOT_FOUND,".repeat(3_000);
    let many = format!("let a = match x {{ {arms} _ => StatusCode::GONE }}; a.into_response()");
    let deep = format!("StatusCode::GONE{}", ".into()".repeat(100));
    let start = "use axum::http::StatusCode;";
    check(start, &[(&deep, &["410 no"]), (&many, &["?"])]);

    let line =
        "if x { return StatusCode::GONE; } if y { return json!({}); } if z { return refuse(); }";
    // A rule gives at most 1,000 findings for a file.
    let lines = format!("{line} {}", "log(x);".repeat(20)).repeat(300);
    let code = format!(
        "{start} fn refuse() -> StatusCode {{ StatusCode::GONE }} fn load() -> StatusCode {{ {lines} refuse() }}"
    );
    let found = exits(&code);
    let count = |wanted: &str| found.iter().filter(|exit| *exit == wanted).count();
    assert_eq!((count("410 no"), count("?")), (601, 300));
}
