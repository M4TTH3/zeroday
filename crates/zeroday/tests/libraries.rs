//! Tests of a rule can use the library files of the user.

use zeroday::check;
use zeroday::rules::{CommandInjection, OpenRedirect, PathTraversal, RequestForgery, SqlInjection};
use zeroday::sdk::{
    Library, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST, WRITE_FILE, does, safe_for,
};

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
