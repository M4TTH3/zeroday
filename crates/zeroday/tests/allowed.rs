//! Whether some code only runs if a check said yes.

mod support;

use support::{messages, run_once};
use zeroday::sdk::{Code, FileCx, Findings, ProjectCx};

/// What the project has.
const PROJECT: &str = "
    pub fn ok(user: &User) -> bool { user.is_admin }
    pub fn may(user: &User) -> Result<(), Error> { if ok(user) { Ok(()) } else { Err(Error) } }
    pub fn can(user: &User) -> Result<bool, Error> { Ok(user.is_admin) }
    pub fn who(user: &User) -> Result<Option<Role>, Error> { Ok(user.role) }
    pub fn maybe(user: &User) -> Option<bool> { None }
    pub fn twice(user: &User) -> Result<Result<(), Error>, Error> { Ok(may(user)) }
    pub async fn wait(user: &User) -> Result<(), Error> { load().await?; Ok(()) }";

fn is_allowed(body: &str, by: &'static str) -> bool {
    is_allowed_with("", body, by)
}

/// The same with more functions and types.
fn is_allowed_with(items: &str, body: &str, by: &'static str) -> bool {
    let code =
        format!("{PROJECT} {items} async fn f(user: &User) -> Result<(), Error> {{ {body} }}");
    let rule = move |cx: FileCx, out: &mut Findings| {
        let delete = cx.calls("delete")[0];
        out.report(delete, delete.is_allowed_by(by).to_string());
    };
    messages(&[("src/lib.rs", &code)], rule) == ["true"]
}

/// All of `cases` with a check for `by`.
fn check_all(by: &'static str, cases: &[(&str, bool)]) {
    for &(body, expected) in cases {
        assert_eq!(is_allowed(body, by), expected, "{by}: {body}");
    }
}

#[test]
fn a_bool_has_to_be_true() {
    check_all(
        "crate::ok",
        &[
            ("if ok(user) { delete(); }", true),
            ("if !ok(user) { return Err(Error); } delete();", true),
            (
                "if ok(user) == false { return Err(Error); } delete();",
                true,
            ),
            ("if ok(user) != true { return Err(Error); } delete();", true),
            (
                "if ok(user) != false { return Err(Error); } delete();",
                false,
            ),
            ("if user.is_new && ok(user) { delete(); }", true),
            ("if user.is_new || ok(user) { delete(); }", false),
            ("if ok(user) && a || ok(user) && b { delete(); }", true),
            ("if ok(user) { log(); } delete();", false),
            ("if ok(user) { return Ok(()); } delete();", false),
            ("ok(user); delete();", false),
            ("assert!(ok(user)); delete();", true),
            ("ok(user).then(|| delete());", true),
            ("Some(1).filter(|_| ok(user)).map(|_| delete());", true),
            (
                "Some(1).filter(|x| { if x > 1 { return true; } ok(user) }).map(|_| delete());",
                false,
            ),
            (
                "let x = if a { None } else { Some(ok(user)) }; if x == Some(true) { delete(); }",
                true,
            ),
            (
                "match (ok(user), a) { (true, true) => return Err(Error), _ => delete() }",
                false,
            ),
            (
                "match (ok(user), a) { (true, true) | (false, false) => delete(), _ => {} }",
                false,
            ),
            ("ok(user).then_some(()).ok_or(Error)?; delete();", true),
            ("delete(); if ok(user) {}", false),
            ("match ok(user) { true => delete(), false => {} }", true),
            ("match ok(user) { true => {}, false => delete() }", false),
            (
                "match (ok(user), a) { (true, _) => delete(), _ => {} }",
                true,
            ),
            (
                "match (ok(user), a) { (_, true) => delete(), _ => {} }",
                false,
            ),
            (
                "match 1 { _ if !ok(user) => return Err(Error), _ => delete() }",
                true,
            ),
            (
                "match 1 { #[cfg(unix)] _ if !ok(user) => return Err(Error), _ => delete() }",
                false,
            ),
        ],
    );
}

#[test]
fn an_answer_in_a_variable_is_followed() {
    check_all(
        "crate::ok",
        &[
            (
                "let yes = ok(user); if !yes { return Err(Error); } delete();",
                true,
            ),
            (
                "let mut yes = ok(user); yes = true; if yes { delete(); }",
                false,
            ),
            (
                "let yes = user.is_new && ok(user); if yes { delete(); }",
                true,
            ),
            (
                "let yes = if user.is_new { false } else { ok(user) }; if yes { delete(); }",
                true,
            ),
            (
                "let yes = if user.is_new { true } else { ok(user) }; if yes { delete(); }",
                false,
            ),
            (
                "let yes = if ok(user) { a() } else { false }; if yes { delete(); }",
                true,
            ),
            (
                "let no = !ok(user); if no { return Err(Error); } delete();",
                true,
            ),
            ("let no = !ok(user); if no { delete(); }", false),
            (
                "let yes = ok(user); let yes = true; if yes { delete(); }",
                false,
            ),
            (
                "#[cfg(unix)] let yes = true; #[cfg(not(unix))] let yes = ok(user); if yes { delete(); }",
                false,
            ),
            (
                "#[cfg(unix)] let yes = ok(user); #[cfg(not(unix))] let yes = true; if yes { delete(); }",
                false,
            ),
            (
                "#[cfg(unix)] let yes = ok(user); #[cfg(not(unix))] let yes = ok(user); if yes { delete(); }",
                true,
            ),
        ],
    );
    check_all(
        "crate::may",
        &[
            (
                "let r = may(user); if r.is_err() { return Err(Error); } delete();",
                true,
            ),
            ("let r = may(user); r?; delete();", true),
            ("may(user).map_or_else(|e| log(e), |_| delete());", true),
            ("may(user).map_or_else(|e| delete(), |_| log());", false),
            (
                "let r = may(user); match r { Ok(()) => delete(), Err(e) => log(e) }",
                true,
            ),
            ("let r = may(user); log(r); delete();", false),
        ],
    );
}

#[test]
fn a_result_has_to_be_ok() {
    check_all(
        "crate::may",
        &[
            ("may(user)?; delete();", true),
            ("may(user).context(\"no\")?; delete();", true),
            ("may(user).map_err(|_| Error)?; delete();", true),
            ("may(user).inspect_err(|e| log(e))?; delete();", true),
            ("may(user).unwrap(); delete();", true),
            ("may(user).expect(\"no\"); delete();", true),
            ("if a { may(user).unwrap(); } delete();", false),
            ("may(delete()).unwrap();", false),
            ("may(user).unwrap_err(); delete();", false),
            ("may(user).err().unwrap(); delete();", false),
            ("let _ = || may(user).unwrap(); delete();", false),
            ("let _ = may(user); delete();", false),
            ("may(user).ok(); delete();", false),
            (
                "if may(user).is_err() { return Err(Error); } delete();",
                true,
            ),
            ("if may(user).is_err() { log(); } delete();", false),
            ("if may(user).is_ok() { delete(); }", true),
            ("if may(user).is_err() { delete(); }", false),
            (
                "if let Err(e) = may(user) { return Err(e); } delete();",
                true,
            ),
            ("if let Err(e) = may(user) { log(e); } delete();", false),
            (
                "let Ok(()) = may(user) else { return Ok(()); }; delete();",
                true,
            ),
            (
                "match may(user) { Ok(()) => delete(), Err(e) => log(e) }",
                true,
            ),
            (
                "match may(user) { Ok(()) => log(), Err(e) => delete() }",
                false,
            ),
            ("if matches!(may(user), Ok(_)) { delete(); }", true),
            (
                "if matches!(may(user), Err(_)) { return Err(Error); } delete();",
                true,
            ),
            ("may(user).and_then(|()| delete());", true),
            ("may(user).map(|()| delete());", true),
            ("may(user).map(|()| { fn later() { delete() } });", false),
            ("may(user).or_else(|_| delete());", false),
            ("may(user)?; ids.iter().for_each(|id| delete(id));", true),
            ("may(user)?; tokio::spawn(async move { delete() });", true),
            ("for id in ids { may(user)?; delete(id); }", true),
            ("for id in ids { may(user)?; } delete();", false),
            // Other errors still get there.
            (
                "if let Err(E::Banned) = may(user) { return Err(Error); } delete();",
                false,
            ),
            (
                "match may(user) { Err(E::Banned) => return Err(Error), _ => delete() }",
                false,
            ),
            (
                "if matches!(may(user), Err(E::Banned)) { return Err(Error); } delete();",
                false,
            ),
        ],
    );
}

/// Without an `.await`, nothing ran, and the `map` of a future also runs for an `Err`.
#[test]
fn an_answer_has_to_be_there() {
    check_all(
        "crate::wait",
        &[
            ("wait(user).await?; delete();", true),
            ("wait(user).await.context(\"no\")?; delete();", true),
            ("wait(user).map_err(|e| e).await?; delete();", true),
            (
                "let r = wait(user).await; if let Err(e) = r { return Err(e); } delete();",
                true,
            ),
            ("wait(user).and_then(|()| async { delete() }).await;", true),
            ("wait(user); delete();", false),
            ("wait(user).map(|r| delete()).await;", false),
            ("wait(user).inspect(|r| delete()).await;", false),
            ("wait(user).then(|r| async move { delete() }).await;", false),
        ],
    );
}

#[test]
fn an_ok_can_have_a_no_in_it() {
    check_all(
        "crate::can",
        &[
            ("can(user)?; delete();", false),
            ("can(user).unwrap(); delete();", false),
            ("can(user).expect(\"no\"); delete();", false),
            ("if can(user).unwrap() { delete(); }", true),
            ("if !can(user).unwrap() { delete(); }", false),
            (
                "if !can(user).expect(\"no\") { return Ok(()); } delete();",
                true,
            ),
            ("assert!(can(user).unwrap()); delete();", true),
            ("let yes = can(user)?; delete();", false),
            ("log(can(user)?); delete();", false),
            ("let yes = can(user)?; if yes { delete(); }", true),
            (
                "let yes = can(user)?; if !yes { return Err(Error); } delete();",
                true,
            ),
            ("let yes = can(user)?; if !yes { delete(); }", false),
            ("if can(user)? { delete(); }", true),
            ("if !can(user)? { return Err(Error); } delete();", true),
            ("if !can(user)? { log(); } delete();", false),
            ("match can(user)? { true => delete(), false => {} }", true),
            ("match can(user)? { true => {}, false => delete() }", false),
            ("if let Ok(yes) = can(user) { delete(); }", false),
            ("if let Ok(yes) = can(user) { if yes { delete(); } }", true),
            ("if let Ok(yes) = can(user) && yes { delete(); }", true),
            ("if let Ok(true) = can(user) { delete(); }", true),
            ("if let Ok(false) = can(user) { delete(); }", false),
            (
                "let Ok(_) = can(user) else { return Ok(()); }; delete();",
                false,
            ),
            (
                "let Ok(true) = can(user) else { return Ok(()); }; delete();",
                true,
            ),
            ("if matches!(can(user), Ok(false)) { delete(); }", false),
            ("if matches!(can(user), Ok(true)) { delete(); }", true),
            (
                "match can(user) { Ok(true) => log(), Ok(false) => delete(), Err(e) => return Err(e) }",
                false,
            ),
            (
                "match can(user) { Ok(false) => return Ok(()), Err(e) => return Err(e), _ => delete() }",
                true,
            ),
            (
                "if can(user).is_err() { return Err(Error); } delete();",
                false,
            ),
            ("if can(user).is_ok() { delete(); }", false),
            (
                "if let Err(e) = can(user) { return Err(e); } delete();",
                false,
            ),
            ("if can(user).unwrap_or(false) { delete(); }", true),
            ("if can(user).unwrap_or(true) { delete(); }", false),
            ("if can(user).unwrap_or_default() { delete(); }", true),
            ("if can(user).is_ok_and(|yes| yes) { delete(); }", true),
            ("if can(user).is_ok_and(|yes| !yes) { delete(); }", false),
            ("if can(user) == Ok(true) { delete(); }", true),
            (
                "if can(user) != Ok(true) { return Ok(()); } delete();",
                true,
            ),
            ("if can(user) != Ok(true) { delete(); }", false),
            (
                "if can(user) == Ok(false) { return Ok(()); } delete();",
                false,
            ),
            ("can(user).map(|yes| delete());", false),
            ("can(user).and_then(|yes| delete());", false),
        ],
    );
    check_all(
        "crate::maybe",
        &[
            ("if let Some(false) = maybe(user) { delete(); }", false),
            ("if maybe(user).is_some() { delete(); }", false),
            ("maybe(user).unwrap(); delete();", false),
            ("if maybe(user).unwrap() { delete(); }", true),
            ("if maybe(user) == Some(true) { delete(); }", true),
            (
                "match maybe(user) { Some(false) | None => return Err(Error), _ => {} } delete();",
                true,
            ),
            (
                "match maybe(user) { Some(false) => return Err(Error), _ => {} } delete();",
                false,
            ),
            (
                "match maybe(user) { Some(true) | None => return Err(Error), _ => {} } delete();",
                false,
            ),
            (
                "if maybe(user).map_or(false, |yes| yes) { delete(); }",
                true,
            ),
            (
                "if maybe(user).map_or(false, |yes| !yes) { delete(); }",
                false,
            ),
            (
                "if maybe(user).map_or(true, |yes| yes) { delete(); }",
                false,
            ),
            (
                "if maybe(user).map_or_else(|| false, |yes| yes) { delete(); }",
                true,
            ),
            (
                "if maybe(user).map_or_else(|| true, |yes| yes) { delete(); }",
                false,
            ),
            (
                "if maybe(user).unwrap_or_else(|| { log(); false }) { delete(); }",
                true,
            ),
            (
                "if maybe(user).unwrap_or_else(|| { if a { return true; } false }) { delete(); }",
                false,
            ),
        ],
    );
    check_all(
        "crate::who",
        &[
            ("who(user)?; delete();", false),
            ("if let Ok(None) = who(user) { delete(); }", false),
            (
                "match who(user)? { None => delete(), Some(role) => log(role) }",
                false,
            ),
            (
                "match who(user)? { None => {}, Some(role) => delete() }",
                true,
            ),
            (
                "let Some(role) = who(user)? else { return Ok(()); }; delete();",
                true,
            ),
            ("if let Ok(Some(role)) = who(user) { delete(); }", true),
        ],
    );
    check_all(
        "crate::twice",
        &[
            ("twice(user)?; delete();", false),
            ("twice(user)??; delete();", true),
        ],
    );
}

/// What a helper says has to be what the check said.
#[test]
fn a_helper_can_ask() {
    for (helper, body, expected) in [
        (
            "fn h(u: &User) -> Result<(), E> { may(u)?; log(); Ok(()) }",
            "h(user)?; delete();",
            true,
        ),
        (
            "fn h(u: &User) -> Result<(), E> { may(u) }",
            "h(user)?; delete();",
            true,
        ),
        (
            "fn h(u: &User) -> Result<(), E> { let _ = may(u); Ok(()) }",
            "h(user)?; delete();",
            false,
        ),
        (
            "fn h(u: &User) -> Result<(), E> { if u.is_new { may(u)?; } Ok(()) }",
            "h(user)?; delete();",
            false,
        ),
        (
            "fn h(u: &User) -> Result<(), E> { if may(u).is_err() { return Err(E); } Ok(()) }",
            "h(user)?; delete();",
            true,
        ),
        (
            "fn h(u: &User) -> bool { may(u).is_ok() }",
            "if h(user) { delete(); }",
            true,
        ),
        (
            "fn h(u: &User) -> bool { may(u).is_ok() && u.is_new }",
            "if h(user) { delete(); }",
            true,
        ),
        (
            "fn h(u: &User) -> bool { may(u).is_ok() || u.is_new }",
            "if h(user) { delete(); }",
            false,
        ),
        (
            "fn h(u: &User) -> bool { may(u).is_err() }",
            "if h(user) { delete(); }",
            false,
        ),
        (
            "fn h(u: &User) -> bool { may(u).is_err() }",
            "if h(user) { return Err(Error); } delete();",
            true,
        ),
        (
            "fn h(u: &User) -> bool { if may(u).is_err() { return false; } true }",
            "if h(user) { delete(); }",
            true,
        ),
        (
            "fn h(u: &User) -> Result<Context, E> { let ok = may(u).is_ok(); Ok(Context { ok }) }",
            "h(user)?; delete();",
            false,
        ),
        (
            "fn h(u: &User) -> Result<bool, E> { let ok = may(u).is_ok(); log(ok)?; Ok(ok) }",
            "if h(user)? { delete(); }",
            true,
        ),
        (
            "fn h(u: &User) -> Result<bool, E> { let ok = may(u).is_ok(); log(ok)?; Ok(ok) }",
            "h(user)?; delete();",
            false,
        ),
        (
            "async fn h(u: &User) -> Result<(), E> { g(u).await } async fn g(u: &User) -> Result<(), E> { may(u) }",
            "h(user).await?; delete();",
            true,
        ),
    ] {
        let found = is_allowed_with(helper, body, "crate::may");
        assert_eq!(found, expected, "{helper} {body}");
    }
}

/// Nobody knows the type of the answer, so it could be a `false`.
#[test]
fn a_check_of_a_library_can_give_anything() {
    check_all(
        "lib::check",
        &[
            ("lib::check(user)?; delete();", true),
            ("lib::check(user)??; delete();", true),
            ("lib::check(user).unwrap(); delete();", true),
            (
                "if lib::check(user).is_err() { return Err(Error); } delete();",
                true,
            ),
            ("if lib::check(user) { delete(); }", true),
            ("let yes = lib::check(user)?; delete();", false),
            ("let yes = lib::check(user)?; if yes { delete(); }", true),
            ("let () = lib::check(user)?; delete();", true),
            (
                "lib::check(user).await.map_err(|e| log(e))?; delete();",
                true,
            ),
            ("if lib::check(user) == Ok(()) { delete(); }", true),
            ("if let Ok(()) = lib::check(user) { delete(); }", true),
            (
                "if let Err(e) = lib::check(user) { return Err(e); } delete();",
                true,
            ),
            ("lib::check(user).map(|()| delete());", true),
            (
                "match lib::check(user) { Ok(_) => delete(), Err(e) => log(e) }",
                true,
            ),
            // It looks at what is in the `Ok`, so that can be a `false` or a `None`.
            ("lib::check(user)?.then(|| log()); delete();", false),
            ("lib::check(user).unwrap().then(|| log()); delete();", false),
            ("if lib::check(user)?.is_none() { log(); } delete();", false),
            ("if lib::check(user)?.is_some() { delete(); }", true),
            (
                "match lib::check(user)? { None => log(), Some(_) => {} } delete();",
                false,
            ),
            (
                "match lib::check(user)? { None => {}, Some(_) => delete() }",
                true,
            ),
            // It asks for the opposite, or only writes it down.
            ("if !lib::check(user)? { delete(); }", false),
            ("if !lib::check((1, 2))? { log(\"no\"); } delete();", false),
            (
                "match lib::check(user)? { Decision::Deny => delete(), _ => {} }",
                false,
            ),
            (
                "if let Ok(yes) = lib::check(user) { log(yes); delete(); }",
                false,
            ),
            ("lib::check(user).map(|yes| delete());", false),
            ("lib::check(user).map(delete);", false),
            // With an input, it is the `then` of a future.
            ("lib::check(user).then(|r| delete());", false),
            ("lib::check(user).then()?; delete();", false),
            (
                "if lib::check(user).then(|r| r).await.is_some() { delete(); }",
                false,
            ),
        ],
    );
}

/// An `Ok` is no yes if what is in it can say no.
#[test]
fn an_answer_can_have_a_no_in_it() {
    let gives = |ty: &str, body: &str| {
        let items = format!(
            "enum Access {{ Denied, Granted }} struct Session {{ user: User }}
            fn check(u: &User) -> Result<{ty}, Error> {{ load(u) }}"
        );
        is_allowed_with(&items, body, "crate::check")
    };
    let looks = "let x = check(user)?; log(x); delete();";
    for ty in ["()", "Session", "Vec<Session>", "(Session, u8)"] {
        assert!(gives(ty, looks), "{ty}");
    }
    let unsure = [
        "Access",
        "Vec<Access>",
        "Box<Access>",
        "(Access, u8)",
        "(bool, String)",
    ];
    for ty in unsure.into_iter().chain(["Vec<bool>", "Option<Session>"]) {
        assert!(!gives(ty, looks), "{ty}");
    }
    for body in [
        "check(user)?; delete();",
        "if let Err(e) = check(user) { return Err(e); } delete();",
        "if check(user).is_ok() { delete(); }",
    ] {
        assert!(!gives("Access", body), "{body}");
        assert!(!gives("(bool, String)", body), "{body}");
        assert!(gives("()", body), "{body}");
    }
    let items = "fn load<T>(u: &User) -> Result<T, Error> { get(u) }
        fn deep(u: &User) -> Result<Result<bool, Error>, Error> { get(u) }";
    for (by, body) in [
        ("crate::load", "let x: bool = load(user)?; delete();"),
        // It can still be `Ok(Err(..))`.
        (
            "crate::deep",
            "match deep(user) { Ok(Ok(false)) | Err(_) => return Err(Error), _ => {} } delete();",
        ),
    ] {
        assert!(!is_allowed_with(items, body, by), "{body}");
    }
    let asks = "match check(user)? { Access::Denied => delete(), _ => {} }";
    assert!(!gives("Access", asks));
}

/// Written by somebody who wants us to be slow.
#[test]
fn many_unwraps_are_no_problem() {
    let lines = "let a = load().unwrap(); log(a);\n".repeat(1_500);
    let code = format!(
        "fn load() -> Result<u8, u8> {{ Ok(1) }}
         fn f() {{ let e = load().unwrap_err(); {lines} }}"
    );
    let found = messages(&[("src/lib.rs", &code)], |cx, out| {
        let all = cx.calls("log").into_iter();
        let count: usize = all.map(|log| log.failed_before().len()).sum();
        out.report(cx.code(), count.to_string());
    });
    assert_eq!(found, ["1500"]);
}

/// A method of the project can have the name of one of `Option` or `Result`. It can do anything.
#[test]
fn an_own_method_is_not_the_one_of_a_result() {
    let own = "pub struct Answer { ok: bool }
        impl Answer {
            pub fn unwrap(self) -> bool { self.ok }
            pub fn expect(&mut self, kind: Token) -> Result<u8, Error> { read(kind) }
            pub fn is_ok(&self) -> bool { true }
            pub fn is_err(&self) -> bool { false }
            pub fn map(self, then: impl Fn(u8) -> u8) -> Answer { self }
            pub fn then(self, then: impl Fn() -> u8) -> Answer { self }
        }
        pub fn answer(user: &User) -> Answer { Answer { ok: user.is_admin } }
        pub trait Say { fn unwrap(self) -> bool; }
        impl Say for u8 { fn unwrap(self) -> bool { self > 1 } }
        impl Say for u16 { fn unwrap(self) -> bool { self > 1 } }
        pub fn say(user: &User) -> Box<dyn Say> { Box::new(1_u8) }
        pub enum Reply { Ok(u8), Err(u8), Later }";
    for (by, body) in [
        ("crate::answer", "answer(user).unwrap(); delete();"),
        ("crate::answer", "answer(user).expect(Token::A)?; delete();"),
        (
            "crate::answer",
            "let mut a = answer(user); a.expect(Token::A)?; delete();",
        ),
        ("crate::answer", "if answer(user).is_ok() { delete(); }"),
        (
            "crate::answer",
            "if answer(user).is_err() { return Ok(()); } delete();",
        ),
        ("crate::answer", "answer(user).map(|x| delete());"),
        ("crate::answer", "answer(user).then(|| delete());"),
        ("crate::say", "say(user).unwrap(); delete();"),
        // Not an `Err` can also be a `Later`.
        (
            "lib::check",
            "if let Reply::Err(_) = lib::check(user) { return Ok(()); } delete();",
        ),
    ] {
        assert!(!is_allowed_with(own, body, by), "{body}");
        assert!(!is_after_success(own, body, by), "{body}");
    }
    let own = "pub fn check(user: &User) -> Result<(), Error> { load(user) }
        pub struct Answer;
        impl Answer { pub fn unwrap(self) -> bool { false } }";
    for by in ["crate::check", "lib::check"] {
        let body = format!("{}(user).unwrap(); delete();", by.replace("crate::", ""));
        assert!(is_allowed_with(own, &body, by), "{body}");
        assert!(is_after_success(own, &body, by), "{body}");
    }
}

#[test]
fn a_result_can_have_another_name() {
    let own = "type Result<T, E = Error> = std::result::Result<T, E>;";
    for items in [
        "use anyhow::Result;",
        "use diesel::QueryResult as Result;",
        own,
    ] {
        let items = format!("{items} fn h(u: &User) -> Result<bool> {{ load(u) }}");
        for (body, expected) in [
            ("if h(user)? { delete(); }", true),
            ("h(user)?; delete();", false),
            ("if !h(user)? { log(); } delete();", false),
            ("if !h(user)? { delete(); }", false),
        ] {
            let found = is_allowed_with(&items, body, "crate::h");
            assert_eq!(found, expected, "{items} {body}");
        }
    }
}

/// All functions that a call can go to have to ask, and each way out of them.
#[test]
fn every_function_and_build_has_to_ask() {
    let auth = "trait Auth { fn may(&self, u: &User) -> bool; } struct A; struct B;
        impl Auth for A { fn may(&self, u: &User) -> bool { ok(u) } }";
    let other = |attribute: &str, gives: &str| {
        format!(
            "{auth} {attribute} impl Auth for B {{ fn may(&self, u: &User) -> bool {{ {gives} }} }}"
        )
    };
    let ask = "let auth: &dyn Auth = make(); if auth.may(user) { delete(); }";
    let builds = |windows: &str| {
        let unix = "#[cfg(unix)] { ok(u) }";
        format!("fn h(u: &User) -> bool {{ #[cfg(windows)] {{ {windows} }} {unix} }}")
    };
    for (items, body, expected) in [
        (other("", "ok(u)"), ask, true),
        (other("", "true"), ask, false),
        // A test can have one that always says yes.
        (other("#[cfg(test)]", "true"), ask, true),
        (builds("ok(u)"), "if h(user) { delete(); }", true),
        (builds("true"), "if h(user) { delete(); }", false),
    ] {
        let found = is_allowed_with(&items, body, "crate::ok");
        assert_eq!(found, expected, "{items} {body}");
    }
}

/// For more than a name, such as a field or one of several checks.
#[test]
fn a_rule_can_say_what_a_check_is() {
    for (body, expected) in [
        ("if user.is_admin { delete(); }", true),
        ("if !user.is_admin { return Err(Error); } delete();", true),
        ("if user.is_admin || ok(user) { delete(); }", true),
        ("if user.is_admin || user.is_new { delete(); }", false),
        ("if user.is_new { delete(); }", false),
    ] {
        let code = format!(
            "{PROJECT} struct User {{ is_admin: bool, is_new: bool }} fn f(user: &User) -> Result<(), Error> {{ {body} }}"
        );
        let found = run_once(&[("src/lib.rs", &code)], |cx, out| {
            let checks = cx.checks(|code| {
                code.is_surely_named("crate::User::is_admin") || code.is_call_to("crate::ok")
            });
            for delete in cx.calls("delete") {
                if !checks.allow(delete) {
                    out.report(delete, "");
                }
            }
        });
        assert_eq!(found.is_empty(), expected, "{body}");
    }
}

/// A long function has many conditions, and each can be about the one before.
#[test]
fn many_conditions_do_not_take_long() {
    let steps: String = (1..3_000)
        .map(|i| format!("let x{i} = x{} && x{}; if x{i} {{ log(); }} ", i - 1, i - 1))
        .collect();
    let body = format!("let x0 = ok(user); {steps} if x2999 {{ delete(); }}");
    assert!(!is_allowed(&body, "crate::ok"));
}

/// The check can be in each function that calls the one with the `delete`.
#[test]
fn a_walk_can_stop_where_a_check_said_yes() {
    let ways = |callers: &str| {
        let code = format!("{PROJECT} fn remove(id: u8) {{ delete(id); }} {callers}");
        let found = run_once(&[("src/lib.rs", &code)], |cx, out| {
            let walk = cx.walk().stop_at(|code| code.is_allowed_by("crate::may"));
            for delete in cx.calls("delete") {
                for way in walk.up_from(delete, |code| code.is_public()) {
                    out.report_route(&way, "");
                }
            }
        });
        found.len()
    };
    let good = "pub fn a(user: &User) -> R { may(user)?; remove(1); Ok(()) }";
    let bad = "pub fn b(user: &User) { let _ = may(user); remove(2); }";
    let deep = "pub fn c() { between(); } fn between() { remove(3); }";
    assert_eq!(ways(good), 0);
    assert_eq!(ways(bad), 1);
    assert_eq!(ways(&format!("{good} {bad} {deep}")), 2);
}

/// The last rule of `err!` is no code before somebody uses it, but the call says which one it is.
#[test]
fn a_macro_can_say_no() {
    let own = "macro_rules! err {
        ($msg:expr) => {{ return Err(Error::new($msg)); }};
        ($msg:expr, Event $event:tt) => {{ return Err(Error::new($msg).with(Event $event)); }};
    }
    macro_rules! note { ($msg:expr) => { log($msg) }; ($msg:expr, stop) => { return Err($msg) } }
    macro_rules! deny { ($msg:literal $(, $r:expr)?) => { error!($msg); $( return $r; )? } }
    macro_rules! stop { ($($r:expr),+) => { $( error!($r); return Err($r); )+ } }";
    for (no, expected) in [
        ("err!(\"no\");", true),
        ("err!(\"no\", Event { kind: 1 });", true),
        ("note!(\"no\", stop);", true),
        ("note!(\"no\");", false),
        // What is in `$( .. )?` does not have to be there.
        ("deny!(\"no\");", false),
        ("deny!(\"no\"); return Ok(());", true),
        ("stop!(\"no\");", true),
    ] {
        let body = format!("{own} if !ok(user) {{ {no} }} delete();");
        assert_eq!(is_allowed(&body, "crate::ok"), expected, "{no}");
    }
}

#[test]
fn some_code_only_runs_after_a_call_went_well() {
    // Nobody knows the types of these. A `done` can be a `false`.
    for (body, expected) in [
        ("lib::save()?; delete();", true),
        ("let done = lib::save()?; delete();", true),
        ("let done = lib::save().await?; log(done); delete();", true),
        (
            "let Ok(_) = lib::save() else { return Err(Error) }; delete();",
            true,
        ),
        (
            "if let Err(e) = lib::save() { return Err(e); } delete();",
            true,
        ),
        ("if let Err(e) = lib::save() { log(e); } delete();", false),
        ("if let Ok(done) = lib::save() { delete(); }", true),
        ("if let Some(done) = lib::save().ok() { delete(); }", true),
        (
            "match lib::save() { Ok(done) => delete(), Err(_) => {} }",
            true,
        ),
        (
            "match lib::save() { Ok(done) => {} Err(_) => delete() }",
            false,
        ),
        (
            "match lib::save() { Err(E::Io) => {} _ => delete() }",
            false,
        ),
        ("match lib::save() { Err(_) => {} _ => delete() }", true),
        (
            "let r = lib::save(); if r.is_err() { return r; } delete();",
            true,
        ),
        ("let r = lib::save(); if r.is_ok() { delete(); }", true),
        ("let r = lib::save(); delete(); r?;", false),
        ("let done = lib::save().unwrap(); delete();", true),
        (
            "let done = lib::save().map_err(|_| Error).expect(\"no\"); delete();",
            true,
        ),
        ("lib::save().map(|done| delete());", true),
        ("lib::save().and_then(|done| delete());", true),
        ("lib::save().map_err(|e| delete());", false),
        ("lib::save().unwrap_or_else(|e| delete());", false),
        ("delete(lib::save()?);", true),
        ("lib::save(); delete();", false),
        ("let _ = lib::save(); delete();", false),
        ("lib::save().ok(); delete();", false),
        ("lib::save().unwrap_or(1); delete();", false),
        ("if a { lib::save()?; } delete();", false),
        ("delete(); lib::save()?;", false),
        ("while let Ok(x) = lib::save() { delete(); }", true),
        ("while let Ok(x) = lib::save() { b(); } delete();", false),
        (
            "spawn(async move { lib::save().await?; delete(); Ok(()) });",
            true,
        ),
    ] {
        assert_eq!(is_after_success("", body, "lib::save"), expected, "{body}");
    }
    // The project has these, with all kinds of answers.
    for (by, body, expected) in [
        ("crate::may", "may(user)?; delete();", true),
        ("crate::can", "can(user)?; delete();", true),
        ("crate::can", "if !can(user)? { delete(); }", true),
        ("crate::who", "who(user)?; delete();", true),
        (
            "crate::who",
            "if let Ok(role) = who(user) { delete(); }",
            true,
        ),
        (
            "crate::maybe",
            "let Some(x) = maybe(user) else { return }; delete();",
            true,
        ),
        ("crate::maybe", "maybe(user); delete();", false),
        ("crate::ok", "if ok(user) { delete(); }", true),
        ("crate::ok", "ok(user); delete();", false),
        // The error is in the `Ok`.
        ("crate::twice", "twice(user)?; delete();", false),
        ("crate::twice", "twice(user)??; delete();", true),
        ("crate::wait", "wait(user).await?; delete();", true),
        ("crate::wait", "if let x = wait(user) { delete(); }", false),
    ] {
        assert_eq!(is_after_success("", body, by), expected, "{by}: {body}");
    }
}

#[test]
fn a_helper_can_say_that_a_call_went_well() {
    for (helper, body, expected) in [
        (
            "fn store() -> Result<(), Error> { lib::save()?; Ok(()) }",
            "store()?; delete();",
            true,
        ),
        (
            "fn store() -> Result<bool, Error> { lib::save()?; Ok(false) }",
            "store()?; delete();",
            true,
        ),
        (
            "fn store() -> Result<(), Error> { lib::save() }",
            "store()?; delete();",
            true,
        ),
        (
            "fn store() -> Result<(), Error> { lib::save().map(|_| ()) }",
            "store()?; delete();",
            true,
        ),
        (
            "async fn store() -> Result<(), Error> { lib::save().await?; Ok(()) }",
            "store().await?; delete();",
            true,
        ),
        (
            "fn store() -> bool { lib::save().is_ok() }",
            "if store() { delete(); }",
            true,
        ),
        (
            "fn failed() -> bool { lib::save().is_err() }",
            "if failed() { return Ok(()); } delete();",
            true,
        ),
        (
            "fn store() -> Option<u8> { lib::save().ok() }",
            "if store().is_some() { delete(); }",
            true,
        ),
        // An error is lost here.
        (
            "fn store() -> Result<(), Error> { lib::save().ok(); Ok(()) }",
            "store()?; delete();",
            false,
        ),
        (
            "fn store() -> Result<(), Error> { if a { return Ok(()); } lib::save() }",
            "store()?; delete();",
            false,
        ),
        ("fn store() { lib::save()?; }", "store(); delete();", false),
        (
            "fn store() -> Result<(), Error> { lib::save()?; Ok(()) }",
            "let _ = store(); delete();",
            false,
        ),
    ] {
        assert_eq!(
            is_after_success(helper, body, "lib::save"),
            expected,
            "{helper} {body}"
        );
    }
}

fn is_after_success(items: &str, body: &str, by: &'static str) -> bool {
    let code =
        format!("{PROJECT} {items} async fn f(user: &User) -> Result<(), Error> {{ {body} }}");
    let rule = move |cx: FileCx, out: &mut Findings| {
        let delete = cx.calls("delete")[0];
        out.report(delete, delete.is_after_success_of(by).to_string());
    };
    let found = messages(&[("src/lib.rs", &code)], rule);
    // The same without a name.
    let rule = move |cx: ProjectCx, out: &mut Findings| {
        let saved = cx.successes(|code| code.is_surely_named(by));
        let delete = cx.calls("delete")[0];
        out.report(delete, saved.allow(delete).to_string());
    };
    let more = run_once(&[("src/lib.rs", &code)], rule);
    assert_eq!(found, [more[0].message()], "{body}");
    found == ["true"]
}

#[test]
fn some_code_only_runs_after_an_error() {
    for (body, expected) in [
        ("if let Err(e) = save() { log(e); }", "save()"),
        ("if let Err(E::Io) = save().await { log(e); }", "save()"),
        ("match save() { Ok(_) => {} Err(e) => log(e) }", "save()"),
        (
            "match save() { Err(E::Io) | Err(E::Net) => log(e), _ => {} }",
            "save()",
        ),
        ("match save() { Ok(x) => {} e => log(e) }", "save()"),
        ("match save() { Ok(5) => {} e => log(e) }", ""),
        (
            "match save() { Ok(5) => {} Err(_) if x => {} _ => log(e) }",
            "",
        ),
        ("let Ok(x) = save() else { log(e); return };", "save()"),
        ("let Some(x) = find() else { log(e); return };", ""),
        ("if save().is_err() { log(e); }", "save()"),
        ("if !save().is_ok() { log(e); }", "save()"),
        ("if save().is_ok() { return; } log(e);", "save()"),
        ("if find().is_none() { log(e); }", ""),
        ("if !find().is_some() { log(e); }", ""),
        ("if let None = find() { log(e); }", ""),
        ("match find() { Some(x) => {} None => log(e) }", ""),
        ("match find() { Some(x) => {} _ => log(e) }", ""),
        ("if matches!(find(), None) { log(e); }", ""),
        (
            "loop { let Some(job) = jobs.pop() else { log(e); break; }; }",
            "",
        ),
        // Without the `ok()`, it was an error.
        (
            "let Some(x) = save().ok() else { log(e); return };",
            "save()",
        ),
        ("if save().ok().is_none() { log(e); }", "save()"),
        (
            "let r = save().await.ok(); if r.is_none() { log(e); }",
            "save()",
        ),
        ("save().ok().unwrap_or_else(|| log(e));", "save()"),
        ("save().ok().ok_or_else(|| log(e))?;", "save()"),
        ("if save().ok().is_some() { log(e); }", ""),
        // Somebody makes an error out of nothing.
        (
            "if let Err(e) = find().ok_or(E) { log(e); }",
            "find().ok_or(E)",
        ),
        (
            "let r = find().cloned().ok_or_else(E::new); if r.is_err() { log(e); }",
            "find().cloned().ok_or_else(E::new)",
        ),
        (
            "if let Err(e) = known().context(\"a\") { log(e); }",
            "known().context(\"a\")",
        ),
        (
            "if let Err(e) = save().context(\"a\") { log(e); }",
            "save()",
        ),
        (
            "if let Err(e) = sure().context(\"a\") { log(e); }",
            "sure()",
        ),
        ("if let Ok(x) = find().ok_or(E) { log(e); }", ""),
        (
            "if let Err(e) = save().err().ok_or(E) { log(e); }",
            "save().err().ok_or(E)",
        ),
        (
            "if let Err(e) = find().ok_or(E).context(\"a\") { log(e); }",
            "find().ok_or(E)",
        ),
        (
            "let Ok(x) = save().ok().ok_or(E) else { log(e); return };",
            "save()",
        ),
        ("let r = save(); if r.is_err() { log(e); }", "save()"),
        (
            "let r = save().await.map_err(E::from); if let Err(e) = &r { log(e); }",
            "save()",
        ),
        (
            "let mut r = save(); r = b(); if let Err(e) = &r { log(e); }",
            "r",
        ),
        ("if matches!(save(), Err(_)) { log(e); }", "save()"),
        (
            "if let Err(e) = save() { if let Err(e) = send() { log(e); } }",
            "save(), send()",
        ),
        (
            "if let Err(e) = save() { if let None = find() { log(e); } }",
            "save()",
        ),
        ("save().map_err(|e| log(e))?;", "save()"),
        ("save().unwrap_or_else(|e| log(e));", "save()"),
        ("find().unwrap_or_else(|| log(e));", ""),
        ("find().ok_or_else(|| log(e))?;", ""),
        ("save().or_else(|e| log(e))?;", "save()"),
        ("find().or_else(|| log(e))?;", ""),
        ("save().map_or_else(|e| log(e), |x| 1);", "save()"),
        ("find().map_or_else(|| log(e), |x| 1);", ""),
        ("save().with_context(|| log(e))?;", "save()"),
        ("sure().with_context(|| log(e))?;", "sure()"),
        ("known().with_context(|| log(e))?;", ""),
        (
            "match save() { Err(_) | Err(E::Net) => log(e), _ => {} }",
            "save()",
        ),
        ("match save() { Err(_) | Ok(0) => log(e), _ => {} }", ""),
        // Only an error has something for these.
        ("let e = save().unwrap_err(); log(e);", "save()"),
        ("let e = save().await.expect_err(\"a\"); log(e);", "save()"),
        ("if let Some(e) = save().err() { log(e); }", "save()"),
        ("if save().err().is_some() { log(e); }", "save()"),
        ("let e = save().err()?; log(e);", "save()"),
        ("let e = save().err().unwrap(); log(e);", "save()"),
        ("save().err().map(|e| log(e));", "save()"),
        (
            "let r = save().err(); if let Some(e) = r { log(e); }",
            "save()",
        ),
        ("if save().err().is_none() { log(e); }", ""),
        ("let None = save().err() else { log(e); return };", "save()"),
        ("let Some(e) = save().err() else { log(e); return };", ""),
        // With these, it is a `Some` that the closure did not like.
        ("if find().is_none_or(|v| v > 1) { return; } log(e);", ""),
        ("if !find().is_none_or(|v| v > 1) { log(e); }", ""),
        ("if find().is_none_or(|v| v > 1) { log(e); }", ""),
        ("if save().is_ok_and(|v| v > 1) { return; } log(e);", ""),
        ("if save().is_err_and(|e| e > 1) { log(e); }", "save()"),
        // These are not the ones of an `Option` or a `Result`.
        ("if own().is_err() { log(e); }", ""),
        ("own().map_err(|e| log(e));", ""),
        ("own().unwrap_err(); log(e);", ""),
        ("if own().ok().is_none() { log(e); }", ""),
        ("if let Some(e) = own().err() { log(e); }", ""),
        ("if let Level::None = own() { log(e); }", ""),
        ("let Level::Ok = own() else { log(e); return };", ""),
        ("if let Reply::Err(e) = save() { log(e); }", "save()"),
        // It also runs if all is well.
        ("save()?; log(e);", ""),
        ("save().map(|e| log(e))?;", ""),
        ("save().map_or_else(|e| 1, |x| log(x));", ""),
        ("if let Ok(e) = save() { log(e); }", ""),
        ("if let Err(e) = save() { b(); } log(e);", ""),
        ("if save().is_err() || x { log(e); }", ""),
        ("if save().is_err() && x { log(e); }", "save()"),
        ("match save() { _ => log(e) }", ""),
        ("log(e);", ""),
    ] {
        let own = "pub struct Own;
            impl Own {
                fn is_err(&self) -> bool { true } fn unwrap_err(self) {}
                fn map_err(self, f: impl Fn(u8)) {} fn ok(self) -> Option<u8> { None }
                fn err(self) -> Option<u8> { None }
            }
            fn own() -> Own { Own }
            fn known() -> Option<u8> { None } fn sure() -> Result<u8, E> { Ok(1) }";
        let code = format!("{own} async fn f(x: X) {{ {body} }}");
        let found = messages(&[("src/lib.rs", &code)], |cx, out| {
            let log = cx.calls("log")[0];
            let failed: Vec<&str> = log.failed_before().into_iter().map(Code::text).collect();
            out.report(log, failed.join(", "));
        });
        assert_eq!(found, [expected], "{body}");
    }
}
