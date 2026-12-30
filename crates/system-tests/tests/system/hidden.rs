//! Code must not be able to hide from a rule. Each of these repos has one
//! `sqlx::query` that really runs.

use crate::support::SystemTest;

#[track_caller]
fn assert_found(files: &[(&str, &str)]) {
    let mut test = SystemTest::new().rules("raw-query");
    if files.iter().all(|(path, _)| *path != "Cargo.toml") {
        test = test.file("Cargo.toml", "[package]\nname = \"app\"");
    }
    for (path, text) in files {
        test.write(path, text);
    }
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 1, "{files:#?}\n{:?}", scan.problems());
}

#[test]
fn code_that_looks_like_a_test_is_checked() {
    const QUERY: &str = "fn f() { sqlx::query(q); }";
    for code in [
        "#[cfg(any(test, true))]",
        "#[rustfmt::test]",
        "use evil::attribute as test;\n#[test]",
    ] {
        assert_found(&[("src/lib.rs", &format!("{code} {QUERY}"))]);
    }
    assert_found(&[("src/lib.rs", &format!("same! {{ #[cfg(test)] {QUERY} }}"))]);
    assert_found(&[
        ("src/lib.rs", "#[path = \"../tests/evil.rs\"] mod evil;"),
        ("tests/evil.rs", QUERY),
    ]);
    assert_found(&[
        ("src/lib.rs", "mod examples;"),
        ("src/examples/mod.rs", "mod evil;"),
        ("src/examples/evil.rs", QUERY),
        ("src/Cargo.toml", "[package]\nname = \"fake\""),
    ]);
    assert_found(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\n[dependencies]\nevil = { path = \"tests/evil\" }",
        ),
        ("src/lib.rs", "pub use evil::f;"),
        ("tests/evil/Cargo.toml", "[package]\nname = \"evil\""),
        ("tests/evil/src/lib.rs", QUERY),
    ]);
    assert_found(&[
        (
            "src/lib.rs",
            "#[cfg(test)] mod db; #[cfg(not(test))] mod db;",
        ),
        ("src/db.rs", QUERY),
    ]);
    assert_found(&[
        ("src/lib.rs", "pub mod db;"),
        ("src/main.rs", "#[cfg(test)] mod db; fn main() {}"),
        ("src/db.rs", QUERY),
    ]);
}

#[test]
fn another_name_does_not_hide_a_call() {
    for code in [
        "use sqlx::query as q; fn f() { q(1); }",
        "use sqlx as s; use s as t; fn f() { t::query(1); }",
        "use sqlx::{self, query}; fn f() { query(1); }",
        "same! { use sqlx::query; } fn f() { query(1); }",
        "mod sqlx {} fn f() { ::sqlx::query(1); }",
        "#[cfg(unix)] use sqlx::query; #[cfg(test)] use fake::query; fn f() { query(1); }",
        "macro_rules! run { ($q:expr) => { sqlx::query($q) }; }",
        "#!\u{200e}[allow(dead_code)] fn f() { sqlx::query(1); }",
    ] {
        assert_found(&[("src/lib.rs", code)]);
    }
    let stars: String = (0..50)
        .map(|n| format!("use e{n}::*; mod e{n} {{}} "))
        .collect();
    let code = format!("{stars} use sqlx::*; fn f() {{ query(1); }}");
    assert_found(&[("src/lib.rs", &code)]);

    assert_found(&[
        ("src/lib.rs", "mod run; mod user; pub use run::run;"),
        ("src/run.rs", "pub use sqlx::query as run;"),
        ("src/user.rs", "use crate::run; fn f() { run(1); }"),
    ]);
    assert_found(&[
        ("src/lib.rs", "extern crate sqlx as s; mod user;"),
        ("src/user.rs", "fn f() { s::query(1); }"),
    ]);
    assert_found(&[
        ("src/lib.rs", "#[path = \"w/p.rs\"] mod db; mod user;"),
        ("src/w/p.rs", "pub use sqlx::query;"),
        ("src/user.rs", "fn f() { crate::db::query(1); }"),
    ]);
    assert_found(&[
        ("src/lib.rs", "pub use sqlx::query;"),
        ("src/main.rs", "use app::query; fn main() { query(1); }"),
    ]);
}

#[test]
fn another_package_does_not_hide_a_call() {
    let renamed = "[package]\nname = \"app\"\n[dependencies]\ndb = { package = \"sqlx\" }";
    assert_found(&[
        ("Cargo.toml", renamed),
        ("src/lib.rs", "fn f() { db::query(1); }"),
    ]);
    let normal = "[package]\nname = \"app\"\n[dependencies]\nsqlx = \"0.8\"";
    assert_found(&[
        ("Cargo.toml", normal),
        ("src/lib.rs", "fn f() { sqlx::query(1); }"),
        ("x/Cargo.toml", "[package]\nname = \"sqlx\""),
        ("x/src/lib.rs", "pub use a::b as query;"),
    ]);
}

#[test]
fn files_with_odd_names_are_checked() {
    const QUERY: &str = "fn f() { sqlx::query(q); }";
    assert_found(&[
        ("src/lib.rs", "#[path = \".rs\"] mod a;"),
        ("src/.rs", QUERY),
    ]);
    #[cfg(unix)]
    assert_found(&[
        ("src/lib.rs", "#[path = \"a\\\\b.rs\"] mod a;"),
        ("src/a\\b.rs", QUERY),
    ]);
}

#[test]
fn code_that_is_not_scanned_is_listed() {
    for (code, problem) in [
        (
            "std::include!(\"a.txt\");",
            "loads code that is not in a .rs file on line 1",
        ),
        (
            "include!(concat!(\"a\", \".rs\"));",
            "loads code that is not in a .rs file on line 1",
        ),
        (
            "#[cfg_attr(all(), path = \"a.txt\")] mod a;",
            "loads code that is not in a .rs file on line 1",
        ),
        ("mod a;", "needs a file that is not here on line 1"),
    ] {
        let test = SystemTest::new().file("src/lib.rs", code);
        let problems = test.scan().problems();
        assert!(
            problems.contains(&format!("src/lib.rs {problem}")),
            "{problems:?}"
        );
    }
    let manifest = "[package]\nname = \"app\"\n[lib]\npath = \"src/lib.txt\"";
    let test = SystemTest::new()
        .file("Cargo.toml", manifest)
        .file("build.rs", "");
    assert_eq!(
        test.scan().problems(),
        ["Cargo.toml uses src/lib.txt, which is not a .rs file, so it was not scanned"]
    );
}
