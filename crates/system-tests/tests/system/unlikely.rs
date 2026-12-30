//! Issues with a route that is probably wrong. They stay in the results, but nobody has to
//! look at them.

use std::fs;

use serde_json::{Value, json};

use crate::support::{SystemTest, read_folder};

/// The text goes through four functions, and `is_safe` may decide if that is fine.
const HANDLER: &str = "use axum::extract::Query;
fn page(Query(p): Query<P>) { search(&p.name); }
fn search(name: &str) { let name = name.trim(); find(name); }
fn find(name: &str) { let name = name.to_lowercase(); if is_safe(&name) { run(&name); } }
fn run(name: &str) { sqlx::query(&format!(\"SELECT {name}\")); }
fn is_safe(name: &str) -> bool { name.len() == 2 }";

fn handler(rule: &'static str) -> SystemTest {
    SystemTest::new()
        .rules(rule)
        .file("src/lib.rs", HANDLER)
        .jev_answers("fixed_list", 0.02)
}

/// What the model says about the route.
fn says(test: SystemTest, own: f64, other: f64) -> SystemTest {
    test.jev_answers("route_own", own)
        .jev_answers("route_other", other)
}

fn status(test: &SystemTest) -> Value {
    test.scan().issues()[0]["status"].clone()
}

#[test]
fn a_wrong_route_is_unlikely() {
    let test = says(handler("sql-list"), 0.7, 0.9);
    let scan = test.scan_with(&["--fail-on", "needs_review"]);
    assert_eq!(scan.exit_code, 0, "{}", scan.stdout);
    assert!(scan.stdout.contains("  1 unlikely\n"), "{}", scan.stdout);
    assert_eq!(scan.manifest()["counts"]["unlikely"], 1);
    let issue = &scan.issues()[0];
    assert_eq!(issue["status"], "unlikely");
    assert_eq!(issue["wrong_route"], 0.7);
    assert_eq!(issue["answers"], json!({ "fixed_list": 0.02 }));
    let sarif = fs::read_to_string(test.out().join("zeroday.sarif")).unwrap();
    assert!(!sarif.contains("sql-list"), "{sarif}");
}

#[test]
fn both_answers_have_to_agree() {
    for (own, other) in [(0.69, 0.99), (0.99, 0.69), (0.0, 1.0)] {
        assert_eq!(status(&says(handler("sql-list"), own, other)), "open");
    }
}

/// The answers are about the route, so the code of a helper says nothing new.
#[test]
fn a_route_is_asked_about_once() {
    let names = |test: &SystemTest| -> Vec<bool> {
        let requests = test.jev_requests().into_iter();
        requests
            .map(|request| request["questions"].get("route_own").is_some())
            .collect()
    };
    let test = says(handler("sql-list"), 0.1, 0.1).jev_answers("is_safe", 0.9);
    let test = test.jev_answers("fixed_list", 0.5);
    assert_eq!(status(&test), "needs_review");
    assert_eq!(names(&test), [true, false]);
    let test = says(handler("sql-list"), 0.9, 0.9).jev_answers("is_safe", 0.9);
    assert_eq!(status(&test), "unlikely");
    assert_eq!(names(&test), [true], "no more questions are needed");
}

/// Calls are sure. Only data can take another way than we think. What makes calls safe is
/// often at the start, so the model sees all of them.
#[test]
fn only_routes_of_data_can_be_wrong() {
    let code = "fn start() { if ready() { a(); } } fn a() { b(); } fn b() { c(); }
        fn c() { d(); } fn d() { boom(); } fn boom() {} fn ready() -> bool { true }";
    let test = SystemTest::new()
        .rules("reaches-boom")
        .file("src/lib.rs", code)
        .jev_answers("fine", 0.02);
    assert_eq!(status(&test), "open");
    let request = &test.jev_requests()[0];
    assert!(request["questions"].get("route_own").is_none());
    let function = request["state"]["function"].as_str().unwrap();
    assert!(function.starts_with("fn start("), "{function}");
    let steps = request["state"]["steps"].as_str().unwrap();
    assert_eq!(steps.lines().count(), 5, "{steps}");
}

/// A step can be in a function that `function` does not show.
#[test]
fn secrets_are_hidden_in_the_steps() {
    const SECRET: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";
    let code = HANDLER.replace("search(&p.name)", &format!("search(&p.name, \"{SECRET}\")"));
    let test = handler("sql-list");
    test.write("src/lib.rs", &code);
    test.scan();
    assert!(test.jev_requests()[0].to_string().contains("<hidden, "));
    for sent in test.jev_requests() {
        assert!(!sent.to_string().contains(SECRET), "{sent}");
    }
    for (path, text) in read_folder(&test.out()) {
        assert!(!text.contains(SECRET), "{}", path.display());
    }
}

#[test]
fn jev_sees_all_steps_and_the_last_functions() {
    let test = handler("sql-list");
    test.scan();
    let request = &test.jev_requests()[0];
    let steps = request["state"]["steps"].as_str().unwrap();
    let steps: Vec<&str> = steps.lines().collect();
    assert_eq!(steps[0], "1. in page: Query(p): Query<P>", "{steps:#?}");
    assert_eq!(steps[1], "2. in page: search(&p.name)", "{steps:#?}");
    let last = steps.last().unwrap();
    assert!(last.contains(" in run: sqlx::query("), "{steps:#?}");
    let function = request["state"]["function"].as_str().unwrap();
    assert!(!function.contains("fn page("), "{function}");
    assert!(function.starts_with("fn search("), "{function}");
    assert!(function.contains("fn find("), "{function}");
    assert!(function.contains(">>>sqlx::query("), "{function}");
    let question = request["questions"]["fixed_list"].to_string();
    assert!(question.contains("the last functions"), "{question}");
    assert!(question.contains("`steps` has every step"), "{question}");
}

#[test]
fn an_issue_has_what_the_model_saw() {
    let test = handler("sql-list");
    let issue = &test.scan().issues()[0];
    let evidence = &issue["evidence"];
    let question = evidence["questions"]["fixed_list"].as_str().unwrap();
    assert!(question.starts_with("Is every value"), "{question}");
    let request = &test.jev_requests()[0];
    for (name, lines) in evidence["code"].as_object().unwrap() {
        let lines = lines.as_array().unwrap().iter();
        let lines: Vec<&str> = lines.map(|line| line.as_str().unwrap()).collect();
        let sent = request["state"][name].as_str().unwrap();
        assert_eq!(lines.join("\n"), sent.trim_end(), "{name}");
    }
    let scan = test.scan_with(&["--no-triage"]);
    assert!(scan.issues()[0].get("evidence").is_none());
}

/// Programs read these files, so a change in the format should not happen by accident.
#[test]
fn format_of_an_issue_with_a_route() {
    let test = says(handler("sql-list"), 0.9, 0.8);
    test.scan().assert_snapshot("issue_with_a_route");
}

/// `let a1 = a0;` and so on, with one step on each line.
fn lines(count: usize) -> String {
    let line = |n| format!("let a{n} = a{};\n", n - 1);
    (1..=count).map(line).collect()
}

/// A handler with that code. The request is in `a0` and `b`.
fn handler_with(body: &str) -> SystemTest {
    let code = format!(
        "use axum::extract::Query;
        fn f(Query(a0): Query<P>, Query(b): Query<P>) {{\n{body} }}"
    );
    SystemTest::new()
        .file("src/lib.rs", &code)
        .jev_answers("fixed_list", 0.02)
}

/// A route with 100 steps.
fn long_way() -> SystemTest {
    handler_with(&(lines(98) + "sqlx::query(&a98);"))
}

#[test]
fn a_very_long_route_is_unlikely() {
    let test = long_way().rules("sql-list");
    for args in [&[][..], &["--no-triage"]] {
        let issue = &test.scan_with(args).issues()[0];
        assert_eq!(issue["status"], "unlikely");
        assert_eq!(issue["route"].as_array().unwrap().len(), 50);
        let route = issue["route"].to_string();
        assert!(
            route.contains("Some steps before this one are left out."),
            "{route}"
        );
    }
    assert!(test.jev_requests().is_empty());
}

#[test]
fn a_long_route_is_unlikely_for_a_rule_without_a_question() {
    let issue = &long_way().rules("sql-normal").scan().issues()[0];
    assert_eq!(issue["status"], "unlikely");
}

#[test]
fn a_route_can_have_50_steps() {
    // The parameter and the query are steps too.
    for (count, expected) in [(48, "open"), (49, "unlikely")] {
        let test = handler_with(&format!("{}sqlx::query(&a{count});", lines(count)));
        assert_eq!(status(&test.rules("sql-list")), expected, "{count} lines");
    }
}

/// The order in the code must not decide if somebody looks at it.
#[test]
fn a_short_way_is_not_hidden_behind_a_long_one() {
    let long = lines(60);
    for end in [
        "sqlx::query(&format!(\"{} {}\", a60, b.sort));",
        "sqlx::query(&format!(\"{} {}\", b.sort, a60));",
        "let q = if b.x { a60 } else { b.sort }; sqlx::query(&q);",
        "let q = if b.x { b.sort } else { a60 }; sqlx::query(&q);",
        "let mut q = String::new(); q.push_str(&a60); q.push_str(&b.sort); sqlx::query(&q);",
        "let q = join(&a60, &b.sort); sqlx::query(&q);",
        "if b.x { run(&a60); } else { run(&b.sort); }",
    ] {
        let test = handler_with(&format!("{long}{end}")).rules("sql-list");
        let helpers = "pub fn join(a: &str, b: &str) -> String { format!(\"{a}{b}\") }
            pub fn run(sql: &str) { sqlx::query(sql); }";
        test.write("src/helpers.rs", helpers);
        let code = std::fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
        test.write(
            "src/lib.rs",
            &format!("mod helpers; use helpers::*;\n{code}"),
        );
        let scan = test.scan();
        let shown = |issue: &&Value| issue["status"] == "open";
        assert!(scan.issues().iter().any(|i| shown(&i)), "{end}");
    }
}

/// Both ways are easy to read, and the first one has the mistake. This is the bug in lemmy.
#[test]
fn the_shortest_way_is_not_always_the_best() {
    let body = "sqlx::query(&address(&b.kind, &b.name));
        fn address(kind: &str, name: &str) -> String {
            if kind.is_empty() { return format!(\"original/{name}\"); }
            let kind = kind.trim();
            let address = format!(\"process.{kind}/{name}\");
            address
        }";
    let issue = &handler_with(body).rules("sql-list").scan().issues()[0];
    assert!(issue["route"].to_string().contains("process."), "{issue:#}");
}

/// `q.sort` is short, but the query only has `q.name`. A mix of both would be wrong.
#[test]
fn a_short_way_to_one_part_says_nothing_about_the_others() {
    let body = lines(12) + "let mut q = a12;\nq.sort = b.sort;\nsqlx::query(&q.name);";
    let issues = handler_with(&body).rules("sql-list").scan().issues();
    let from = |name: &str| {
        let has = |issue: &&Value| issue["route"][0].to_string().contains(name);
        issues.iter().filter(has).count()
    };
    assert_eq!((from("a0"), from("(b)")), (1, 0), "{issues:#?}");

    // The caller only gives data to `name`.
    let code = format!(
        "fn page(Query(p): axum::extract::Query<P>) {{
            save(P {{ name: p.name, sort: \"id\".to_owned() }});
        }}
        fn save(a0: P) {{
            {}let mut q = String::new();
            if a0.x {{ q.push_str(&text(a12)); }} else {{ q.push_str(&a0.sort); }}
            sqlx::query(&q);
        }}
        fn text(p: P) -> String {{ format!(\"{{p:?}}\") }}",
        lines(12)
    );
    let test = SystemTest::new()
        .rules("sql-list")
        .file("src/lib.rs", &code)
        .jev_answers("fixed_list", 0.02);
    let route = test.scan().issues()[0]["route"].to_string();
    assert!(route.contains("text(a12)"), "{route}");
}

/// The model never saw `other`, so it cannot dismiss this.
#[test]
fn a_better_way_does_not_hide_that_there_are_others() {
    let end = "let mut q = String::new();
        q.push_str(&a14);
        q.push_str(&other(&b.name));
        q.push_str(&b.sort);
        sqlx::query(&q);";
    let test = handler_with(&(lines(14) + end)).rules("sql-list");
    let code = std::fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    let other = format!(
        "fn other(a0: &str) -> String {{\n{}a18.to_owned() }}",
        lines(18)
    );
    test.write("src/lib.rs", &format!("{code}\n{other}"));
    let test = test.jev_answers("fixed_list", 0.95);
    let scan = test.scan();
    let statuses: Vec<_> = scan.issues().iter().map(|i| i["status"].clone()).collect();
    assert!(!statuses.contains(&"dismissed".into()), "{statuses:?}");
}

/// Each function calls the next one twice, so nobody can count the steps.
#[test]
fn an_endless_way_does_not_win() {
    let mut code: String = (0..70)
        .map(|n| format!("fn w{n}(s: &str) -> String {{ w{0}(&w{0}(s)) }}\n", n + 1))
        .collect();
    code += "fn w70(s: &str) -> String { s.trim().to_owned() }";
    let body = lines(12) + "let q = if b.x { a12 } else { w0(&b.sort) };\nsqlx::query(&q);";
    let test = handler_with(&body).rules("sql-list");
    let handler = std::fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    test.write("src/lib.rs", &format!("{handler}\n{code}"));
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    let issues = scan.issues();
    assert!(issues.iter().any(|i| i["status"] == "open"), "{issues:#?}");
}

/// Nobody can tell which of its routes is right, but the short one is worth a look.
#[test]
fn one_short_route_is_enough() {
    let both = lines(98) + "sqlx::query(&format!(\"{} {}\", a98, b));";
    let issue = &handler_with(&both).rules("once-per-place").scan().issues()[0];
    assert_ne!(issue["status"], "unlikely", "{issue:#}");
    let issue = &long_way().rules("once-per-place").scan().issues()[0];
    assert_eq!(issue["status"], "unlikely");
}

/// All of these are on one line, so the route we show is short. Nobody knows what else is on
/// the way, and it may not be unlikely.
#[test]
fn a_short_route_with_a_gap_is_not_unlikely() {
    let mut code: String = (0..6)
        .map(|n| format!("fn w{n}(s: &str) -> String {{ w{0}(&w{0}(s)) }}\n", n + 1))
        .collect();
    code += "fn w6(s: &str) -> String { s.trim().to_owned() }
        fn f(Query(p): axum::extract::Query<P>) { sqlx::query(&w0(&p.name)); }";
    let test = SystemTest::new()
        .rules("sql-list")
        .file("src/lib.rs", &code)
        .jev_answers("fixed_list", 0.95);
    let issue = &test.scan().issues()[0];
    assert!(issue["route"].to_string().contains("left out"), "{issue:#}");
    assert_eq!(issue["status"], "untriaged");
    assert!(test.jev_requests().is_empty());
}

/// Settings of a rule must not hide a bug from a strict scan.
#[test]
fn a_strict_scan_ignores_a_low_limit() {
    let test = handler("sql-list-two-steps");
    assert_eq!(status(&test), "unlikely");
    let scan = test.scan_with(&["--strict"]);
    assert_eq!(scan.issues()[0]["status"], "open");
}

#[test]
fn all_limits_can_be_changed() {
    let test = long_way().rules("sql-list-adjusted");
    let scan = test.scan();
    let issue = &scan.issues()[0];
    assert_eq!(issue["status"], "open");
    assert_eq!(issue["route"].as_array().unwrap().len(), 100);
    let rule = &scan.manifest()["rules"][0];
    let limit = |name: &str| rule[name].as_f64().unwrap();
    assert_eq!(limit("max_steps"), 120.0);
    assert_eq!(limit("max_functions"), 1.0);
    assert_eq!(limit("max_characters"), 48_000.0);
    assert_eq!(limit("unlikely_at"), 0.9);

    let test = handler("sql-list-adjusted");
    test.scan();
    let function = test.jev_requests()[0]["state"]["function"].take();
    assert!(function.as_str().unwrap().starts_with("fn run("));
    let less_sure = says(handler("sql-list-adjusted"), 0.89, 0.99);
    assert_eq!(status(&less_sure), "open");
}

/// The handler has the check, and calls everything else.
#[test]
fn the_function_that_was_last_on_the_way_is_shown() {
    let code = "fn page(Query(p): axum::extract::Query<P>) {
            let name = lower(&short(&trim(&p.name)));
            if is_safe(&name) { run(&name); }
        }
        fn trim(s: &str) -> String { s.trim().to_owned() }
        fn short(s: &str) -> String { s.replace(' ', \"\") }
        fn lower(s: &str) -> String { s.to_lowercase() }
        fn run(sql: &str) { sqlx::query(sql); }
        fn is_safe(name: &str) -> bool { name.len() == 2 }";
    let test = handler("sql-list");
    test.write("src/lib.rs", code);
    test.scan();
    let function = test.jev_requests()[0]["state"]["function"].take();
    let function = function.as_str().unwrap();
    let shown = ["fn lower(", "fn page(", "fn run("].map(|name| function.find(name));
    assert!(shown.is_sorted() && shown[0] == Some(0), "{function}");
}

/// The text can be a few letters in thousands of spaces.
#[test]
fn a_step_with_a_lot_of_code_is_cut_short() {
    let long = format!("search({}&p.name{})", "{".repeat(90), "}".repeat(90));
    let many = format!("search(&p.name, [{}])", "call(1), ".repeat(5_000));
    for code in [long, many] {
        let test = handler("sql-list");
        test.write("src/lib.rs", &HANDLER.replace("search(&p.name)", &code));
        test.scan();
        let steps = test.jev_requests()[0]["state"]["steps"].take();
        let steps: Vec<&str> = steps.as_str().unwrap().lines().collect();
        assert!(steps[1].starts_with("2. in page: search("), "{steps:#?}");
        assert!(
            steps[1].ends_with("..") && steps[1].len() < 200,
            "{steps:#?}"
        );
    }
}

/// Fewer functions are better than no answer.
#[test]
fn functions_that_do_not_fit_are_left_out() {
    let long = format!("if is_safe(&name) {{ {} ", "work(1); ".repeat(800));
    let code = HANDLER.replace("if is_safe(&name) {", &long);
    let test = handler("sql-list-short");
    test.write("src/lib.rs", &code);
    assert_eq!(status(&test), "open");
    let function = test.jev_requests()[0]["state"]["function"].take();
    assert!(function.as_str().unwrap().starts_with("fn run("));
}

#[test]
fn an_odd_limit_is_refused() {
    let test = handler("too-many-steps");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    let expected = "the limits of too-many-steps are not allowed, because max_steps has to be";
    assert!(scan.stderr.contains(expected), "{}", scan.stderr);
}

/// The step that was wrong is right after the change.
#[test]
fn an_issue_that_was_unlikely_before_is_new() {
    let test = says(handler("sql-list"), 0.9, 0.9);
    test.commit("before");
    let since = ["--new-since", "before", "--fail-on", "open"];
    assert_eq!(test.scan_with(&since).exit_code, 0);

    let test = test
        .jev_answers_code("route_own", "trim_start", 0.1)
        .file("src/lib.rs", &HANDLER.replace("trim()", "trim_start()"));
    let scan = test.scan_with(&since);
    let issue = &scan.issues()[0];
    assert_eq!(
        (&issue["status"], &issue["new"]),
        (&"open".into(), &true.into())
    );
    assert_eq!(scan.exit_code, 1);
}

/// Nobody would look at it, so the question hides it.
#[test]
fn an_example_of_a_bug_must_not_be_unlikely() {
    for (sure, exit_code) in [(0.1, 0), (0.9, 1)] {
        let test = says(handler("sql-list"), sure, sure);
        let result = test.run(&mut test.zeroday("check-questions"));
        assert_eq!(result.exit_code, exit_code, "{}", result.stdout);
        let note = "hidden bug, the route looks wrong, answer 0.90: example 1";
        assert_eq!(result.stdout.contains(note), exit_code == 1);
    }
}
