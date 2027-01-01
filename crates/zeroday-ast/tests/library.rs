//! Checks the types that we know of often used libraries.

mod support;

use support::project;
use zeroday_ast::{Kind, Place, Type};

/// The type of the last `x` in a function `f`, or `unknown`.
fn type_of(code: &str) -> String {
    let project = project(&[("src/lib.rs", code)]);
    let (id, file) = project.files().next().unwrap();
    let tree = &file.tree;
    let is_x = |&node: &_| {
        matches!(tree.kind(node), Kind::Path { .. }) && tree.text(tree.node(node).span) == "x"
    };
    let node = tree
        .nodes()
        .filter(is_x)
        .max_by_key(|&node| tree.node(node).span.start);
    let place = Place {
        file: id,
        node: node.unwrap(),
    };
    project
        .type_of(place)
        .map_or("unknown".to_owned(), |ty| shown(&ty))
}

fn shown(ty: &Type) -> String {
    let args: Vec<String> = ty.args.iter().map(shown).collect();
    match args.is_empty() {
        true => ty.name.clone(),
        false => format!("{}<{}>", ty.name, args.join(", ")),
    }
}

fn check(rows: &[(&str, &str)]) {
    for (code, expected) in rows {
        let code = format!("struct User {{ id: i64 }} async fn f() {{ {code} }}");
        assert_eq!(type_of(&code), *expected, "{code}");
    }
}

#[test]
fn a_channel_gives_both_ends() {
    check(&[
        (
            "let (x, _) = tokio::sync::mpsc::channel(8); x;",
            "tokio::sync::mpsc::Sender<unknown>",
        ),
        (
            "let (_, x) = tokio::sync::mpsc::channel::<User>(8); x;",
            "tokio::sync::mpsc::Receiver<crate::User>",
        ),
        (
            "let (x, _) = tokio::sync::mpsc::unbounded_channel::<u8>(); x;",
            "tokio::sync::mpsc::UnboundedSender<u8>",
        ),
        (
            "use tokio::sync::oneshot; let (x, _) = oneshot::channel::<u8>(); x;",
            "tokio::sync::oneshot::Sender<u8>",
        ),
        (
            "use tokio::sync::broadcast::channel; let (x, _) = channel::<u8>(1); x;",
            "tokio::sync::broadcast::Sender<u8>",
        ),
        (
            "let (_, x) = tokio::sync::watch::channel(true); x;",
            "tokio::sync::watch::Receiver<bool>",
        ),
        (
            "let (_, x) = rocket::tokio::sync::oneshot::channel::<u8>(); x;",
            "tokio::sync::oneshot::Receiver<u8>",
        ),
        (
            "let (x, _) = std::sync::mpsc::channel::<u8>(); x;",
            "std::sync::mpsc::Sender<u8>",
        ),
        (
            "let (x, _) = std::sync::mpsc::sync_channel::<u8>(1); x;",
            "std::sync::mpsc::SyncSender<u8>",
        ),
        (
            "let (x, _) = crossbeam_channel::bounded::<u8>(1); x;",
            "crossbeam_channel::Sender<u8>",
        ),
        ("let (x, _) = lib::channel::<u8>(1); x;", "unknown"),
    ]);
}

#[test]
fn a_temporary_file_or_folder_has_a_type() {
    check(&[
        ("let x = tempfile::tempdir()?; x;", "tempfile::TempDir"),
        (
            "let x = tempfile::Builder::new().prefix(\"a\").tempfile()?; x;",
            "tempfile::NamedTempFile",
        ),
        (
            "let x = tempfile::Builder::new().tempdir_in(\".\").unwrap(); x;",
            "tempfile::TempDir",
        ),
        ("let x = tempfile::tempfile()?; x;", "std::fs::File"),
        (
            "let x = tempfile::NamedTempFile::new_in(\".\")?; x;",
            "tempfile::NamedTempFile",
        ),
        (
            "let x = tempfile::NamedTempFile::with_prefix(\"a\")?; x;",
            "tempfile::NamedTempFile",
        ),
        (
            "let x = tempfile::NamedTempFile::with_suffix_in(\"a\", \".\")?; x;",
            "tempfile::NamedTempFile",
        ),
        (
            "let x = tempfile::TempDir::new_in(\".\")?; x;",
            "tempfile::TempDir",
        ),
        (
            "if let Err(x) = tempfile::NamedTempFile::new() { x; }",
            "std::io::Error",
        ),
        (
            "let dir = tempfile::tempdir()?; let x = dir.path(); x;",
            "std::path::Path",
        ),
        (
            "if let Err(x) = tempfile::tempdir() { x; }",
            "std::io::Error",
        ),
    ]);
}

#[test]
fn json_text_can_fail() {
    check(&[
        (
            "let x = serde_json::from_str::<User>(a)?; x;",
            "crate::User",
        ),
        ("let x = serde_json::from_str(a)?; x;", "unknown"),
        (
            "let x: User = serde_json::from_slice(a)?; x;",
            "crate::User",
        ),
        (
            "match serde_json::from_str::<u8>(a) { Ok(_) => {} Err(x) => { x; } }",
            "serde_json::Error",
        ),
        (
            "serde_json::to_string(a).map_err(|x| see(x));",
            "serde_json::Error",
        ),
        ("let x = serde_json::to_vec(a)?; x;", "Vec<u8>"),
    ]);
}

#[test]
fn a_request_has_a_type_until_the_answer() {
    let http = "let http = reqwest::Client::new();";
    for (code, expected) in [
        (
            "let x = http.post(a).json(b).header(c, d); x;",
            "reqwest::RequestBuilder",
        ),
        ("let x = http.get(a).send().await?; x;", "reqwest::Response"),
        (
            "if let Some(x) = http.get(a).try_clone() { x; }",
            "reqwest::RequestBuilder",
        ),
        (
            "let x = http.get(a).send().await?.error_for_status()?.text().await?; x;",
            "String",
        ),
        (
            "let x = http.get(a).send().await?.json::<User>().await?; x;",
            "crate::User",
        ),
        (
            "let x: User = http.get(a).send().await?.json().await?; x;",
            "crate::User",
        ),
        (
            "if let Err(x) = reqwest::get(a).await { x; }",
            "reqwest::Error",
        ),
        ("let x = reqwest::blocking::get(a)?.text()?; x;", "String"),
        (
            "let x = reqwest::Client::builder().timeout(a).build()?; x;",
            "reqwest::Client",
        ),
        ("let x = http.get(a).lib(); x;", "unknown"),
    ] {
        check(&[(&format!("{http} {code}"), expected)]);
    }
}

#[test]
fn a_query_knows_its_row() {
    let pool = "let pool: sqlx::PgPool = a();";
    for (code, expected) in [
        (
            "let x = sqlx::query_as::<_, User>(a).bind(1).fetch_one(&pool).await?; x;",
            "crate::User",
        ),
        (
            "let x = sqlx::query_as::<_, User>(a).fetch_optional(&pool).await?; x;",
            "Option<crate::User>",
        ),
        (
            "let x = sqlx::query_as::<_, User>(a).fetch_all(&pool).await?; x;",
            "Vec<crate::User>",
        ),
        (
            "let x = sqlx::query_scalar::<_, i64>(a).fetch_one(&pool).await?; x;",
            "i64",
        ),
        (
            "let x = sqlx::query_as!(User, \"a\").fetch_one(&pool).await?; x;",
            "crate::User",
        ),
        (
            "sqlx::query(a).execute(&pool).await.map_err(|x| see(x));",
            "sqlx::Error",
        ),
        (
            "let x = sqlx::query(a).fetch_one(&pool).await?; x;",
            "unknown",
        ),
        ("let x = pool.begin().await?; x;", "sqlx::Transaction"),
        (
            "let tx = pool.begin().await?; if let Err(x) = tx.commit().await { x; }",
            "sqlx::Error",
        ),
    ] {
        check(&[(&format!("{pool} {code}"), expected)]);
    }
}

#[test]
fn a_database_knows_its_errors() {
    let start = "let db = rusqlite::Connection::open_in_memory()?;
        let (pg, _) = tokio_postgres::connect(a, b).await?;";
    for (code, expected) in [
        ("let x = db.execute(a, b)?; x;", "usize"),
        ("let x = db.transaction()?; x;", "rusqlite::Transaction"),
        (
            "if let Err(x) = db.transaction()?.commit() { x; }",
            "rusqlite::Error",
        ),
        // Only a transaction has one.
        ("if let Err(x) = db.commit() { x; }", "unknown"),
        (
            "let x = db.prepare(a)?.query(b)?.next()?.unwrap(); x;",
            "rusqlite::Row",
        ),
        (
            "let x: rusqlite::Result<User> = lib::load(); let x = x.optional()?; x;",
            "Option<crate::User>",
        ),
        (
            "let x: rusqlite::Result<User, lib::Bad> = lib::load(); if let Err(x) = x { x; }",
            "lib::Bad",
        ),
        (
            "let x = pg.query(a, b).await?; x;",
            "Vec<tokio_postgres::Row>",
        ),
        (
            "let x = diesel::insert_into(a).values(b).returning(c); x;",
            "diesel::query_builder::InsertStatement",
        ),
        (
            "let x = diesel::sql_query(a).load::<User>(b)?; x;",
            "Vec<crate::User>",
        ),
        (
            "let x: diesel::QueryResult<User> = lib::load(); if let Err(x) = x { x; }",
            "diesel::result::Error",
        ),
    ] {
        check(&[(&format!("{start} {code}"), expected)]);
    }
}

#[test]
fn a_name_with_brackets_makes_its_type() {
    check(&[
        ("let x = axum::Json(1); x;", "axum::Json"),
        ("let x = axum::Json(1_u8); x;", "axum::Json<u8>"),
        (
            "let x = axum::Json(User { id: 1 }); let x = x.0; x;",
            "crate::User",
        ),
        // Whatever is in there can have the method that somebody calls.
        ("let x = axum::Json(lib::load()); x;", "unknown"),
        (
            "let x = axum::response::Html(\"a\"); x;",
            "axum::response::Html",
        ),
        ("use axum::*; let x = Json(1); x;", "Json"),
        ("let x = std::cmp::Reverse(1); x;", "std::cmp::Reverse"),
        // These are no types.
        ("let x = lib::Value::Text(1); x;", "unknown"),
        (
            "let x = windows_sys::Win32::Foundation::CloseHandle(1); x;",
            "unknown",
        ),
        ("let x = libc::WEXITSTATUS(1); x;", "unknown"),
        ("let x = openssl_sys::SSL_new(1); x;", "unknown"),
        ("let x = Own(1); x;", "unknown"),
    ]);
}
