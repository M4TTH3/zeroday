//! `check-questions`, which tries the questions of a rule on its examples.

use crate::support::{Scan, SystemTest};

fn check(test: &SystemTest) -> Scan<'_> {
    test.run(&mut test.zeroday("check-questions"))
}

/// The rule has one bug, and one safe example that calls `contains_key`.
fn answers(bug: f64, safe: f64) -> SystemTest {
    SystemTest::new()
        .rules("unwrap-in-handler")
        .jev_answers("guarded", bug)
        .jev_answers_code("guarded", "contains_key", safe)
}

#[test]
fn good_question_passes() {
    let test = answers(0.02, 0.95);
    let result = check(&test);
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(
        result.stdout,
        "unwrap-in-handler, guarded\n  \
         real bugs    1 tested    0 dismissed\n  \
         safe code    1 tested    1 cleared\n\n"
    );
}

#[test]
fn hidden_bug_fails() {
    let test = answers(0.9, 0.95);
    let result = check(&test);
    assert_eq!(result.exit_code, 1, "{}", result.stderr);
    let note = "hidden bug, answer 0.90: example 1, fn bad() { m.get(&k).unwrap(); }";
    assert!(result.stdout.contains(note), "{}", result.stdout);
}

/// Somebody has to look at more, but no bug is lost.
#[test]
fn safe_code_that_is_not_cleared_is_shown() {
    let test = answers(0.02, 0.5);
    let result = check(&test);
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let note = "not cleared, answer 0.50: example 2, fn good()";
    assert!(result.stdout.contains(note), "{}", result.stdout);
}

#[test]
fn rule_on_trial_is_tried_like_a_trusted_one() {
    let test = answers(0.9, 0.95).rules("trial-unwrap");
    assert_eq!(check(&test).exit_code, 1);
}

#[test]
fn examples_that_do_not_fit_the_rule_fail() {
    let test = SystemTest::new().rules("wrong-examples");
    let result = check(&test);
    assert_eq!(result.exit_code, 1, "{}", result.stderr);
    for note in [
        "the rule does not ask guarded about it: example 1, fn nothing_to_report() {}",
        "the rule does not ask gaurded about it: example 2, fn wrong_name()",
        "src/lib.rs: could not read line 1: example 3, fn does_not_parse(",
    ] {
        assert!(result.stdout.contains(note), "{}", result.stdout);
    }
    assert_eq!(test.jev_requests().len(), 0);
}

#[test]
fn no_answer_is_an_error() {
    let test = answers(0.02, 0.95).jev_is_down();
    let result = check(&test);
    assert_eq!(result.exit_code, 2, "{}", result.stdout);
    assert!(
        result.stderr.contains("key was refused"),
        "{}",
        result.stderr
    );
}

#[test]
fn one_rule_can_be_picked() {
    let test = answers(0.02, 0.95).rules("unwrap-in-handler,strict-unwrap,unwrap");
    let run = |rule: &str| test.run(test.zeroday("check-questions").args(["--rule", rule]));
    let picked = run("strict-unwrap");
    assert!(picked.stdout.starts_with("strict-unwrap, guarded\n"));
    assert!(!picked.stdout.contains("unwrap-in-handler"));
    assert_eq!(run("unwrap").stdout, "There are no examples to try\n");
    let missing = run("nope");
    assert_eq!(missing.exit_code, 2);
    assert!(
        missing.stderr.contains("no rule called nope"),
        "{}",
        missing.stderr
    );
}

/// Checks that the rules find the snippets, without asking the real Jev.
#[test]
fn every_snippet_is_asked_about() {
    let test = SystemTest::new()
        .rules("jev-unwrap,jev-sql,jev-secret,jev-shell,jev-path")
        .jev_answers("safe", 0.5)
        .jev_answers("unsafe", 0.5);
    let result = check(&test);
    assert_eq!(result.exit_code, 0, "{}{}", result.stdout, result.stderr);
    assert_eq!(result.stdout.matches("not cleared").count(), 27);
    assert_eq!(test.jev_requests().len(), 55);
}
