//! Scans with an index of the code.

use std::collections::BTreeSet;

use serde_json::json;

use crate::support::{Scan, SystemTest};

/// A project with an index that is newer than its code.
fn shop() -> SystemTest {
    let test = SystemTest::fixture("index").rules("sql-injection");
    touch(&test);
    test
}

/// Writes the index again, so that it is new.
fn touch(test: &SystemTest) {
    let index = test.repo().join("index.scip");
    std::fs::write(&index, std::fs::read(&index).unwrap()).unwrap();
}

fn scan<'a>(test: &'a SystemTest, more: &[&str]) -> Scan<'a> {
    let index = test.repo().join("index.scip");
    let first = ["--no-triage", "--index", index.to_str().unwrap()];
    test.scan_with(&[&first, more].concat())
}

/// Every bug is still there, and what is gone are wrong guesses.
#[test]
fn an_index_replaces_guesses() {
    let test = shop();
    let found = scan(&test, &[]);
    found.assert_expected();
    let used = &found.manifest()["index"];
    assert_eq!(used["files"], 2);
    assert!(used["methods"].as_u64().unwrap() > 10, "{used}");

    // The next scan replaces the results.
    let ids = |scan: &Scan| -> BTreeSet<String> {
        let issues = scan.issues().into_iter();
        issues.map(|issue| issue["id"].to_string()).collect()
    };
    let with_index = ids(&found);
    let found = test.scan_with(&["--no-triage"]);
    let without = ids(&found);
    assert!(without.is_superset(&with_index));
    assert_eq!(without.len(), with_index.len() + 3);
    assert_eq!(found.manifest()["index"], json!(null));
}

/// Two indexes of the same code say the same.
#[test]
fn there_can_be_several() {
    let test = shop();
    let index = test.repo().join("index.scip");
    let found = scan(&test, &["--index", index.to_str().unwrap()]);
    found.assert_expected();
    assert_eq!(found.manifest()["index"]["files"], 2);
}

/// One changed line can change what a method is in every other file.
#[test]
fn an_index_that_is_older_than_the_code_is_an_error() {
    let test = shop();
    let code = std::fs::read_to_string(test.repo().join("src/far.rs")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    test.write("src/far.rs", &code);
    let found = scan(&test, &[]);
    assert_eq!(found.exit_code, 2);
    let why = "index.scip: src/far.rs is newer than the index, or not in this folder. Make a new \
               index in the folder that you scan";
    assert!(found.stderr.contains(why), "{}", found.stderr);

    touch(&test);
    assert_eq!(scan(&test, &[]).exit_code, 0);
    // Another version of a library can have other types.
    let manifest = std::fs::read_to_string(test.repo().join("Cargo.toml")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    test.write("Cargo.toml", &manifest);
    let found = scan(&test, &[]);
    assert_eq!(found.exit_code, 2);
    assert!(
        found.stderr.contains("Cargo.toml is newer"),
        "{}",
        found.stderr
    );

    touch(&test);
    std::fs::rename(
        test.repo().join("src/far.rs"),
        test.repo().join("src/near.rs"),
    )
    .unwrap();
    assert_eq!(scan(&test, &[]).exit_code, 2);
}

#[test]
fn a_strict_scan_takes_no_index() {
    let test = shop();
    let found = scan(&test, &["--strict"]);
    assert_eq!(found.exit_code, 2);
    assert!(
        found.stderr.contains("cannot be used with"),
        "{}",
        found.stderr
    );
}

/// The index is about the new code, so the old commit is scanned without it.
#[test]
fn an_earlier_commit_has_no_index() {
    let test = shop();
    test.commit("before");
    let found = scan(&test, &["--new-since", "before"]);
    let is_old = |issue: &serde_json::Value| issue["new"] == false;
    assert!(found.issues().iter().all(is_old));
    let problems = found.problems();
    assert!(
        problems.len() == 1 && problems[0].contains("there is no index for the commit"),
        "{problems:?}"
    );
}

#[test]
fn a_file_that_is_no_index_is_an_error() {
    let test = shop();
    for (name, why) in [
        ("src/lib.rs", "not a SCIP file"),
        ("nothing", "No such file"),
        ("src", "this is not a file"),
    ] {
        let file = test.repo().join(name);
        let scan = test.scan_with(&["--index", file.to_str().unwrap()]);
        assert_eq!(scan.exit_code, 2);
        assert!(scan.stderr.contains(why), "{}", scan.stderr);
    }
}
