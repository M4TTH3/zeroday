//! Library files of a user, which say what the calls of a library do.

use serde_json::json;

use crate::support::SystemTest;

const RULES: &str = "sql-injection,request-forgery,sends-data,spends-money";

/// A repo with one file, and the fake Jev says that everything is a real bug.
fn case(name: &str) -> SystemTest {
    SystemTest::with_case("libraries", name)
        .rules(RULES)
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
}

/// Every issue as `line rule`.
fn issues(test: &SystemTest, args: &[&str]) -> Vec<String> {
    let issues = test.scan_with(args).issues().into_iter();
    let mut issues: Vec<String> = issues
        .map(|issue| format!("{} {}", issue["line"], issue["rule"].as_str().unwrap()))
        .collect();
    issues.sort();
    issues
}

#[test]
fn library_file_adds_a_sink() {
    let test = case("billing");
    let without = ["17 request-forgery", "17 sends-data", "21 sql-injection"];
    assert_eq!(issues(&test, &[]), without);
    assert!(test.scan().manifest().get("libraries").is_none());

    let test = test.libraries("billing");
    let scan = test.scan();
    scan.assert_expected();
    let expected = json!([{
        "name": "billing",
        "calls": 3,
        "settings": ["billing::clean_url passes_on(0) safe_for(send-data)"],
    }]);
    assert_eq!(scan.manifest()["libraries"], expected);
}

/// What the file says comes before the code of the project, and before what we know.
#[test]
fn yours_wins() {
    let test = case("shop").rules("sql-injection,request-forgery");
    let without = [
        "18 sql-injection",
        "22 sql-injection",
        "27 sql-injection",
        "31 request-forgery",
        "35 request-forgery",
    ];
    assert_eq!(issues(&test, &[]), without);
    test.libraries("shop").scan().assert_expected();
}

/// A text is only safe for the rule about it.
#[test]
fn a_cleaner_counts_for_one_rule() {
    let test =
        case("cleaners").rules("sql-injection,path-traversal,command-injection,request-forgery");
    let test = test.libraries("cleaners");
    let test = test
        .jev_answers("in_shell", 0.98)
        .jev_answers("stays_inside", 0.02);
    test.scan().assert_expected();
}

#[test]
fn strict_ignores_what_you_removed() {
    let test = case("billing").libraries("billing");
    let expected = [
        "13 request-forgery",
        "13 sends-data",
        "17 request-forgery",
        "17 sends-data",
        "21 sql-injection",
        "25 spends-money",
        "5 request-forgery",
        "5 sends-data",
    ];
    assert_eq!(issues(&test, &["--strict"]), expected);
    // It is still listed, because nobody should miss that it is there.
    let libraries = &test.scan_with(&["--strict"]).manifest()["libraries"];
    assert_eq!(libraries[0]["settings"].as_array().unwrap().len(), 1);
}

#[test]
fn two_entries_for_one_call() {
    let test = case("billing").libraries("billing,invoices");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    let expected = "error: the library files billing and invoices both describe \
                    billing::Client::fetch. Write all of it in one place, and connect the parts \
                    with `and`\n";
    assert_eq!(scan.stderr, expected);
    assert!(!test.out().exists());
}

/// Nobody described this one, so the data comes out, and the route says that it is a guess.
#[test]
fn unknown_call_passes_data_on() {
    let test = SystemTest::new()
        .rules("sql-injection")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
        .libraries("billing")
        .file(
            "src/main.rs",
            "use axum::extract::Query;
async fn save(Query(name): Query<String>) {
    let text = billing::shorten(&name);
    sqlx::query(&text);
}
",
        );
    let issues = test.scan().issues();
    assert_eq!(issues.len(), 1);
    let route = issues[0]["route"].to_string();
    assert!(route.contains("billing::shorten"), "{route}");
}

#[test]
fn rule_asks_for_a_concept() {
    // Each of these is in another library, and the rule names none of them.
    let test = case("billing").rules("sends-data").file(
        "src/more.rs",
        "use axum::extract::Query;
async fn a(Query(url): Query<String>) { ureq::get(&url); }
async fn b(Query(url): Query<String>) { attohttpc::get(&url); }
async fn c(Query(url): Query<String>) { std::fs::read(&url); }
",
    );
    let found = issues(&test, &[]);
    assert_eq!(found, ["17 sends-data", "2 sends-data", "3 sends-data"]);
    let found = issues(&test.libraries("billing"), &[]);
    assert_eq!(found, ["2 sends-data", "3 sends-data", "5 sends-data"]);

    // Nothing says what spends money.
    let test = case("billing").rules("spends-money");
    let expected = ". sink(\"calls_that(spend-money)\") in rule spends-money matches nothing it \
                    could check. Is it a typo?";
    assert_eq!(test.scan().problems(), [expected]);
    assert_eq!(issues(&test.libraries("billing"), &[]), ["25 spends-money"]);
}

#[test]
fn a_typo_in_a_library_file_is_a_problem() {
    let test = case("shop").rules("sql-injection").libraries("shop,typo");
    let expected = ". the library file typo describes calls that nothing in the project has. Is it \
                    a typo? billing::Client::fecth, crate::text::cuont";
    assert_eq!(test.scan().problems(), [expected]);
}

/// The other commands know the files too.
#[test]
fn a_fix_can_be_checked_with_a_library_file() {
    let code = |url: &str| {
        format!(
            "use axum::extract::Query;
async fn load(Query(url): Query<String>, client: billing::Client) {{
    client.fetch({url}).await;
    client.refund(1).await;
    billing::clean_url(1);
}}
"
        )
    };
    let test = SystemTest::new()
        .rules("request-forgery")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
        .libraries("billing")
        .file("src/main.rs", &code("&url"));
    test.commit("bug");
    test.write("src/main.rs", &code("\"https://example.com\""));
    test.commit("fix");
    let check = |test: &SystemTest| {
        let mut command = test.zeroday("check-rule");
        let args = ["request-forgery", "--before", "bug", "--after", "fix"];
        test.run(command.args(args).arg(test.repo())).exit_code
    };
    assert_eq!(check(&test), 0);
    assert_eq!(check(&test.libraries("")), 1);
}
