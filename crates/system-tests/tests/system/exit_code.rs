//! When a scan passes and when it fails.

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

#[test]
fn issues_alone_do_not_fail() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    assert_eq!(test.scan().exit_code, 0);
}

#[test]
fn fail_on_open() {
    let bad = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let good = SystemTest::new().file("src/lib.rs", "fn fine() {}\n");
    for status in ["open", "needs_review"] {
        assert_eq!(bad.scan_with(&["--fail-on", status]).exit_code, 1);
        assert_eq!(good.scan_with(&["--fail-on", status]).exit_code, 0);
    }
}

#[test]
fn unanswered_questions_count_as_open() {
    let test = SystemTest::fixture("text").rules("no-drop-table");
    let scan = test.scan_with(&["--fail-on", "open"]);
    assert_eq!(scan.exit_code, 1);
    assert_eq!(scan.manifest()["counts"]["untriaged"], 1);
}

#[test]
fn problems_alone_do_not_fail() {
    let test = SystemTest::new().file("src/lib.rs", "fn broken( {\n");
    let scan = test.scan_with(&["--fail-on", "open"]);
    assert_eq!(scan.problems().len(), 1);
    assert_eq!(scan.exit_code, 0);
}

#[test]
fn unknown_status_is_an_error() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    assert_eq!(test.scan_with(&["--fail-on", "dismissed"]).exit_code, 2);
}
