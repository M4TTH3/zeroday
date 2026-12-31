//! Checks what a rule can find out about the code after a yes or a no.

mod support;

use zeroday::sdk::{Code, FileCx, Findings};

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
        "async bool" => "async fn check(x: &X) -> bool { x.y }".to_owned(),
        ty => format!("fn check(x: &X) -> {ty} {{ x.go() }}"),
    };
    let code = format!(
        "{check} struct User; enum Verdict {{ Fine, Denied }}
        enum Role {{ Admin, Guest(u8), Nobody }}
        async fn f(x: X, y: bool, k: Option<Role>, r: Role) -> Result<bool, E> {{ {body} }}"
    );
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

/// The type of the check, the code, and then what runs after a no and after a yes.
#[track_caller]
fn check_all(cases: &[(&str, &str, &str, &str)]) {
    let mut wrong = String::new();
    for (ty, body, no, yes) in cases {
        for (is, expected) in [(false, no), (true, yes)] {
            let found = after(is, ty, body);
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
            "a, Error Err(E), End a()",
            "a, Error Err(E), End a()",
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
        (
            "",
            "if check(&x).is_err() { b() } else { a() }",
            "b, End b()",
            "a, End a()",
        ),
        ("", "check(&x)?; a()", "Error check(&x)?", "a, End a()"),
        // The user could be a `false`.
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
        let expected = match body.starts_with("#[cfg") {
            // Here it says what runs if the check is there.
            true => "Error Err(E)",
            false => both,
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
            "Error Err(check(&x).unwrap_err())",
            "Error Err(check(&x).unwrap_err())",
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
        // Nobody knows what an own macro does with it.
        ("bool", "own!(check(&x)); a()", "a, End a()", "a, End a()"),
        (
            "bool",
            "let ok = check(&x); own!(ok); if !ok { return b(); } a()",
            "b, Return b()",
            "a, End a()",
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

/// We do not follow an answer into a branch of `select!`, so both ways are there.
#[test]
fn select_gives_too_many_ways() {
    let body = "tokio::select! { ok = check(&x) => { if ok { a() } else { b() } } _ = c() => {} }";
    for is in [false, true] {
        let found = after(is, "async bool", body);
        assert!(found.starts_with("a, b, c, End"), "{is}: {found}");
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
        support::in_time(|| after(false, "bool", &body));
    }
    // One question for each of them.
    let body = "if !check(&x) { return Err(E); } ".repeat(count / 3);
    let code = format!("fn check(x: &X) -> bool {{ x.y }} fn f(x: X) -> R {{ {body} go() }}");
    let rule = |cx: FileCx, out: &mut Findings| {
        for check in cx.calls("check") {
            if check.if_it_says(false).exits_without(|_| false).len() != 1 {
                out.report(check, "goes on");
            }
        }
    };
    let found = support::in_time(|| support::messages(&[("src/lib.rs", &code)], rule));
    assert_eq!(found.len(), 0);
}
