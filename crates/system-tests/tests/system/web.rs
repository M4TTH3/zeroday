//! What zeroday knows about web frameworks. Each test scans one file of `tests/fixtures/web`.

use std::fs;

use crate::support::SystemTest;

/// Behind its line, each endpoint has a note such as `// serves: GET /users [log]`, as the rule
/// `list-endpoints` writes it. Several on one line are separated by `; `.
fn check_endpoints(name: &str) {
    let test = SystemTest::with_case("web", name).rules("list-endpoints");
    let code = fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    let notes = (1..).zip(code.lines()).filter_map(|(line, text)| {
        let (_, notes) = text.split_once("// serves: ")?;
        Some(notes.split("; ").map(move |note| (line, note.to_owned())))
    });
    let mut missed: Vec<(u64, String)> = notes.flatten().collect();
    assert!(!missed.is_empty(), "no notes in this file");
    let mut found = Vec::new();
    for issue in test.scan().issues() {
        let message = issue["message"].as_str().unwrap().to_owned();
        let one = (issue["line"].as_u64().unwrap(), message);
        match missed.iter().position(|note| *note == one) {
            Some(index) => drop(missed.remove(index)),
            None => found.push(one),
        }
    }
    assert!(
        found.is_empty() && missed.is_empty(),
        "missed: {missed:#?}\nnot expected: {found:#?}"
    );
}

/// What a visitor sends gets into SQL or into a path. The fake Jev says that this is always a
/// real bug.
fn check_inputs(name: &str) {
    SystemTest::with_case("web", name)
        .rules("sql-injection,path-traversal")
        .jev_answers("fixed_list", 0.02)
        .jev_answers("stays_inside", 0.02)
        .scan()
        .assert_expected();
}

#[test]
fn axum() {
    check_endpoints("axum");
    check_inputs("axum");
}

#[test]
fn actix() {
    check_endpoints("actix");
    check_inputs("actix");
}

#[test]
fn rocket() {
    check_endpoints("rocket");
    check_inputs("rocket");
}

#[test]
fn warp() {
    check_endpoints("warp");
    check_inputs("warp");
}

#[test]
fn salvo() {
    check_endpoints("salvo");
    check_inputs("salvo");
}

#[test]
fn poem() {
    check_endpoints("poem");
    check_inputs("poem");
}

#[test]
fn methods_of_routers() {
    check_endpoints("routers");
}

#[test]
fn servers_and_pages() {
    check_endpoints("servers");
}

#[test]
fn described_for_the_docs() {
    check_endpoints("described");
}

#[test]
fn logins() {
    check_endpoints("logins");
}

#[test]
fn bodies() {
    check_inputs("bodies");
}

#[test]
fn made_from_a_request() {
    check_inputs("made_from_a_request");
}

#[test]
fn attributes() {
    check_inputs("attributes");
}

#[test]
fn one_address() {
    check_inputs("one_address");
}
