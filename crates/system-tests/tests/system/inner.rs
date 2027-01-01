//! `inner`, which writes down how zeroday understands each function. `bench/same.sh` compares it
//! for two versions of zeroday.

use crate::support::{Scan, SystemTest};

const CODE: &str = "use axum::extract::Query;
fn run(Query(p): Query<P>) {
    if p.ok {
        std::fs::read(&p.name);
    }
}
fn other() {}
";

fn repo() -> SystemTest {
    SystemTest::new()
        .rules("path-traversal")
        .file("src/main.rs", CODE)
}

fn inner<'a>(test: &'a SystemTest, args: &[&str]) -> Scan<'a> {
    let mut command = test.zeroday("inner");
    test.run(command.arg(test.repo()).args(args))
}

#[test]
fn each_function_has_a_code_that_only_changes_with_it() {
    let test = repo();
    let old = inner(&test, &[]).stdout;
    assert_eq!(old, inner(&test, &[]).stdout);
    let codes_of = |text: &str, line: &str| -> Vec<String> {
        let own = text.lines().filter(|text| text.contains(line));
        own.map(str::to_owned).collect()
    };
    let other = codes_of(&old, "src/main.rs:7 ");
    assert!(other[0].starts_with("order src/main.rs:7 "), "{old}");

    let test = test.file("src/main.rs", &CODE.replace("if p.ok", "if p.no"));
    let new = inner(&test, &[]).stdout;
    assert_eq!(codes_of(&new, "src/main.rs:7 "), other);
    assert_ne!(
        codes_of(&new, "src/main.rs:2 "),
        codes_of(&old, "src/main.rs:2 ")
    );
}

#[test]
fn one_line_can_be_shown_in_full() {
    let test = repo();
    let text = inner(&test, &["--at", "src/main.rs:2"]).stdout;
    for expected in [
        // What runs after what, and with which answer.
        "order src/main.rs:2 ",
        "`p.ok` is true",
        "ends End at ",
        // What a call does with the data, and what it gets.
        "data path-traversal src/main.rs:2 ",
        "sinks [0]",
        "gets 0 [\"source None at\"] safe false constant None",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    assert!(!text.contains("main.rs:7"), "{text}");
    // The question for the model belongs to the line of the finding.
    let text = inner(&test, &["--at", "src/main.rs:4"]).stdout;
    let question = "asks path-traversal src/main.rs:4 {\"model\":\"none\"";
    assert!(text.starts_with(question), "{text}");
}

#[test]
fn one_line_shows_the_core_steps() {
    let code = format!("{CODE}fn ask(id: u8) {{\n    let ok = has(id)? && is_set(id);\n}}\n")
        + "fn stop() { loop { a(); } }\n";
    let test = repo().file("src/main.rs", &code);
    let text = inner(&test, &["--at", "src/main.rs:8"]).stdout;
    let (_, steps) = text.split_once("steps src/main.rs:8 \n").expect(&text);
    for expected in [
        "b0:  id = input 0",
        "_2 = call has(_1)",
        "branch _2 is ok: b",
        "done has(id)?",
        "ok = copy _",
    ] {
        assert!(steps.contains(expected), "{expected} in {text}");
    }
    // Here the two readers do not get the same.
    let text = inner(&test, &["--at", "src/main.rs:11"]).stdout;
    let (_, steps) = text
        .split_once("steps src/main.rs:11 for the order\n")
        .expect(&text);
    let (order, data) = steps.split_once("for the data\n").expect(&text);
    assert!(!order.contains("mark endless"), "{text}");
    assert!(data.contains("mark endless"), "{text}");
}

/// Otherwise we would not notice that the model gets other code in a later round.
#[test]
fn questions_go_on_with_the_helpers_of_a_helper() {
    let helpers = "
fn is_fine(name: &str) -> bool { is_short(name) }
fn is_short(name: &str) -> bool { name.len() < 9 }
";
    let code = CODE.replace("p.ok", "is_fine(&p.name)") + helpers;
    let test = repo().file("src/main.rs", &code);
    let text = inner(&test, &["--at", "src/main.rs:4"]).stdout;
    let requests: Vec<&str> = text.split("{\"model\"").skip(1).collect();
    let has_body = |text: &&str| text.contains("fn is_short(name: &str)");
    let seen: Vec<bool> = requests.iter().map(has_body).collect();
    assert_eq!(seen, [false, false, true], "{text}");
}

#[test]
fn a_line_that_is_not_there_is_an_error() {
    let test = repo();
    for (at, expected) in [
        ("src/main.rs", "give a line such as src/main.rs:12"),
        ("src/lib.rs:1", "there is no file src/lib.rs"),
    ] {
        let result = inner(&test, &["--at", at]);
        assert_eq!(result.exit_code, 2);
        assert!(result.stderr.contains(expected), "{}", result.stderr);
    }
}

/// `bench/same.sh` only sees these lines.
#[test]
fn without_at_every_kind_of_line_is_there() {
    let code = "use axum::extract::Query;
fn run(Query(p): Query<P>) {
    std::fs::read(path_of(&p.name));
    let _ = || p.ok;
}
fn path_of(name: &str) -> String { format!(\"/a/{name}\") }
";
    let test = repo().file("src/main.rs", code);
    let text = inner(&test, &[]).stdout;
    let is_code = |word: &&str| word.bytes().all(|byte| byte.is_ascii_hexdigit());
    let without_codes = text.lines().map(|line| {
        let words: Vec<&str> = line.split(' ').filter(|word| !is_code(word)).collect();
        words.join(" ")
    });
    let expected = [
        "asks path-traversal src/main.rs:3",
        "data path-traversal src/main.rs:2",
        "data path-traversal src/main.rs:6",
        "order src/main.rs:2",
        "order src/main.rs:4",
        "order src/main.rs:6",
        "types src/main.rs:2",
        "types src/main.rs:6",
    ];
    assert_eq!(without_codes.collect::<Vec<_>>(), expected);

    let text = inner(&test, &["--at", "src/main.rs:2"]).stdout;
    for expected in ["Borrow `&p.name`.name/", "runs Sure src/main.rs:6@"] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    assert!(!text.contains("asks "), "{text}");
    let text = inner(&test, &["--at", "src/main.rs:6"]).stdout;
    assert!(text.contains("result input 0"), "{text}");
}

#[test]
fn a_crash_is_an_error() {
    let test = repo().rules("broken").file("src/odd_1.rs", "fn a() {}");
    assert_eq!(inner(&test, &[]).exit_code, 2);
}

#[test]
fn a_line_without_anything_is_an_error() {
    let test = repo();
    let scan = inner(&test, &["--at", "src/main.rs:3"]);
    assert_eq!(scan.exit_code, 2);
    assert!(
        scan.stderr.contains("no function starts at src/main.rs:3"),
        "{}",
        scan.stderr
    );
}

/// What we say about the types of each library. Without one of them no rule fails, and scans only
/// get worse.
#[test]
fn the_types_of_libraries_are_known() {
    const ROWS: &[(&str, &str)] = &[
        (
            "tokio::sync::watch::channel(1_u8).1",
            "tokio::sync::watch::Receiver",
        ),
        ("serde_json::from_str::<User>(text)?", "crate::User"),
        (
            "tempfile::Builder::new().prefix(text).tempdir()?",
            "tempfile::TempDir",
        ),
        (
            "http.get(text).send().await?.status()",
            "reqwest::StatusCode",
        ),
        (
            "sqlx::query_as::<_, User>(text).fetch_one(pool).await?",
            "crate::User",
        ),
        ("sqlx::query_as!(User, \"a\")", "sqlx::query::Map"),
        ("db.prepare(text)?", "rusqlite::Statement"),
        ("found.optional()?.unwrap()", "crate::User"),
        ("pg.query_one(text, &[]).await?", "tokio_postgres::Row"),
        (
            "diesel::update(users).set(id)",
            "diesel::query_builder::UpdateStatement",
        ),
        ("loaded.unwrap_err()", "diesel::result::Error"),
        ("map.get(&1).unwrap().value()", "crate::User"),
        ("swap.load()", "arc_swap::Guard"),
        ("ArcSwap::from_pointee(1_u8)", "arc_swap::ArcSwap"),
    ];
    let lines = ROWS.iter().enumerate();
    let lines = lines.map(|(number, (code, _))| format!("let x{number} = {code}; see(x{number});"));
    let lines: Vec<String> = lines.collect();
    let code = format!(
        "use arc_swap::ArcSwap; use dashmap::DashMap; struct User {{ id: i64 }}
async fn run(text: &str, http: reqwest::Client, db: rusqlite::Connection,
    found: rusqlite::Result<User>, loaded: diesel::QueryResult<User>, pg: tokio_postgres::Client,
    map: DashMap<u8, User>, swap: ArcSwap<User>) -> Result<(), Error> {{
    {}
}}",
        lines.join("\n    ")
    );
    // Here `QueryResult` could be from both.
    let after_stars = "use diesel::prelude::*; use other::*;
fn run(loaded: QueryResult<u8>) { see(loaded.unwrap_err()); }";
    let test = repo()
        .file("src/main.rs", &code)
        .file("src/stars.rs", after_stars);
    let text = inner(&test, &["--at", "src/main.rs:2"]).stdout;
    for (number, (code, expected)) in ROWS.iter().enumerate() {
        let wanted = format!("`x{number}` is Type {{ name: \"{expected}\"");
        assert!(text.contains(&wanted), "{expected} for {code} in {text}");
    }
    let text = inner(&test, &["--at", "src/stars.rs:2"]).stdout;
    let wanted = "`loaded.unwrap_err()` is Type { name: \"diesel::result::Error\"";
    assert!(text.contains(wanted), "{text}");
}
