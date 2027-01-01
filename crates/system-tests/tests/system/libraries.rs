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
        "settings": ["billing::clean_url passes_on(0) safe_for(send-request)"],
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

#[test]
fn a_name_that_nothing_can_have_stops_the_scan() {
    let test = case("billing").libraries("billing,dots");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    let expected = "error: in the library file dots, nothing in Rust can have the name \
                    \"billing.Client.fetch\". Write :: and not a dot\n";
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
fn library_file_says_the_type_of_a_result() {
    let test = SystemTest::new()
        .rules("request-forgery,sql-injection")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
        .file(
            "src/main.rs",
            "use axum::extract::Query;
async fn load(Query(url): Query<String>) -> Result<(), shop::Error> {
    shop::connect()?.get(&url).send().await;
}
async fn list(Query(page): Query<String>) {
    sqlx::query(&format!(\"select * from bills limit {}\", shop::page(&page)));
}
",
        );
    assert_eq!(issues(&test, &[]), ["6 sql-injection"]);
    let test = test.libraries("types");
    assert_eq!(issues(&test, &[]), ["3 request-forgery"]);
    // The number hides a bug here, and the client shows one.
    let expected = ["3 request-forgery", "6 sql-injection"];
    assert_eq!(issues(&test, &["--strict"]), expected);
    let settings = json!([
        "shop::connect returns(Result<reqwest::Client, shop::Error>)",
        "shop::page returns(u32)",
    ]);
    assert_eq!(test.scan().manifest()["libraries"][0]["settings"], settings);

    let test = test.libraries("half");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    let expected = "error: `shop::connect` cannot give `Result<reqwest::Client`, because there \
                    should be a `>` at the end\n";
    assert_eq!(scan.stderr, expected);
}

#[test]
fn a_typo_in_a_library_file_is_a_problem() {
    let test = case("shop").rules("sql-injection").libraries("shop,typo");
    let expected = ". the library file typo describes calls that nothing in the project has. Is it \
                    a typo? billing::Client::fecth, crate::text::cuont";
    let harmless = ". the library file typo has harmless types that nothing in the project has. Is \
                    it a typo? billing::Idd";
    assert_eq!(test.scan().problems(), [expected, harmless]);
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

/// What a user says about the result of a call is not about its code, or its other arguments.
#[test]
fn an_entry_hides_nothing_else() {
    let test = case("rows").rules("sql-injection").libraries("rows");
    test.scan().assert_expected();
}

/// What a call does adds results, so it counts where nobody is sure.
#[test]
fn a_danger_counts_if_it_is_possible() {
    let test = case("fetch").rules("request-forgery");
    assert_eq!(issues(&test, &[]), Vec::<String>::new());
    test.libraries("fetch").scan().assert_expected();
}

/// A `String` has a method of a library if the trait of that is imported. A star can bring it too,
/// but nobody knows that, so this is not enough to make something safe.
#[test]
fn a_trait_of_a_library_adds_methods_to_other_types() {
    let test = case("adds").rules("sql-injection");
    let without = issues(&test, &[]);
    assert!(
        !without.contains(&"8 sql-injection".to_owned()),
        "{without:?}"
    );
    test.libraries("adds").scan().assert_expected();
}

/// The whole name counts, also for a type of the project, for `core` and behind an `Arc`.
#[test]
fn each_name_is_only_for_one_thing() {
    let manifest = "[package]\nname = \"my-app\"\n[dependencies]\nacme = \"1\"\naxum = \"1\"\n\
                    billing = \"1\"\npingora = \"1\"\nreqwest = \"1\"\nsqlx = \"1\"\n";
    let test = case("names").file("Cargo.toml", manifest);
    let test = test.rules("sql-injection,request-forgery");
    test.libraries("names").scan().assert_expected();
}

/// In `db.acquire().await.explain("no database")?`, the last call only changes the error. So what
/// comes out still is a connection, and what that makes safe is safe.
#[test]
fn a_call_can_give_the_same_value_again() {
    let test = case("again").rules("sql-injection").libraries("again");
    test.scan().assert_expected();
}

/// Everything else can hide a bug in every rule, so there it has to be sure.
#[test]
fn a_cleaner_counts_if_it_is_sure() {
    let test = case("quotes").rules("sql-injection").libraries("quotes");
    // Everything but the first function.
    let expected = [26, 30, 34, 39, 43, 47, 51];
    assert_eq!(
        issues(&test, &[]),
        expected.map(|line| format!("{line} sql-injection"))
    );
    // The trait of the project has a `quote` too, so this one is never sure.
    let problems = test.scan().problems();
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].ends_with("shop::Buyer::quote may be 2 calls"),
        "{problems:?}"
    );
}

#[test]
fn two_names_for_one_call() {
    let test = case("twice").rules("sql-injection").libraries("twice");
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 1);
    let expected = ". the library file twice says two things about one call that has two names. \
                    Only what both say can hide something. crate::text::quote is also crate::quote";
    assert_eq!(scan.problems(), [expected]);
}

/// Nobody would look for these, because fewer results look like good news.
#[test]
fn an_entry_that_does_nothing_is_a_problem() {
    let test = case("wrong").rules("request-forgery").libraries("wrong");
    let mut problems = test.scan().problems();
    problems.sort();
    let expected = [
        ". the library file wrong describes calls that zeroday never finds for sure, so they may \
         not count. Use the name that the code imports, or write down the type of the value. \
         billing::Client::get may be 1 call, billing::Client::quote may be 2 calls",
        ". the library file wrong describes functions with `method`, so the numbers of their \
         arguments may be wrong. Use `call`. billing::quote",
        ". the library file wrong describes macros without the `!` at the end, so they do not count. \
         billing::sql",
        ". the library file wrong describes methods with `call`, so the numbers of their arguments \
         may be wrong. Use `method`, where 0 is the value before the dot. billing::Client::store",
        ". the library file wrong has numbers of arguments that no call has. The first one is 0, \
         and for a method that is the value before the dot. billing::Client::fetch has no argument \
         2",
    ];
    assert_eq!(problems, expected);
}

/// The project has these calls, but what the file says about them changes nothing.
#[test]
fn what_an_entry_says_for_nothing_is_a_problem() {
    let test = case("nothing").rules("sql-injection").libraries("nothing");
    let mut problems = test.scan().problems();
    problems.sort();
    let expected = [
        ". the library file nothing gives types that neither the code nor a library file knows. Is \
         it a typo? billing::connect gives billing::Poll",
        ". the library file nothing makes something safe for what no call in a library file does, \
         so this does nothing. Is it a typo? billing::quote has safe_for(run-sqll)",
        ". the library file nothing says that the client itself is dangerous. Argument 0 is the \
         value before the dot, and the first one in the brackets is 1. billing::Pool::execute",
        ". the library file nothing says what type your own code gives, where that does not count. \
         zeroday reads it there. crate::open",
        ". the library file nothing takes away dangers that zeroday does not see there, so this \
         does nothing. billing::parse has does_not(run-sql)",
    ];
    assert_eq!(problems, expected);
}

/// In a workspace, each package has its own `crate::text::count`.
#[test]
fn two_packages_can_have_one_name() {
    let main = "use axum::extract::Query;
mod text;
async fn load(Query(name): Query<String>) {
    sqlx::query(&text::count(&name));
}
";
    let package = |name: &str| {
        format!(
            "[package]\nname = \"{name}\"\nedition = \"2024\"\n[dependencies]\naxum = \"1\"\nsqlx = \"1\"\n"
        )
    };
    let gives_it_back = "pub fn count(text: &str) -> String { text.to_owned() }\n";
    let test = |library| {
        SystemTest::new()
            .rules("sql-injection")
            .jev_answers("fixed_list", 0.02)
            .jev_answers("is_fixed", 0.02)
            .libraries(library)
            .file(
                "Cargo.toml",
                "[workspace]\nmembers = [\"first\", \"second\"]\n",
            )
            .file("first/Cargo.toml", &package("first"))
            .file("first/src/main.rs", main)
            .file(
                "first/src/text.rs",
                "pub fn count(text: &str) -> String { clean(text) }\n",
            )
            .file("second/Cargo.toml", &package("second"))
            .file("second/src/main.rs", main)
            .file("second/src/text.rs", gives_it_back)
    };
    let found = |test: &SystemTest| -> Vec<String> {
        let issues = test.scan().issues().into_iter();
        issues
            .map(|issue| issue["path"].as_str().unwrap().to_owned())
            .collect()
    };
    // Nobody knows which of the two the file means.
    let both = test("shop");
    assert_eq!(found(&both), ["first/src/main.rs", "second/src/main.rs"]);
    let problems = both.scan().problems();
    let expected = ". the library file shop describes names that several packages have, so they do \
                    not count. Write the name of the package and not `crate`. crate::text::count";
    assert!(
        problems.iter().any(|problem| problem == expected),
        "{problems:?}"
    );
    let only_first = test("first");
    assert_eq!(found(&only_first), ["second/src/main.rs"]);
    assert_eq!(only_first.scan().problems(), Vec::<String>::new());
}

/// A rule can have one of your own functions as its sink. Then only you know what it does.
#[test]
fn a_rule_with_your_own_sink_knows_what_is_safe_there() {
    let test = case("cleaners").rules("own-sink");
    assert_eq!(issues(&test, &[]), ["72 own-sink", "76 own-sink"]);
    let found = issues(&test.libraries("cleaners"), &[]);
    // It also finds everything else that runs SQL.
    assert!(found.contains(&"72 own-sink".to_owned()), "{found:?}");
    assert!(found.contains(&"24 own-sink".to_owned()), "{found:?}");
    for safe in ["8 own-sink", "76 own-sink"] {
        assert!(!found.contains(&safe.to_owned()), "{found:?}");
    }
}

/// The earlier commit gets the same library files. Otherwise everything that they find is new.
#[test]
fn an_old_commit_knows_the_library_files() {
    let test = case("billing")
        .rules("request-forgery")
        .libraries("billing");
    test.commit("before");
    let more = "use axum::extract::Query;
async fn more(Query(url): Query<String>, client: billing::Client) { client.fetch(&url); }
";
    test.write("src/more.rs", more);
    test.commit("after");
    let scan = test.scan_with(&["--new-since", "before"]);
    let issues = scan.issues().into_iter();
    let new: Vec<(String, bool)> = issues
        .map(|issue| {
            let is_new = issue["new"].as_bool().unwrap();
            (issue["path"].as_str().unwrap().to_owned(), is_new)
        })
        .collect();
    let expected = [
        ("src/lib.rs".to_owned(), false),
        ("src/more.rs".to_owned(), true),
    ];
    assert_eq!(new, expected);
}

/// `--strict` also brings back what somebody took away from a rule.
#[test]
fn strict_brings_back_what_a_rule_looked_for() {
    let test = case("billing").rules("sends-nothing").libraries("billing");
    assert_eq!(issues(&test, &[]), ["21 sends-nothing"]);
    let strict = issues(&test, &["--strict"]);
    let expected = [13, 17, 21, 5].map(|line| format!("{line} sends-nothing"));
    assert_eq!(strict, expected);
    let settings = test.scan().manifest()["rules"].to_string();
    let expected = "with_taint removes sink calls_that(send-request)";
    assert!(settings.contains(expected), "{settings}");
}

/// An example of a rule can need the files too.
#[test]
fn questions_are_checked_with_the_library_files() {
    let test = SystemTest::new()
        .rules("library-example")
        .jev_answers("fine", 0.02);
    let check = |test: &SystemTest| test.run(&mut test.zeroday("check-questions")).exit_code;
    assert_eq!(check(&test), 1);
    assert_eq!(check(&test.libraries("billing")), 0);
}

/// `inner` shows what a scan does, and that depends on the files.
#[test]
fn inner_shows_what_a_library_file_says() {
    let text = |test: &SystemTest| {
        let mut command = test.zeroday("inner");
        let args = ["--at", "src/lib.rs:9"];
        let result = test.run(command.arg(test.repo()).args(args));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        result.stdout
    };
    let test = case("rows").rules("sql-injection");
    assert!(!text(&test).contains(" only ["));
    assert!(text(&test.libraries("rows")).contains(" only [] safe false"));
}

/// zeroday runs no macro, so only the library file can say that this one leaves the function.
#[test]
fn macro_with_a_meaning() {
    let test = SystemTest::new()
        .rules("sql-injection")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
        .file(
            "src/main.rs",
            "use axum::extract::Query;
use billing::check;
async fn load(Query(name): Query<String>) -> Result<(), String> {
    check!(name == \"bills\", \"there is no {name}\");
    sqlx::query(&format!(\"select * from {name}\"));
}
async fn other(Query(name): Query<String>) -> Result<(), String> {
    check!(name != \"bills\", \"there is no {name}\");
    sqlx::query(&format!(\"select * from {name}\"));
}
async fn same(Query(name): Query<String>) -> Result<(), String> {
    billing::same!(name, \"bills\");
    sqlx::query(&format!(\"select * from {name}\"));
}
async fn passes_on(Query(name): Query<Option<String>>) -> Option<()> {
    let name = billing::get!(name);
    sqlx::query(&format!(\"select * from {name}\"));
}
async fn gives_back(Query(name): Query<String>) {
    sqlx::query(&table(name));
}
fn table(name: String) -> String {
    billing::give!(name);
    String::new()
}
async fn in_a_closure(Query(name): Query<String>) {
    let table = |name: String| { billing::give!(name); String::new() };
    sqlx::query(&table(name));
}
",
        );
    let without = ["13", "17", "5", "9"].map(|line| format!("{line} sql-injection"));
    assert_eq!(issues(&test, &[]), without);
    let test = test.libraries("checks");
    let with = ["17", "20", "28", "9"].map(|line| format!("{line} sql-injection"));
    assert_eq!(issues(&test, &[]), with);
    assert_eq!(test.scan().problems(), [""; 0]);
    // It can hide something, so it is listed, and a strict scan does without it.
    let settings = json!([
        "billing::check!($ok, $message..) macro_means(if !$ok { return Err($message); })",
        "billing::same!($left, $right) macro_means(if $left != $right { return Err(()); })",
        "billing::get!($x) macro_means(match $x { Some(value) => value, None => return None })",
        "billing::give!($x) macro_means(return $x)",
    ]);
    let library = test.scan().manifest()["libraries"][0].clone();
    assert_eq!(library["settings"], settings);
    assert_eq!(library["calls"], 4);
    assert_eq!(issues(&test, &["--strict"]), without);
}

/// A repo where each of two macros ends the function before something happens.
fn checks() -> SystemTest {
    SystemTest::new()
        .rules("sql-injection")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("is_fixed", 0.02)
        .file(
            "src/main.rs",
            "use axum::extract::Query;
async fn load(Query(name): Query<String>) -> Result<(), String> {
    billing::check!(name == \"bills\", \"there is no {name}\");
    sqlx::query(&format!(\"select * from {name}\"));
}
async fn other(Query(name): Query<String>) -> anyhow::Result<()> {
    anyhow::ensure!(name == \"bills\", \"there is no {name}\");
    sqlx::query(&format!(\"select * from {name}\"));
}
",
        )
}

#[test]
fn a_meaning_that_nobody_can_read_stops_the_scan() {
    let test = checks().libraries("loops");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    let expected = "error: in the library file loops, `billing::each!($x)` cannot mean `for one in \
                    $x { return one; }`, because zeroday cannot use `for one in $x { return one; }` \
                    there. The code can only have the inputs, `if`, `else`, `match`, `return`, \
                    `panic!`, `==`, `!=`, `!`, `Ok`, `Err`, `Some`, `None`, blocks and names such \
                    as `Poll::Pending`. For any error, write `Err($message)`\n";
    assert_eq!(scan.stderr, expected);
    assert!(!test.out().exists());
}

#[test]
fn two_entries_for_one_macro() {
    let error = |libraries| {
        let test = checks().libraries(libraries);
        let scan = test.scan();
        assert_eq!(scan.exit_code, 2);
        scan.stderr.clone()
    };
    let expected = |one, other| {
        format!(
            "error: the library files {one} and {other} both describe billing::check!. Only one of \
             them can count, so remove the other\n"
        )
    };
    let twice = error("checks,check_again");
    assert_eq!(twice, expected("checks", "check_again"));
    let as_a_call = error("checks,check_call");
    assert_eq!(as_a_call, expected("checks", "check_call"));
}

#[test]
fn a_meaning_that_fits_nothing_is_a_problem() {
    let test = checks().libraries("no_macro");
    assert_eq!(issues(&test, &[]), ["4 sql-injection"]);
    let expected = [
        ". the library file no_macro describes calls that nothing in the project has. Is it a typo? \
         billing::chek!",
        ". the library file no_macro describes macros with another number of inputs than the code \
         has, so there it does not count. Write `..` after the last input if there can be several. \
         billing::check! in 1 place",
    ];
    assert_eq!(test.scan().problems(), expected);
}

#[test]
fn your_meaning_of_a_macro_wins() {
    let test = checks();
    assert_eq!(issues(&test, &[]), ["4 sql-injection"]);
    let test = test.libraries("other_ensure");
    let both = ["4 sql-injection", "8 sql-injection"];
    assert_eq!(issues(&test, &[]), both);
    assert_eq!(issues(&test, &["--strict"]), ["4 sql-injection"]);
}

#[test]
fn two_meanings_of_one_macro_hide_nothing() {
    let test = SystemTest::new()
        .rules("sql-injection")
        .jev_answers("fixed_list", 0.02)
        .file(
            "Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"1.0.0\"\n",
        )
        .file(
            "src/lib.rs",
            "use axum::extract::Query;
#[macro_export]
macro_rules! check { ($ok:expr) => { do_check($ok) } }
async fn load(Query(name): Query<String>) -> Result<(), ()> {
    check!(name == \"bills\");
    sqlx::query(&format!(\"select * from {name}\"));
    Ok(())
}
",
        );
    let test = test.libraries("opposites");
    assert_eq!(issues(&test, &[]), ["6 sql-injection"]);
    let expected = ". the library file opposites says two things about one call that has two names. \
                    Only what both say can hide something. crate::check! is also shop::check!";
    assert_eq!(test.scan().problems(), [expected]);
}

/// Somebody can build the program without such a check.
#[test]
fn a_check_that_not_every_build_has_hides_nothing() {
    let test = checks().libraries("debug_check");
    assert_eq!(issues(&test, &[]), ["4 sql-injection"]);
    // zeroday does not read a `#[cfg(..)]` in there, so it has to say so.
    let test = checks().libraries("cfg_check");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2, "{}", scan.stderr);
    assert!(scan.stderr.contains("billing::check!"), "{}", scan.stderr);
}

/// This hides everything after it, so somebody has to be able to see that.
#[test]
fn a_meaning_that_always_leaves_is_listed() {
    let test = SystemTest::new().rules("sql-injection").file(
        "src/main.rs",
        "use axum::extract::Query;
async fn load(Query(name): Query<String>) {
    billing::stop!();
    sqlx::query(&format!(\"select * from {name}\"));
}
",
    );
    assert_eq!(issues(&test, &[]), ["4 sql-injection"]);
    let test = test.libraries("stops");
    assert_eq!(issues(&test, &[]), [""; 0]);
    let library = test.scan().manifest()["libraries"][0].clone();
    let settings = json!(["billing::stop!() macro_means(return)"]);
    assert_eq!(library["settings"], settings);
    assert_eq!(issues(&test, &["--strict"]), ["4 sql-injection"]);
}

/// The macro leaves with a yes if the check said no.
#[test]
fn a_macro_in_a_helper_can_say_yes_without_the_check() {
    let test = SystemTest::new()
        .rules("delete-needs-check")
        .file(
            "src/db.rs",
            "pub struct Shop; impl Shop { pub fn delete_order(&self, id: u64) {} }",
        )
        .file(
            "src/auth.rs",
            "pub fn may_change(id: u64) -> bool { id == 3 }",
        )
        .file(
            "src/lib.rs",
            "mod auth;
mod db;
fn is_fine(id: u64) -> bool {
    billing::same!(auth::may_change(id), true);
    auth::may_change(id)
}
pub fn remove(shop: db::Shop, id: u64) {
    if !is_fine(id) {
        return;
    }
    shop.delete_order(id);
}
",
        );
    let test = test.libraries("yes_if_other");
    assert_eq!(issues(&test, &[]), ["11 delete-needs-check"]);
}

/// In the rule of such a macro, all inputs are one `$($input)*`.
#[test]
fn a_macro_with_a_meaning_in_your_own_macro() {
    let test = SystemTest::new().rules("sql-injection").file(
        "src/main.rs",
        "macro_rules! both { ($($input:tt)*) => { billing::same!($($input)*) }; }
fn load(name: &str) -> Result<(), ()> {
    both!(name, \"bills\");
    Ok(())
}
",
    );
    assert_eq!(test.libraries("same").scan().problems(), [""; 0]);
}

/// Your entry counts before ours, also if it is a `call`.
#[test]
fn your_call_for_a_macro_that_we_know_wins() {
    let test = checks();
    assert_eq!(issues(&test, &[]), ["4 sql-injection"]);
    let test = test.libraries("plain_ensure");
    let both = ["4 sql-injection", "8 sql-injection"];
    assert_eq!(issues(&test, &[]), both);
    assert_eq!(issues(&test, &["--strict"]), ["4 sql-injection"]);
}

/// A macro of the project can have a meaning too. One with the same name in a library is another
/// one, also after a `use`.
#[test]
fn a_meaning_for_a_macro_of_your_own() {
    let code = |start: &str| {
        format!(
            "{start}
async fn load(axum::extract::Query(name): axum::extract::Query<String>) -> Result<(), ()> {{
    must!(name == \"bills\");
    sqlx::query(&format!(\"select * from {{name}}\"));
}}
"
        )
    };
    let found = |start, library| {
        let test = SystemTest::new()
            .rules("sql-injection")
            .jev_answers("fixed_list", 0.02)
            .jev_answers("is_fixed", 0.02)
            .file("src/main.rs", &code(start))
            .libraries(library);
        issues(&test, &[])
    };
    let own = "macro_rules! must { ($ok:expr) => { some::thing!($ok) }; }";
    assert_eq!(found(own, ""), ["4 sql-injection"]);
    assert_eq!(found(own, "own_macro"), [""; 0]);
    assert_eq!(
        found("use billing::must;", "own_macro"),
        ["4 sql-injection"]
    );
}

/// A `tokio::select!` is the one of tokio, whatever the project has with the same name.
#[test]
fn a_select_of_your_own_changes_no_other() {
    let test = SystemTest::new()
        .rules("no-await-with-lock")
        .file(
            "src/pick.rs",
            "macro_rules! select { ($one:expr) => { $one }; }",
        )
        .file(
            "src/lib.rs",
            "mod pick;
pub async fn wait(count: std::sync::Mutex<u8>) -> u8 {
    let held = count.lock().unwrap();
    tokio::select! { one = first() => one, other = second() => other }
}
",
        );
    assert_eq!(issues(&test, &[]), ["3 no-await-with-lock"]);
}
