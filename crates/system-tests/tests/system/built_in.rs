//! The newer built in rules, each on its own. See `taint.rs` for the others.
//!
//! Each file of `tests/fixtures/built_in` has a bug, and code that looks almost the same.

use crate::support::SystemTest;

/// The fake Jev says that it is a real bug.
fn check(name: &str, rule: &'static str, question: &'static str, answer: f64) {
    SystemTest::with_case("built_in", name)
        .rules(rule)
        .jev_answers(question, answer)
        .scan()
        .assert_expected();
}

#[test]
fn open_redirect() {
    check("open_redirect", "open-redirect", "stays_here", 0.02);
}

#[test]
fn quoted_for_sql() {
    check("quoted_for_sql", "sql-injection", "fixed_list", 0.02);
}

#[test]
fn huge_allocation() {
    check("huge_allocation", "huge-allocation", "limited", 0.02);
}

#[test]
fn panic_on_input() {
    check("panic_on_input", "panic-on-input", "enough_data", 0.02);
}

#[test]
fn panic_at_a_fixed_place() {
    check(
        "panic_at_a_fixed_place",
        "panic-on-input",
        "only_ascii",
        0.02,
    );
}

#[test]
fn fixed_temp_file() {
    check("fixed_temp_file", "fixed-temp-file", "is_own", 0.02);
}

#[test]
fn secret_in_log() {
    check("secret_in_log", "secret-in-log", "is_secret", 0.98);
}

#[test]
fn incomplete_address_check() {
    check(
        "incomplete_address_check",
        "incomplete-address-check",
        "lets_in",
        0.02,
    );
}

#[test]
fn no_certificate_check() {
    check(
        "no_certificate_check",
        "no-certificate-check",
        "is_wanted",
        0.02,
    );
}

#[test]
fn endless_nesting() {
    check("endless_nesting", "endless-nesting", "limited", 0.02);
}

/// These two ask the model nothing.
#[test]
fn send_without_bound() {
    SystemTest::with_case("built_in", "send_without_bound")
        .rules("send-without-bound")
        .scan()
        .assert_expected();
}

#[test]
fn uninitialized_memory() {
    SystemTest::with_case("built_in", "uninitialized_memory")
        .rules("uninitialized-memory")
        .scan()
        .assert_expected();
}
