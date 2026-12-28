//! `check-rule`, which tries a rule on the code before and after a real fix.

use std::fs;

use crate::support::{Scan, SystemTest};

const BUG: &str = "fn stop() { std::process::exit(1); }\nfn a(x: Option<u8>) { x.unwrap(); }\n";
const FIX: &str = "fn stop() {}\nfn a(x: Option<u8>) { x.map(drop); }\n";

/// A repo with two versions of one file.
fn versions(before: &str, after: &str) -> SystemTest {
    let test = SystemTest::new().file("src/lib.rs", before);
    test.commit("before");
    test.write("src/lib.rs", after);
    test.commit("after");
    test
}

fn check<'a>(test: &'a SystemTest, rule: &str, before: &str, after: &str) -> Scan<'a> {
    let mut command = test.zeroday("check-rule");
    command.arg(rule).arg(test.repo());
    command.args(["--before", before, "--after", after]);
    test.run(&mut command)
}

#[track_caller]
fn assert_says(result: &Scan, exit_code: i32, text: &str) {
    assert_eq!(
        result.exit_code, exit_code,
        "{}{}",
        result.stdout, result.stderr
    );
    assert!(result.stdout.contains(text), "{}", result.stdout);
}

#[test]
fn rule_that_finds_the_bug_passes() {
    let test = versions(BUG, FIX);
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 0, "fixed: src/lib.rs:2 ");
    assert_says(&result, 0, "quiet about the fix");
}

#[test]
fn rule_needs_both_sides() {
    let test = versions(BUG, &format!("{BUG}// Fixed.\n"));
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 1, "does not find what was fixed");
    assert_says(&result, 1, "1 other issue in both versions");

    // The bug moved to another function, so the rule still reports the fix.
    let test = versions(BUG, "fn b(x: Option<u8>) { x.unwrap(); }");
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 1, "also reports the fix");
}

/// A fix that adds a check leaves the reported line as it is. Only the question
/// can tell the two apart.
#[test]
fn question_can_tell_the_versions_apart() {
    let bug = "fn f() { m.get(&k).unwrap(); }";
    let fixed = "fn f() { if m.contains_key(&k) { m.get(&k).unwrap(); } }";
    let test = SystemTest::new()
        .rules("trial-unwrap")
        .file("src/handlers/user.rs", bug)
        .jev_answers("guarded", 0.02)
        .jev_answers_code("guarded", "contains_key", 0.95);
    test.commit("before");
    test.write("src/handlers/user.rs", fixed);
    test.commit("after");
    let result = check(&test, "trial-unwrap", "before", "after");
    assert_says(&result, 0, "quiet about the fix");
}

#[test]
fn files_in_the_folder_do_not_matter() {
    let test = versions(BUG, FIX);
    test.write("src/lib.rs", "fn edited(x: Option<u8>) { x.unwrap(); }");
    assert_says(&check(&test, "unwrap", "before", "after"), 0, "fixed");
    let text = fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    assert!(text.contains("edited"), "{text}");
    assert!(!test.out().exists());
}

#[test]
fn wrong_names_are_errors() {
    let test = versions(BUG, FIX);
    let missing = check(&test, "unwrap", "nope", "after");
    assert_eq!(missing.exit_code, 2);
    assert!(
        missing.stderr.contains("no commit nope"),
        "{}",
        missing.stderr
    );
    let missing = check(&test, "nope", "before", "after");
    assert_eq!(missing.exit_code, 2);
    assert!(
        missing.stderr.contains("no rule called nope"),
        "{}",
        missing.stderr
    );
}
