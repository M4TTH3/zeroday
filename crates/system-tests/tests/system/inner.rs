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
