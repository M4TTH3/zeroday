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
            "use tempfile::NamedTempFile; fn a() -> Result<()> { see(NamedTempFile::new_in(\".\")?); Ok(()) }",
            "tempfile::NamedTempFile",
        ),
        (
            "use tokio::time::Instant; fn a() { let start = Instant::now(); see(start); }",
            "tokio::time::Instant",
        ),
        (
            "trait Num { fn read(from: &[u8]) -> Self; } impl Num for u32 { fn read(from: &[u8]) -> u32 { 1 } }
            fn a(from: &[u8]) { see(<u32 as Num>::read(from)); }",
            "u32",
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

/// The error is the same for all that a connection, a transaction or a query can do.
#[test]
fn a_database_has_its_own_error() {
    let rusqlite = [
        "db.execute(\"a\", [])",
        "db.execute_batch(\"a\")",
        "db.prepare(\"a\")",
        "db.query_row(\"a\", [], |row| row.get::<_, i64>(0))",
        "db.query_row(\"a\", [], |row| row.get(0)).optional()",
        "db.prepare(\"a\").unwrap().query_map([], |row| row.get(0))",
        "db.prepare_cached(\"a\").unwrap().execute([])",
        "db.transaction().unwrap().execute(\"a\", [])",
        "db.unchecked_transaction().unwrap().commit()",
        "db.transaction().unwrap().rollback()",
        "db.savepoint().unwrap().finish()",
        "db.prepare(\"a\").unwrap().exists([])",
        "db.prepare(\"a\").unwrap().insert([])",
        "db.pragma_update(None, \"a\", 1)",
        "db.pragma_query_value(None, \"a\", |row| row.get(0))",
        "db.busy_timeout(wait)",
        "rusqlite::Connection::open(\"a\")",
        "rusqlite::Connection::open_in_memory()",
        "count(db)",
    ];
    let start = "use rusqlite::{Connection, OptionalExtension};
        fn count(db: &Connection) -> rusqlite::Result<i64> { todo!() }";
    for call in rusqlite {
        let code = format!("{start} fn a(db: &mut Connection) {{ {call}.map_err(|e| see(e)); }}");
        assert_eq!(seen(&code), ["rusqlite::Error"], "{call}");
    }
    let postgres = [
        "db.execute(\"a\", &[])",
        "db.query(\"a\", &[])",
        "db.query_opt(\"a\", &[])",
        "db.batch_execute(\"a\")",
        "db.transaction().await.unwrap().execute(\"a\", &[])",
        "db.transaction().await.unwrap().commit()",
        "db.transaction().await.unwrap().rollback()",
        "db.transaction().await.unwrap().savepoint(\"a\")",
        "db.query_raw(\"a\", names)",
        "db.query_typed(\"a\", &[])",
        "db.simple_query(\"a\")",
        "tokio_postgres::Config::new().connect(tokio_postgres::NoTls)",
        "tokio_postgres::connect(\"a\", tokio_postgres::NoTls)",
        "tokio_postgres::connect(\"a\", tokio_postgres::NoTls).await.unwrap().0.prepare(\"a\")",
    ];
    for call in postgres {
        let code = format!(
            "async fn a(db: &mut tokio_postgres::Client) {{ if let Err(e) = {call}.await {{ see(e); }} }}"
        );
        assert_eq!(seen(&code), ["tokio_postgres::Error"], "{call}");
    }
    let diesel = [
        "diesel::sql_query(\"a\").execute(db)",
        "diesel::sql_query(\"a\").bind::<Text, _>(\"a\").load::<User>(db)",
        "diesel::insert_into(users).values(&user).execute(db)",
        "diesel::insert_into(users).values(&user).returning(id).get_result::<i64>(db)",
        "diesel::update(users.find(1)).set(name.eq(\"a\")).execute(db)",
        "diesel::delete(users.find(1)).execute(db)",
        "diesel::select(now).first::<i64>(db).optional()",
        "diesel::insert_into(users).values(&user).on_conflict_do_nothing().execute(db)",
        "count(db)",
        "names(db)",
    ];
    let start = "use diesel::prelude::*; struct User { id: i64 }
        fn count(db: &mut PgConnection) -> diesel::QueryResult<i64> { todo!() }
        fn names(db: &mut PgConnection) -> QueryResult<Vec<String>> { todo!() }";
    for call in diesel {
        for call in [call.to_owned(), format!("{call}.await")] {
            // Only with `diesel_async`.
            if matches!(&call[..], "count(db).await" | "names(db).await") {
                continue;
            }
            let code = format!(
                "{start} async fn a(db: &mut PgConnection) {{ match {call} {{ Ok(_) => {{}} Err(e) => see(e) }} }}"
            );
            assert_eq!(seen(&code), ["diesel::result::Error"], "{call}");
        }
    }
}

/// `rusqlite::Result<T>` and such are other names for a `Result<T, E>`.
#[test]
fn the_result_of_a_database_is_a_result() {
    let own = "struct Bad; type Rows<T> = rusqlite::Result<Vec<T>>;";
    for (ty, error) in [
        ("rusqlite::Result<u8>", "rusqlite::Error"),
        ("std::io::Result<u8>", "std::io::Error"),
        ("diesel::QueryResult<u8>", "diesel::result::Error"),
        ("diesel::result::QueryResult<u8>", "diesel::result::Error"),
        ("Rows<u8>", "rusqlite::Error"),
        // Somebody says which error it is.
        ("rusqlite::Result<u8, Bad>", "my_app::Bad"),
        ("rusqlite::Result<u8, lib::Bad>", "lib::Bad"),
        ("anyhow::Result<u8, Bad>", "my_app::Bad"),
        ("rusqlite::Result<u8, Made!()>", "-"),
    ] {
        for see in [
            "if let Err(e) = load() { see(e); }",
            "match load() { Err(e) => see(e), _ => {} }",
            "load().map_err(|e| see(e));",
            "see(load().unwrap_err());",
            "see(load().expect_err(\"no\"));",
            "if let Some(e) = load().err() { see(e); }",
        ] {
            let code = format!("{own} fn load() -> {ty} {{ todo!() }} fn a() {{ {see} }}");
            assert_eq!(seen(&code), [error], "{ty} {see}");
        }
    }
    for ty in [
        "rusqlite::Result<User>",
        "diesel::QueryResult<User>",
        "rusqlite::Result<User, Bad>",
    ] {
        for see in [
            "see(load().unwrap());",
            "see(load()?);",
            "if let Ok(user) = load() { see(user); }",
        ] {
            let code = format!(
                "{own} struct User; fn load() -> {ty} {{ todo!() }} fn a() -> Result<(), Bad> {{ {see} Ok(()) }}"
            );
            assert_eq!(seen(&code), ["my_app::User"], "{ty} {see}");
        }
    }
    // A macro can get one too.
    let made = "macro_rules! row { ($name:ident, $ty:ty) => { struct $name { all: $ty } } }
        row!(Rows, rusqlite::Result<u8>); fn a(rows: Rows) { see(rows.all.unwrap_err()); }";
    assert_eq!(seen(made), ["rusqlite::Error"]);
    // A rule can still ask for the name that somebody wrote.
    let has_name = answers("fn load(x: rusqlite::Result<u8>) {}", |cx| {
        let inputs = cx
            .functions()
            .into_iter()
            .flat_map(|function| function.params());
        inputs
            .map(|input| input.has_type("rusqlite::Result").to_string())
            .collect()
    });
    assert_eq!(has_name, ["true"]);
}

#[test]
fn what_a_database_gives_has_a_type() {
    for (code, expected) in [
        (
            "fn a(db: &rusqlite::Connection) { see(db.execute(\"a\", []).unwrap()); }",
            "usize",
        ),
        (
            "fn a(db: &rusqlite::Connection) -> rusqlite::Result<()> { let mut all = db.prepare(\"a\")?;
                let mut rows = all.query([])?; while let Some(row) = rows.next()? { see(row); } Ok(()) }",
            "rusqlite::Row",
        ),
        (
            "fn a(db: &rusqlite::Connection) { let mut all = db.prepare(\"a\").unwrap();
                for row in all.query_map([], |row| row.get::<_, i64>(0)).unwrap() { row.map_err(|e| see(e)); } }",
            "rusqlite::Error",
        ),
        (
            "async fn a(db: &tokio_postgres::Client) { for row in db.query(\"a\", &[]).await.unwrap() { see(row); } }",
            "tokio_postgres::Row",
        ),
        (
            "fn a(row: &tokio_postgres::Row) { row.try_get::<_, i64>(0).map_err(|e| see(e)); }",
            "tokio_postgres::Error",
        ),
        (
            "struct User { id: i64 } fn a(db: &mut diesel::PgConnection) {
                for user in diesel::sql_query(\"a\").load::<User>(db).unwrap() { see(user); } }",
            "my_app::User",
        ),
        // Nobody knows these: what is in the row, an own type, and an own method.
        (
            "fn a(db: &rusqlite::Connection) { see(db.query_row(\"a\", [], |row| row.get(0)).unwrap()); }",
            "-",
        ),
        (
            "mod rusqlite { pub struct Connection; } fn a(db: &rusqlite::Connection) { see(db.execute(\"a\", []).unwrap_err()); }",
            "-",
        ),
        (
            "trait Count { fn count(&self) -> u8; } impl Count for rusqlite::Connection { fn count(&self) -> u8 { 1 } }
                fn a(db: &rusqlite::Connection) { see(db.count()); }",
            "u8",
        ),
        (
            "fn a(x: Result<u8, String>) { see(x.optional()); }",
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
