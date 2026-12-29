//! Comments that ignore an issue.

use crate::support::{Scan, SystemTest};

const IGNORED: &str = "\
fn first(x: Option<u8>) -> u8 {
    // zeroday: allow(unwrap) the caller checks it
    x.unwrap()
}
";

const FAIL: [&str; 2] = ["--fail-on", "needs_review"];

fn statuses(scan: &Scan) -> Vec<String> {
    let issues = scan.issues().into_iter();
    issues
        .map(|issue| issue["status"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_ignored_issue_is_kept_with_its_reason() {
    let test = SystemTest::new().file("src/lib.rs", IGNORED);
    let scan = test.scan_with(&FAIL);
    assert_eq!(scan.exit_code, 0);
    let issue = &scan.issues()[0];
    assert_eq!(issue["status"], "ignored");
    assert_eq!(issue["comment"], "the caller checks it");
    assert_eq!(scan.manifest()["counts"]["ignored"], 1);
    assert_eq!(scan.problems(), Vec::<String>::new());
}

#[test]
fn it_is_for_one_rule_and_one_line() {
    let code = "\
fn f() {
    x.unwrap(); // zeroday: allow(unwrap) fine
    x.unwrap();
    // zeroday: allow(unwrap) fine
    a.b(|| {
        c.unwrap();
    })
    .unwrap();
    a
        // zeroday: allow(unwrap) fine
        .unwrap();
}
";
    let test = SystemTest::new().file("src/lib.rs", code);
    // The long chain starts before the one inside it.
    let expected = ["ignored", "open", "ignored", "open", "ignored"];
    assert_eq!(statuses(&test.scan()), expected);

    let test = SystemTest::new()
        .rules("unwrap,unwrap-in-tests")
        .file("src/lib.rs", IGNORED);
    assert_eq!(statuses(&test.scan()), ["ignored", "open"]);
}

#[test]
fn it_works_inside_macros_and_in_other_files() {
    let code = "fn f() {\n    json!({\n        // zeroday: allow(unwrap) fine\n        \"a\": x.unwrap(),\n    });\n}\n";
    let test = SystemTest::new().file("src/lib.rs", code);
    assert_eq!(statuses(&test.scan()), ["ignored"]);

    let sql = "-- zeroday: allow(no-drop-table) it is empty\nDROP TABLE users;\n";
    let test = SystemTest::new()
        .rules("no-drop-table")
        .file("src/lib.rs", "")
        .file("migrations/1.sql", sql);
    assert_eq!(statuses(&test.scan()), ["ignored"]);
}

#[test]
fn comments_that_do_nothing_are_listed() {
    let code = "\
fn f() {
    // zeroday: allow(unwrap)
    x.unwrap();
    // zeroday: allow(unwrap) gone
    // zeroday: allow(unwarp) a typo
    x.go();
    // zeroday: ignore(unwrap) wrong word
}
";
    let scan_test = SystemTest::new().file("src/lib.rs", code);
    let scan = scan_test.scan_with(&FAIL);
    assert_eq!(statuses(&scan), ["open"]);
    assert_eq!(scan.exit_code, 1);
    assert_eq!(
        scan.problems(),
        [
            "src/lib.rs has a comment that does not look like `zeroday: allow(rule) reason` on line 7",
            "src/lib.rs ignores a rule that does not exist on line 5",
            "src/lib.rs ignores an issue that is not there on line 4",
            "src/lib.rs ignores an issue without a reason, which does not count, on line 2",
        ]
    );
}

#[test]
fn strict_does_not_listen_to_comments() {
    let test = SystemTest::new().file("src/lib.rs", IGNORED);
    let scan = test.scan_with(&["--strict"]);
    assert_eq!(statuses(&scan), ["open"]);
}

#[test]
fn a_change_cannot_approve_itself() {
    let approved = ["--fail-on", "open", "--approved-in", "before"];
    let test = SystemTest::new().file("src/other.rs", IGNORED);
    test.commit("before");
    test.write("src/lib.rs", IGNORED);
    let scan = test.scan_with(&approved);
    assert_eq!(statuses(&scan), ["open", "ignored"]);
    assert_eq!(
        scan.issues()[0]["comment"],
        "the caller checks it",
        "people can see it"
    );
    assert_eq!(scan.exit_code, 1);

    test.commit("after");
    let scan = test.scan_with(&["--fail-on", "open", "--approved-in", "after"]);
    assert_eq!(statuses(&scan), ["ignored", "ignored"]);
    assert_eq!(scan.exit_code, 0);
}

#[test]
fn a_removed_comment_makes_an_issue_new() {
    let test = SystemTest::new().file("src/lib.rs", IGNORED);
    test.commit("before");
    test.write("src/lib.rs", &IGNORED.replace("zeroday: ", ""));
    let args = ["--fail-on", "open", "--new-since", "before"];
    assert_eq!(test.scan_with(&args).exit_code, 1);
    test.write("src/lib.rs", IGNORED);
    assert_eq!(test.scan_with(&args).exit_code, 0);
}

#[test]
fn secrets_in_a_reason_are_hidden() {
    let code = IGNORED.replace(
        "the caller checks it",
        "token = \"ghp_a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6q7r8\"",
    );
    let test = SystemTest::new().file("src/lib.rs", &code);
    let comment = test.scan().issues()[0]["comment"].to_string();
    assert!(comment.contains("<hidden"), "{comment}");
}

#[test]
fn it_is_for_the_next_code_and_the_next_finding() {
    // An attribute can have code behind it.
    let code = "\
// zeroday: allow(unwrap) fine
#[inline] fn f(x: Option<u8>) -> u8 { x.unwrap() }
fn g(x: Option<u8>) -> u8 { x.unwrap() }
";
    let test = SystemTest::new().file("src/lib.rs", code);
    assert_eq!(statuses(&test.scan()), ["ignored", "open"]);

    for chain in [
        "x.lock().unwrap()\n        .get(&id)\n        .unwrap();",
        "x\n        .lock().unwrap()\n        .get(&id)\n        .unwrap();",
    ] {
        let code = format!("fn f() {{\n    // zeroday: allow(unwrap) fine\n    {chain}\n}}\n");
        let test = SystemTest::new().file("src/lib.rs", &code);
        // The whole chain starts first, so its last call comes first.
        let mut statuses = statuses(&test.scan());
        statuses.sort();
        assert_eq!(statuses, ["ignored", "open"], "{chain}");
    }
}

/// The new code could be dangerous, and nobody but its author said it is fine.
#[test]
fn a_comment_has_to_be_approved_again_if_the_code_changes() {
    let approved = ["--fail-on", "open", "--approved-in", "before"];
    let start = "\
fn f() {
    let n = Some(1);
    // zeroday: allow(unwrap) n is always there
    n.unwrap();
}
";
    let test = SystemTest::new().file("src/lib.rs", start);
    test.commit("before");
    let exit_code = |code: &str| {
        test.write("src/lib.rs", code);
        test.scan_with(&approved).exit_code
    };
    assert_eq!(exit_code(&format!("// New.\nfn g() {{}}\n{start}")), 0);
    assert_eq!(
        exit_code(&start.replace("let n = Some(1);", "let n =\n        Some(1); // One.")),
        0
    );
    assert_eq!(
        exit_code(&start.replace("Some(1)", "input.parse().ok()")),
        1
    );
    assert_eq!(exit_code(&start.replace("always there", "checked")), 1);
    // An attribute can be what makes it safe.
    let guarded = format!("#[only(admin)]\n{start}");
    test.write("src/lib.rs", &guarded);
    test.commit("guarded");
    let approved = ["--fail-on", "open", "--approved-in", "guarded"];
    assert_eq!(test.scan_with(&approved).exit_code, 0);
    test.write("src/lib.rs", start);
    assert_eq!(test.scan_with(&approved).exit_code, 1);
}

#[test]
fn a_comment_does_not_cover_another_secret() {
    let code = |key: &str| {
        format!(
            "// zeroday: allow(hard-coded-key) not a real one\nconst API_KEY: &str = \"{key}\";\n"
        )
    };
    let test = SystemTest::new().rules("hard-coded-key").file(
        "src/lib.rs",
        &code("ghp_a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6q7r8"),
    );
    test.commit("before");
    let args = [
        "--fail-on",
        "open",
        "--new-since",
        "before",
        "--approved-in",
        "before",
    ];
    assert_eq!(test.scan_with(&args).exit_code, 0);
    test.write(
        "src/lib.rs",
        &code("ghp_z9y8x7w6v5u4t3s2r1q0p9o8n7m6l5k4j3i2"),
    );
    assert_eq!(test.scan_with(&args).exit_code, 1);
}

/// Otherwise it would pass here, and be gone after the merge.
#[test]
fn a_new_comment_makes_an_old_issue_fail() {
    let test = SystemTest::new().file("src/lib.rs", &IGNORED.replace("zeroday: ", ""));
    test.commit("before");
    let args = [
        "--fail-on",
        "open",
        "--new-since",
        "before",
        "--approved-in",
        "before",
    ];
    assert_eq!(test.scan_with(&args).exit_code, 0);
    test.write("src/lib.rs", IGNORED);
    let scan = test.scan_with(&args);
    assert_eq!(scan.exit_code, 1);
    assert_eq!(scan.issues()[0]["new"], true);
}

#[test]
fn each_commit_is_compared_for_itself() {
    let test = SystemTest::new().file("src/lib.rs", &IGNORED.replace("zeroday: ", ""));
    test.commit("without");
    test.write("src/lib.rs", IGNORED);
    test.commit("with");
    let exit_code = |new_since, approved_in| {
        let args = [
            "--fail-on",
            "open",
            "--new-since",
            new_since,
            "--approved-in",
            approved_in,
        ];
        test.scan_with(&args).exit_code
    };
    assert_eq!(exit_code("without", "with"), 0);
    assert_eq!(exit_code("with", "without"), 1);
}

#[test]
fn a_huge_comment_is_cut() {
    let names = "a,".repeat(5_000);
    let reason = "long ".repeat(1_000);
    let code = format!(
        "// zeroday: allow({names}) x\n// zeroday: allow(unwrap) {reason}\nfn f() {{ x.unwrap(); }}\n"
    );
    let scan_test = SystemTest::new().file("src/lib.rs", &code);
    let scan = scan_test.scan();
    let comment = scan.issues()[0]["comment"].as_str().unwrap().to_owned();
    assert_eq!(comment.len(), 500);
    assert_eq!(scan.problems().len(), 1, "too many names");
}
