//! What rules can find.

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

#[test]
fn finds_unwrap() {
    SystemTest::fixture("unwrap").scan().assert_expected();
}

#[test]
fn finds_calls_inside_macros() {
    SystemTest::fixture("macros").scan().assert_expected();
}

#[test]
fn finds_calls_under_any_import_name() {
    let test = SystemTest::fixture("imports").rules("raw-query");
    test.scan().assert_expected();
}

#[test]
fn only_payments_may_use_stripe() {
    let test = SystemTest::fixture("payments").rules("stripe-in-payments");
    test.scan().assert_expected();
}

/// Each rule here asks something that goes further than the name of a function.
#[test]
fn rules_of_a_shop() {
    let test = SystemTest::fixture("shop").rules(
        "delete-needs-check,change-needs-login,delete-needs-where,transaction-needs-an-end,\
         no-await-with-lock,builds-on-windows,no-long-wait,commit-needs-a-note,\
         remove-the-label,look-at-the-voucher",
    );
    test.scan().assert_expected();
}

/// The macro can leave the function in the middle of it.
#[test]
fn a_transaction_and_an_own_macro() {
    let code = r#"
macro_rules! answer {
    ($status:expr) => {
        return $status
    };
}
macro_rules! undo {
    ($tx:expr, $status:expr) => {{
        $tx.rollback().await.ok();
        return $status;
    }};
}

async fn close(pool: PgPool, day: Day) -> Status {
    let Ok(tx) = pool.begin().await else { // expect: transaction-needs-an-end
        answer!(Status::Busy);
    };
    if day.is_empty() {
        answer!(Status::Nothing);
    }
    tx.commit().await.map_or(Status::Busy, |()| Status::Done)
}

// A known false alarm. We do not look for the end inside of a macro.
async fn open(pool: PgPool, day: Day) -> Status {
    let Ok(tx) = pool.begin().await else { // expect: transaction-needs-an-end
        answer!(Status::Busy);
    };
    if day.is_empty() {
        undo!(tx, Status::Nothing);
    }
    tx.commit().await.map_or(Status::Busy, |()| Status::Done)
}
"#;
    let test = SystemTest::new()
        .rules("transaction-needs-an-end")
        .file("src/main.rs", code);
    test.scan().assert_expected();
}

/// The rules in `bench/rules/src/team.rs`.
#[test]
fn rules_of_a_team() {
    let test = SystemTest::fixture("team").rules(
        "ask-before-delete,no-wait-with-lock,keep-async-fast,runs-on-windows,needs-login,\
         only-the-owner,small-pages,explain-the-api",
    );
    test.scan().assert_expected();
}

#[test]
fn layer_rule() {
    let test = SystemTest::fixture("layers").rules("layers");
    let scan = test.scan();
    scan.assert_expected();
    assert_eq!(scan.issues()[0]["why"], "docs/decisions/007-layers.md");
}

#[test]
fn a_decision_about_nothing_is_a_problem() {
    let test = SystemTest::fixture("layers")
        .rules("typo")
        .file("tests/web.rs", "")
        .file(
            "src/bin/tool/main.rs",
            "mod old; pub use old as older; macro_rules! old_log { () => {} }",
        )
        .file("src/bin/tool/old.rs", "pub enum Level { Low }");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0);
    assert_eq!(
        scan.problems(),
        [
            r#". in_files("src/handler") in rule typo matches nothing it could check. Is it a typo?"#,
            r#". in_files("tests") in rule typo matches nothing it could check. Is it a typo?"#,
            r#". layers("crate::bd") in rule typo matches nothing it could check. Is it a typo?"#,
            r#". module_loops("shop::wbe") in rule typo matches nothing it could check. Is it a typo?"#,
            r#". no_use("crate::bd") in rule typo matches nothing it could check. Is it a typo?"#,
            r#". strict_layers("crate::sevrices") in rule typo matches nothing it could check. Is it a typo?"#,
        ]
    );
}

/// A typo would look like good news.
#[test]
fn a_question_about_nothing_is_a_problem() {
    let app = "use axum::{Router, routing::get};
        fn read(id: u8) -> String { String::new() }
        async fn show(id: u8) -> String { read(id) }
        async fn main() { axum::serve(l, Router::new().route(\"/\", get(show))).await; }";
    let test = SystemTest::new()
        .rules("asks-wrong-names")
        .file("src/main.rs", app);
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0);
    assert!(scan.issues().is_empty());
    let mut expected: Vec<String> = [
        "always_calls",
        "always_tries",
        "calls",
        "definitions_of",
        "derives",
        "has_input",
        "has_type",
        "has_type_inside",
        "impls_of",
        "is_allowed_by",
        "is_behind",
        "is_call_to",
        "is_from",
        "is_in",
        "is_named",
        "is_surely_named",
        "macros",
        "reaches",
        "route_to",
        "uses_of",
    ]
    .map(|question| format!("{question}(\"crate::{question}\")"))
    .into();
    expected.push("source(\"crate::compared_with\")".to_owned());
    expected.sort();
    let text = |what| {
        format!(". {what} in rule asks-wrong-names matches nothing it could check. Is it a typo?")
    };
    let expected: Vec<String> = expected.into_iter().map(text).collect();
    assert_eq!(scan.problems(), expected);
}

#[test]
fn recursion_is_reported_once() {
    let test = SystemTest::fixture("recursion").rules("no-recursion");
    test.scan().assert_expected();
}

#[test]
fn recursion_comes_with_its_route() {
    let test = SystemTest::fixture("recursion").rules("no-recursion");
    let issue = &test.scan().issues()[0];
    let route: Vec<_> = issue["route"].as_array().unwrap().iter().collect();
    assert_eq!(route.len(), 2, "{route:?}");
    assert_eq!(route[0]["code"], "check(node)");
    assert_eq!(route[1]["code"], "visit(child)");
    assert_eq!(route[1]["line"], 12);
}

#[test]
fn modules_that_need_each_other() {
    let test = SystemTest::fixture("circles").rules("no-module-loops");
    let scan = test.scan();
    scan.assert_expected();
    assert_eq!(scan.problems(), Vec::<String>::new());
    let route = scan.issues()[0]["route"].clone();
    let steps = route.as_array().unwrap().iter();
    let steps: Vec<_> = steps
        .map(|step| [&step["path"], &step["code"], &step["note"]])
        .collect();
    assert_eq!(
        steps,
        [
            [
                "src/db.rs",
                "crate::web::pages::title",
                "shop::db uses shop::web."
            ],
            ["src/web.rs", "crate::db", "shop::web uses shop::db."],
        ]
    );
}

#[test]
fn a_rule_can_leave_out_folders() {
    let test = SystemTest::new()
        .rules("unwrap-in-src")
        .file("src/lib.rs", ONE_UNWRAP)
        .file("src/gen/api.rs", ONE_UNWRAP)
        .file("other/src/lib.rs", ONE_UNWRAP);
    let scan = test.scan();
    let issues = scan.issues();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0]["path"], "src/lib.rs");
    let typo =
        r#". in_files("scr") in rule unwrap-in-src matches nothing it could check. Is it a typo?"#;
    assert_eq!(scan.problems(), [typo]);
}

#[test]
fn settings_that_leave_nothing_are_a_problem() {
    let test = SystemTest::new()
        .rules("nothing-left,nothing-in-docs,no-drop-in-docs")
        .file("src/lib.rs", ONE_UNWRAP)
        .file("docs/a.md", "DROP");
    let scan = test.scan();
    assert_eq!(scan.ids().len(), 1, "only the rule that looks at text");
    let rules = scan.manifest()["rules"].clone();
    let left_out = |rule: usize| rules[rule]["files_left_out"].clone();
    assert_eq!([left_out(0), left_out(1)], [1, 1], "{rules}");
    assert_eq!(
        scan.problems(),
        [
            r#". in_files("docs") in rule nothing-in-docs matches nothing it could check. Is it a typo?"#,
            ". the settings of rule nothing-left leave out every file it could check",
        ]
    );
}

#[test]
fn too_many_circles_are_a_problem() {
    let mut lib = String::new();
    for number in 0..200 {
        let (one, two) = ((number + 1) % 200, (number + 2) % 200);
        lib += &format!(
            "mod m{number} {{ use crate::m{one}::A; use crate::m{two}::A; pub struct A; }}\n"
        );
    }
    let test = SystemTest::new()
        .rules("no-module-loops")
        .file("src/lib.rs", &lib);
    let scan = test.scan();
    let expected = ". rule no-module-loops found too many routes, so some were dropped";
    assert_eq!(scan.problems(), [expected]);
}

#[test]
fn naming_rule() {
    let test = SystemTest::fixture("names").rules("handler-names");
    test.scan().assert_expected();
}

#[test]
fn check_is_found_through_a_helper() {
    let test = SystemTest::fixture("permission").rules("check-permission");
    test.scan().assert_expected();
}

/// A macro that ends like `matches!` is read like one, but this one can leave before the check.
#[test]
fn an_own_macro_that_leaves_comes_before_the_check() {
    for name in ["need_kind", "need_matches"] {
        let code = format!(
            "macro_rules! {name} {{
    ($value:expr, $wanted:pat) => {{ if !matches!($value, $wanted) {{ return; }} }};
}}
pub fn edit(kind: Option<u8>) {{
    {name}!(kind, Some(_));
    check_permission();
}}
pub fn show(kind: Option<u8>) {{
    check_permission();
    {name}!(kind, Some(_));
}}
"
        );
        let test = SystemTest::new()
            .rules("check-permission")
            .file("src/auth.rs", "pub fn check_permission() {}")
            .file("src/handlers/user.rs", &code);
        let issues = test.scan().issues();
        assert_eq!(issues.len(), 1, "{name} {issues:?}");
        assert_eq!(issues[0]["line"], 4, "{name} {issues:?}");
    }
}

#[test]
fn rule_can_use_the_tree() {
    let test = SystemTest::fixture("orders").rules("approved-orders");
    test.scan().assert_expected();
}

#[test]
fn text_in_another_file() {
    let test = SystemTest::fixture("text").rules("no-drop-table");
    test.scan().assert_expected();
}

#[test]
fn test_code_is_skipped_unless_a_rule_wants_it() {
    let test = SystemTest::fixture("tests").rules("unwrap,unwrap-in-tests");
    let scan = test.scan();
    scan.assert_expected();
    assert_eq!(scan.manifest()["skipped_in_tests"], 5);
}

#[test]
fn two_rules_can_report_the_same_code() {
    let test = SystemTest::new()
        .rules("unwrap,unwrap-in-tests")
        .file("src/lib.rs", ONE_UNWRAP);
    assert_eq!(test.scan().issues().len(), 2);
}

#[test]
fn crashing_rule_fails_the_scan() {
    let test = SystemTest::new()
        .rules("broken,unwrap")
        .file("src/lib.rs", ONE_UNWRAP)
        .file("src/odd_1.rs", "")
        .file("src/odd_2.rs", "");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert_eq!(scan.issue_files().len(), 1, "other rules go on");
    let problems = scan.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    let start = "src/odd_1.rs rule broken crashed 2 times, first here: \
                 I did not expect src/odd_1.rs at ";
    assert!(problems[0].starts_with(start), "{problems:?}");
    assert!(scan.stdout.contains("a rule crashed"), "{}", scan.stdout);
}

#[test]
fn one_rule_cannot_fill_the_disk() {
    let test = SystemTest::new().rules("too-much").file("src/lib.rs", "");
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 1000);
    assert!(
        scan.problems()[0].contains("200 of 1200"),
        "{:?}",
        scan.problems()
    );
}

#[test]
fn a_scan_can_run_only_one_rule() {
    let code = "\
fn f(x: Option<u8>) {
    x.unwrap(); // zeroday: allow(unwrap) fine
    x.unwrap(); // zeroday: allow(unwrap-in-tests) fine
    x.unwrap(); // zeroday: allow(unwarp) fine
}
";
    let test = SystemTest::new()
        .rules("unwrap,unwrap-in-tests,no-recursion")
        .file("src/lib.rs", code);
    let ran = |args: &[&str]| {
        let scan = test.scan_with(args);
        assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
        let manifest = scan.manifest();
        let rules = manifest["rules"].as_array().unwrap().iter();
        let name = |rule: &serde_json::Value| {
            assert!(rule["seconds"].as_f64().unwrap() < 60.0);
            rule["id"].as_str().unwrap().to_owned()
        };
        (
            rules.map(name).collect::<Vec<_>>(),
            scan.issues().len(),
            scan.problems(),
        )
    };
    let typo = "src/lib.rs ignores a rule that does not exist on line 4";
    let (rules, issues, problems) = ran(&[]);
    assert_eq!(rules, ["unwrap", "unwrap-in-tests", "no-recursion"]);
    assert_eq!(issues, 6);
    assert_eq!(problems, [typo]);
    // A comment for a rule that did not run is no problem.
    let (rules, issues, problems) = ran(&["--rule", "no-recursion"]);
    assert_eq!((rules, issues), (vec!["no-recursion".to_owned()], 0));
    assert_eq!(problems, [typo]);
    let (rules, issues, _) = ran(&["--rule", "no-recursion", "--rule", "unwrap"]);
    assert_eq!((rules.len(), issues), (2, 3));

    let scan = test.scan_with(&["--rule", "unwarp"]);
    assert_eq!(scan.exit_code, 2);
    let expected =
        "there is no rule called unwarp. There are unwrap, unwrap-in-tests, no-recursion";
    assert!(scan.stderr.contains(expected), "{}", scan.stderr);
}
