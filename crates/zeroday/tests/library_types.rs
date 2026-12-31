//! Checks what a rule sees of the types that often used libraries give.

mod support;

use support::answers;
use zeroday::sdk::{Code, Kind, ProjectCx};

/// The type of what each `see(..)` gets, or `-`.
fn seen(code: &str) -> Vec<String> {
    answers(&format!("fn see<T>(x: T) {{}} {code}"), |cx| {
        let calls = cx.calls("crate::see").into_iter();
        let ty = |call: Code| call.arg(0)?.type_of();
        calls
            .map(|call| ty(call).map_or("-".to_owned(), |ty| ty.name))
            .collect()
    })
}

#[test]
fn what_a_library_gives_has_a_type() {
    for (code, expected) in [
        (
            "async fn a(pool: &sqlx::PgPool) {
                sqlx::query(\"SELECT 1\").execute(pool).await.map_err(|e| see(e)); }",
            "sqlx::Error",
        ),
        (
            "async fn a(url: &str) { if let Err(e) = reqwest::get(url).await { see(e); } }",
            "reqwest::Error",
        ),
        (
            "fn a(text: &str) { match serde_json::from_str::<u8>(text) { Ok(_) => {} Err(e) => see(e) } }",
            "serde_json::Error",
        ),
        (
            "struct User { id: i64 } async fn a(pool: &sqlx::PgPool) {
                see(sqlx::query_as::<_, User>(\"SELECT 1\").fetch_one(pool).await.unwrap()); }",
            "my_app::User",
        ),
        (
            "async fn a() { let (tx, _) = tokio::sync::mpsc::channel(8); see(tx); }",
            "tokio::sync::mpsc::Sender",
        ),
        (
            "fn a() -> Result<()> { let dir = tempfile::tempdir()?; see(dir); Ok(()) }",
            "tempfile::TempDir",
        ),
        (
            "pub struct Long<T>(T); type Short = Long<u8>; impl Short { fn a(&self) { see(self); } }",
            "my_app::Long",
        ),
        // An own `reqwest` can give anything.
        (
            "mod reqwest { pub fn get() {} } fn a() { see(reqwest::get()); }",
            "-",
        ),
    ] {
        assert_eq!(seen(code), [expected], "{code}");
    }
}

#[test]
fn a_method_of_a_library_is_found_by_its_name() {
    let own = "pub struct Failed; impl IntoResponse for Failed { fn into_response(self) -> Response { todo!() } }
        pub struct Mail; impl Mail { pub fn send(&self) {} }";
    for (code, name, expected) in [
        (
            "async fn a(http: &reqwest::Client, id: i64) { http.post(\"a\").json(&id).send().await; }",
            "reqwest::RequestBuilder::send",
            "1 to []",
        ),
        (
            "async fn a() -> Response { axum::Json(1).into_response() }",
            "axum::Json::into_response",
            "1 to []",
        ),
        (
            "async fn a(mail: Mail) { mail.send(); }",
            "crate::Mail::send",
            "1 to [send]",
        ),
    ] {
        let ask = move |cx: &ProjectCx| {
            let calls = cx.find(|code| code.is_call_to(name));
            let targets = calls.iter().flat_map(|call| call.possible_targets());
            let targets: Vec<&str> = targets.map(Code::name).collect();
            vec![format!("{} to [{}]", calls.len(), targets.join(", "))]
        };
        assert_eq!(answers(&format!("{own} {code}"), ask), [expected], "{code}");
    }
}

/// A `query_as!` can get its type through a `use models::*`.
#[test]
fn a_type_in_a_macro_is_found() {
    for import in ["use models::*;", "use models::Tag;"] {
        let code = format!(
            "mod models {{ pub struct Tag {{ id: i64 }} }} {import}
            fn a() {{ sqlx::query_as!(Tag, \"SELECT id FROM tags\"); }}"
        );
        let ask = |cx: &ProjectCx| {
            let is_it = |code: Code| matches!(code.kind(), Kind::Macro { .. });
            let queries = cx.find(is_it).into_iter();
            let types = queries.filter_map(|query| query.arg(0));
            let types = types.flat_map(Code::definitions);
            types.flat_map(Code::full_names).collect()
        };
        assert_eq!(answers(&code, ask), ["my_app::models::Tag"], "{import}");
    }
}

#[test]
fn each_field_has_a_name() {
    let code = "pub struct User { name: String } pub struct Token(String);
        pub enum Failed { Text { text: String }, Other(u8, u8), Empty }";
    let ask = |cx: &ProjectCx| {
        let is_it =
            |code: Code| matches!(code.kind(), Kind::FieldDef { .. } | Kind::Variant { .. });
        cx.find(is_it)
            .into_iter()
            .flat_map(Code::full_names)
            .collect()
    };
    let expected = [
        "my_app::User::name",
        "my_app::Token::0",
        "my_app::Failed::Text",
        "my_app::Failed::Text::text",
        "my_app::Failed::Other",
        "my_app::Failed::Other::0",
        "my_app::Failed::Other::1",
        "my_app::Failed::Empty",
    ];
    assert_eq!(answers(code, ask), expected);
}
