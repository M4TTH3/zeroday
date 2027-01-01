//! Checks what a rule can find out about the code after a yes or a no.

use crate::support;
use zeroday::sdk::{Code, Exit, FileCx, Findings};

/// What can run after the first `check(..)` said this, and how the function can end then. A `?` at
/// the start says that nobody knows what this answer looks like.
fn after(yes: bool, ty: &str, body: &str) -> String {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let is_check = |code: Code| code.is_call() && code.name() == "check";
        let check = cx.find(is_check)[0];
        let answer = check.if_it_says(yes);
        let mut shown = Vec::new();
        if !answer.is_known() {
            shown.push("?".to_owned());
        }
        let after = answer.code_after(|_| false).into_iter();
        let calls = after.filter(|code| code.is_call() && code.name().len() == 1);
        shown.extend(calls.map(|call| call.name().to_owned()));
        let exits = answer.exits_without(|_| false).into_iter();
        shown.extend(exits.map(|exit| {
            let text = exit.code.text();
            let value = text.strip_prefix("return ").unwrap_or(text);
            format!("{:?} {value}", exit.kind)
        }));
        out.report(check, shown.join(", "));
    };
    let check = match ty {
        "" => "use lib::check;".to_owned(),
        ty => {
            let (start, ty) = match ty.strip_prefix("async ") {
                Some(ty) => ("async ", ty),
                None => ("", ty),
            };
            format!("{start}fn check(x: &X) -> {ty} {{ x.go() }}")
        }
    };
    let code = format!(
        "{check} struct User; enum Verdict {{ Fine, Denied }}
        enum Role {{ Admin, Guest(u8), Nobody }}
        async fn f(x: X, y: bool, k: Option<Role>, r: Role) -> Result<bool, E> {{ {body} }}"
    );
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

/// This is the example of `if_it_says`.
#[test]
fn a_loop_can_go_on_after_a_no() {
    for (body, expected) in [
        // The next key can be right.
        (
            "for k in x { if check(&k) { return Ok(()); } } Err(E)",
            false,
        ),
        (
            "for k in x { if !check(&k) { continue; } return Ok(()); } Err(E)",
            false,
        ),
        ("if !check(&x) { return Err(E); } Ok(())", false),
        // Nobody looks at the no of the last one.
        ("for k in x { check(&k); } Ok(())", true),
        (
            "for k in x { if check(&k) { return Ok(()); } } Ok(())",
            true,
        ),
        ("for k in x { if !check(&k) { log(); } a(k); } Ok(())", true),
        ("if !check(&x) { log(); } Ok(())", true),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let check = cx.calls("check")[0];
            let exits = check.if_it_says(false).exits_without(|code| code == check);
            out.report(check, exits.iter().any(Exit::ends_well).to_string());
        };
        let code = format!(
            "fn check(x: &X) -> bool {{ x.go() }} fn f(x: X) -> Result<(), E> {{ {body} }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.to_string()], "{body}");
    }
}

/// The type of the check, the code, and then what runs after a no and after a yes.
#[track_caller]
fn check_all(cases: &[(&str, &str, &str, &str)]) {
    check_all_with("", cases);
}

/// The same with some more functions of the project.
#[track_caller]
fn check_all_with(helpers: &str, cases: &[(&str, &str, &str, &str)]) {
    let mut wrong = String::new();
    for (ty, body, no, yes) in cases {
        for (is, expected) in [(false, no), (true, yes)] {
            let found = after(is, ty, &format!("{body} }} {helpers} fn last() {{"));
            if found != *expected {
                wrong += &format!("{ty}: {body}\n  {is}: {found}\n  not:  {expected}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn an_answer_decides_which_branch_runs() {
    check_all(&[
        (
            "bool",
            "if check(&x) { a() } else { b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "if !check(&x) { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "if y && check(&x) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "bool",
            "if check(&x) && y { return a(); } b()",
            "b, End b()",
            "a, b, Return a(), End b()",
        ),
        (
            "bool",
            "if check(&x) || y { return a(); } b()",
            "a, b, Return a(), End b()",
            "a, Return a()",
        ),
        (
            "bool",
            "if !(y || !check(&x)) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        ("bool", "check(&x); a()", "a, End a()", "a, End a()"),
        (
            "bool",
            "y || check(&x)",
            "End y || check(&x)",
            "End y || check(&x)",
        ),
        ("bool", "let _ = check(&x); a()", "a, End a()", "a, End a()"),
        // In another `if`.
        (
            "bool",
            "if y { if !check(&x) { return Err(E); } a(); } b()",
            "Error Err(E)",
            "a, b, End b()",
        ),
        (
            "bool",
            "if y { check(&x); } b()",
            "b, End b()",
            "b, End b()",
        ),
        (
            "async bool",
            "if !check(&x).await { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
    ]);
}

#[test]
fn a_guard_of_a_match_is_followed() {
    check_all(&[
        (
            "bool",
            "match k { Some(_) if check(&x) => {} Some(_) => return Err(E), None => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        // The second arm does not fit all of them.
        (
            "bool",
            "match k { Some(_) if check(&x) => {} Some(Role::Admin) => return Err(E), _ => {} } a()",
            "a, Error Err(E), End a()",
            "a, End a()",
        ),
        (
            "bool",
            "match r { Role::Admin if check(&x) => {} Role::Nobody => b(), Role::Admin => return Err(E), _ => c() } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "match r { Role::Guest(1) if check(&x) => {} Role::Guest(1) => return Err(E), Role::Guest(_) => b(), _ => c() } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        // Another part of it can be different.
        (
            "bool",
            "match r { Role::Guest(_) if check(&x) => {} Role::Guest(1) => return Err(E), Role::Guest(_) => b(), _ => c() } a()",
            "b, a, Error Err(E), End a()",
            "a, End a()",
        ),
        (
            "bool",
            "match r { r if check(&x) => a(), _ => b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "match y { true if check(&x) => a(), true => b(), false => c() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "match (y, k) { (true, Some(_)) if !check(&x) => return Err(E), (true, None) => b(), (_, Some(_)) => c(), _ => d() } a()",
            "Error Err(E)",
            "c, a, End a()",
        ),
        // Numbers and constants.
        (
            "bool",
            "match x.n { 1 if check(&x) => a(), 2 => b(), 1 => c(), _ => d() }",
            "c, End c()",
            "a, End a()",
        ),
        (
            "bool",
            "match x.n { 1 if check(&x) => a(), MAX => b(), _ => d() }",
            "b, d, End b(), End d()",
            "a, End a()",
        ),
        // Two constants can be the same number.
        (
            "bool",
            "match x.n { LOW if check(&x) => a(), MAX => b(), _ => d() }",
            "b, d, End b(), End d()",
            "a, End a()",
        ),
        // An earlier arm that did not fit.
        (
            "bool",
            "match k { None => b(), _ if check(&x) => a(), None => c(), _ => d() }",
            "d, End d()",
            "a, End a()",
        ),
    ]);
}

#[test]
fn an_answer_in_a_loop_can_change() {
    check_all(&[
        (
            "bool",
            "loop { if check(&x) { break; } a(); } b()",
            "a, b, End b()",
            "b, End b()",
        ),
        (
            "bool",
            "while !check(&x) { a(); } b()",
            "a, b, End b()",
            "b, End b()",
        ),
        (
            "bool",
            "for z in x { if !check(&z) { return Err(E); } a(); } b()",
            "Error Err(E)",
            "a, b, Error Err(E), End b()",
        ),
        (
            "bool",
            "for z in x { if !check(&z) { continue; } a(); } b()",
            "a, b, End b()",
            "a, b, End b()",
        ),
        // The loop starts after it.
        (
            "bool",
            "let ok = check(&x); loop { if ok { return a(); } b(); }",
            "b",
            "a, Return a()",
        ),
        (
            "bool",
            "loop { let ok = check(&x); if !ok { return b(); } if y { break; } } a()",
            "b, Return b()",
            "b, a, Return b(), End a()",
        ),
    ]);
}

#[test]
fn a_variable_keeps_the_answer() {
    check_all(&[
        (
            "bool",
            "let ok = check(&x); if !ok { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "let ok = y && check(&x); b(); if !ok { return Err(E); } a()",
            "b, Error Err(E)",
            "b, a, End a()",
        ),
        (
            "bool",
            "let ok = check(&x) && y; if !ok { return Err(E); } a()",
            "Error Err(E)",
            "a, Error Err(E), End a()",
        ),
        (
            "bool",
            "let bad = !check(&x); let worse = bad || y; if worse { return Err(E); } a()",
            "Error Err(E)",
            "a, Error Err(E), End a()",
        ),
        (
            "bool",
            "let ok = if y { check(&x) } else { b() }; if !ok { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "let ok; ok = check(&x); if !ok { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        // It can change, so both are possible.
        (
            "bool",
            "let mut ok = check(&x); ok |= y; if !ok { return Err(E); } a()",
            "?, a, Error Err(E), End a()",
            "?, a, Error Err(E), End a()",
        ),
        // Another variable with this name.
        (
            "bool",
            "let ok = check(&x); let ok = b(); if !ok { return Err(E); } a()",
            "b, a, Error Err(E), End a()",
            "b, a, Error Err(E), End a()",
        ),
        (
            "Result<(), E>",
            "let done = check(&x); if done.is_err() { return b(); } a()",
            "b, Return b()",
            "a, End a()",
        ),
    ]);
}

#[test]
fn errors_and_missing_values_are_a_no() {
    check_all(&[
        (
            "Result<(), E>",
            "check(&x)?; a()",
            "Error check(&x)?",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "check(&x); a()",
            "a, End a()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "check(&x).unwrap(); a()",
            "Panic check(&x).unwrap()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "check(&x).map_err(E::from)?; a()",
            "Error check(&x).map_err(E::from)?",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "check(&x).ok(); a()",
            "a, End a()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "if let Err(e) = check(&x) { b(); } a()",
            "b, a, End a()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "if check(&x).is_err() { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "match check(&x) { Ok(()) => a(), Err(e) => b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "match check(&x) { Err(_) => {} _ => return a() } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Option<User>",
            "let Some(user) = check(&x) else { return Err(E); }; a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "Option<User>",
            "let user = check(&x).ok_or(E)?; a()",
            "Error check(&x).ok_or(E)?",
            "a, End a()",
        ),
        (
            "Option<User>",
            "let user = match check(&x) { Some(user) => user, None => return Err(E) }; a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "Option<User>",
            "if let Some(user) = check(&x) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Option<User>",
            "while let Some(user) = check(&x) { a(); } b()",
            "b, End b()",
            "a, b, End b()",
        ),
        (
            "Result<User, E>",
            "let user = check(&x).unwrap_or_default(); a()",
            "a, End a()",
            "a, End a()",
        ),
        // It is the caller who has to look at it.
        (
            "Result<bool, E>",
            "check(&x)",
            "End check(&x), Error check(&x)",
            "End check(&x)",
        ),
        (
            "Result<(), E>",
            "return check(&x);",
            "Error check(&x)",
            "Return check(&x)",
        ),
        (
            "Result<(), E>",
            "check(&x).map(|_| true)",
            "Error check(&x).map(|_| true)",
            "End check(&x).map(|_| true)",
        ),
    ]);
}

#[test]
fn a_bool_can_be_in_a_result() {
    check_all(&[
        (
            "Result<bool, E>",
            "check(&x)?; a()",
            "a, Error check(&x)?, End a()",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "if !check(&x)? { return Err(E); } a()",
            "Error check(&x)?, Error Err(E)",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "if check(&x).is_err() { return Err(E); } a()",
            "a, Error Err(E), End a()",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "if check(&x).unwrap_or(false) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Result<bool, E>",
            "if check(&x).unwrap_or(true) { return a(); } b()",
            "a, b, Return a(), End b()",
            "a, Return a()",
        ),
        (
            "Result<bool, E>",
            "if check(&x).is_ok_and(|ok| ok) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Result<bool, E>",
            "if check(&x) == Ok(true) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Result<bool, E>",
            "match check(&x) { Ok(true) => a(), Ok(false) => b(), Err(_) => c() }",
            "b, c, End b(), End c()",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "let Ok(ok) = check(&x) else { return b(); }; if ok { a() } else { c() }",
            "b, c, Return b(), End c()",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "if let Ok(true) = check(&x) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Result<Option<User>, E>",
            "let Some(user) = check(&x)? else { return b(); }; a()",
            "b, Error check(&x)?, Return b()",
            "a, End a()",
        ),
    ]);
}

#[test]
fn macros_can_ask_too() {
    check_all(&[
        (
            "bool",
            "assert!(check(&x)); a()",
            "Panic assert!(check(&x))",
            "a, End a()",
        ),
        (
            "bool",
            "assert!(!check(&x), \"no\"); a()",
            "a, End a()",
            "Panic assert!(!check(&x), \"no\")",
        ),
        (
            "bool",
            "assert_eq!(check(&x), true); a()",
            "Panic assert_eq!(check(&x), true)",
            "a, End a()",
        ),
        (
            "bool",
            "assert_ne!(false, check(&x)); a()",
            "Panic assert_ne!(false, check(&x))",
            "a, End a()",
        ),
        // Not in a release build.
        (
            "bool",
            "debug_assert!(check(&x)); a()",
            "a, Panic debug_assert!(check(&x)), End a()",
            "a, Panic debug_assert!(check(&x)), End a()",
        ),
        (
            "bool",
            "anyhow::ensure!(check(&x)); a()",
            "Error anyhow::ensure!(check(&x))",
            "a, End a()",
        ),
        (
            "Option<User>",
            "if matches!(check(&x), Some(_)) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Option<User>",
            "if !matches!(check(&x), None) { return a(); } b()",
            "b, End b()",
            "a, Return a()",
        ),
        (
            "Result<bool, E>",
            "let ok = matches!(check(&x), Ok(true)); if ok { a() } else { b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "Option<Role>",
            "if matches!(check(&x), Some(Role::Admin)) { return a(); } b()",
            "?, a, b, Return a(), End b()",
            "?, a, b, Return a(), End b()",
        ),
    ]);
}

/// If we do not know what a no is, everything can run.
#[test]
fn some_answers_are_not_known() {
    check_all(&[
        (
            "Verdict",
            "match check(&x) { Verdict::Fine => a(), Verdict::Denied => b() }",
            "?, a, b, End a(), End b()",
            "?, a, b, End a(), End b()",
        ),
        (
            "(bool, u8)",
            "if check(&x).0 { a() } else { b() }",
            "?, a, b, End a(), End b()",
            "?, a, b, End a(), End b()",
        ),
        ("()", "check(&x); a()", "?, a, End a()", "?, a, End a()"),
        // The code says what it is.
        (
            "",
            "if check(&x) { a() } else { b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "",
            "if check(&x)? { a() } else { b() }",
            "b, Error check(&x)?, End b()",
            "a, End a()",
        ),
        // There could be a `false` in the `Ok`.
        (
            "",
            "if check(&x).is_err() { b() } else { a() }",
            "?, b, a, End b(), End a()",
            "?, a, End a()",
        ),
        (
            "",
            "check(&x)?; a()",
            "?, a, Error check(&x)?, End a()",
            "?, a, End a()",
        ),
        (
            "",
            "let user = check(&x)?; a()",
            "?, a, Error check(&x)?, End a()",
            "?, a, End a()",
        ),
        (
            "",
            "let user = check(&x)?; log(user.name); a()",
            "Error check(&x)?",
            "a, End a()",
        ),
    ]);
}

/// Where it would be easy to say too much. If we miss a way, nobody hears about it.
#[test]
fn it_does_not_claim_too_much() {
    let both = "a, Error Err(E), End a()";
    for body in [
        "let ok = check(&x); #[cfg(unix)] let ok = true; if !ok { return Err(E); } a()",
        "let ok = check(&x); let ok = ok || y; if !ok { return Err(E); } a()",
        "let ok = check(&x) || y; if !ok { return Err(E); } a()",
        "if let Some(ref mut ok) = Some(check(&x)) { *ok = true; if !*ok { return Err(E); } } a()",
        "let ok = x.own(check(&x)); if !ok { return Err(E); } a()",
        "let (_, ok) = (check(&x), y); if !ok { return Err(E); } a()",
        "let (.., ok) = (check(&x), y); if !ok { return Err(E); } a()",
        "#[cfg(unix)] if !check(&x) { return Err(E); } a()",
        "match check(&x) { #[cfg(unix)] false => return Err(E), _ => {} } a()",
        "match check(&x) { ok if y => {} _ => return Err(E) } a()",
        "while y { if x.go(check(&x)) { return Err(E); } } a()",
    ] {
        // Here it says what runs if the check is there.
        let is_there = body.starts_with("#[cfg");
        // It does not know what somebody made of the answer.
        let is_lost = body.contains("x.") || body.contains("*ok = true");
        let expected = match (is_there, is_lost) {
            (true, _) => "Error Err(E)".to_owned(),
            (_, true) => format!("?, {both}"),
            _ => both.to_owned(),
        };
        assert_eq!(after(false, "bool", body), expected, "{body}");
    }
}

#[test]
fn the_last_value_is_an_exit_too() {
    check_all(&[
        (
            "Result<bool, E>",
            "check(&x)?",
            "End check(&x)?, Error check(&x)?",
            "End check(&x)?",
        ),
        (
            "Result<bool, E>",
            "Ok(check(&x)?)",
            "Error check(&x)?, End Ok(check(&x)?)",
            "End Ok(check(&x)?)",
        ),
        (
            "Result<bool, E>",
            "a(); let ok = check(&x)?; Ok(ok)",
            "Error check(&x)?, End Ok(ok)",
            "End Ok(ok)",
        ),
        (
            "Result<bool, E>",
            "let done = check(&x); b(); done",
            "b, End done, Error done",
            "b, End done",
        ),
        (
            "Result<bool, E>",
            "return Err(check(&x).unwrap_err());",
            // It panics for an `Ok(false)`.
            "Panic check(&x).unwrap_err(), Error Err(check(&x).unwrap_err())",
            "Panic check(&x).unwrap_err()",
        ),
        (
            "bool",
            "if check(&x) { Ok(a()) } else { Err(b()) }",
            "b, Error Err(b())",
            "a, End Ok(a())",
        ),
    ]);
}

#[test]
fn closures_and_blocks_have_ways_of_their_own() {
    check_all(&[
        (
            "bool",
            "x.each(|z| { if !check(&x) { return a(); } b() }); c()",
            "a, Return a()",
            "b, End b()",
        ),
        (
            "bool",
            "spawn(async move { if !check(&x) { return a(); } b() }); c()",
            "a, Return a()",
            "b, End b()",
        ),
        (
            "bool",
            "let ok = check(&x); x.each(|z| if ok { a() }); if !ok { return b(); } c()",
            "b, Return b()",
            "c, End c()",
        ),
        (
            "bool",
            "'out: { if !check(&x) { break 'out; } a(); } b()",
            "b, End b()",
            "a, b, End b()",
        ),
        (
            "bool",
            "let z = unsafe { check(&x) }; if z { a() } else { b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "if y { b() } else if check(&x) { a() } else { c() }",
            "c, End c()",
            "a, End a()",
        ),
        (
            "bool",
            "let Some(z) = check(&x).then(|| 1) else { return b(); }; a()",
            "b, Return b()",
            "a, End a()",
        ),
        (
            "bool",
            "check(&x).then_some(()).ok_or(E)?; a()",
            "Error check(&x).then_some(()).ok_or(E)?",
            "a, End a()",
        ),
    ]);
}

#[test]
fn the_check_can_be_in_a_macro_or_wait() {
    check_all(&[
        // Nobody knows what an own macro does with it. It can have a `return`.
        (
            "bool",
            "own!(check(&x)); a()",
            "?, a, End a()",
            "?, a, End a()",
        ),
        (
            "bool",
            "let ok = check(&x); own!(ok); if !ok { return b(); } a()",
            "?, b, Return b()",
            "?, a, End a()",
        ),
        (
            "bool",
            "println!(\"{}\", check(&x)); a()",
            "a, End a()",
            "a, End a()",
        ),
        (
            "async bool",
            "let ok = check(&x); b(); if !ok.await { return Err(E); } a()",
            "b, Error Err(E)",
            "b, a, End a()",
        ),
    ]);
}

/// We do not follow an answer into a branch of `select!`, so both ways are there, and it says that it
/// does not know.
#[test]
fn select_gives_too_many_ways() {
    let body = "tokio::select! { ok = check(&x) => { if ok { a() } else { b() } } _ = c() => {} }";
    for is in [false, true] {
        let found = after(is, "async bool", body);
        assert!(found.starts_with("?, a, b, c, End"), "{is}: {found}");
    }
}

/// A rule can ask about a condition as well, as it gets it from `conditions`.
#[test]
fn a_condition_has_an_answer() {
    for (body, code, no, yes) in [
        ("if x.n == 1 { a() } else { b() }", "x.n == 1", "b", "a"),
        (
            "if x.n > 1 && y { a() } else { b() }",
            "x.n > 1",
            "b",
            "a b",
        ),
        (
            "if let Some(z) = k { a() } else { b() }",
            "let Some(z) = k",
            "b",
            "a",
        ),
        (
            "if let Some(z) = k { a(); } if k.is_some() { b() } else { c() }",
            "let Some(z) = k",
            "c",
            "a b",
        ),
        (
            "match k { Some(z) => a(), None => b() }",
            "Some(z)",
            "b",
            "a",
        ),
        ("match x.n { 1 => a(), 2 => b(), _ => c() }", "2", "c", "b"),
        (
            "match x.n { 1 => a(), z @ 2..=3 => if z { b() } else { d() }, _ => c() }",
            "z @ 2..=3",
            "c",
            "b d",
        ),
        (
            "let Some(z) = k else { return b(); }; a()",
            "let Some(z) = k else { return b(); };",
            "b",
            "a",
        ),
        ("assert_eq!(x.n, 1); a()", "assert_eq!(x.n, 1)", "", "a"),
        (
            "if matches!(k, Some(1)) { a() } else { b() }",
            "matches!(k, Some(1))",
            "b",
            "a",
        ),
        ("if y { a() } else { b() }", "y", "b", "a"),
        ("b(); if y { a() } else { c() }", "y: bool", "b c", "b a"),
    ] {
        for (is, expected) in [(false, no), (true, yes)] {
            let rule = move |cx: FileCx, out: &mut Findings| {
                let mut all = cx.find(|found| found.text() == code);
                let asked = all.pop().unwrap();
                let answer = asked.if_it_says(is);
                assert!(answer.is_known(), "{body}");
                let after = answer.code_after(|_| false).into_iter();
                let calls = after.filter(|code| code.is_call() && code.name().len() == 1);
                let calls: Vec<&str> = calls.map(|call| call.name()).collect();
                out.report(asked, calls.join(" "));
            };
            let file = format!("fn f(x: X, y: bool, k: Option<u8>) -> R {{ {body} }}");
            let found = support::messages(&[("src/lib.rs", &file)], rule);
            assert_eq!(found, [expected], "{is}: {body}");
        }
    }
}

/// A plain `true` and `false` are asked for as any other pattern.
#[test]
fn a_match_can_be_about_true_and_false() {
    check_all(&[
        (
            "bool",
            "match check(&x) { true => a(), false => b() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "match check(&x) { false => b(), true => a() }",
            "b, End b()",
            "a, End a()",
        ),
        (
            "bool",
            "match check(&x) { false => return Err(E), true => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "match check(&x) { false => return Err(E), _ => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "match !check(&x) { true => return Err(E), false => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "if matches!(check(&x), false) { return Err(E); } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "let ok = check(&x); match ok { false => return Err(E), true => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "async bool",
            "match check(&x).await { false => return Err(E), true => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            "match check(&x)? { true => a(), false => b() }",
            "b, Error check(&x)?, End b()",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            "match check(&x).is_ok() { false => return Err(E), true => {} } a()",
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "bool",
            "match (check(&x), y) { (true, _) => a(), (false, true) => b(), _ => c() }",
            "b, c, End b(), End c()",
            "a, End a()",
        ),
        (
            "bool",
            "match check(&x) { true if y => a(), true => b(), false => c() }",
            "c, End c()",
            "a, b, End a(), End b()",
        ),
        // The pattern itself is what somebody asks about.
        (
            "bool",
            "match y { true if check(&x) => a(), false => b(), true => c() }",
            "c, End c()",
            "a, End a()",
        ),
    ]);
}

/// A value behind a `&mut` can change, although the variable is not `mut`.
#[test]
fn a_borrowed_value_can_change() {
    let run = |inputs: &str, body: &str| {
        let rule = |cx: FileCx, out: &mut Findings| {
            let check = cx.calls("check")[0];
            let after = check.if_it_says(false).code_after(|_| false).into_iter();
            let calls = after.filter(|code| code.is_call() && code.name().len() == 1);
            out.report(check, calls.map(|call| call.name()).collect::<String>());
        };
        let code = format!(
            "struct User; fn check(user: &User) -> bool {{ user.go() }}
            fn reset(user: &mut Option<User>) {{ *user = None; }} fn look(user: &Option<User>) {{}}
            fn f({inputs}) -> R {{ {body} Ok(()) }}"
        );
        support::messages(&[("src/lib.rs", &code)], rule).remove(0)
    };
    let mutable = "opt: &mut Option<User>";
    let body = |change: &str| {
        format!(
            "match opt {{ Some(s) if check(s) => return Ok(()), _ => {{ {change} }} }}
            if let Some(s) = opt {{ return b(); }} a();"
        )
    };
    for (inputs, change, expected) in [
        (mutable, "opt.take();", "ba"),
        (mutable, "*opt = None;", "ba"),
        (mutable, "reset(opt);", "ba"),
        (mutable, "lib::frob(opt);", "ba"),
        ("opt: &Option<User>", "look(opt);", "b"),
        ("mut opt: Option<User>", "opt.take();", "ba"),
    ] {
        assert_eq!(run(inputs, &body(change)), expected, "{inputs}: {change}");
    }
    let some = |inputs: &str, change: &str| {
        let body = format!(
            "match opt {{ Some(s) if check(s) => return Ok(()), Some(_) => {{ {change} }} None => return c() }}
            if let Some(s) = opt {{ return b(); }} a();"
        );
        run(inputs, &body)
    };
    assert_eq!(some(mutable, "opt.take();"), "ba");
    assert_eq!(some("opt: &Option<User>", "look(opt);"), "b");
    check_all(&[
        (
            "Option<User>",
            "let s = &mut check(&x); s.get_or_insert(User); if s.is_none() { return b(); } a()",
            "?, b, a, Return b(), End a()",
            "?, b, a, Return b(), End a()",
        ),
        (
            "Option<User>",
            "let s = &check(&x); if s.is_none() { return b(); } a()",
            "b, Return b()",
            "a, End a()",
        ),
    ]);
}

#[test]
fn a_closure_can_give_more_than_its_last_value() {
    let soft = "{ if e.soft() { return true; } false }";
    let hard = "{ log(e); false }";
    check_all(&[
        (
            "Result<bool, E>",
            &format!(
                "let ok = check(&x).unwrap_or_else(|e| {soft}); if !ok {{ return Err(E); }} a()"
            ),
            "a, Error Err(E), End a()",
            "a, End a()",
        ),
        (
            "Result<bool, E>",
            &format!(
                "let ok = check(&x).unwrap_or_else(|e| {hard}); if !ok {{ return Err(E); }} a()"
            ),
            "Error Err(E)",
            "a, End a()",
        ),
        (
            "Result<(), E>",
            &format!(
                "let ok = check(&x).map_or_else(|e| {soft}, |_| true); if !ok {{ return Err(E); }} a()"
            ),
            "a, Error Err(E), End a()",
            "a, Error Err(E), End a()",
        ),
        (
            "Result<(), E>",
            &format!(
                "let ok = check(&x).map_or_else(|e| {hard}, |_| true); if !ok {{ return Err(E); }} a()"
            ),
            "Error Err(E)",
            "a, Error Err(E), End a()",
        ),
        (
            "Result<(), E>",
            "check(&x).or_else(|e| { if e.soft() { return Ok(()); } Err(e) })?; a()",
            "a, Error check(&x).or_else(|e| { if e.soft() { return Ok(()); } Err(e) })?, End a()",
            "a, End a()",
        ),
    ]);
}

/// Only an `Err` is an error for the caller. A `None` can be what a search did not find.
#[test]
fn a_none_at_the_end_is_no_error() {
    check_all(&[
        (
            "bool",
            "if !check(&x) { return None; } Some(a())",
            "Return None",
            "a, End Some(a())",
        ),
        (
            "Option<User>",
            "check(&x)",
            "End check(&x)",
            "End check(&x)",
        ),
        (
            "Result<(), E>",
            "check(&x).err()",
            "End check(&x).err()",
            "End check(&x).err()",
        ),
        (
            "Result<(), E>",
            "check(&x).ok()",
            "End check(&x).ok()",
            "End check(&x).ok()",
        ),
        (
            "Option<User>",
            "check(&x).ok_or(E)",
            "Error check(&x).ok_or(E)",
            "End check(&x).ok_or(E)",
        ),
        (
            "Result<(), E>",
            "check(&x).map_err(E::from)",
            "Error check(&x).map_err(E::from)",
            "End check(&x).map_err(E::from)",
        ),
        // This one leaves early, and `exits_without` calls it an error too.
        (
            "Option<User>",
            "check(&x)?; a()",
            "Error check(&x)?",
            "a, End a()",
        ),
    ]);
}

/// A library can give a `Result<bool, _>`, and then a `false` is an `Ok`.
#[test]
fn a_question_mark_does_not_say_that_no_bool_is_in_it() {
    let both = |check: &str| format!("?, a, Error {check}, End a()");
    for (body, expected) in [
        ("check(&x)?; a()", both("check(&x)?")),
        ("let _ = check(&x)?; a()", both("check(&x)?")),
        (
            "check(&x).unwrap(); a()",
            "?, a, Panic check(&x).unwrap(), End a()".to_owned(),
        ),
        (
            "if check(&x).is_ok() { a() }",
            "?, a, End if check(&x).is_ok() { a() }".to_owned(),
        ),
    ] {
        assert_eq!(after(false, "", body), expected, "{body}");
    }
    // Here the code says that there is none.
    for body in [
        "let user = check(&x)?; log(user.name); a()",
        "check(&x)?.go(); a()",
    ] {
        assert_eq!(after(false, "", body), "Error check(&x)?", "{body}");
    }
}

/// `map` and `then` of a future get what it gives, so they are not the ones of a `Result`. Nobody
/// knows what their closures make of it.
#[test]
fn a_future_has_other_methods() {
    let both = "?, a, Error Err(E), End a()";
    for (ty, body, expected) in [
        (
            "async bool",
            "let ok = check(&x).then(|ok| async move { Some(ok) }).await; if ok.is_none() { return Err(E); } a()",
            both,
        ),
        (
            "async bool",
            "let ok = check(&x).map(|ok| !ok).await; if ok { return Err(E); } a()",
            both,
        ),
        (
            "async bool",
            "let ok = check(&x).boxed().await; if !ok { return Err(E); } a()",
            "Error Err(E)",
        ),
        (
            "async bool",
            "let ok = check(&x).fuse().await; if !ok { return Err(E); } a()",
            "Error Err(E)",
        ),
        (
            "async Result<(), E>",
            "check(&x).map(|r| r.or(Ok(()))).await?; a()",
            "?, a, Error check(&x).map(|r| r.or(Ok(()))).await?, End a()",
        ),
        (
            "async Result<(), E>",
            "check(&x).map_ok(|r| 1).await?; a()",
            "?, a, Error check(&x).map_ok(|r| 1).await?, End a()",
        ),
        (
            "async Result<(), E>",
            "check(&x).timeout(d).await??; a()",
            "?, a, Error check(&x).timeout(d).await?, Error check(&x).timeout(d).await??, End a()",
        ),
        (
            "async Result<(), E>",
            "Job::new(1, check(&x)).await?; a()",
            "?, a, Error Job::new(1, check(&x)).await?, End a()",
        ),
        (
            "async Result<(), E>",
            "Later::new(check(&x)).await?; a()",
            "?, a, Error Later::new(check(&x)).await?, End a()",
        ),
        (
            "async Result<(), E>",
            "Box::pin(check(&x)).await?; a()",
            "Error Box::pin(check(&x)).await?",
        ),
        // These only change the error.
        (
            "async Result<(), E>",
            "check(&x).map_err(E::from).await?; a()",
            "Error check(&x).map_err(E::from).await?",
        ),
        (
            "async Result<(), E>",
            "let later = check(&x).err_into(); if let Err(e) = later.await { return Err(e); } a()",
            "Error Err(e)",
        ),
        (
            "async Result<(), E>",
            "tokio::try_join!(check(&x).inspect_err(log), b())?; a()",
            "b, Error tokio::try_join!(check(&x).inspect_err(log), b())?",
        ),
        (
            "async Result<(), E>",
            "check(&x).await.map(|r| 1)?; a()",
            "Error check(&x).await.map(|r| 1)?",
        ),
    ] {
        let own = "impl Later { async fn new(later: L) -> R { lib::later(later) } }";
        let code = format!("{body} }} {own} fn last() {{");
        assert_eq!(after(false, ty, &code), expected, "{body}");
    }
}

/// A `Decision { allowed: false }` in an `Ok` is a no that we do not look for.
#[test]
fn a_struct_can_have_the_answer_in_it() {
    let run = |types: &str, ty: &str| {
        let rule = |cx: FileCx, out: &mut Findings| {
            let answer = cx.calls("check")[0].if_it_says(false);
            let after = answer.code_after(|_| false).into_iter();
            let goes_on = after.filter(|code| code.is_call_to("a")).count() > 0;
            out.report(
                cx.calls("check")[0],
                format!("{} {goes_on}", answer.is_known()),
            );
        };
        let code = format!(
            "{types} fn check(x: &X) -> {ty} {{ x.go() }} fn f(x: X) -> R {{ let d = check(&x)?; a() }}"
        );
        support::messages(&[("src/lib.rs", &code)], rule).remove(0)
    };
    for (types, ty, expected) in [
        (
            "struct Decision { allowed: bool }",
            "Result<Decision, E>",
            "false true",
        ),
        ("struct Allowed(bool);", "Result<Allowed, E>", "false true"),
        (
            "enum Verdict { Fine, Denied } struct Decision { verdict: Verdict }",
            "Result<Decision, E>",
            "false true",
        ),
        (
            "struct User { name: String, id: u8 }",
            "Result<User, E>",
            "true false",
        ),
        (
            "struct User { name: String, id: u8 }",
            "Option<User>",
            "true false",
        ),
    ] {
        assert_eq!(run(types, ty), expected, "{types} {ty}");
    }
}

/// A method of the project can do anything, also if it is called like one of a `Result`.
#[test]
fn an_own_method_is_not_one_of_a_result() {
    let rule = |cx: FileCx, out: &mut Findings| {
        let after = cx.calls("check")[0].if_it_says(false).code_after(|_| false);
        let calls = after.into_iter();
        let calls = calls.filter(|code| code.is_call() && code.name().len() == 1);
        out.report(
            cx.calls("check")[0],
            calls.map(|call| call.name()).collect::<String>(),
        );
    };
    for (own, expected) in [
        ("impl Turn for bool { fn ok(self) -> bool { !self } }", "a"),
        (
            "impl Turn for bool { fn ok(self) -> bool { lib::turn(self) } }",
            "ab",
        ),
        ("", "b"),
    ] {
        let code = format!(
            "trait Turn {{ fn ok(self) -> bool; }} {own} fn check(x: &X) -> bool {{ x.go() }}
            fn f(x: X) {{ if check(&x).ok() {{ a() }} else {{ b() }} }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected], "{own}");
    }
}

/// Written by somebody who wants us to be slow.
#[test]
fn many_answers_are_no_problem() {
    let count = 3_000;
    let steps = |step: &dyn Fn(usize) -> String| (1..count).map(step).collect::<String>();
    let last = count - 1;
    let copies = steps(&|n| format!("let b{n} = b{} && y; ", n - 1));
    let deep = format!("{}check(&x){}", "Some(".repeat(50), ")".repeat(50));
    for body in [
        format!("let b0 = check(&x); {copies} if b{last} {{ a(); }}"),
        format!(
            "let ok = check(&x); {}",
            "if !ok { return b(); } ".repeat(count)
        ),
        format!(
            "let ok = check(&x); match x {{ {} _ => ok }}",
            "1 => ok, ".repeat(count)
        ),
        format!(
            "match x {{ _ if check(&x) => {{}} {} _ => a() }}",
            "1 => b(), ".repeat(count)
        ),
        format!("{} check(&x); a()", "if y { return b(); } ".repeat(count)),
        format!(
            "let z = {deep}; {}",
            "if let Some(Some(_)) = z { b(); }".repeat(count)
        ),
    ] {
        after(false, "bool", &body);
    }
    // One question for each of them.
    let rule = |cx: FileCx, out: &mut Findings| {
        for check in cx.calls("check") {
            let no = check.if_it_says(false);
            let count = no.exits_without(|_| false).len();
            if count != 1 || !no.is_known() {
                out.report(check, "goes on");
            }
        }
    };
    let all = count / 3;
    for (line, count, is_known) in [
        ("if !check(&x) { return Err(E); } ", all, true),
        ("deny(check(&x))?; ", all, true),
        ("lib::deny(check(&x))?; ", all, false),
        (
            "if !check(&x) { n += 1; } if n > 3 { return Err(E); } ",
            200,
            false,
        ),
        (
            "if check(&x) { x.s.ok = true; } if !x.s.ok { return Err(E); } ",
            200,
            false,
        ),
        // What changes for each check has nothing to do with the answer.
        ("n += 1; if !check(&n) { return Err(E); } ", 200, true),
        ("n += 1; if !check(&x) { return Err(E); } ", 200, true),
        (
            "let mut one = 1; one += 1; if !check(&x) { return Err(E); } ",
            200,
            true,
        ),
        // Each of them has too many uses to look at all of them.
        ("all.push(check(&x)); ", all, false),
        ("x.s.all.push(check(&x)); ", all, false),
        ("OK.store(check(&x), Relaxed); ", all, false),
        (
            "x.ok = check(&x); if x.is_bad() { return Err(E); } ",
            200,
            false,
        ),
        // Another field each time.
        (
            "x.ok_# = check(&x); if x.is_bad() { return Err(E); } ",
            300,
            false,
        ),
        ("tokio::spawn(must(check(&x))); ", all, true),
        ("info!(\"{}\", check(&x)); ", all, true),
    ] {
        let expected = if is_known { 0 } else { count };
        let lines = (0..count).map(|n| line.replace('#', &n.to_string()));
        let body: String = lines.collect();
        let code = format!(
            "fn check(x: &X) -> bool {{ x.y }} fn deny(ok: bool) -> R {{ if ok {{ Ok(()) }} else {{ Err(E) }} }}
            async fn must(ok: bool) {{ assert!(ok) }}
            fn f(x: X) -> R {{ let mut n = 0; let mut all = Vec::new(); {body} go() }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found.len(), expected, "{line}");
    }
}

/// What comes after a no, for a check with this type and some more functions of the project.
#[track_caller]
fn after_no_with(helpers: &str, cases: &[(&str, &str, &str)]) {
    let mut wrong = String::new();
    for (ty, body, expected) in cases {
        let found = after(false, ty, &format!("{body} }} {helpers} fn last() {{"));
        if found != *expected {
            wrong += &format!("{ty}: {body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// The most usual one is a trait for a `Result` that makes another error of it.
#[test]
fn a_function_of_the_project_gets_the_answer() {
    let helpers = "
        trait MapResult<S> { fn map_res(self, text: &str) -> Result<S, E>; }
        impl<S, F: Into<E>> MapResult<S> for Result<S, F> {
            fn map_res(self, text: &str) -> Result<S, E> { self.map_err(|e| e.into().with(text)) }
        }
        trait OrDeny { fn or_deny(self) -> Result<(), E>; fn swapped(self) -> bool; fn must(self); }
        impl OrDeny for bool {
            fn or_deny(self) -> Result<(), E> { if self { Ok(()) } else { Err(E::Denied) } }
            fn swapped(self) -> bool { !self }
            fn must(self) { assert!(self, \"no\") }
        }
        trait Forget { fn forget(self) -> Result<(), E>; fn matched(self) -> Option<u8>; }
        impl<S> Forget for Result<S, E> {
            fn forget(self) -> Result<(), E> { if let Err(e) = self { warn!(\"{e}\"); } Ok(()) }
            fn matched(self) -> Option<u8> { let _ = self.ok()?; Some(1) }
        }
        fn ensure(ok: bool, text: &str) -> Result<(), E> { if !ok { return Err(E::new(text)); } Ok(()) }
        async fn deny(answer: Result<(), E>) -> Result<(), E> {
            match answer { Ok(()) => Ok(()), Err(e) => { log(&e).await; Err(e) } }
        }
        fn audit(db: &Db, ok: bool) -> Result<(), E> { db.write(ok)?; Ok(()) }
        fn deep(answer: Result<(), E>) -> Result<(), E> { answer.map_res(\"deep\") }
        fn kept(ok: bool) -> Result<(), E> {
            let mut bad = None;
            if !ok { bad = Some(E); }
            if let Some(e) = bad { return Err(e); }
            Ok(())
        }
        fn noted(ok: bool, db: &mut Db) -> Result<(), E> { db.count += 1; db.open()?; Ok(()) }
        fn sometimes(ok: bool, y: bool) -> Result<(), E> { if ok || y { Ok(()) } else { Err(E) } }
    ";
    let both = |code: &str| format!("a, Error {code}, End a()");
    after_no_with(
        helpers,
        &[
            (
                "Result<(), E>",
                "check(&x).map_res(\"wrong\")?; a()",
                "Error check(&x).map_res(\"wrong\")?",
            ),
            (
                "async Result<(), E>",
                "check(&x).await.map_res(\"wrong\")?; a()",
                "Error check(&x).await.map_res(\"wrong\")?",
            ),
            (
                "Result<(), E>",
                "let r = check(&x).map_res(\"wrong\"); r?; a()",
                "Error r?",
            ),
            (
                "Result<bool, E>",
                "if !check(&x).map_res(\"\")? { return Err(E); } a()",
                "Error check(&x).map_res(\"\")?, Error Err(E)",
            ),
            (
                "bool",
                "check(&x).or_deny()?; a()",
                "Error check(&x).or_deny()?",
            ),
            (
                "bool",
                "let ok = check(&x); ensure(ok, \"no\")?; a()",
                "Error ensure(ok, \"no\")?",
            ),
            ("bool", "ensure(!check(&x), \"no\")?; a()", "a, End a()"),
            (
                "bool",
                "if check(&x).swapped() { return Err(E); } a()",
                "Error Err(E)",
            ),
            ("bool", "check(&x).must(); a()", "Panic check(&x).must()"),
            (
                "Result<(), E>",
                "deny(check(&x)).await?; a()",
                "Error deny(check(&x)).await?",
            ),
            // They look at it and go on.
            ("Result<(), E>", "check(&x).forget()?; a()", "a, End a()"),
            (
                "Result<(), E>",
                "check(&x).matched().unwrap(); a()",
                "Panic check(&x).matched().unwrap()",
            ),
            // The `?` is about something else, or both can be.
            (
                "bool",
                "let ok = check(&x); audit(&x.db, ok)?; a()",
                &both("audit(&x.db, ok)?"),
            ),
            (
                "bool",
                "sometimes(check(&x), y)?; a()",
                &both("sometimes(check(&x), y)?"),
            ),
            (
                "bool",
                "noted(check(&x), &mut x.db)?; a()",
                &both("noted(check(&x), &mut x.db)?"),
            ),
            // A variable has it.
            (
                "bool",
                "kept(check(&x))?; a()",
                &format!("?, {}", both("kept(check(&x))?")),
            ),
            // It only looks into one function, and then it has to say so.
            (
                "Result<(), E>",
                "deep(check(&x))?; a()",
                &format!("?, {}", both("deep(check(&x))?")),
            ),
            ("Result<(), E>", "deep(check(&x)); a()", "a, End a()"),
        ],
    );
}

#[test]
fn it_says_if_somebody_unknown_gets_the_answer() {
    let result = "Result<(), E>";
    let both = |code: &str| format!("a, Error {code}, End a()");
    let lost = |code: &str| format!("?, {}", both(code));
    after_no_with(
        "",
        &[
            (
                result,
                "check(&x).into_report()?; a()",
                &lost("check(&x).into_report()?"),
            ),
            (
                result,
                "let r = check(&x).into_report(); r?; a()",
                &lost("r?"),
            ),
            (
                result,
                "lib::wrap(check(&x))?; a()",
                &lost("lib::wrap(check(&x))?"),
            ),
            (
                result,
                "if x.is_fine(check(&x)) { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "if !x.decide(check(&x)) { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "let ok = x.decide(check(&x)) && y; if ok { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "lib::ensure(check(&x), 1)?; a()",
                &lost("lib::ensure(check(&x), 1)?"),
            ),
            (
                "Result<bool, E>",
                "check(&x).and_then(|ok| x.go(ok))?; a()",
                &lost("check(&x).and_then(|ok| x.go(ok))?"),
            ),
            (
                "Result<bool, E>",
                "if check(&x).map(|ok| x.go(ok))? { return Err(E); } a()",
                "?, a, Error check(&x).map(|ok| x.go(ok))?, Error Err(E), End a()",
            ),
            (
                "bool",
                "let s = Status { ok: check(&x) }; if !s.ok { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "x.ok = check(&x); if !x.ok { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            // A method can look at the field.
            (
                "bool",
                "x.ok = check(&x); if x.is_bad() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "x.s.ok = check(&x); if x.s.show() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "x.s.all.push(check(&x)); if show(&x) { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "let ok = check(&x); x.all = lib::turn(ok); x.all.push(ok); x.all?; a()",
                &lost("x.all?"),
            ),
            (
                "bool",
                "let ok = check(&x); x.all.push(ok); x.all = lib::turn(ok); x.all?; a()",
                &lost("x.all?"),
            ),
            (
                "bool",
                "if check(&x) { x.ok = true; } if x.show() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "x.load()?; x.s.ok = check(&x); x.n.show()?; x.s.n.show()?; a()",
                "a, Error x.n.show()?, Error x.s.n.show()?, End a()",
            ),
            (
                "bool",
                "x.each(|k| { x.s.ok = check(k); }); if x.s.is_bad() { return Err(E); } a()",
                "?, End { x.s.ok = check(k); }",
            ),
            (
                "bool",
                "while y { if x.old() { return Err(E); } x.ok = check(&x); } a()",
                &lost("Err(E)"),
            ),
            // The caller gets it.
            (
                result,
                "check(&x).into_report()",
                "?, End check(&x).into_report()",
            ),
            (
                result,
                "let r = lib::wrap(check(&x)); a(); r",
                "?, a, End r",
            ),
            // A `false` that the caller gets is no error.
            (
                "bool",
                "} fn g(x: X) -> bool { lib::turn(check(&x))",
                "End lib::turn(check(&x))",
            ),
            // Nobody asks for it.
            (result, "check(&x).into_report(); a()", "a, End a()"),
            (result, "let _ = lib::wrap(check(&x)); a()", "a, End a()"),
            ("bool", "log(check(&x)); a()", "a, End a()"),
            (
                "bool",
                "let ok = check(&x); info!(\"{ok}\"); x.seen(ok); a()",
                "a, End a()",
            ),
            (
                "bool",
                "let s = Status { ok: check(&x) }; x.show(s); a()",
                "a, End a()",
            ),
            // The error is one of the database.
            (
                "bool",
                "let ok = check(&x); x.db.save(ok)?; a()",
                &both("x.db.save(ok)?"),
            ),
            (
                "bool",
                "let ok = check(&x); if x.db.save(ok).is_err() { return Err(E); } a()",
                &both("Err(E)"),
            ),
            (
                "bool",
                "let ok = check(&x); if let Err(e) = x.db.save(ok) { return Err(E); } a()",
                &both("Err(E)"),
            ),
            // It knows the way anyway.
            (
                result,
                "let r = check(&x); x.db.save(&r); r?; a()",
                "Error r?",
            ),
        ],
    );
}

/// `if_it_says` gives both ways, and `is_known` says that this is why.
#[test]
fn it_says_if_a_variable_that_changes_has_the_answer() {
    let both = "a, Error Err(E), End a()";
    let lost = &format!("?, {both}");
    after_no_with(
        "",
        &[
            (
                "bool",
                "let mut ok = false; for k in x.keys() { if check(k) { ok = true; break; } } if !ok { return Err(E); } a()",
                lost,
            ),
            (
                "bool",
                "let mut ok = false; for k in x.keys() { if check(k) { ok = true; } } if !ok { return Err(E); } a()",
                lost,
            ),
            (
                "bool",
                "let mut all = true; for k in x.keys() { all &= check(k); } if !all { return Err(E); } a()",
                lost,
            ),
            (
                "bool",
                "let mut ok = check(&x); if y { ok = true; } if !ok { return Err(E); } a()",
                lost,
            ),
            (
                "Result<(), E>",
                "let mut bad = Vec::new(); if let Err(e) = check(&x) { bad.push(e); } if !bad.is_empty() { return Err(E); } a()",
                lost,
            ),
            (
                "Result<(), E>",
                "let mut e = None; match check(&x) { Ok(()) => {} Err(new) => e = Some(new) } if let Some(e) = e { return Err(E); } a()",
                lost,
            ),
            (
                "bool",
                "let mut ok = true; if !check(&x) { x.note(&mut ok); } if !ok { return Err(E); } a()",
                lost,
            ),
            // Nobody asks for it.
            (
                "bool",
                "let mut bad = 0; if !check(&x) { bad += 1; } x.show(bad); a()",
                "a, End a()",
            ),
            // Both answers change it, or none does.
            (
                "bool",
                "let mut n = 0; check(&x); n += 1; if n > y { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let mut n = Vec::new(); if check(&x) { x.show(n.len()); } if n.is_empty() { return Err(E); } a()",
                both,
            ),
            // Only a no gets to the question, and then both can be.
            (
                "bool",
                "let mut n = 0; if !check(&x) { n += 1; if n > 3 { return Err(E); } } a()",
                both,
            ),
        ],
    );
}

/// A `join!` gives the same as `(one.await, other.await)`.
#[test]
fn the_answers_of_a_join_are_in_a_tuple() {
    let result = "async Result<(), E>";
    check_all(&[
        (
            result,
            "match tokio::join!(check(&x), b()) { (Ok(_), Ok(_)) => a(), (Err(e), _) | (_, Err(e)) => return Err(e) }",
            "b, Error Err(e)",
            "b, a, End a(), Error Err(e)",
        ),
        (
            result,
            "let (Ok(_), Ok(_)) = tokio::join!(check(&x), b()) else { return Err(E) }; a()",
            "b, Error Err(E)",
            "b, a, Error Err(E), End a()",
        ),
        (
            result,
            "if let (.., Ok(_)) = tokio::join!(b(), c(), check(&x)) { a() } else { d() }",
            "d, End d()",
            "a, End a()",
        ),
        (
            result,
            "let (r, _) = tokio::join!(check(&x), b()); r?; a()",
            "b, Error r?",
            "b, a, End a()",
        ),
        // The other one can be an error too.
        (
            result,
            "let (_, r) = tokio::join!(check(&x), b()); r?; a()",
            "b, a, Error r?, End a()",
            "b, a, Error r?, End a()",
        ),
        // Nobody knows what is in a constant.
        (
            result,
            "match tokio::join!(check(&x), b()) { FINE => a(), _ => return Err(E) }",
            "b, a, End a(), Error Err(E)",
            "b, a, End a(), Error Err(E)",
        ),
        // We do not follow `r.0`.
        (
            result,
            "let r = tokio::join!(check(&x), b()); r.0?; a()",
            "?, b, a, Error r.0?, End a()",
            "?, b, a, Error r.0?, End a()",
        ),
        (
            result,
            "match tokio::join!(check(&x), b()) { (Ok(_), Ok(_)) => a(), all => all.0? }",
            "?, b, End all.0?, Error all.0?",
            "?, b, a, End a(), End all.0?, Error all.0?",
        ),
        (
            result,
            "let r = tokio::join!(check(&x), b()); log(r); a()",
            "b, a, End a()",
            "b, a, End a()",
        ),
    ]);
}

/// Not only a `true` can say yes. The answer is also in a role that an `if` picks.
#[test]
fn a_value_can_stand_for_the_answer() {
    let both = "a, Error Err(E), End a()";
    let lost = &format!("?, {both}");
    check_all(&[
        (
            "bool",
            "let role = if check(&x) { Role::Admin } else { Role::Nobody }; if role != Role::Admin { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "bool",
            "let role = if check(&x) { \"admin\" } else { \"guest\" }; if role != \"admin\" { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "bool",
            "let n = if check(&x) { 1 } else { log(); 0 }; if n == 0 { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "Result<User, E>",
            "let role = match check(&x) { Ok(user) => user.role, Err(_) => Role::Nobody }; let ok = match role { Role::Admin => 1, _ => return Err(E) }; a()",
            lost,
            lost,
        ),
        (
            "Option<User>",
            "let role = check(&x).map_or(Role::Nobody, |user| user.role); if role != Role::Admin { return Err(E); } a()",
            lost,
            both,
        ),
        (
            "Option<User>",
            "let name = check(&x).map(|user| user.name).unwrap_or_default(); if name.is_empty() { return Err(E); } a()",
            lost,
            both,
        ),
        // Nobody knows which one of them runs.
        (
            "bool",
            "let role = match check(&x) { true => Role::Admin, false if y => Role::Nobody, false => Role::Guest }; if role != Role::Admin { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "Result<Option<User>, E>",
            "let role = match check(&x) { Ok(Some(_)) => Role::Admin, Ok(None) => Role::Nobody, Err(e) => return Err(e) }; if role != Role::Admin { return Err(E); } a()",
            "?, a, Error Err(e), Error Err(E), End a()",
            lost,
        ),
        (
            "bool",
            "let ok = check(&x); let all = if y { ok } else { x.other() }; if !all { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "bool",
            "let ok = check(&x); let all = if y { ok } else { true }; if !all { return Err(E); } a()",
            lost,
            lost,
        ),
        (
            "Result<(), E>",
            "let r = check(&x); let all = match k { None => Ok(()), _ => r }; all?; a()",
            "?, a, Error all?, End a()",
            "?, a, Error all?, End a()",
        ),
        // These are known.
        (
            "bool",
            "let r = if check(&x) { Ok(1) } else { Err(E) }; r?; a()",
            "Error r?",
            "a, End a()",
        ),
        (
            "Option<User>",
            "let user = match check(&x) { Some(user) => user, None => return Err(E) }; if user.old { return Err(E); } a()",
            "Error Err(E)",
            both,
        ),
        // What is in there comes from something else.
        (
            "Option<User>",
            "let user = match check(&x) { Some(user) => user, None => x.make() }; if user.old { return Err(E); } a()",
            both,
            both,
        ),
        // Nobody asks for it.
        (
            "bool",
            "let role = if check(&x) { Role::Admin } else { Role::Nobody }; x.show(role); a()",
            "a, End a()",
            "a, End a()",
        ),
        (
            "bool",
            "if check(&x) { b(); } else { c(); } if y { return Err(E); } a()",
            &format!("c, {both}"),
            &format!("b, {both}"),
        ),
    ]);
}

/// A panic of a function only matters if it is about the answer.
#[test]
fn a_function_can_panic_because_of_the_answer() {
    let helpers = "
        fn must(ok: bool) { assert!(ok) }
        fn must_all(oks: &[bool]) { for ok in oks { assert!(ok) } }
        fn render(ok: bool, n: u8) { assert!(n > 0); show(ok) }
        fn show(ok: bool) { println!(\"{ok}\") }
        fn deep(ok: bool) { must(ok) }
        impl User { fn must(&self) { assert!(self.ok) } }
        struct X { ok: bool }
        impl X { fn must(&self) { assert!(self.ok) } }
        async fn later(ok: bool) { assert!(ok) }
        async fn either(ok: bool, y: bool) {
            let mut job = later(ok);
            if y { job = later(true); }
            job.await;
        }
        fn asked(ok: bool) { if lib::turn(ok) { panic!(\"no\") } }
        fn asked_mildly(ok: bool) { if lib::turn(ok) { show(ok) } }
        fn in_struct(User { ok, n }: User) { assert!(ok) }
        fn audit(ok: bool) { db.write(ok); }
        trait Has { fn see(&self, ok: bool); }
        impl Has for One { fn see(&self, ok: bool) { assert!(ok) } }
        impl Has for Two { fn see(&self, ok: bool) { lib::go(ok); } }
        trait Both { fn both(&self, ok: bool) -> bool; }
        impl Both for One { fn both(&self, ok: bool) -> bool { must(ok); true } }
        impl Both for Two { fn both(&self, ok: bool) -> bool { lib::turn(ok) } }
        fn some_both() -> Box<dyn Both> { Box::new(One) }
        fn some_one() -> Box<dyn Has> { Box::new(One) }
    ";
    let goes_on = "a, End a()";
    let lost = "?, a, End a()";
    check_all_with(
        helpers,
        &[
            (
                "bool",
                "must(check(&x)); a()",
                "Panic must(check(&x))",
                goes_on,
            ),
            (
                "bool",
                "let ok = check(&x); render(ok, 1); a()",
                goes_on,
                goes_on,
            ),
            ("bool", "deep(check(&x)); a()", lost, lost),
            (
                "bool",
                "User { ok: check(&x), n: 1 }.must(); a()",
                lost,
                lost,
            ),
            ("bool", "x.ok = check(&x); x.must(); a()", lost, lost),
            (
                "bool",
                "x.ok = check(&x); x.n.must(); a()",
                goes_on,
                goes_on,
            ),
            ("bool", "either(check(&x), y).await; a()", lost, lost),
            // We do not look into all of them.
            (
                "bool",
                &format!(
                    "let ok = check(&x); must(ok); {} a()",
                    "show(ok);".repeat(30)
                ),
                lost,
                lost,
            ),
            ("bool", "asked(check(&x)); a()", lost, lost),
            ("bool", "asked_mildly(check(&x)); a()", goes_on, goes_on),
            ("bool", "audit(check(&x)); a()", goes_on, goes_on),
            ("bool", "some_one().see(check(&x)); a()", goes_on, goes_on),
            ("bool", "some_both().both(check(&x)); a()", lost, lost),
        ],
    );
}

/// Every program that the review of `if_it_says` found wrong. The first ones say that code is safe
/// that is not, and nobody would hear about that.
#[test]
fn a_future_only_panics_where_somebody_waits() {
    let helpers = "
        async fn must(ok: bool) { assert!(ok) }
        fn must_now(ok: bool) { assert!(ok) }
        async fn deny(ok: bool) -> Result<(), E> { if ok { Ok(()) } else { Err(E) } }
    ";
    after_no_with(
        helpers,
        &[
            (
                "bool",
                "must(check(&x)).await; a()",
                "Panic must(check(&x)).await",
            ),
            (
                "bool",
                "Box::pin(must(check(&x))).await; a()",
                "Panic Box::pin(must(check(&x))).await",
            ),
            (
                "bool",
                "must(check(&x)).boxed().await; a()",
                "Panic must(check(&x)).boxed().await",
            ),
            (
                "bool",
                "let f = must(check(&x)); f.await; a()",
                "Panic f.await",
            ),
            (
                "bool",
                "tokio::join!(must(check(&x)), b()); a()",
                "b, Panic tokio::join!(must(check(&x)), b())",
            ),
            (
                "bool",
                "tokio::try_join!(must(check(&x)), b())?; a()",
                "b, Panic tokio::try_join!(must(check(&x)), b())",
            ),
            (
                "bool",
                "rt.block_on(must(check(&x))); a()",
                "Panic rt.block_on(must(check(&x)))",
            ),
            (
                "bool",
                "timeout(d, must(check(&x))).await; a()",
                "?, a, End a()",
            ),
            // It also goes somewhere else.
            (
                "bool",
                "let f = must(check(&x)); if y { f.await; } else { x.f = f; x.go(); } a()",
                "?, a, End a()",
            ),
            (
                "bool",
                "let f = must(check(&x)); if y { f.await; } else { tokio::spawn(f).await?; } a()",
                "?, a, Error tokio::spawn(f).await?, End a()",
            ),
            (
                "bool",
                "let mut all = Vec::new(); all.push(must(check(&x))); join_all(all).await; a()",
                "?, a, End a()",
            ),
            (
                "bool",
                "let f = if y { must(check(&x)) } else { must(y) }; f.await; a()",
                "?, a, End a()",
            ),
            (
                "bool",
                "tokio::select! { _ = must(check(&x)) => {} _ = c() => {} } a()",
                "?, c, a, End a()",
            ),
            (
                "bool",
                "let f = pin!(must(check(&x))); f.await; a()",
                "Panic f.await",
            ),
            (
                "bool",
                "let mut all = Vec::new(); all.push(must(check(&x))); let f = all.pop().unwrap(); f.await; a()",
                "?, a, End a()",
            ),
            // Nobody knows who waits for it.
            (
                "bool",
                "let mut job = must(check(&x)); if y { job = must(true); } job.await; a()",
                "?, a, End a()",
            ),
            (
                "bool",
                "x.job = must(check(&x)); x.run().await; a()",
                "?, a, End a()",
            ),
            (
                "bool",
                "x.job = must(check(&x)); x.job.await; a()",
                "Panic x.job.await",
            ),
            (
                "bool",
                "x.tasks.push(must(check(&x))); x.run().await; a()",
                "?, a, End a()",
            ),
            // It runs later, or never.
            (
                "bool",
                "rt.spawn(must(check(&x))); rt.shutdown(); a()",
                "a, End a()",
            ),
            ("bool", "tokio::spawn(must(check(&x))); a()", "a, End a()"),
            ("bool", "let _ = must(check(&x)); a()", "a, End a()"),
            ("bool", "must(check(&x)); a()", "a, End a()"),
            ("bool", "x.tasks.push(must(check(&x))); a()", "a, End a()"),
            (
                "bool",
                "x.start(); x.tasks.push(must(check(&x))); x.n += 1; a()",
                "a, End a()",
            ),
            (
                "bool",
                "x.start(); x.job = must(check(&x)); a()",
                "a, End a()",
            ),
            (
                "bool",
                "let mut set = JoinSet::new(); set.spawn(must(check(&x))); a()",
                "a, End a()",
            ),
            ("bool", "let f = must(check(&x)); a()", "a, End a()"),
            // The error of the task says that it did panic.
            (
                "bool",
                "tokio::spawn(must(check(&x))).await?; a()",
                "?, a, Error tokio::spawn(must(check(&x))).await?, End a()",
            ),
            (
                "bool",
                "timeout(d, must(check(&x))).await?; a()",
                "?, a, Error timeout(d, must(check(&x))).await?, End a()",
            ),
            (
                "bool",
                "let mut set = JoinSet::new(); set.spawn(must(check(&x))); while let Some(r) = set.join_next().await { r?; } a()",
                "?, a, Error r?, End a()",
            ),
            // An error is a value, so it goes wherever the future goes.
            (
                "bool",
                "deny(check(&x)).await?; a()",
                "Error deny(check(&x)).await?",
            ),
            ("bool", "tokio::spawn(deny(check(&x))); a()", "a, End a()"),
            (
                "bool",
                "tokio::spawn(deny(check(&x))).await??; a()",
                "?, a, Error tokio::spawn(deny(check(&x))).await?, Error tokio::spawn(deny(check(&x))).await??, End a()",
            ),
            (
                "bool",
                "must_now(check(&x)); a()",
                "Panic must_now(check(&x))",
            ),
            (
                "bool",
                "tokio::spawn(must_now(check(&x))); a()",
                "Panic must_now(check(&x))",
            ),
        ],
    );
}

#[test]
fn a_macro_can_ask_for_the_answer() {
    let result = "Result<(), E>";
    let helpers = "
        macro_rules! deny { ($ok:expr) => { if !$ok { return Err(E); } } }
        macro_rules! say { ($ok:expr) => { println!(\"{}\", $ok) } }
        macro_rules! same { ($ok:expr) => { $ok } }
    ";
    after_no_with(
        helpers,
        &[
            (
                "async Result<(), E>",
                "tokio::select! { r = check(&x) => r?, _ = c() => return Err(E) } a()",
                "?, c, a, Error r?, Error Err(E), End a()",
            ),
            (
                "async Result<(), E>",
                "let r = tokio::select! { r = check(&x) => r, _ = c() => Ok(()) }; r?; a()",
                "?, c, a, Error r?, End a()",
            ),
            (
                "async Result<(), E>",
                "tokio::select! { _ = check(&x) => b(), _ = c() => {} } a()",
                "?, b, c, a, End a()",
            ),
            (
                "async Result<(), E>",
                "let (one, two) = tokio::join!(check(&x), b()); one?; a()",
                "b, Error one?",
            ),
            (
                "async Result<(), E>",
                "let (one, two) = tokio::join!(check(&x), b()); a()",
                "b, a, End a()",
            ),
            (
                "async Result<(), E>",
                "tokio::try_join!(check(&x), b())?; a()",
                "b, Error tokio::try_join!(check(&x), b())?",
            ),
            (
                "bool",
                "deny!(check(&x)); a()",
                "?, a, Error deny!(check(&x)), End a()",
            ),
            (
                "bool",
                "let ok = check(&x); deny!(ok); a()",
                "?, a, Error deny!(ok), End a()",
            ),
            ("bool", "say!(check(&x)); a()", "a, End a()"),
            (
                "bool",
                "if !same!(check(&x)) { return Err(E); } a()",
                "?, a, Error Err(E), End a()",
            ),
            ("bool", "lib::refuse!(check(&x)); a()", "?, a, End a()"),
            (
                "bool",
                "let ok = check(&x); info!(\"{ok}\"); tracing::warn!(ok, \"no\"); a()",
                "a, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); writeln!(out, \"{ok}\")?; a()",
                "a, Error writeln!(out, \"{ok}\")?, End a()",
            ),
            (
                result,
                "for r in vec![check(&x)] { r?; } a()",
                "?, a, Error r?, End a()",
            ),
            (
                result,
                "for r in smallvec![check(&x)] { r?; } a()",
                "?, a, Error r?, End a()",
            ),
            // Not every macro with `assert` in its name is one that we know.
            (
                "bool",
                "assert!(check(&x)); a()",
                "Panic assert!(check(&x))",
            ),
            (
                result,
                "assert_matches!(check(&x), Ok(())); a()",
                "Panic assert_matches!(check(&x), Ok(()))",
            ),
            (
                result,
                "claims::assert_ok!(check(&x)); a()",
                "?, a, End a()",
            ),
            ("bool", "defmt::assert!(check(&x)); a()", "?, a, End a()"),
            // These only look, or only somebody who asks for what they give can know more.
            (
                "bool",
                "let ok = check(&x); metrics::counter!(\"x\", \"ok\" => ok.to_string()); a()",
                "a, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); x.db.execute(\"update\", params![ok])?; a()",
                "a, Error x.db.execute(\"update\", params![ok])?, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); let page = html! { p { (ok) } }; x.show(page); a()",
                "a, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); x.find(doc! { \"ok\": ok }).await; a()",
                "a, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); x.render(context! { ok }).await; a()",
                "a, End a()",
            ),
            (
                "bool",
                "let ok = check(&x); let _span = info_span!(\"go\", ok).entered(); a()",
                "a, End a()",
            ),
        ],
    );
}

#[test]
fn a_helper_can_end_with_a_macro_or_another_function() {
    let helpers = "
        fn deny(ok: bool) -> anyhow::Result<()> { if !ok { bail!(\"no\"); } Ok(()) }
        fn deny_with(ok: bool) -> anyhow::Result<()> { if !ok { return Err(anyhow!(\"no\")); } Ok(()) }
        fn ensures(ok: bool) -> anyhow::Result<()> { ensure!(ok, \"no\"); Ok(()) }
        fn no() -> Result<(), E> { Err(E) }
        fn deny_no(ok: bool) -> Result<(), E> { if !ok { return no(); } Ok(()) }
        fn deny_lib(ok: bool) -> Result<(), E> { if !ok { return lib::no(); } Ok(()) }
        fn go(ok: bool) -> Result<(), E> { let go = || if ok { Ok(()) } else { Err(E) }; go() }
        fn go_deep(ok: bool) { go_must(ok); }
        fn go_must(ok: bool) { assert!(ok) }
        fn go_say(ok: bool) { go_log(ok); }
        fn go_log(ok: bool) { println!(\"{ok}\") }
        fn pair(ok: bool) -> (bool, u8) { (ok, 1) }
        fn noisy(ok: bool, y: bool) -> Result<(), E> { if !ok { if y { return Err(E); } panic!(\"no\"); } Ok(()) }
        trait Two { fn two(&self, ok: bool) -> Result<bool, E>; }
        struct A; struct B; fn some_two() -> Box<dyn Two> { Box::new(A) }
        impl Two for A { fn two(&self, ok: bool) -> Result<bool, E> { if ok { Err(E) } else { Ok(true) } } }
        impl Two for B { fn two(&self, ok: bool) -> Result<bool, E> { if ok { Err(E) } else { Ok(false) } } }
    ";
    let both = |code: &str| format!("?, a, Error {code}, End a()");
    after_no_with(
        helpers,
        &[
            ("bool", "deny(check(&x))?; a()", "Error deny(check(&x))?"),
            (
                "bool",
                "deny_with(check(&x))?; a()",
                "Error deny_with(check(&x))?",
            ),
            (
                "bool",
                "ensures(check(&x))?; a()",
                "Error ensures(check(&x))?",
            ),
            (
                "bool",
                "deny_no(check(&x))?; a()",
                "Error deny_no(check(&x))?",
            ),
            (
                "bool",
                "deny_lib(check(&x))?; a()",
                &both("deny_lib(check(&x))?"),
            ),
            ("bool", "go(check(&x))?; a()", &both("go(check(&x))?")),
            ("bool", "go_deep(check(&x)); a()", "?, a, End a()"),
            ("bool", "go_say(check(&x)); a()", "a, End a()"),
            (
                "bool",
                "let (ok, n) = pair(check(&x)); if !ok { return Err(E); } a()",
                &both("Err(E)"),
            ),
            // One gives an `Ok(true)` and the other one an `Ok(false)`, so there is no error.
            ("bool", "some_two().two(check(&x))?; a()", "a, End a()"),
            (
                "bool",
                "noisy(check(&x), y)?; a()",
                "Error noisy(check(&x), y)?",
            ),
        ],
    );
}

#[test]
fn what_changes_later_is_not_the_answer() {
    let result = "Result<(), E>";
    after_no_with(
        "",
        &[
            (
                result,
                "let mut n = 0; check(&x, n)?; n += 1; a()",
                "Error check(&x, n)?",
            ),
            (
                "bool",
                "let mut x = x; if !check(&x) { return Err(E); } x.set_name(1); if x.y { b(); } a()",
                "Error Err(E)",
            ),
            (
                "bool",
                "let mut x = x; if !check(&x) { warn!(\"no\"); } else { x.push(1); } a()",
                "a, End a()",
            ),
            (
                "bool",
                "let mut x = x; while check(&x) { x.push(1); } a()",
                "a, End a()",
            ),
            (
                "bool",
                "let mut x = x; if check(&x) { x.ok = true; } if x.other { return Err(E); } a()",
                "a, Error Err(E), End a()",
            ),
            (
                "bool",
                "let mut x = x; if check(&x) { x.ok = true; } if !x.ok { return Err(E); } a()",
                "?, a, Error Err(E), End a()",
            ),
            (
                "bool",
                "let mut x = x; if check(&x) { x.s.ok = true; } if x.s.other { return Err(E); } a()",
                "a, Error Err(E), End a()",
            ),
            (
                "bool",
                "let mut x = x; if check(&x) { x.s.ok = true; } if !x.s.ok { return Err(E); } a()",
                "?, a, Error Err(E), End a()",
            ),
        ],
    );
}

#[test]
fn an_answer_can_be_in_a_list_or_a_cell() {
    let both = "?, a, Error Err(E), End a()";
    after_no_with(
        "static OK: AtomicBool = AtomicBool::new(false);",
        &[
            (
                "bool",
                "let mut all = Vec::new(); for k in x.keys() { all.push(check(k)); } if all.iter().any(|ok| !ok) { return Err(E); } a()",
                both,
            ),
            (
                "Result<(), E>",
                "let mut all = Vec::new(); for k in x.keys() { all.push(check(k)); } for one in all { one?; } a()",
                "?, a, Error one?, End a()",
            ),
            (
                "bool",
                "let mut m = HashMap::new(); m.insert(\"ok\", check(&x)); if !m[\"ok\"] { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let ok = Cell::new(false); if check(&x) { ok.set(true); } if !ok.get() { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let ok = Cell::new(false); ok.set(check(&x)); if !ok.get() { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "OK.store(check(&x), Relaxed); if !OK.load(Relaxed) { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let mut ok = false; let mut set = || ok = true; if check(&x) { set(); } if !ok { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "*x.ok.lock().unwrap() = check(&x); if !*x.ok.lock().unwrap() { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let v = [check(&x), y]; if !v[0] { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let v = (check(&x), y); if !v.0 { return Err(E); } a()",
                both,
            ),
            (
                "async bool",
                "let all = join_all([check(&x), b()]).await; if !all[0] { return Err(E); } a()",
                "?, b, a, Error Err(E), End a()",
            ),
            (
                "bool",
                "x.count.fetch_add(check(&x) as u8, Relaxed); if x.count.load(Relaxed) == 0 { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "OK.compare_exchange(false, check(&x), Relaxed, Relaxed); if !OK.load(Relaxed) { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "x.tx.send_replace(check(&x)); if !*x.tx.borrow() { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "x.ok.get_or_insert(check(&x)); if x.ok == Some(false) { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "std::mem::replace(&mut x.ok, check(&x)); if !x.ok { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let mut ok = false; lib::set(&mut ok, check(&x)); if !ok { return Err(E); } a()",
                both,
            ),
            (
                "bool",
                "let ok = check(&x); lib::set(&mut x.ok, lib::turn(ok)); if !x.ok { return Err(E); } a()",
                both,
            ),
            (
                "Result<(), E>",
                "let mut r = Ok(()); lib::set(&mut r, check(&x)); r?; a()",
                "?, a, Error r?, End a()",
            ),
            // The error is one of the database.
            (
                "bool",
                "lib::save(&mut x.db, check(&x)); x.db.close()?; a()",
                "a, Error x.db.close()?, End a()",
            ),
            // Nobody asks for it.
            ("bool", "x.show([check(&x), y]); a()", "a, End a()"),
            (
                "bool",
                "} fn g(x: X) -> (bool, u8) { (check(&x), 1)",
                "End (check(&x), 1)",
            ),
            (
                "bool",
                "let mut all = Vec::new(); for k in x.keys() { all.push(check(k)); } x.show(all); a()",
                "a, End a()",
            ),
            (
                "bool",
                "x.log.push(check(&x)); if x.y { return Err(E); } a()",
                "a, Error Err(E), End a()",
            ),
        ],
    );
}

#[test]
fn small_things_that_keep_or_lose_the_answer() {
    let result = "Result<bool, E>";
    after_no_with(
        "",
        &[
            (
                result,
                "check(&x).and(Ok(1))?; a()",
                "a, Error check(&x).and(Ok(1))?, End a()",
            ),
            (
                "bool",
                "let n = check(&x) as u8; if n == 0 { return Err(E); } a()",
                "?, a, Error Err(E), End a()",
            ),
            (
                "bool",
                "match x.db.save(check(&x)) { Err(e) => return Err(E), Ok(_) => {} } a()",
                "a, Error Err(E), End a()",
            ),
            (
                "bool",
                "lib::wrap(check(&x)).unwrap(); a()",
                "?, a, End a()",
            ),
        ],
    );
}

/// What a method gives instead of an error, and whether the code goes on with that.
#[test]
fn a_method_can_give_something_else_after_a_no() {
    let result = "Result<(), E>";
    let user = "Result<User, E>";
    let both = |code: &str| format!("a, Error {code}, End a()");
    let lost = |code: &str| format!("?, a, Error {code}, End a()");
    let only = |code: &str| format!("Error {code}");
    after_no_with(
        "fn deny(e: E) -> Result<(), E> { Err(e) }
        fn die(e: E) -> ! { log(e); std::process::exit(1) }
        fn stop(e: E) -> ! { quit(1) }
        trait Rules { fn user(e: E) -> User; fn again(e: E) -> Result<(), E>; }
        fn fail(e: E) { panic!(\"{e}\") }
        fn allow(e: E) -> Result<(), E> { Ok(()) }",
        &[
            // The same error again.
            (
                result,
                "check(&x).or_else(|e| Err(e.into()))?; a()",
                &only("check(&x).or_else(|e| Err(e.into()))?"),
            ),
            (
                result,
                "check(&x).or_else(|e| { log(e); Err(E) })?; a()",
                &only("check(&x).or_else(|e| { log(e); Err(E) })?"),
            ),
            (result, "check(&x).or_else(|_| Ok(()))?; a()", "a, End a()"),
            (
                result,
                "check(&x).or_else(|e| { x.go(e)?; Ok(()) })?; a()",
                &both("check(&x).or_else(|e| { x.go(e)?; Ok(()) })?"),
            ),
            (
                result,
                "check(&x).or_else(deny)?; a()",
                &only("check(&x).or_else(deny)?"),
            ),
            (
                result,
                "check(&x).or_else(|e| deny(e))?; a()",
                &only("check(&x).or_else(|e| deny(e))?"),
            ),
            (
                result,
                "check(&x).or_else(|e| { return Err(e); })?; a()",
                &only("check(&x).or_else(|e| { return Err(e); })?"),
            ),
            // It never comes back.
            (
                result,
                "check(&x).unwrap_or_else(|e| panic!(\"{e}\")); a()",
                "Panic check(&x).unwrap_or_else(|e| panic!(\"{e}\"))",
            ),
            (
                result,
                "check(&x).unwrap_or_else(|e| { log(e); std::process::exit(1) }); a()",
                "Panic check(&x).unwrap_or_else(|e| { log(e); std::process::exit(1) })",
            ),
            (
                user,
                "check(&x).unwrap_or_else(|e| { log(e); User }); a()",
                "a, End a()",
            ),
            (
                result,
                "check(&x).unwrap_or_else(die); a()",
                "Panic check(&x).unwrap_or_else(die)",
            ),
            (
                result,
                "check(&x).unwrap_or_else(stop); a()",
                "Panic check(&x).unwrap_or_else(stop)",
            ),
            (
                result,
                "check(&x).unwrap_or_else(|e| stop(e)); a()",
                "Panic check(&x).unwrap_or_else(|e| stop(e))",
            ),
            (
                result,
                "check(&x).unwrap_or_else(fail); a()",
                "Panic check(&x).unwrap_or_else(fail)",
            ),
            // Nobody knows what these are.
            (
                result,
                "check(&x).unwrap_or_else(Rules::user); a()",
                "a, End a()",
            ),
            (
                result,
                "check(&x).or_else(Rules::again)?; a()",
                &lost("check(&x).or_else(Rules::again)?"),
            ),
            (
                user,
                "let u = check(&x).unwrap_or_else(|e| x.guest(e)); u.validate()?; a()",
                &lost("u.validate()?"),
            ),
            (
                result,
                "check(&x).or_else(x.other)?; a()",
                &lost("check(&x).or_else(x.other)?"),
            ),
            (
                result,
                "check(&x).or_else(again)?; a()",
                &lost("check(&x).or_else(again)?"),
            ),
            (
                result,
                "check(&x).or_else(allow)?; a()",
                &lost("check(&x).or_else(allow)?"),
            ),
            (
                result,
                "check(&x).unwrap_or_else(only_log); a()",
                "a, End a()",
            ),
            (
                result,
                "check(&x).or_else(|e| x.again(e))?; a()",
                &lost("check(&x).or_else(|e| x.again(e))?"),
            ),
            (
                result,
                "check(&x).or_else(|e| { if y { return Ok(()); } Err(e) })?; a()",
                &both("check(&x).or_else(|e| { if y { return Ok(()); } Err(e) })?"),
            ),
            (
                result,
                "check(&x).or_else(|e| if y { Ok(()) } else { Err(e) })?; a()",
                &lost("check(&x).or_else(|e| if y { Ok(()) } else { Err(e) })?"),
            ),
            (
                result,
                "check(&x).or(x.again())?; a()",
                &both("check(&x).or(x.again())?"),
            ),
            // A `false` is one of a `bool`, and others look at a `0`.
            (
                "Result<bool, E>",
                "if !check(&x).unwrap_or_default() { return Err(E); } a()",
                &only("Err(E)"),
            ),
            (
                user,
                "let u = check(&x).unwrap_or_default(); if u.id == 0 { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "Result<u8, E>",
                "if check(&x).unwrap_or_default() == 0 { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "",
                "if !check(&x).unwrap_or_default() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                user,
                "let u = check(&x).unwrap_or_default(); log(u); a()",
                "a, End a()",
            ),
            // The answer picks another value.
            (
                result,
                "let n = match check(&x) { Ok(_) => 200, Err(e) => e.code() }; if n != 200 { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                result,
                "let n = match check(&x) { Ok(_) => x.code(), Err(_) => 500 }; if n == 500 { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                result,
                "let n = match check(&x) { Ok(_) => 200, Err(e) => e.code() }; log(n); a()",
                "a, End a()",
            ),
        ],
    );
}

/// After `x.ok = check(&x)`, something about all of `x` can look at that.
#[test]
fn a_method_can_ask_for_the_answer_in_a_field() {
    let both = |code: &str| format!("a, Error {code}, End a()");
    let lost = |code: &str| format!("?, a, Error {code}, End a()");
    let only = |code: &str| format!("Error {code}");
    after_no_with(
        "struct Db; impl Db {
            fn put(&self, n: u8) -> Result<(), E> { if n > 9 { Err(E) } else { Ok(()) } } }
        struct X { db: Db } impl X {
            fn keep(&self) -> Result<(), E> { self.db.put(1)?; Ok(()) }
            fn validate(&self) -> Result<(), E> { if self.ok { Ok(()) } else { Err(E) } }
            fn ensure(&self) -> Result<(), E> { ensure!(self.ok, \"no\"); Ok(()) }
            fn id(&self) -> Result<u8, E> { self.id.ok_or(E) }
            fn save(&self) -> Result<(), E> { db().write(self)?; Ok(()) }
            fn save_good(&self) -> Result<(), E> { self.validate()?; self.save() }
            fn save_all(&self) -> Result<(), E> { self.save_good() }
            fn save_twice(&self) -> Result<(), E> { self.save()?; self.save_twice() }
            async fn store(&self) -> Result<(), E> { db().write(self).await }
            fn is_bad(&self) -> bool { !self.ok } }",
        &[
            (
                "bool",
                "x.ok = check(&x); x.validate()?; a()",
                &lost("x.validate()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.ensure()?; a()",
                &lost("x.ensure()?"),
            ),
            ("bool", "x.ok = check(&x); x.id()?; a()", &lost("x.id()?")),
            (
                "bool",
                "x.ok = check(&x); x.save_good()?; a()",
                &lost("x.save_good()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.save_all()?; a()",
                &lost("x.save_all()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.save_twice()?; a()",
                &both("x.save_twice()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.keep()?; a()",
                &both("x.keep()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); if x.is_bad() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            (
                "bool",
                "x.ok = check(&x); if x.validate().is_err() { return Err(E); } a()",
                &lost("Err(E)"),
            ),
            // The error is one of the database. Somebody forgot to look at the field.
            (
                "bool",
                "x.ok = check(&x); x.save()?; a()",
                &both("x.save()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.store().await?; a()",
                &both("x.store().await?"),
            ),
            (
                "bool",
                "x.ok = check(&x); if x.save().is_err() { return Err(E); } a()",
                &both("Err(E)"),
            ),
            (
                "bool",
                "if !check(&x) { x.failed += 1; } x.save()?; a()",
                &both("x.save()?"),
            ),
            (
                "bool",
                "x.ok = check(&x); x.show()?; a()",
                &both("x.show()?"),
            ),
            // This never runs after a no.
            (
                "bool",
                "let ok = check(&x); x.ok = ok; if !ok { return Err(E); } x.validate()?; a()",
                &only("Err(E)"),
            ),
            (
                "bool",
                "let ok = check(&x); x.ok = ok; x.validate()?; if !ok { return Err(E); } a()",
                "?, Error x.validate()?, Error Err(E)",
            ),
            ("bool", "x.validate()?; x.ok = check(&x); a()", "a, End a()"),
            (
                "bool",
                "while y { x.validate()?; x.ok = check(&x); } a()",
                "?, a, Error x.validate()?, End a()",
            ),
        ],
    );
}

/// In a struct with many methods, we do not look into all of them.
#[test]
fn many_methods_can_call_each_other() {
    let answers = |count: usize| {
        let next = |i: usize| (i + 1) % count;
        let method = |i: usize| {
            let calls = format!("self.m{}()?; self.m{}()?;", next(i), next(i * 7));
            format!("fn m{i}(&self) -> Result<(), E> {{ {calls} Ok(()) }}")
        };
        let methods: String = (0..count).map(method).collect();
        let uses: String = (0..20).map(|i| format!("x.m{}()?;", i % count)).collect();
        let body = format!(
            "x.ok = check(&x); {uses} a() }} struct X; impl X {{ {methods} }} fn last() {{"
        );
        after(false, "bool", &body)
    };
    assert!(answers(10).starts_with("a, Error"));
    assert!(answers(400).starts_with("?, a, Error"));
}
