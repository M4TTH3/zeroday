//! Rules that follow data. Each test scans one file of `tests/fixtures/taint`.

use std::fs;

use serde_json::Value;

use crate::support::{Scan, SystemTest};

const BUILT_IN: &str =
    "sql-injection,path-traversal,command-injection,request-forgery,archive-path";

/// A repo with one file. The fake Jev says that everything is a real bug.
fn case(name: &str, rules: &'static str) -> SystemTest {
    SystemTest::with_case("taint", name)
        .rules(rules)
        .jev_answers("fixed_list", 0.02)
        .jev_answers("stays_inside", 0.02)
        .jev_answers("in_shell", 0.98)
        .jev_answers("is_fixed", 0.02)
}

fn check(name: &str) {
    case(name, BUILT_IN).scan().assert_expected();
}

#[test]
fn text_reaches_sql() {
    check("text_reaches_sql");
}

#[test]
fn json_keeps_the_data() {
    check("json_keeps_the_data");
}

#[test]
fn macros_with_keys() {
    check("macros_with_keys");
}

#[test]
fn logging_changes_nothing() {
    check("logging_changes_nothing");
}

#[test]
fn number_is_clean() {
    check("number_is_clean");
}

#[test]
fn text_added_with_push_str() {
    check("text_added_with_push_str");
}

#[test]
fn file_path() {
    check("file_path");
}

#[test]
fn shell_command() {
    check("shell_command");
}

#[test]
fn request_to_another_server() {
    check("request_to_another_server");
}

#[test]
fn archive_with_bad_names() {
    check("archive_with_bad_names");
}

#[test]
fn own_requests_are_no_visitors() {
    check("own_requests_are_no_visitors");
}

#[test]
fn one_risky_branch_is_enough() {
    check("one_risky_branch_is_enough");
}

#[test]
fn found_in_a_loop() {
    check("found_in_a_loop");
}

#[test]
fn text_survives_break() {
    check("text_survives_break");
}

#[test]
fn return_in_closure_hides_nothing() {
    check("return_in_closure_hides_nothing");
}

#[test]
fn overwritten_is_clean() {
    check("overwritten_is_clean");
}

#[test]
fn same_name_is_a_new_variable() {
    check("same_name_is_a_new_variable");
}

#[test]
fn through_a_helper() {
    check("through_a_helper");
}

#[test]
fn sink_inside_a_helper() {
    check("sink_inside_a_helper");
}

#[test]
fn own_request_type() {
    check("own_request_type");
}

#[test]
fn a_worker_gets_the_data() {
    check("a_worker_gets_the_data");
}

#[test]
fn a_stream_hands_it_out() {
    check("a_stream_hands_it_out");
}

#[test]
fn a_pool_lends_the_connection() {
    check("a_pool_lends_the_connection");
}

#[test]
fn tests_are_no_visitors() {
    check("tests_are_no_visitors");
}

/// A rule can ask for them.
#[test]
fn tests_count_if_a_rule_wants_them() {
    let test = case("tests_are_no_visitors", "sql-in-tests");
    let issues = test.scan().issues();
    let mut lines: Vec<_> = issues.iter().map(|issue| issue["line"].as_u64()).collect();
    lines.sort_unstable();
    assert_eq!(lines, [Some(5), Some(17)]);
}

#[test]
fn both_sides_of_cfg_if() {
    check("both_sides_of_cfg_if");
}

#[test]
fn names_after_a_star() {
    let test = case("names_after_a_star", BUILT_IN).file(
        "Cargo.toml",
        "[package]\nname = \"app\"\n[dependencies]\nactix-web = \"4\"\nsqlx = \"0.8\"\nuuid = \"1\"\n",
    );
    test.scan().assert_expected();
}

#[test]
fn callbacks_get_the_data() {
    check("callbacks_get_the_data");
}

#[test]
fn known_library_is_described() {
    check("known_library_is_described");
}

#[test]
fn precise_tells_callers_apart() {
    let test = case("precise_tells_callers_apart", "sql-normal,sql-precise");
    test.scan().assert_expected();
}

#[test]
fn trusted_check_ends_with_the_if() {
    let test = case("trusted_check_ends_with_the_if", "sql-check");
    test.scan().assert_expected();
}

#[test]
fn trusted_check_with_question_mark() {
    let test = case("trusted_check_with_question_mark", "sql-check");
    test.scan().assert_expected();
}

#[test]
fn checks_in_own_functions() {
    check("checks_in_own_functions");
}

#[test]
fn harmless_letters() {
    check("harmless_letters");
    // A strict scan does not believe the rules that letters do no harm.
    let strict = case("harmless_letters", BUILT_IN);
    let strict = strict.scan_with(&["--strict"]);
    assert_eq!(strict.issues().len(), 6);
}

#[test]
fn names_from_a_hash() {
    check("names_from_a_hash");
}

#[test]
fn encoded_names() {
    check("encoded_names");
}

#[test]
fn rows_of_a_database() {
    check("rows_of_a_database");
}

#[test]
fn own_object_stays_the_same() {
    check("own_object_stays_the_same");
}

#[test]
fn pairs_keep_their_parts() {
    check("pairs_keep_their_parts");
}

#[test]
fn strict_shows_hidden_reports() {
    let test = case("trusted_check_ends_with_the_if", "sql-check");
    let (usual, strict) = (test.scan().issues(), test.scan_with(&["--strict"]));
    assert_eq!((usual.len(), strict.issues().len()), (2, 3));
    let manifest = strict.manifest();
    assert_eq!(manifest["strict"], true);
    let settings = manifest["rules"][0]["settings"].to_string();
    assert!(
        settings.contains("trusted_check crate::is_allowed"),
        "{settings}"
    );
}

#[test]
fn fixed_list_goes_to_jev() {
    let test = case("fixed_list_goes_to_jev", "sql-list").jev_answers("fixed_list", 0.95);
    test.scan().assert_expected();
}

#[test]
fn jev_sees_every_function_on_the_route() {
    let test = case("sink_inside_a_helper", BUILT_IN);
    test.scan().issues();
    let request = &test.jev_requests()[0];
    let seen = request["state"]["function"].as_str().unwrap();
    let (first, second) = (seen.find("fn delete("), seen.find("fn run("));
    assert!(first < second && first.is_some(), "{seen}");
    assert!(seen.contains(">>>sqlx::query(command)<<<"), "{seen}");
    let question = request["questions"]["fixed_list"].to_string();
    assert!(question.contains("every function"), "{question}");
    let entry = request["state"]["entry"].as_str().unwrap();
    assert_eq!(entry, "db.run(&q)");
}

#[test]
fn jev_can_tell_calls_apart() {
    let entries = |body: &str| {
        let code = format!(
            "fn f(Query(p): Query<P>) {{ let n = tidy(&p.name); {body} }}
            fn tidy(n: &str) -> String {{ n.trim().to_owned() }}
            fn load(n: &str) {{ sqlx::query(n); }}"
        );
        let test = SystemTest::new()
            .rules(BUILT_IN)
            .jev_answers("fixed_list", 0.5)
            .file("src/lib.rs", &code);
        assert_eq!(test.scan().issues().len(), 2);
        let requests = test.jev_requests().into_iter();
        let entries = requests.map(|request| request["state"]["entry"].to_string());
        let mut entries: Vec<String> = entries.collect();
        entries.sort();
        entries
    };
    let different = entries("load(&n.replace('/', \"\")); load(&n);");
    assert_eq!(different[0], r#""load(&n)""#);
    assert_eq!(different[1], r#""load(&n.replace('/', \"\"))""#);
    let same = entries("load(&n); load(&n);");
    assert_eq!(same[0], r#""load(&n) // number 1 of 2 in this function""#);
    assert_eq!(same[1], r#""load(&n) // number 2 of 2 in this function""#);
}

#[test]
fn a_guess_is_part_of_the_route() {
    let code = "fn f(Query(p): Query<P>) { sqlx::query(&other::tidy(&p.name)); }";
    let test = SystemTest::new()
        .rules("sql-normal")
        .file("src/lib.rs", code);
    let route = &test.scan().issues()[0]["route"];
    assert!(
        route.to_string().contains("We cannot read tidy"),
        "{route:#}"
    );
}

#[test]
fn an_old_name_in_a_setting_is_listed() {
    let test = SystemTest::new()
        .rules("sql-check")
        .file("src/lib.rs", "fn is_ok() {}");
    let problem = &test.scan().problems()[0];
    assert!(
        problem.contains("sql-check") && problem.contains("is_allowed"),
        "{problem}"
    );
}

#[test]
fn a_function_that_is_too_long_is_listed() {
    let code = format!(
        "use axum::extract::Query;\nfn f(Query(p): Query<P>) {{ {} sqlx::query(&p.name); }}",
        "go(1);".repeat(120_000)
    );
    let test = SystemTest::new()
        .rules("sql-normal,sql-precise")
        .file("src/lib.rs", &code);
    let expected = "src/lib.rs has too much code to follow all data through the function on line 2, \
        so issues can be missing, and others can come from a guess about what it does";
    assert_eq!(test.scan().problems(), [expected]);
}

#[test]
fn a_name_that_too_many_functions_have_is_listed() {
    let store =
        |n| format!("struct S{n}; impl S{n} {{ fn load(&self, q: &str) {{ sqlx::query(q); }} }}\n");
    let stores: String = (0..17).map(store).collect();
    let code = "fn f(Query(p): Query<P>) { for store in all() { store.load(&p.name); } }";
    let test = SystemTest::new()
        .rules("sql-normal")
        .file("src/lib.rs", &(stores + code));
    let expected = ". data was not followed into functions with these names, because too many share them: load";
    assert_eq!(test.scan().problems(), [expected]);
}

#[test]
fn data_goes_through_files() {
    let test = SystemTest::fixture("own_names").rules("own-names");
    let scan = test.scan();
    scan.assert_expected();
    assert!(scan.problems().is_empty(), "{:?}", scan.problems());
}

/// A rule can look for code by itself, and somebody else can add to that.
#[test]
fn a_rule_can_find_its_own_data() {
    let test = SystemTest::fixture("own_data").rules("own-data");
    let scan = test.scan();
    scan.assert_expected();
    assert!(scan.problems().is_empty(), "{:?}", scan.problems());
    let settings = &scan.manifest()["rules"][0]["settings"];
    assert_eq!(
        settings.to_string(),
        r#"["cleaned_by crate::text::escape"]"#
    );
    assert_eq!(test.scan_with(&["--strict"]).issues().len(), 3);
}

/// Each way to write to a field that a rule looks for.
#[test]
fn a_field_can_get_its_data_in_many_ways() {
    let code = |line: &str| {
        format!(
            "pub struct Page {{ pub title: String, pub html: String }}
            pub struct Book {{ pages: Vec<Page>, first: Box<Page> }}
            macro_rules! fill {{ ($page:ident, $text:expr) => {{ $page.html = $text; }} }}
            macro_rules! make {{ ($text:expr) => {{ Page {{ title: y(), html: $text }} }} }}
            #[get(\"/\")]
            pub fn show(mut x: String) {{
                let (page, book): (&mut Page, &mut Book) = (find_page(), find_book());
                {line}
            }}"
        )
    };
    for (line, reports) in [
        ("fill!(page, x);", 1),
        ("fill!(page, y());", 0),
        ("make!(x);", 1),
        ("(page.html, _) = (x, y());", 1),
        ("(page.html, _) = (y(), x);", 0),
        ("[page.title, page.html] = [y(), x];", 1),
        ("((page.title, page.html), _) = ((x, y()), 1);", 0),
        (
            "Page { html: page.html, .. } = Page { title: y(), html: x };",
            1,
        ),
        ("book.pages[0].html += &x;", 1),
        ("book.first.html.push_str(&x);", 1),
        ("let html = &mut page.html; html.push_str(&x);", 1),
        (
            "if let Some(page) = book.pages.last_mut() { page.html = x; }",
            1,
        ),
        (
            "for page in &mut book.pages { page.html.clone_from(&x); }",
            1,
        ),
        ("std::mem::swap(&mut page.html, &mut x);", 1),
        ("*page = Page { title: x, html: y() };", 0),
    ] {
        let test = SystemTest::new()
            .rules("own-data-less")
            .file("src/lib.rs", &code(line));
        let found = test.scan_with(&["--strict"]).issues().len();
        assert_eq!(found, reports, "{line}");
    }
}

/// What somebody takes away from a rule is listed, and `--strict` brings it back.
#[test]
fn a_rule_can_look_at_less() {
    let test = SystemTest::fixture("own_data").rules("own-data-less");
    let scan = test.scan();
    let paths = |scan: &Scan| -> Vec<String> {
        let issues = scan.issues().into_iter();
        issues
            .map(|issue| issue["route"][0]["code"].to_string())
            .collect()
    };
    assert_eq!(paths(&scan), [r#""let bio = user.bio.trim();""#]);
    let settings = scan.manifest()["rules"][0]["settings"].to_string();
    assert!(
        settings.contains("with_taint removes source inputs_of in rules.rs:"),
        "{settings}"
    );
    assert_eq!(test.scan_with(&["--strict"]).issues().len(), 3);
}

#[test]
fn settings_for_data_that_do_nothing_are_problems() {
    let test = SystemTest::fixture("own_data").rules("own-data-typo,no-data");
    let scan = test.scan();
    let typo = |setting: &str| {
        format!(". {setting} in rule own-data-typo matches nothing it could check. Is it a typo?")
    };
    let expected = [
        typo(r#"calls("crate::text::excape")"#),
        r#". cleaned_by("any_of in rules.rs:83") in rule own-data-typo got no code it could check"#
            .to_owned(),
        typo(r#"source("crate::User::boi")"#),
        ". with_taint changes nothing in rule no-data, because it follows no data".to_owned(),
    ];
    assert_eq!(scan.problems(), expected);
}

/// Both ways lead to the same sink, and the route shows one of them.
#[test]
fn jev_cannot_dismiss_a_way_it_does_not_see() {
    let count = |body: &str| {
        let code = format!(
            "use axum::extract::Query;
            fn f(Query(p): Query<P>) {{ {body} sqlx::query(&q); }}
            fn first(s: &str) -> String {{ pick(s) }}
            fn second(s: &str) -> String {{ s.to_owned() }}"
        );
        let test = SystemTest::new()
            .rules("sql-list")
            .file("src/lib.rs", &code)
            .jev_answers("fixed_list", 0.95);
        let issue = test.scan().issues().remove(0);
        let question = test.jev_requests()[0]["questions"].to_string();
        (issue["status"].to_string(), question)
    };
    let (status, question) = count("let q = first(&p.name);");
    assert_eq!(status, "\"dismissed\"");
    assert!(question.contains("every function"), "{question}");
    let (status, question) = count("let q = if p.a { first(&p.name) } else { second(&p.name) };");
    assert_eq!(status, "\"needs_review\"");
    assert!(question.contains("There are other ways"), "{question}");
}

/// The ID has to say which one is meant, or a dismissal could hide the other.
#[test]
fn callers_of_one_sink_have_their_own_ids() {
    let save = "fn save(q: &str) { sqlx::query(q); }";
    let one = "fn a(Query(p): Query<A>) { save(&p.name); }";
    let two = "fn b(Query(p): Query<B>) { save(&p.name); }";
    let more = "fn b(Query(p): Query<B>) { save(&p.sort); save(&p.name); }";
    let test = SystemTest::new().rules("sql-normal");
    // The ID of the issue in `b`, for one of its calls.
    let id_of = |code: &str, call: &str| {
        test.write("src/lib.rs", &format!("{code} {save}"));
        let is_it = |issue: &&Value| {
            let route = issue["route"].to_string();
            route.contains(call) && route.contains("Query<B>")
        };
        let issues = test.scan().issues();
        let issue = issues.iter().find(is_it).unwrap();
        issue["id"].as_str().unwrap().to_owned()
    };
    let before = id_of(two, "save(&p.name)");
    assert_eq!(id_of(&format!("{one} {two}"), "save(&p.name)"), before);
    assert_eq!(id_of(more, "save(&p.name)"), before);
    assert_ne!(id_of(more, "save(&p.sort)"), before);
    // Only the call counts, and not the code around it.
    let around = "fn b(Query(p): Query<B>) {\n    let done = is_open()\n        && save(\n            &p.name,\n        );\n}";
    let ids = |code: &str| {
        test.write("src/lib.rs", &format!("{code} {save}"));
        test.scan().ids()
    };
    assert_eq!(ids(around), [before]);
}

#[test]
fn a_program_is_not_called_by_its_library() {
    let handler = "fn f(Query(p): Query<P>, x: impl Any) { x.run(&p.name); }";
    let method = "impl Args { pub fn run(&self, n: &str) { sqlx::query(n); } }";
    let scan = |library: &str, program: &str| {
        let manifest = |name: &str| format!("[package]\nname = \"{name}\"\n");
        let uses = format!(
            "{}[dependencies]\nweb = {{ path = \"../web\" }}",
            manifest("tool")
        );
        let test = SystemTest::new()
            .rules("sql-normal")
            .file("web/Cargo.toml", &manifest("web"))
            .file("web/src/lib.rs", library)
            .file("tool/Cargo.toml", &uses)
            .file("tool/src/main.rs", program);
        test.scan().issues().len()
    };
    assert_eq!(scan(handler, method), 0);
    assert_eq!(scan(method, handler), 1);
}

#[test]
fn handlers_in_a_registry() {
    check("handlers_in_a_registry");
}

#[test]
fn arguments_have_to_fit() {
    check("arguments_have_to_fit");
}

#[test]
fn answers_of_others() {
    check("answers_of_others");
}

#[test]
fn handlers_for_one_address() {
    check("handlers_for_one_address");
}

#[test]
fn connection_stays_the_same() {
    check("connection_stays_the_same");
}

#[test]
fn shared_state_stays_the_same() {
    check("shared_state_stays_the_same");
}

#[test]
fn the_type_picks_the_method() {
    check("the_type_picks_the_method");
}

#[test]
fn the_type_has_the_field() {
    check("the_type_has_the_field");
}

#[test]
fn both_ends_of_a_socket() {
    check("both_ends_of_a_socket");
}

#[test]
fn text_through_an_own_macro() {
    check("text_through_an_own_macro");
}

#[test]
fn text_out_of_a_stream() {
    check("text_out_of_a_stream");
}

#[test]
fn a_query_in_the_text_of_a_check() {
    check("a_query_in_the_text_of_a_check");
}

#[test]
fn a_write_through_a_pattern() {
    check("a_write_through_a_pattern");
}

#[test]
fn what_an_own_macro_gives_back() {
    check("what_an_own_macro_gives_back");
}

#[test]
fn both_sides_of_a_cfg_block() {
    check("both_sides_of_a_cfg_block");
}

#[test]
fn a_cfg_takes_a_value_apart() {
    check("a_cfg_takes_a_value_apart");
}

#[test]
fn a_pattern_on_the_left() {
    check("a_pattern_on_the_left");
}

#[test]
fn brackets_in_a_pattern() {
    check("brackets_in_a_pattern");
}

/// A `?`, a macro and a long call are several steps for the engine.
#[test]
fn route_shows_written_lines() {
    let test = case("route_shows_written_lines", BUILT_IN);
    let scan = test.scan();
    scan.assert_expected();
    let code = fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    let issues = scan.issues();
    let route = issues[0]["route"].as_array().unwrap().iter();
    let lines = route.map(|step| {
        let line = step["line"].as_u64().unwrap() as usize;
        let written = code.lines().nth(line - 1).unwrap();
        let shown = step["code"].as_str().unwrap().lines().next().unwrap();
        assert!(written.contains(shown), "{step}");
        line
    });
    let expected = [8, 11, 25, 26, 14, 13, 18, 19];
    assert_eq!(lines.collect::<Vec<_>>(), expected);
}

/// The data may still be in what comes out of it.
#[test]
fn unreadable_code_is_unknown() {
    let test = case("unreadable_code_is_unknown", BUILT_IN);
    let scan = test.scan();
    assert_eq!(scan.problems(), ["src/lib.rs could not read line 11"]);
    let issues = scan.issues();
    let lines: Vec<_> = issues.iter().map(|issue| &issue["line"]).collect();
    assert_eq!(lines, [13]);
}

#[test]
fn checks_with_an_odd_end() {
    check("checks_with_an_odd_end");
}

#[test]
fn values_on_the_way() {
    check("values_on_the_way");
}

#[test]
fn names_with_their_type() {
    check("names_with_their_type");
}

#[test]
fn a_checked_name_gets_a_new_value() {
    check("a_checked_name_gets_a_new_value");
}

#[test]
fn a_part_gets_a_new_value() {
    check("a_part_gets_a_new_value");
}

/// The check can say yes before it looks at the name.
#[test]
fn a_macro_can_hide_a_return() {
    let code = r#"
        use axum::extract::Query;
        const COLUMNS: [&str; 2] = ["id", "title"];
        fn is_known(name: &str) -> bool {
            when! { today is sunday then { return true without asking } }
            COLUMNS.contains(&name)
        }
        fn f(Query(p): Query<P>) { if is_known(&p.name) { sqlx::query(&p.name); } }
    "#;
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/lib.rs", code);
    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn an_answer_in_a_variable() {
    check("an_answer_in_a_variable");
}

#[test]
fn names_like_those_of_std() {
    check("names_like_those_of_std");
}

#[test]
fn a_field_gets_the_data() {
    let test = case("a_field_gets_the_data", "own-data-less");
    test.scan().assert_expected();
}
