//! Tests of a rule can use the library files of the user.

use zeroday::rules::{CommandInjection, OpenRedirect, PathTraversal, RequestForgery, SqlInjection};
use zeroday::sdk::{
    Findings, Library, Plugin, ProjectCx, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST,
    WRITE_FILE, does, input_of_type, safe_for,
};
use zeroday::{Check, check};

fn billing() -> Library {
    Library::rust("billing")
        .call("billing::run", does(RUN_SQL, 0))
        .call("billing::quote", safe_for(RUN_SQL))
}

const CODE: &str = "use axum::extract::Query;
async fn load(Query(name): Query<String>) {
    billing::run(&name);
    billing::run(&billing::quote(&name));
}";

#[test]
fn a_rule_knows_the_library_files() {
    let check = check(SqlInjection).file("src/main.rs", CODE);
    check.finds(0);
    let check = check.library(billing());
    check.finds(1);
    assert_eq!(check.problems(), Vec::<String>::new());
}

#[test]
fn a_typo_is_a_problem() {
    let library = billing().call("billing::qoute", safe_for(RUN_SQL));
    let check = check(SqlInjection)
        .file("src/main.rs", CODE)
        .library(library);
    let expected = "the library file billing describes calls that nothing in the project has. Is it \
                    a typo? billing::qoute";
    assert_eq!(check.problems(), [expected]);
}

/// `docs/rules.md` lists for which of our rules `safe_for` works.
#[test]
fn a_safe_text_counts_for_rules_that_say_what_they_look_for() {
    let clean = || {
        let all = [RUN_SQL, READ_FILE, WRITE_FILE, RUN_PROGRAM, SEND_REQUEST];
        let all = all.into_iter().map(safe_for);
        let effect = all.reduce(|all, one| all.and(one)).unwrap();
        Library::rust("billing").call("billing::clean", effect)
    };
    let code = |sink: &str| {
        format!(
            "use axum::extract::Query;
            async fn show(Query(name): Query<String>) -> axum::response::Redirect {{ {sink} }}"
        )
    };
    let counts = |check: fn() -> zeroday::Check, sink: &str| {
        let code = code(&sink.replace("$", "&billing::clean(&name)"));
        check().file("src/main.rs", &code).finds(1);
        check().library(clean()).file("src/main.rs", &code).finds(0);
    };
    counts(|| check(SqlInjection), "sqlx::query($);");
    counts(|| check(PathTraversal), "std::fs::read($);");
    counts(|| check(PathTraversal), "std::fs::write($, \"\");");
    counts(
        || check(CommandInjection),
        "std::process::Command::new($).spawn();",
    );
    counts(|| check(RequestForgery), "reqwest::get($).await;");
    let redirect = code("axum::response::Redirect::to(&billing::clean(&name))");
    let redirect = check(OpenRedirect)
        .library(clean())
        .file("src/main.rs", &redirect);
    redirect.finds(1);
}

/// Says what each question of the SDK knows about `load(n, x)`.
struct Questions;

impl Plugin for Questions {
    fn id(&self) -> &'static str {
        "questions"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let load = cx.calls("crate::load")[0];
        let mut known = Vec::new();
        let limited = cx.limited_numbers();
        known.extend(limited.contains(&load.args()[0]).then_some("limited"));
        known.extend(load.is_allowed_by("crate::ok").then_some("allowed"));
        for check in cx.calls("crate::ok") {
            let after_no = check.if_it_says(false).code_after(|_| false);
            known.extend((!after_no.contains(&load)).then_some("never after a no"));
        }
        let compared = cx.compared_with(input_of_type("User"));
        known.extend((!compared.is_empty()).then_some("compared"));
        out.report(load, known.join(", "));
    }
}

/// What a rule asks about an `assert!` also works for a macro that only a library file knows.
#[test]
fn a_macro_with_a_meaning_is_a_check_for_every_question() {
    let known = |library: Option<Library>, line: &str| {
        let code = format!(
            "pub struct User {{ id: u64 }}
            pub fn ok(x: u64) -> bool {{ x == 3 }}
            pub fn load(n: u64, x: u64) {{}}
            pub fn f(n: u64, x: u64, user: User) -> Result<(), E> {{
                {line} load(n, x); Ok(())
            }}"
        );
        let check = check(Questions).file("src/lib.rs", &code);
        let check = library.into_iter().fold(check, Check::library);
        let mut found = check.run();
        assert_eq!(found.len(), 1, "{line}");
        found.remove(0).message().to_owned()
    };
    let checks = || {
        Library::rust("checks")
            .macro_means("checks::yes!($ok)", "if !$ok { return Err(()); }")
            .macro_means("checks::no!($bad)", "if $bad { return Err(()); }")
            .macro_means("checks::same!($a, $b)", "if $a != $b { return Err(()); }")
            .macro_means("checks::other!($a, $b)", "if $a == $b { return Err(()); }")
            .macro_means(
                "checks::both!($a, $b, $c, $d)",
                "if $a != $b { return Err(()); } if $c != $d { return Err(()); }",
            )
            .macro_means(
                "checks::debug_assert_ok!($ok)",
                "if !$ok { return Err(()); }",
            )
            .macro_means(
                "checks::debug!($ok)",
                "if cfg!(debug_assertions) { if !$ok { panic!(); } }",
            )
    };
    for (line, expected) in [
        ("checks::yes!(n < 9);", "limited"),
        ("checks::no!(n > 9);", "limited"),
        ("checks::no!(n < 9);", ""),
        ("checks::same!(n, 9);", "limited"),
        ("checks::other!(n, 9);", ""),
        ("checks::debug!(n < 9);", ""),
        ("checks::yes!(ok(x));", "allowed, never after a no"),
        ("checks::no!(ok(x));", ""),
        ("checks::same!(ok(x), true);", "allowed, never after a no"),
        ("checks::same!(ok(x), false);", ""),
        ("checks::other!(ok(x), false);", "allowed, never after a no"),
        ("checks::debug!(ok(x));", ""),
        ("checks::same!(user.id, x);", "compared"),
        ("checks::both!(n, 9, x, 3);", "limited"),
        ("checks::both!(x, 3, n, 9);", "limited"),
        ("checks::both!(user.id, x, n, 9);", "limited, compared"),
        ("checks::both!(n, 9, user.id, x);", "limited, compared"),
        // What the user says counts more than the name.
        (
            "checks::debug_assert_ok!(ok(x));",
            "allowed, never after a no",
        ),
    ] {
        assert_eq!(known(None, line), "", "{line}");
        assert_eq!(known(Some(checks()), line), expected, "{line}");
    }
    // Ours are the same.
    for (line, expected) in [
        ("assert!(n < 9);", "limited"),
        ("ensure!(n < 9);", "limited"),
        ("debug_assert!(n < 9);", ""),
        ("assert_eq!(n, 9);", "limited"),
        ("assert_ne!(n, 9);", ""),
        ("assert_eq!(ok(x), true);", "allowed, never after a no"),
        ("assert_ne!(ok(x), false);", "never after a no"),
        ("debug_assert!(ok(x));", ""),
        ("assert_eq!(user.id, x);", "compared"),
        ("assert_ne!(user.id, x);", ""),
    ] {
        assert_eq!(known(None, line), expected, "{line}");
    }
}

/// A `check!` of the project with two names. What one entry makes safe is not safe for the other
/// one, and the order of the files does not matter.
#[test]
fn two_names_for_one_macro() {
    let one = |code| Library::rust("one").macro_means("crate::check!($ok)", code);
    let two = |code| Library::rust("two").macro_means("app::check!($ok)", code);
    let call = || Library::rust("two").call("app::check!", safe_for(RUN_SQL));
    let good = "if !$ok { return Err(()); }";
    let bad = "if $ok { return Err(()); }";
    let code = "#[macro_export]
        macro_rules! check { ($ok:expr) => { inner($ok) } }
        use axum::extract::Query;
        async fn load(Query(name): Query<String>) -> Result<(), ()> {
            check!(name == \"bills\");
            sqlx::query(&format!(\"select * from {name}\"));
            Ok(())
        }";
    for (files, reports, problems) in [
        (vec![one(good)], 0, 0),
        (vec![one(good), two(good)], 0, 0),
        (vec![one(good), two(bad)], 1, 1),
        (vec![two(bad), one(good)], 1, 1),
        (vec![one(good), call()], 1, 1),
    ] {
        let check = check(SqlInjection)
            .file(
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"1.0.0\"",
            )
            .file("src/lib.rs", code);
        let check = files.into_iter().fold(check, Check::library);
        let found = (check.run().len(), check.problems());
        assert_eq!((found.0, found.1.len()), (reports, problems), "{found:?}");
    }
}

/// Says for each value of an `a()` where it ends, and how much code shows an `Id`.
struct Ends;

impl Plugin for Ends {
    fn id(&self) -> &'static str {
        "ends"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let made = cx.calls("crate::a")[0];
        let ends = made.value_ends().into_iter();
        let mut ends: Vec<String> = ends.map(|end| format!("{:?}", end.kind)).collect();
        ends.dedup();
        let mut functions = cx.functions().into_iter();
        let show = functions.find(|function| function.is_named("crate::Id::fmt"));
        let shows = show.unwrap().sure_callers().len();
        out.report(made, format!("{} {shows}", ends.join(" ")));
    }
}

/// The code of a macro says what happens to its inputs, and a text in there only looks at them.
#[test]
fn a_macro_with_a_meaning_only_keeps_what_it_gives_to_somebody() {
    let file = || {
        Library::rust("lib")
            .macro_means(
                "lib::check!($ok, $message..)",
                "if !$ok { return Err($message); }",
            )
            .macro_means("lib::same!($a, $b)", "if $a != $b { return Err(()); }")
            .macro_means("lib::run!($_)", "()")
    };
    for (line, expected) in [
        ("lib::other!(g);", "GivenTo 0"),
        ("ensure!(ok(), \"no {g}\");", "Dropped 1"),
        ("lib::check!(ok(), \"no {g}\");", "Dropped 1"),
        ("lib::check!(ok(), \"no {}\", g);", "Dropped 1"),
        ("lib::same!(g, other);", "Dropped 0"),
        ("lib::check!(ok(), g);", "GivenTo 0"),
        ("lib::run!(g);", "GivenTo 0"),
    ] {
        let code = format!(
            "pub struct Id(u8);
            impl std::fmt::Display for Id {{
                fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {{ Ok(()) }}
            }}
            pub fn a() -> Id {{ Id(1) }}
            pub fn f(other: Id) -> Result<(), Id> {{ let g = a(); {line} Ok(()) }}"
        );
        let found = check(Ends).library(file()).file("src/lib.rs", &code).run();
        assert_eq!(found[0].message(), expected, "{line}");
    }
}
