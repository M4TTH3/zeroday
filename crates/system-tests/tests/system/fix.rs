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
    assert_says(&result, 1, "Nothing that the rule reports went away");
    assert_says(&result, 1, "1 issue in both versions");

    // The bug moved to another function, so the rule still reports the fix.
    let test = versions(BUG, "fn b(x: Option<u8>) { x.unwrap(); }");
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 1, "also reports the fix");
}

/// Many lines can come before it, so it is where one looks first.
#[test]
fn the_answer_comes_last() {
    let odd = "fn odd() { choose! { a = b => c } }\n";
    let test = versions(&format!("{BUG}{odd}"), &format!("// Moved.\n{FIX}{odd}"));
    let result = check(&test, "unwrap", "before", "after");
    let lines: Vec<&str> = result.stdout.lines().collect();
    let [warning, fixed, answer] = lines[..] else {
        panic!("{}", result.stdout);
    };
    // Only the line number is different before the fix, so that is no other problem.
    let expected = "Warning: src/lib.rs could not fully read the macro choose on line 4";
    assert_eq!(warning, expected);
    assert!(fixed.starts_with("fixed: src/lib.rs:2 "), "{fixed}");
    assert_eq!(answer, "The rule finds the bug, and is quiet about the fix");
}

/// Something that only the old version has is still said.
#[test]
fn problems_of_the_old_version_are_listed() {
    let test = versions(&format!("{BUG}fn b( {{\n"), FIX);
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 0, "Warning: src/lib.rs could not read line");
}

/// These are about how a rule follows data.
#[test]
fn a_rule_that_follows_no_data_has_no_warnings_about_it() {
    let same = (0..20).map(|n| format!("struct S{n}; impl S{n} {{ fn go(&self, a: u8) {{}} }}\n"));
    let same: String = same.collect();
    let calls = "async fn page(Query(p): Query<P>) { x.go(p.a); }\n";
    let test = versions(
        &format!("{BUG}{calls}{same}"),
        &format!("{FIX}{calls}{same}"),
    );
    let result = check(&test, "unwrap", "before", "after");
    assert!(!result.stdout.contains("Warning"), "{}", result.stdout);
    let result = check(
        &test.rules("sql-injection"),
        "sql-injection",
        "before",
        "after",
    )
    .stdout;
    assert!(result.contains("Warning"), "{result}");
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

/// More steps on the way do not fix anything.
#[test]
fn a_bug_that_is_unlikely_after_the_fix_is_not_gone() {
    let code = |count: usize| {
        let line = |n| format!("let a{n} = a{};\n", n - 1);
        let lines: String = (1..=count).map(line).collect();
        let start = "fn f(Query(a0): axum::extract::Query<P>) {\n";
        format!("{start}{lines}let sql = a{count}; sqlx::query(&sql); }}")
    };
    let test = versions(&code(1), &code(60)).rules("sql-normal");
    let result = check(&test, "sql-normal", "before", "after");
    assert_says(&result, 1, "Nothing that the rule reports went away");
    assert_says(
        &result,
        1,
        "nobody would look at them: 0 before the fix, 1 after",
    );
}

/// The query is in another function now, and there are more steps to it.
#[test]
fn a_bug_that_moved_and_is_unlikely_now_is_not_gone() {
    let line = |n| format!("let a{n} = a{};\n", n - 1);
    let lines: String = (1..=60).map(line).collect();
    let start = "fn f(Query(a0): axum::extract::Query<P>) {\n";
    let before = format!("{start}let sql = a0; sqlx::query(&sql); }}");
    let after = format!("{start}{lines}run(&a60); }}\nfn run(sql: &str) {{ sqlx::query(sql); }}");
    let test = versions(&before, &after).rules("sql-normal");
    let result = check(&test, "sql-normal", "before", "after");
    assert_says(&result, 1, "an unlikely issue is new");
}

#[test]
fn question_without_an_answer_is_an_error() {
    let bug = "fn f() { m.get(&k).unwrap(); }";
    let test = SystemTest::new()
        .rules("trial-unwrap")
        .file("src/handlers/user.rs", bug)
        .jev_is_down();
    test.commit("before");
    test.write("src/handlers/user.rs", "fn f() {}");
    test.commit("after");
    let result = check(&test, "trial-unwrap", "before", "after");
    assert_eq!(result.exit_code, 2, "{}", result.stdout);
    assert!(result.stderr.contains("have no answer"));

    let mut command = test.zeroday("check-rule");
    command.arg("trial-unwrap").arg(test.repo());
    command.args(["--before", "before", "--after", "after"]);
    let result = test.run(command.env("XDG_CACHE_HOME", test.repo()));
    assert_eq!(result.exit_code, 2);
    assert!(result.stderr.contains("inside the repo"));
}

/// The bug could still be there, where the rule does not look.
#[test]
fn fix_that_cannot_be_checked_is_an_error() {
    let test = versions(BUG, "fn a(x: Option<u8>) { x.unwrap( }");
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 2, "Warning: src/lib.rs could not read line 1");
    assert!(result.stderr.contains("could not be checked"));

    let test = versions(BUG, "mod a;");
    std::os::unix::fs::symlink("lib.rs", test.repo().join("src/a.rs")).unwrap();
    test.commit("link");
    let result = check(&test, "unwrap", "before", "link");
    assert_says(&result, 2, "Warning: src/a.rs is a link");
}

/// All of its code was checked.
#[test]
fn fix_with_a_name_that_a_rule_also_has_is_fine() {
    let code = |body| format!("fn a(Query(q): Query<Input>) {{ sqlx::query({body}); }}");
    let own = "mod shell { pub fn escape(a: u8) -> u8 { a } }";
    let test = versions(&code("&q.name"), &(code("&html::escape(&q.name)") + own));
    let test = test.rules("sql-normal");
    let result = check(&test, "sql-normal", "before", "after");
    assert_says(&result, 0, "does not trust your own function");
    assert_says(&result, 0, "quiet about the fix");
}

#[test]
fn old_problems_do_not_matter() {
    let broken = "fn b( {\n";
    let test = versions(&format!("{BUG}{broken}"), &format!("{FIX}\n\n{broken}"));
    let result = check(&test, "unwrap", "before", "after");
    assert_says(&result, 0, "Warning: src/lib.rs could not read line 5");
}

#[test]
fn crash_is_an_error() {
    let test = versions(BUG, FIX).rules("broken");
    test.write("src/odd_1.rs", "");
    test.commit("odd");
    let result = check(&test, "broken", "before", "odd");
    assert_says(&result, 2, "Warning: src/odd_1.rs rule broken crashed");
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
