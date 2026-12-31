//! Checks which arms of a `match` can take a value.

mod support;

use support::messages;
use zeroday::sdk::{Code, FileCx, Findings, Kind};

const TYPES: &str = "
    use std::io::ErrorKind;
    use State::*;
    pub enum Error { Io(u8), Text { at: u8, by: State }, Done }
    pub enum State { Open, Shut(bool) }
    pub struct Pair { state: State, id: u8 }
    const LAST: State = State::Open;";

/// The patterns of the arms that `ask` gives for the first `match` in a function.
#[track_caller]
fn check_arms(
    arms: &str,
    expected: &[&str],
    ask: impl for<'a> Fn(Code<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) {
    let code = format!("{TYPES} fn f(e: Error, x: X) {{ match e {{ {arms} }} }}");
    let rule = move |cx: FileCx, out: &mut Findings| {
        let one = cx.find(|code| matches!(code.kind(), Kind::Match { .. }))[0];
        for arm in ask(one) {
            let Kind::Arm { pattern, .. } = *arm.kind() else {
                panic!("{arm:?}");
            };
            out.report(arm, arm.at(pattern).text());
        }
    };
    let found = messages(&[("src/lib.rs", &code)], rule);
    assert_eq!(found, expected, "{arms}");
}

#[test]
fn arms_for_all_others() {
    for (arms, expected) in [
        ("Error::Io(_) => a(), _ => b()", &["_"][..]),
        ("Error::Io(_) => a(), other => b(other)", &["other"]),
        ("Error::Io(_) => a(), ref other => b(other)", &["other"]),
        (
            "Error::Io(_) => a(), other if x => c(), _ => b()",
            &["other", "_"],
        ),
        (
            "Error::Io(..) => a(), Error::Text { .. } => b(), Error::Done => c()",
            &[],
        ),
        (
            "Error::Io(1) => a(), Error::Io(n) => b(), Error::Done => c()",
            &[],
        ),
        // Deeper in.
        (
            "Ok(x) => a(), Err(Error::Io(_)) => b(), Err(_) => c()",
            &["Err(_)"],
        ),
        (
            "Ok(x) => a(), Err(Error::Io(_)) => b(), Err(e) => c()",
            &["Err(e)"],
        ),
        ("Ok(x) => a(), Err(Error::Io(_)) => b(), _ => c()", &["_"]),
        ("(1, Error::Done) => a(), (_, x) => b()", &["(_, x)"]),
        ("(1, Error::Done) => a(), (_, Error::Io(_)) => b()", &[]),
        (
            "(1, Error::Done) => a(), (2, _) => b(), _ => c()",
            &["(2, _)", "_"],
        ),
        (
            "(1, Error::Done) => a(), (_, _) => b(), _ => c()",
            &["(_, _)"],
        ),
        ("(1, Error::Done) => a(), (2, ..) => b()", &["(2, ..)"]),
        (
            "Pair { state: State::Open, .. } => a(), Pair { state, .. } => b()",
            &["Pair { state, .. }"],
        ),
        (
            "Pair { state: State::Open, .. } => a(), Pair { id: 1, .. } => b()",
            &["Pair { id: 1, .. }"],
        ),
        (
            "Pair { state: State::Open, .. } => a(), Pair { state: State::Shut(_), .. } => b()",
            &[],
        ),
        (
            "Error::Text { by: State::Open, .. } => a(), Error::Text { .. } => b(), Error::Io(_) => c()",
            &["Error::Text { .. }"],
        ),
        // With `|` and `@`.
        ("Error::Io(_) | Error::Done => a(), _ => b()", &["_"]),
        (
            "Err(Error::Io(_)) => a(), Ok(_) | Err(_) => b()",
            &["Ok(_) | Err(_)"],
        ),
        ("e @ Error::Io(_) => a(), e @ _ => b()", &["e"]),
        ("e @ (Error::Io(_) | Error::Done) => a(), e => b()", &["e"]),
        // With `&` and brackets around it.
        ("&Error::Io(_) => a(), &_ => b()", &["&_"]),
        ("&Error::Io(_) => a(), &other => b()", &["other"]),
        (
            "Some(&Error::Io(_)) => a(), Some(&_) => b(), None => c()",
            &["Some(&_)"],
        ),
        ("Error::Io(_) => a(), (_) => b()", &["(_)"]),
        ("(Error::Io(_)) => a(), (((_))) => b()", &["(((_)))"]),
        ("Error::Io(_) => a(), (other) => b()", &["(other)"]),
        ("Error::Io(_) => a(), other @ (_) => b()", &["other @ (_)"]),
        ("(Error::Io(_),) => a(), (_,) => b(), _ => c()", &["(_,)"]),
        (
            "(Error::Done, ..) => a(), (.., false) => b(), _ => c()",
            &["(.., false)", "_"],
        ),
        // Nobody knows which part this is.
        ("[.., Error::Io(_)] => a(), _ => b()", &[]),
        // From an import, and from a library.
        ("Open => a(), _ => b()", &["_"]),
        ("Shut(_) => a(), _ => b()", &["_"]),
        ("ErrorKind::NotFound => a(), _ => b()", &["_"]),
        ("std::io::ErrorKind::NotFound => a(), _ => b()", &["_"]),
        ("lib::Shape::Round { size: 1 } => a(), _ => b()", &["_"]),
        ("IpAddr::V4(x) => a(), _ => b()", &["_"]),
        ("std::net::SocketAddr::V6(x) => a(), _ => b()", &["_"]),
        ("Limits::MAX => a(), _ => b()", &[]),
        ("Limits::B => a(), _ => b()", &[]),
        // These are no variants.
        ("Some(x) => a(), _ => b()", &[]),
        ("Ok(x) => a(), Err(_) => b()", &[]),
        ("1 => a(), _ => b()", &[]),
        ("\"a\" => a(), _ => b()", &[]),
        ("LAST => a(), _ => b()", &[]),
        ("u8::MAX => a(), _ => b()", &[]),
        ("Pair { id: 1, .. } => a(), _ => b()", &[]),
        ("_ => b()", &[]),
    ] {
        check_arms(arms, expected, |one| one.arms_for_others());
    }
}

#[test]
fn arms_for_a_variant() {
    for (arms, expected) in [
        (
            "Error::Io(_) => a(), Error::Done => b()",
            &["Error::Io(_)"][..],
        ),
        (
            "Error::Io(1) => a(), Error::Io(n) => b(), _ => c()",
            &["Error::Io(1)", "Error::Io(n)"],
        ),
        (
            "Error::Io(n) if n > 1 => a(), _ => c()",
            &["Error::Io(n)", "_"],
        ),
        ("Error::Done => a(), _ => c()", &["_"]),
        (
            "Error::Done => a(), other if x => b(), _ => c()",
            &["other", "_"],
        ),
        (
            "Error::Done | Error::Io(_) => a(), _ => c()",
            &["Error::Done | Error::Io(_)"],
        ),
        (
            "Ok(_) => a(), Err(Error::Done) => b(), Err(_) => c()",
            &["Err(_)"],
        ),
        (
            "Ok(_) => a(), Err(Error::Io(_)) => b(), Err(_) => c()",
            &["Err(Error::Io(_))"],
        ),
        (
            "(1, Error::Io(_)) => a(), _ => c()",
            &["(1, Error::Io(_))", "_"],
        ),
        // The type says what this is about.
        ("e if x => a(), _ => c()", &["e", "_"]),
        // Another enum.
        ("State::Open => a(), State::Shut(_) => c()", &[]),
    ] {
        check_arms(arms, expected, |one| one.arms_for("crate::Error::Io"));
    }
    let library = "ErrorKind::TimedOut => a(), ErrorKind::NotFound => b(), _ => c()";
    check_arms(library, &["ErrorKind::NotFound"], |one| {
        one.arms_for("std::io::ErrorKind::NotFound")
    });
    check_arms(library, &["_"], |one| {
        one.arms_for("std::io::ErrorKind::Other")
    });
}

/// Written by somebody who wants us to be slow.
#[test]
fn a_long_match_is_no_problem() {
    let arms = "(Error::Io(1), Error::Io(2)) => a(), ".repeat(5_000);
    check_arms(&format!("{arms} (x, _) => b()"), &["(x, _)"], |one| {
        one.arms_for_others()
    });
    let deep = format!("{}Error::Done{}", "Some(".repeat(60), ")".repeat(60));
    check_arms(&format!("{deep} => a(), _ => b()"), &["_"], |one| {
        one.arms_for_others()
    });
}
