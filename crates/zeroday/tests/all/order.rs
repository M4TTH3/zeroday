//! Checks what a rule can find out about the order in which code runs.

use crate::support;
use zeroday::sdk::{Code, FileCx, Findings, Kind, Plugin, ProjectCx};

/// The names of the calls that `find` gives for the first `a()` in a function.
fn calls(
    body: &str,
    find: impl for<'a> Fn(Code<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> String {
    calls_in("2024", body, find)
}

/// The same for an edition of Rust.
fn calls_in(
    edition: &str,
    body: &str,
    find: impl for<'a> Fn(Code<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> String {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let is_call = |code: &Code| {
            matches!(
                code.kind(),
                Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Await { .. }
            )
        };
        let all = cx.find(|code| is_call(&code));
        let first = all.iter().find(|call| call.name() == "a").unwrap();
        for call in find(*first).into_iter().filter(is_call) {
            let is_await = matches!(call.kind(), Kind::Await { .. });
            out.report(call, if is_await { ".await" } else { call.name() });
        }
    };
    let code = format!("async fn f(x: X, m: M) {{ {body} }}");
    let package = format!("[package]\nname = \"app\"\nedition = \"{edition}\"");
    let files = [("src/lib.rs", &*code), ("Cargo.toml", &*package)];
    support::messages(&files, rule).join(" ")
}

#[test]
fn code_before_and_after() {
    let until = |code: Code<'_>| code.is_call_to("z");
    for (body, after, before) in [
        ("b(); a(); c();", "c", "b"),
        ("b(); if x { z(); } a(); if x { z(); c(); } d();", "d", "b"),
        ("loop { a(); b(); }", "a b", "a b"),
    ] {
        assert_eq!(calls(body, move |a| a.code_after(until)), after, "{body}");
        assert_eq!(calls(body, move |a| a.code_before(until)), before, "{body}");
    }
}

/// What runs while the value of `a()` is there. We ran most of these as real programs to see what
/// Rust does.
fn check_alive(cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        assert_eq!(calls(body, |a| a.code_while_alive()), *expected, "{body}");
    }
}

#[test]
fn a_variable_keeps_a_value_until_the_end_of_its_block() {
    check_alive(&[
        ("let g = m.a().unwrap(); b(); c();", "unwrap b c"),
        ("{ let g = m.a(); b(); } c();", "b"),
        ("if x { let g = m.a().await?; b(); } c();", ".await b"),
        ("let g = m.a(); g.b(); c(&g); d();", "b c d"),
        ("let g; g = m.a(); b();", "b"),
        ("let g; { g = m.a(); b(); } c();", "b c"),
        ("loop { b(); let g = m.a(); if x { continue; } c(); }", "c"),
        (
            "loop { b(); let g = m.a(); while x { c(); continue; } }",
            "c",
        ),
        (
            "'o: loop { b(); let g = m.a(); loop { c(); continue 'o; } }",
            "c",
        ),
        // Out of something else, and in something else.
        ("let g = { b(); m.a() }; c();", "c"),
        ("let g = unsafe { m.a() }; c();", "c"),
        ("let g = match x { 1 => m.a(), _ => b() }; c();", "c"),
        ("let g = loop { if x { break m.a(); } b(); }; c();", "c"),
        ("let g = Some(m.a()); b(); c();", "Some b c"),
        ("let g = Arc::new(m.a()); c();", "new c"),
        ("let g = Box::pin(m.a()); c();", "pin c"),
        (
            "let g = MutexGuard::map(m.a().unwrap(), |g| g); c();",
            "unwrap map c",
        ),
        ("let g = timeout(1, m.a()).await; c();", "timeout .await c"),
        ("let g = S { m: m.a() }; c();", "c"),
        ("let g = vec![m.a()]; c();", "c"),
        // Nobody knows how long a field is there.
        ("{ x.g = m.a(); b(); } c();", "b c"),
    ]);
    // The usual way without a panic.
    check_alive(&[(
        "let g = m.a().unwrap_or_else(PoisonError::into_inner); c().await;",
        "unwrap_or_else c .await",
    )]);
    for method in [
        "unwrap",
        "expect",
        "ok",
        "map_err",
        "context",
        "unwrap_or_else",
        "into_inner",
        "inspect_err",
        "transpose",
    ] {
        let body = format!("let g = m.a().{method}(x); c();");
        check_alive(&[(&body, &format!("{method} c"))]);
    }
}

#[test]
fn a_pattern_can_have_a_value() {
    check_alive(&[
        ("let (g, h) = (m.a(), b()); drop(h); c();", "b drop c"),
        ("let (g, h) = (m.a(), b()); drop(g); c();", "b"),
        ("let Pair { g, h } = m.a(); drop(g); c();", "drop c"),
        ("let Ok(g) = m.a() else { return b(); }; c();", "c"),
        ("let Ok(_) = m.a() else { return b(); }; c();", ""),
        ("if let Ok(g) = m.a() { b(); drop(g); c(); } d();", "b"),
        ("if let Ok(g) = m.a() && b() { c(); } d();", "b c"),
        ("while let Ok(g) = m.a() { b(); drop(g); c(); } d();", "b"),
        (
            "match m.a() { Ok(g) => { drop(g); b(); }, Err(_) => c() } d();",
            "c",
        ),
        // If the guard says no, the next arm gets it.
        (
            "match m.a() { Ok(g) if b() => { drop(g); c(); } _ => d() }",
            "b d",
        ),
        // The usual way to go on after somebody else had a panic.
        (
            "let g = match m.a() { Ok(g) => g, Err(e) => e.into_inner() }; b();",
            "into_inner b",
        ),
        (
            "let g = if let Ok(g) = m.a() { g } else { return }; b();",
            "b",
        ),
        // This one only borrows.
        (
            "let r = m.a(); match r { Ok(ref g) => b(), _ => return } c();",
            "b c",
        ),
        (
            "let r = m.a(); match r { Ok(g) => b(), _ => return } c();",
            "b",
        ),
        (
            "let r = m.a(); if let Ok(g) = r { drop(g); return; } c();",
            "c",
        ),
    ]);
}

#[test]
fn a_value_can_be_given_away() {
    check_alive(&[
        ("let g = m.a(); b(); drop(g); c();", "b"),
        ("drop(m.a()); c();", ""),
        ("let g = m.a(); if x { drop(g); } c();", "c"),
        ("let g = m.a(); if x { drop(g); return; } c();", "c"),
        ("let g = m.a(); x.push(g); c();", ""),
        ("save(m.a(), b()); c();", "b"),
        ("let g = m.a(); { g }; c();", ""),
        ("let g = m.a(); { let h = g; b(); } c();", "b"),
        ("let g = m.a(); { let h = &g; b(); } c();", "b c"),
        ("let g = m.a(); let _ = g; c();", "c"),
        // To another variable, which gives it away.
        ("let g = m.a(); let h = g; drop(h); c();", ""),
        (
            "let g = m.a(); let h = Some(g); b(); drop(h); c();",
            "Some b",
        ),
        ("let g = m.a(); let h = g.unwrap(); drop(h); c();", "unwrap"),
        (
            "let g = m.a(); let g = cv.wait(g).unwrap(); c();",
            "wait unwrap c",
        ),
        // Libraries have methods for a value that is done.
        (
            "let g = m.a()?; b(); g.commit().await?; c();",
            "b commit .await",
        ),
        ("let g = m.a(); g.finish(); c();", ""),
        ("let g = m.a(); if x { g.rollback()?; return; } c();", "c"),
        ("m.a().close(); c();", ""),
        // It is only pinned.
        ("let g = m.a(); tokio::pin!(g); c();", "c"),
        ("let g = m.a(); let g = pin!(g); c();", "c"),
        ("let g = m.a() as Box<dyn X>; c();", "c"),
        (
            "let g = m.a(); let h = Box::new(g) as Box<dyn X>; drop(h); c();",
            "new",
        ),
        // Another value takes its place.
        ("let mut g = m.a(); g = b(); c();", "b"),
        ("let mut g = m.a(); g += b(); c();", "b c"),
        // A closure can take it, and somebody else can run that.
        ("let g = m.a(); spawn(async move { g.b(); }); c();", ""),
        ("let g = m.a(); spawn(|| drop(g)); c();", ""),
        ("let g = m.a(); let h = move || g.b(); c();", "c"),
        ("let g = m.a(); each(|x| g.b()); c();", "each c"),
        // `let _ = g` does not use the variable, so the block does not take it.
        (
            "let g = m.a(); spawn(async move { let _ = g; }); c();",
            "spawn c",
        ),
        (
            "let g = m.a(); spawn(async move { _ = g.x; }); c();",
            "spawn c",
        ),
        ("let g = m.a(); spawn(async move { let _ = &g; }); c();", ""),
        (
            "let g = m.a(); spawn(async move { let _ = g; g.b(); }); c();",
            "",
        ),
        // Whoever waits for it still has it.
        ("save(m.a().unwrap()).await; c();", "unwrap save .await"),
        ("let g = m.a(); b(); save(g).await; c();", "b save .await"),
    ]);
}

/// The types of a function say if it gives the value back.
#[test]
fn an_own_function_can_keep_a_value() {
    let more = "struct Locked { inner: Option<Inner>, name: String } struct Inner(Guard);
        struct Loop { next: Box<Loop> } type Same = Guard;
        struct Maker; impl Maker { fn new(g: Guard) -> lib::Thing {} }
        fn wrap(g: Guard) -> Locked {} fn same(g: Guard) -> Result<(Guard, u8), E> {}
        fn alias(g: Guard) -> Same {} fn any<T>(x: T, y: u8) -> Vec<T> {}
        fn second(x: u8, g: Guard) -> Locked {} fn other(g: Guard, x: Inner) -> Option<Loop> {}
        async fn later(g: Guard) -> Locked {} fn unknown(g: Guard) -> lib::Thing {}
        fn plain(g: Guard) -> String {} fn done(g: Guard) {}
        impl Guard { fn done(self) -> u8 {} fn look(&self) {} fn name(mut self, x: u8) -> Self {}
        fn lock(self) -> Locked {} fn finish(&mut self) {} } struct Guard;
        impl Locked { fn new(g: Guard) -> Self {} fn save(g: Guard) {} fn len(g: Guard) -> usize {} }";
    for (line, expected) in [
        ("let y = wrap(g); b();", "wrap b"),
        ("let y = same(g)?; b();", "same b"),
        ("let y = alias(g); b();", "alias b"),
        ("let y = any(g, 1); b();", "any b"),
        ("let y = second(1, g); b();", "second b"),
        ("let y = later(g).await; b();", "later .await b"),
        ("wrap(g); b();", "wrap"),
        ("let y = wrap(g); drop(y); b();", "wrap"),
        ("let y = Locked::new(g); b();", "new b"),
        ("let y = other(g, x); b();", ""),
        ("let y = unknown(g); b();", ""),
        // Nobody knows the type, but a `new` mostly keeps what it gets.
        ("let y = Maker::new(g); b();", "new b"),
        ("let y = plain(g); b();", ""),
        ("done(g); b();", ""),
        ("let y = Locked::save(g); b();", ""),
        ("let y = Locked::len(g); b();", ""),
        ("let y = Unknown::len(g); b();", "len b"),
        // Methods can take it too.
        ("let g: Guard = g; g.done(); b();", ""),
        ("let g: Guard = g; g.look(); b();", "look b"),
        ("let g: Guard = g; let g = g.name(1); b();", "name b"),
        ("let g: Guard = g; let g = g.lock(); b();", "lock b"),
        (
            "let g: Guard = g; let g = g.name(1); g.done(); b();",
            "name",
        ),
        ("let g: Guard = g; g.finish(); b();", "finish b"),
    ] {
        let body = format!("let g = m.a(); {line} }} {more} fn end() {{");
        assert_eq!(calls(&body, |a| a.code_while_alive()), expected, "{line}");
    }
}

#[test]
fn a_value_without_a_variable_is_soon_gone() {
    check_alive(&[
        ("m.a().unwrap().push(b()); c();", "unwrap b push"),
        ("let n = m.a().unwrap().len(); c();", "unwrap len"),
        ("let _ = m.a(); c();", ""),
        ("_ = m.a(); c();", ""),
        ("save(m.a().unwrap().name, b()); c();", "unwrap b save"),
        ("save(&m.a().unwrap()).await; c();", "unwrap save .await"),
        ("return m.a().get(); c();", "get"),
        // A function only gets a reference, so what it gives is something else.
        ("let y = Arc::clone(&m.a().unwrap()); b();", "unwrap clone"),
        (
            "let y = String::from(&*m.a().unwrap()); b();",
            "unwrap from",
        ),
        ("let y = Config::from(&m.a().cfg); b();", "from"),
        ("let y = Some(&m.a().unwrap()); b();", "unwrap Some b"),
        // A condition is done before the rest runs.
        ("if m.a().is_empty() { b(); } c();", "is_empty"),
        ("if m.a().is_empty() && b() { c(); }", "is_empty"),
        ("let y = m.a().is_empty() || b();", "is_empty"),
        ("while m.a().is_empty() { b(); } c();", "is_empty"),
        (
            "match x { 1 if m.a().is_empty() => b(), _ => c() }",
            "is_empty",
        ),
        // And so is a branch.
        ("save(if x { m.a().len() } else { 0 }, b());", "len"),
        ("save(match x { 1 => m.a().len(), _ => 0 }, b());", "len"),
        // Here it stays longer than most people think.
        ("match m.a().get() { 1 => b(), _ => c() } d();", "get b c"),
        (
            "save(match m.a().get() { _ => b() }, c()); d();",
            "get b c save",
        ),
        ("if let Some(y) = m.a().get() { b(); } c();", "get b"),
        ("if x && let Some(y) = m.a().get() { b(); } c();", "get b"),
        ("while let Some(y) = m.a().pop() { b(); } c();", "pop b"),
        (
            "while let Some(y) = m.a().pop() { b(); if y { continue; } c(); }",
            "pop b c",
        ),
        (
            "for y in m.a().iter() { b(); if y { continue; } c(); } d();",
            "iter b c",
        ),
        // It gets the life of the variable.
        ("let y = &m.a(); b();", "b"),
        ("let y = &*m.a().unwrap(); b();", "unwrap b"),
        ("let y = &mut m.a().unwrap().name; b();", "unwrap b"),
        ("let y = &m.a()[0]; b();", "b"),
        ("let y = Some(&m.a()); b();", "Some b"),
        ("let y = if x { &m.a() } else { return }; b();", "b"),
        ("let y = &m.a().len(); b();", "len"),
    ]);
}

/// The `select!` waited before there was something in `g`.
#[test]
fn a_select_can_wait_before_there_is_a_value() {
    for (body, expected) in [
        (
            "let g = select! { g = m.a() => g, _ = s() => return }; c();",
            false,
        ),
        (
            "let g = select! { _ = s() => m.a(), _ = b() => return }; c();",
            false,
        ),
        (
            "let y = select! { _ = s() => &m.a(), _ = b() => return }; c();",
            false,
        ),
        ("select! { g = m.a() => c(&g), _ = s() => return }", false),
        (
            "loop { let g = select! { g = m.a() => g, _ = s() => return }; }",
            false,
        ),
        (
            "let g = m.a(); select! { _ = b() => c(&g), _ = s() => return }",
            true,
        ),
        (
            "let g = m.a(); select! { _ = b() => drop(g), _ = s() => return }",
            true,
        ),
        (
            "let mut h = None; loop { select! { g = m.a() => { h = Some(g); } _ = s() => b() } }",
            true,
        ),
        (
            "let g = select! { g = m.a() => g, _ = s() => return }; select! { _ = b() => c() }",
            true,
        ),
    ] {
        let code = format!("async fn f(m: M) {{ {body} }}");
        let found = messages(&code, |cx, out| {
            let first = cx.method_calls("a")[0];
            let waits = first.code_while_alive().into_iter();
            let mut waits = waits.filter(|code| matches!(code.kind(), Kind::Macro { .. }));
            out.report(first, waits.next().is_some().to_string());
        });
        assert_eq!(found, [expected.to_string()], "{body}");
    }
}

/// It works like a `match`: only one branch runs, and its value is the one of the macro.
#[test]
fn a_value_can_come_out_of_a_select() {
    for name in ["tokio::select!", "futures::select!", "select_biased!"] {
        for (body, expected) in [
            (
                "let g = SELECT { g = m.a() => g?, _ = s() => return b() }; c().await;",
                "c .await",
            ),
            (
                "let g = SELECT { _ = s() => return b(), g = m.a() => { b(); g } }; c();",
                "b c",
            ),
            (
                "let g = SELECT { g = m.a() => Some(g), _ = s() => None }; c();",
                "Some c",
            ),
            (
                "let g = SELECT { Ok(g) = m.a() => g, else => return }; c();",
                "c",
            ),
            (
                "let g = SELECT { g = m.a(), if x => g.unwrap(), _ = s() => return }; c();",
                "unwrap c",
            ),
            (
                "let g = SELECT { _ = s() => m.a(), _ = b() => return }; c();",
                "c",
            ),
            (
                "let g = loop { SELECT { g = m.a() => break g, _ = s() => b() } }; c();",
                "c",
            ),
            (
                "let g = SELECT { g = m.a() => { b(); drop(g); d() } _ = s() => d() }; c();",
                "b",
            ),
            (
                "SELECT { g = m.a() => { b(); d(&g); } _ = s() => e() } c();",
                "b d",
            ),
            ("SELECT { _ = m.a() => b(), _ = s() => e() } c();", "b"),
            (
                "let g = m.a(); SELECT { g = g => b(), _ = s() => e() } c();",
                "b",
            ),
            (
                "let mut g = m.a(); SELECT { h = &mut g => b(), _ = s() => e() } c();",
                "b s e c",
            ),
            (
                "let y = SELECT { _ = s() => &m.a(), _ = b() => return }; c();",
                "c",
            ),
            (
                "let y = SELECT { _ = s() => m.a().len(), _ = b() => return }; c();",
                "len",
            ),
        ] {
            let body = body.replace("SELECT", name);
            check_alive(&[(&body, expected)]);
        }
    }
    check_alive(&[
        // The one of `crossbeam` gets something out of a channel, and only borrows that.
        (
            "let r = m.a(); select! { recv(r) -> y => b(y), default => c() } d();",
            "b c d",
        ),
        (
            "let g = select! { recv(r) -> _ => m.a(), default => return b() }; d();",
            "d",
        ),
    ]);
}

#[test]
fn a_closure_has_values_of_its_own() {
    check_alive(&[
        ("let f = |y| { let g = m.a(); b(); }; c();", "b"),
        ("let f = |y| m.a().get(); c();", "get"),
        ("let g = m.a(); let f = || b(); c();", "c"),
        ("const X: u8 = a(); b();", ""),
    ]);
}

#[test]
fn the_edition_changes_how_long_a_value_is_there() {
    for (body, old, new) in [
        (
            "if let Some(y) = m.a().get() { b(); } else { c(); } d();",
            "get b c",
            "get b",
        ),
        ("save({ m.a().len() }, b());", "len b save", "len"),
        // The same in both.
        (
            "tokio::select! { Some(y) = m.a().get() => b(), _ = s() => c() } d();",
            "get b",
            "get b",
        ),
        ("if let Ok(g) = m.a() { drop(g); b(); } c();", "", ""),
        (
            "let g = m.a(); spawn(move || { let _ = g; }); c();",
            "spawn c",
            "spawn c",
        ),
        ("let Ok(g) = m.a() else { return b(); }; c();", "c", "c"),
    ] {
        for (edition, expected) in [("2021", old), ("2024", new)] {
            let found = calls_in(edition, body, |a| a.code_while_alive());
            assert_eq!(found, expected, "{edition} {body}");
        }
    }
}

/// Before 2021, a closure with `move` took everything that it names. We ran this with each edition.
#[test]
fn an_old_closure_takes_what_it_ignores() {
    for (edition, expected) in [("2018", ""), ("2021", "spawn c")] {
        let body = "let g = m.a(); spawn(move || { let _ = g; }); c();";
        let found = calls_in(edition, body, |a| a.code_while_alive());
        assert_eq!(found, expected, "{edition}");
    }
}

/// The lines where a function with this body ends, but never called `audit`, and how.
fn silent(body: &str) -> Vec<String> {
    let rule = |cx: FileCx, out: &mut Findings| {
        for function in cx.functions().into_iter().filter(|code| code.name() == "f") {
            for exit in function.exits_without(|code| code.is_call_to("crate::audit")) {
                let line = exit.code.line() + exit.code.line_count() - 1;
                out.report(exit.code, format!("{line} {:?}", exit.kind));
            }
        }
    };
    let code = format!("use crate::log::audit;\nfn f(x: X) {{ {body}\n}}");
    let files = [("src/lib.rs", &*code), ("src/log.rs", "pub fn audit() {}")];
    support::messages(&files, rule)
}

#[test]
fn a_forgotten_way_out_is_found() {
    for (body, expected) in [
        ("audit();", vec![]),
        ("save();", vec!["3 End"]),
        // Each branch at the end has an end of its own.
        (
            "match x { 1 => Err(x), _ => { audit(); Ok(1) } }",
            vec!["2 Error"],
        ),
        (
            "tokio::select! { _ = b() => Err(x), _ = c() => { audit(); Ok(1) } }",
            vec!["2 Error"],
        ),
        (
            "tokio::select! { _ = b() => Ok(x), _ = c() => { audit(); Ok(1) } }",
            vec!["2 End"],
        ),
        (
            "return futures::select! { _ = b() => Err(x), complete => { audit(); Ok(1) } };",
            vec!["2 Error"],
        ),
        (
            "tokio::select! { _ = b() => { audit(); Ok(x) } _ = c() => { audit(); Ok(1) } }",
            vec![],
        ),
        ("if x {\nreturn save(); }\naudit();", vec!["3 Return"]),
        ("save()?;\naudit();", vec!["2 Error"]),
        ("audit();\nsave()?;", vec![]),
        // Each branch at the end is a way out of its own.
        (
            "match x {\n1 => audit(),\n2 => save(),\n3 => Err(1),\n_ => return }",
            vec!["4 End", "5 Error", "6 Return"],
        ),
        (
            "return match x {\n1 => audit(),\n2 => save(),\n_ => Err(1) };",
            vec!["4 Return", "5 Error"],
        ),
        // The name alone does not call it.
        ("let f = audit;", vec!["3 End"]),
        // The macro has the way out.
        (
            "macro_rules! done { () => { return Ok(()) } }\nif x {\ndone!(); }\naudit();",
            vec!["4 Return"],
        ),
        (
            "macro_rules! err { ($x:expr) => {{ return Err($x); }} }\nif x { audit(); } else { err!(1) }",
            vec!["3 Error"],
        ),
        (
            "macro_rules! own { ($($x:tt)*) => { ensure!($($x)*) } }\nown!(x, \"no\");\naudit();",
            vec!["3 Error"],
        ),
        // For us, this `assert_eq!` has one input, and nobody knows how many there are.
        (
            "macro_rules! own { ($($x:tt)*) => {{ a(); assert_eq!($($x)*); }} }\nown!(x, y);\naudit();",
            vec!["3 Panic"],
        ),
        // With the log turned off, nobody reads what is in there.
        ("log::debug!(\"{}\", audit());", vec!["3 End"]),
        ("println!(\"{}\", audit());", vec![]),
    ] {
        assert_eq!(silent(body), expected, "{body}");
    }
}

/// Whether a user can delete something without a check.
#[test]
fn a_check_has_to_be_on_every_way() {
    for (body, is_checked) in [
        // A closure only runs after somebody made it.
        ("can_delete(user); each(|id| delete(id));", true),
        ("can_delete(user); spawn(async move { delete() });", true),
        (
            "can_delete(user); each(|x| each(|y| { a(); delete() }));",
            true,
        ),
        ("each(|id| { can_delete(id); delete(id) });", true),
        ("each(|x| { can_delete(x); each(|y| delete(y)) });", true),
        ("if x { can_delete(user); } each(|id| delete(id));", false),
        ("let c = || delete(); can_delete(user); c();", false),
        ("each(|x| can_delete(x)); each(|x| delete(x));", false),
        ("each(|id| delete(id)); can_delete(user);", false),
        ("can_delete(user); fn g() { delete(); }", false),
        ("if user.is_active && can_delete(user) { delete(); }", true),
        ("if user.is_admin || can_delete(user) { delete(); }", false),
        (
            "if !user.is_active || !can_delete(user) { return; } delete();",
            true,
        ),
        (
            "if !user.is_active && !can_delete(user) { return; } delete();",
            false,
        ),
        (
            "if let Some(user) = user && can_delete(user) { delete(); }",
            true,
        ),
        (
            "assert!(user.is_active && can_delete(user)); delete();",
            true,
        ),
        ("ensure!(can_delete(user), \"no\"); delete();", true),
        ("debug_assert!(can_delete(user)); delete();", false),
        ("if !can_delete(user) { exit(1) } delete();", true),
        ("if !user.is_active { exit(1) } delete();", false),
        (
            "if user.is_admin { can_delete(user); } else { exit(1) } delete();",
            true,
        ),
        (
            "match user { Some(user) if can_delete(user) => delete(), _ => {} }",
            true,
        ),
        (
            "match user { Some(user) => can_delete(user), _ => return }; delete();",
            true,
        ),
        ("while user.waits() && can_delete(user) { delete(); }", true),
        ("loop { if can_delete(user) { break; } } delete();", true),
        (
            "select! { _ = a() => can_delete(user), _ = b() => can_delete(user) } delete();",
            true,
        ),
        (
            "select! { _ = a() => can_delete(user), _ = b() => {} } delete();",
            false,
        ),
        (
            "#[cfg(unix)] can_delete(user); #[cfg(not(unix))] can_delete(user); delete();",
            true,
        ),
        ("#[cfg(unix)] can_delete(user); delete();", false),
        ("macro_rules! stop { () => { return }; } delete();", false),
        // It is not known what is in a variable, or when a closure runs.
        (
            "let ok = user.is_active && can_delete(user); if ok { delete(); }",
            false,
        ),
        ("let check = || can_delete(user); delete();", false),
        ("can_delete(user); let later = || delete();", true),
        // The name comes first, but nothing runs there.
        ("let check = can_delete; delete();", false),
        ("can_delete(delete());", false),
        ("can_delete(user); const N: u8 = delete();", false),
    ] {
        let code = format!("use std::process::exit; fn f(user: User) {{ {body} }}");
        let found = messages(&code, |cx, out| {
            let is_check = |code: Code| code.is_call_to("can_delete");
            let delete = cx.find(|code| code.is_call_to("delete"))[0];
            let is_after = delete.is_always_after(is_check);
            out.report(delete, is_after.to_string());
        });
        assert_eq!(found, [is_checked.to_string()], "{body}");
    }
}

/// The messages of a rule for one file.
fn messages(
    code: &str,
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<String> {
    support::messages(&[("src/lib.rs", code)], rule)
}

/// Somebody who asks about a type or the function itself has to hear "no", because "yes" would
/// hide a missing check.
#[test]
fn code_that_does_not_run_is_not_checked() {
    let code = "const N: u8 = b(); fn f() -> R { let y: T = b(); z(); let y: U = c(); || c() }";
    let found = messages(code, |cx, out| {
        let is_wanted = |code: Code| code.is_call_to("z");
        for code in cx.find(|code| {
            matches!(
                code.kind(),
                Kind::Call { .. }
                    | Kind::Closure { .. }
                    | Kind::Function { .. }
                    | Kind::NamedType { .. }
            )
        }) {
            let is_after = code.is_always_after(is_wanted);
            out.report(code, format!("{} {is_after}", code.text()));
        }
    });
    let found: Vec<&str> = found.iter().map(|line| line.as_str()).collect();
    let short = found.iter().filter(|line| line.len() < 20);
    assert_eq!(
        Vec::from_iter(short),
        [
            &"u8 false",
            &"b() false",
            &"R false",
            &"T false",
            &"b() false",
            &"z() false",
            &"U true",
            &"c() true",
            &"|| c() true",
            &"c() true"
        ]
    );
}

/// Types do not run, wherever they are.
#[test]
fn types_are_in_no_list() {
    for line in [
        "let y = x as T;",
        "let y: T = x;",
        "let y: Vec<[T; 2]> = x;",
        "let y = x as (T, u8);",
        "let y = x as Box<dyn T>;",
        "x.go::<T>();",
        "x.go::<(T, u8)>();",
        "go::<[T; 2]>(x);",
        "let y = Vec::<T>::new();",
        "let y = <Vec<T>>::new();",
        "own!(x as T, <T>::go);",
        "go::<T>(x);",
        "T::go(x);",
        "<T as Go>::go(x);",
        "let y = go::<T>;",
        "let y = T { x };",
        "let T { x } = x;",
        "if let T(y) = x {}",
        "let y = |y: T| -> T { y };",
    ] {
        let code = format!("fn f(user: &T, y: (T, u8)) -> T {{ {line} a(); }}");
        let found = messages(&code, |cx, out| {
            let is_type = |code: Code| matches!(code.kind(), Kind::NamedType { .. });
            let a = cx.find(|code| code.is_call_to("a"))[0];
            let mut all = a.code_before(|_| false);
            all.extend(cx.functions()[0].code_after(|_| false));
            let types = ["T", "u8", "(T, u8)", "[T; 2]", "dyn T", "Vec<T>"];
            all.retain(|&code| is_type(code) || types.contains(&code.text()));
            for code in all {
                out.report(code, code.text());
            }
            if a.is_always_after(is_type) {
                out.report(a, "after a type");
            }
        });
        assert!(found.is_empty(), "{line}: {found:?}");
    }
}

#[test]
fn a_block_can_always_leave() {
    let own = "macro_rules! own_bail { () => {} } macro_rules! own_return { () => { return } }
        fn stop() -> ! { loop {} }";
    for (block, expected) in [
        ("return;", true),
        ("b(); bail!(\"no\");", true),
        ("Err(1)?;", true),
        ("if y { return; } else { stop(); }", true),
        ("continue;", true),
        ("std::process::exit(1)", true),
        ("log::error!(\"no\");", false),
        ("b()?;", false),
        ("if y { return; }", false),
        ("own_bail!();", false),
        ("own_return!();", true),
        ("exit(1);", false),
    ] {
        let code = format!("{own} fn f() {{ loop {{ if x {{ {block} }} a(); }} }}");
        let found = messages(&code, |cx, out| {
            let outer = cx.find(|code| matches!(code.kind(), Kind::Loop { .. }))[1];
            let mut inside = outer.inside();
            let Some(Kind::If { then, .. }) = inside.find_map(|code| match code.kind() {
                kind @ Kind::If { .. } => Some(kind),
                _ => None,
            }) else {
                return;
            };
            out.report(outer, outer.at(*then).always_leaves().to_string());
        });
        assert_eq!(found, [expected.to_string()], "{block}");
    }
}

/// The same for the code that leaves, and not for the block around it.
#[test]
fn some_code_always_leaves() {
    let own =
        "macro_rules! done { () => { return } } macro_rules! maybe { () => { if x { return } } }";
    for (line, wanted, expected) in [
        ("return;", "return", true),
        ("break;", "break", true),
        ("continue;", "continue", true),
        ("bail!(1);", "bail!(1)", true),
        ("done!();", "done!()", true),
        ("maybe!();", "maybe!()", false),
        ("b()?;", "b()?", false),
        ("b();", "b()", false),
        ("if y { b() }", "y", false),
        ("while y { b() }", "b()", false),
    ] {
        let code = format!("{own} fn f() {{ loop {{ a(); {line} c(); }} }}");
        let found = messages(&code, move |cx, out| {
            let function = cx.functions()[0];
            let mut all = function.inside().filter(|code| code.text() == wanted);
            let leaves = all.next().unwrap();
            out.report(leaves, leaves.always_leaves().to_string());
        });
        assert_eq!(found, [expected.to_string()], "{line}");
    }
}

/// If the value of `a` does not fit, `select!` goes on to wait for the others.
#[test]
fn a_branch_of_select_can_get_something_else() {
    let code = "fn f() { select! { Some(y) = a() => b(), z = c() => d() } }";
    let found = messages(code, |cx, out| {
        let a = cx.find(|code| code.is_call_to("a"))[0];
        let is_y = |code: Code| matches!(code.kind(), Kind::Binding { .. }) && code.text() == "y";
        for call in a.code_after(is_y) {
            if matches!(call.kind(), Kind::Call { .. }) {
                out.report(call, call.name());
            }
        }
    });
    assert_eq!(found, ["a", "c", "d"]);
}

/// Finds every `delete` without a `check` before it.
struct Unchecked;

impl Plugin for Unchecked {
    fn id(&self) -> &'static str {
        "unchecked"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let checks = cx.always(|code| code.is_call_to("crate::check"));
        for delete in cx.calls("crate::delete") {
            let by_name = delete.is_always_after(|code| code.always_calls("crate::check"));
            let by_question = delete.is_always_after(|code| checks.done_by(code));
            if !by_name {
                out.report(delete, "nobody checked it");
            }
            if by_name != by_question {
                out.report(delete, "the two ways to ask are not the same");
            }
        }
    }
}

/// Whether the calls of `delete` always come after a `check`, also in a helper.
fn is_checked(more: &str, body: &str) -> bool {
    let code = format!(
        "fn check(x: X) -> Result<(), E> {{ go(x) }} fn delete() {{}}
        fn first(x: X) -> Result<(), E> {{ log(); check(x)?; Ok(()) }}
        fn second(x: X) -> Result<(), E> {{ if x.old {{ return Err(E); }} first(x) }}
        fn either(x: X) -> Result<(), E> {{ if x.old {{ check(x)?; Ok(()) }} else {{ second(x) }} }}
        fn careless(x: X) {{ check(x); }}
        fn strict(x: X) {{ check(x).unwrap(); }}
        fn stern(x: X) {{ if x.is_new {{ panic!(\"no\"); }} check(x).unwrap(); }}
        fn simple(x: X) -> bool {{ check(x).is_ok() }}
        async fn wait(x: X) -> Result<(), E> {{ check(x) }}
        fn maybe(x: X) -> Result<(), E> {{ if x.old {{ return Ok(()); }} check(x) }}
        fn later(x: X) {{ spawn(|| check(x)); }}
        fn again(x: X, n: u8) {{ if n > 0 {{ again(x, n - 1); }} else {{ check(x); }} }}
        {more} fn f(x: X, h: impl Has) {{ {body} delete(); }}"
    );
    let found = zeroday::check(Unchecked).file("src/lib.rs", &code).run();
    let found: Vec<&str> = found.iter().map(|one| one.message()).collect();
    match found[..] {
        [] => true,
        ["nobody checked it"] => false,
        _ => panic!("{found:?} in {body}"),
    }
}

#[test]
fn a_block_starts_before_what_is_in_it() {
    // Everything that is always after a `check`, by its name or its first word.
    let rule = |cx: FileCx, out: &mut Findings| {
        for code in cx.find(|code| code.is_call_to("delete") || is_block(code)) {
            if code.is_always_after(|before| before.name() == "check") {
                let first = code.text().split([' ', '(']).next().unwrap_or_default();
                out.report(code, first.to_owned());
            }
        }
    };
    for (body, expected) in [
        ("{ delete(); check(); }", &[][..]),
        ("if check() { log(); }", &["{"]),
        ("if check() { log(); } if x { log(); }", &["{", "if", "{"]),
        ("check(); { delete(); }", &["{", "delete"]),
        ("delete(check());", &["delete"]),
        ("loop { delete(); check(); }", &[]),
        (
            "check(); for x in list { delete(x); }",
            &["for", "{", "delete"],
        ),
    ] {
        let code = format!("fn f(x: bool, list: Vec<u8>) {{ {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, expected, "{body}");
    }
}

fn is_block(code: Code) -> bool {
    matches!(
        code.kind(),
        Kind::Block { .. } | Kind::If { .. } | Kind::Loop { .. } | Kind::For { .. }
    )
}

#[test]
fn a_check_in_a_helper_counts() {
    for (body, expected) in [
        ("check(x)?;", true),
        ("first(x)?;", true),
        ("second(x)?;", true),
        ("either(x)?;", true),
        ("if x.old { first(x)?; } else { second(x)?; }", true),
        // Nobody looks at the error.
        ("check(x);", false),
        ("first(x);", false),
        ("let _ = check(x);", false),
        ("let _ = first(x);", false),
        ("_ = first(x);", false),
        ("first(x).ok();", false),
        ("wait(x).await;", false),
        ("let _ = wait(x).await;", false),
        ("careless(x);", false),
        // Here somebody does, or there is none.
        ("wait(x).await?;", true),
        ("strict(x);", true),
        ("stern(x);", true),
        ("simple(x);", true),
        ("let _ = simple(x);", true),
        ("let _y = first(x);", false),
        ("let y = first(x);", false),
        ("let y = first(x); log!(\"{y:?}\");", true),
        ("let y = first(x); log(y);", true),
        ("let _y = first(x); log(_y);", true),
        ("let _ = first(x).map_err(|e| log(e));", false),
        ("first(x).context(\"no\").ok();", false),
        ("first(x).inspect_err(|e| log(e)).ok();", false),
        ("first(x).unwrap_or_default();", false),
        ("drop(first(x));", false),
        ("first(x).map_err(|e| E)?;", true),
        ("if first(x).is_err() { return; }", true),
        ("let Ok(y) = check(x) else { return };", true),
        ("maybe(x)?;", false),
        ("later(x);", false),
        ("if x.old { first(x)?; }", false),
        ("other::first(x);", false),
        // We only know that it does it if it comes back, and here it does not matter.
        ("again(x, 1);", false),
    ] {
        assert_eq!(is_checked("", body), expected, "{body}");
    }
    // After an answer that refuses, the code goes on. After an `Err`, it does not.
    let refuse = |result: &str, no: &str, ok: &str| {
        format!(
            "use axum::http::StatusCode;
            fn refuse(x: X) -> {result} {{ if x.old {{ return {no}; }} check(x).unwrap(); {ok} }}"
        )
    };
    let plain = refuse("StatusCode", "StatusCode::FORBIDDEN", "StatusCode::OK");
    assert!(!is_checked(&plain, "let y = refuse(x); log(y);"));
    let error = refuse(
        "Result<(), StatusCode>",
        "Err(StatusCode::FORBIDDEN)",
        "Ok(())",
    );
    assert!(is_checked(&error, "refuse(x)?;"));
    let has = "trait Has { fn has(&self); } struct A; struct B;
        impl Has for A { fn has(&self) { check(self).unwrap(); } }";
    let with_b = |body: &str| format!("{has} impl Has for B {{ fn has(&self) {{ {body} }} }}");
    assert!(is_checked(&with_b("first(self).unwrap();"), "h.has();"));
    assert!(!is_checked(&with_b("log();"), "h.has();"));
    // Nobody knows what `made` is, so it can also be something else that has a `has`.
    assert!(!is_checked(has, "let made = lib::make(); made.has();"));
}

/// The functions out of `code` that always remove a file, and the calls in the first one that do.
fn removers(code: &str) -> String {
    let rule = |cx: &ProjectCx, out: &mut Findings| {
        let name = "std::fs::remove_file";
        let strict = cx.always(|code| code.is_call_to(name));
        let any = cx.always(|code| code.is_call_to(name));
        // What it found out before is not the answer after that.
        let calls = cx.functions().into_iter().flat_map(Code::inside);
        _ = calls.filter(|call| any.done_by(*call)).count();
        let any = any.also_if_it_fails();
        for function in cx.functions() {
            let is_strict = function.always_calls(name);
            let is_any = function.always_tries(name);
            let calls = function.inside().filter(|code| any.done_by(*code));
            for call in calls {
                assert!(call.always_tries(name), "{}", call.text());
            }
            let mut calls = function.inside().filter(|code| strict.done_by(*code));
            assert!(calls.all(|call| call.always_calls(name)));
            assert_eq!(strict.done_by(function), is_strict, "{}", function.name());
            assert_eq!(any.done_by(function), is_any, "{}", function.name());
            if is_any {
                let mark = if is_strict { "" } else { "~" };
                out.report(function, format!("{mark}{}", function.name()));
            }
        }
    };
    let start = "use std::fs; fn go(p: &Path) -> io::Result<()> { fs::remove_file(p) }
        fn try_it(p: &Path) { let _ = go(p); }
        fn late(p: &Path) -> io::Result<()> { open(p)?; go(p) }
        fn stops(p: &Path) -> io::Result<()> { if old(p) { panic!(); } go(p) }
        async fn later(p: &Path) -> io::Result<()> { fs::remove_file(p) }";
    let found = zeroday::check(ForProject(rule))
        .file("src/lib.rs", &format!("{start} {code}"))
        .run();
    let found = found.iter().map(|one| one.message().to_owned());
    let found = found.filter(|name| !matches!(&**name, "go" | "~try_it" | "stops" | "later"));
    found.collect::<Vec<_>>().join(" ")
}

/// A rule for the whole project.
struct ForProject(fn(&ProjectCx, &mut Findings));

impl Plugin for ForProject {
    fn id(&self) -> &'static str {
        "for-project"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        (self.0)(cx, out);
    }
}

/// To clean up, most people do not look at the error. A `~` is for functions where that is so.
#[test]
fn a_call_can_count_if_it_fails() {
    for (body, expected) in [
        ("fs::remove_file(p).unwrap();", "f"),
        ("if let Err(e) = fs::remove_file(p) { log(e); }", "f"),
        ("let _ = fs::remove_file(p);", "~f"),
        ("_ = fs::remove_file(p);", "~f"),
        ("fs::remove_file(p).ok();", "~f"),
        ("fs::remove_file(p).unwrap_or_default();", "~f"),
        ("drop(fs::remove_file(p));", "~f"),
        ("let _ = tokio::fs::remove_file(p).await;", ""),
        ("if old(p) { let _ = fs::remove_file(p); }", ""),
        ("if old(p) { return; } let _ = fs::remove_file(p);", ""),
        ("if old(p) { panic!(); } let _ = fs::remove_file(p);", "~f"),
        (
            "if old(p) { let _ = fs::remove_file(p); } else { fs::remove_file(p).unwrap(); }",
            "~f",
        ),
        ("for p in list { let _ = fs::remove_file(p); }", ""),
        ("let later = || fs::remove_file(p);", ""),
        // Without an `.await`, this never does anything.
        ("let _ = later(p);", ""),
        ("later(p);", ""),
        ("let _ = later(p).await;", "~f"),
        // In a helper, and in a helper of that.
        ("let _ = go(p);", "~f"),
        ("go(p).unwrap();", "f"),
        ("try_it(p);", "~f"),
        // If the program stops, nobody cleans up.
        ("let _ = stops(p);", "~f"),
        // The file can still be there after an error, or if the program stops.
        ("late(p).unwrap();", ""),
        ("if let Err(e) = late(p) { log(e); }", ""),
        ("late(p)?;", ""),
        ("let _ = late(p);", ""),
        ("late(p).ok();", ""),
        ("other(p);", ""),
    ] {
        let code = format!("fn f(p: &Path) {{ {body} }}");
        assert_eq!(removers(&code), expected, "{body}");
    }
    let deep = "fn c(p: &Path) { b(p) } fn b(p: &Path) { a(p) } fn a(p: &Path) { try_it(p) }
        async fn d(p: &Path) { let _ = e(p).await; }
        async fn e(p: &Path) -> io::Result<()> { try_it(p); open(p)?; Ok(()) }
        fn g(p: &Path) -> io::Result<()> { try_late(p); Ok(()) }
        fn try_late(p: &Path) { let _ = late(p); }";
    assert_eq!(removers(deep), "~c ~b ~a ~d ~e");
}

/// Whether the `go()` in some code is surely after a check that went well, and after one that ran.
fn checks_before(body: &str) -> &'static str {
    before_go("crate::check", body)
}

/// The same for a call with another name.
fn before_go(name: &'static str, body: &str) -> &'static str {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let go = cx.calls("go")[0];
        let is_checked = go.is_always_after(|code| code.always_calls(name));
        let did_run = go.is_always_after(|code| code.always_tries(name));
        out.report(go, format!("{is_checked} {did_run}"));
    };
    let code = format!(
        "async fn check(x: &X) -> Result<(), E> {{ x.old() }}
        fn check_now(x: &X) -> Result<(), E> {{ rt().block_on(check(x)) }}
        fn maybe(x: &X) -> Option<()> {{ open(x)?; check_now(x).ok() }}
        async fn audit(x: &X) {{ check(x).await.unwrap(); }}
        fn stops(x: &X) -> Option<()> {{ if x.old {{ panic!() }} check_now(x).unwrap(); Some(()) }}
        fn returned(x: &X) -> Result<(), E> {{
            return match x.y {{ true => check_now(x), false => check_now(x) }};
        }}
        fn find(x: &X) -> Option<u8> {{ x.find() }}
        async fn allowed(x: &X) -> redis::RedisResult<()> {{ check(x).await?; Ok(()) }}
        fn start(x: X) -> JoinHandle<Result<(), E>> {{ tokio::spawn(check(&x)) }}
        async fn start_later(x: &X) -> Result<Result<(), E>, Late> {{ timeout(D, check(x)).await }}
        fn started(x: X) -> (u8, JoinHandle<Result<(), E>>) {{ (1, start(x)) }}
        async fn start_soon(x: &X) -> JoinHandle<Result<(), E>> {{ tokio::spawn(check(x)) }}
        async fn other(x: &X) -> Result<(), E> {{ x.other() }}
        fn only_if_old(e: E) -> Result<(), E> {{ if e.old {{ Ok(()) }} else {{ Err(e) }} }}
        fn start_audit(x: X) -> JoinHandle<()> {{ tokio::spawn(audit(&x)) }}
        fn try_start(x: X) -> Result<JoinHandle<Result<(), E>>, E> {{ Ok(start(x)) }}
        fn deny() -> Result<(), E> {{ Err(E) }}
        fn die(e: E) -> ! {{ log(e); std::process::exit(1) }}
        fn login(x: &X) -> Result<LoginResult, E> {{ check_now(x)?; Ok(LoginResult::new()) }}
        fn start_redis(x: X) -> JoinHandle<redis::RedisResult<()>> {{ tokio::spawn(allowed(&x)) }}
        fn both(x: &X) -> (u8, Result<(), E>) {{ (1, check_now(x)) }}
        fn later_all(x: &X) -> Vec<BoxFuture<Result<(), E>>> {{ vec![check(x).boxed()] }}
        fn all_of(x: &X) -> Vec<Result<(), E>> {{ vec![check_now(x)] }}
        async fn slow(x: &X) -> Result<(), E> {{
            match timeout(D, check(x)).await {{ Ok(r) => r, Err(_) => {{ warn!(\"slow\"); Ok(()) }} }}
        }}
        async fn too_slow(x: &X) -> Result<(), E> {{
            match timeout(D, check(x)).await {{ Ok(r) => r, Err(_) => Err(E::Slow) }}
        }}
        async fn in_task(x: &X) -> Result<(), E> {{
            tokio::spawn(check(x)).await.map_err(E::from).and_then(|r| r)
        }}
        async fn in_span(x: &X) -> Result<(), E> {{
            async move {{ check(x).await }}.instrument(span()).await
        }}
        struct Page;
        impl Page {{
            fn push(&self, r: Result<(), E>) {{ r.unwrap() }}
            fn or(&self, r: Result<(), E>) -> Result<(), E> {{ r }}
        }}
        fn start_all(x: X) -> Vec<JoinHandle<()>> {{ vec![start_audit(x)] }}
        fn start_maybe(x: X) -> JoinHandle<Option<()>> {{
            tokio::spawn(async move {{ check(&x).await.ok() }})
        }}
        fn boxed(x: &X) -> BoxFuture<Result<(), E>> {{ Box::pin(check(x)) }}
        trait Log {{ fn log(self) -> Self; fn or_stop(self); fn inspect(self, other: fn(())); }}
        impl Log for Result<(), E> {{
            fn log(self) -> Self {{ if self.is_err() {{ warn!(\"no\"); }} self }}
            fn or_stop(self) {{ if self.is_err() {{ panic!(\"no\") }} }}
            fn inspect(self, other: fn(())) {{ other(()) }}
        }}
        trait All {{ fn all_good(&self) -> Result<(), E>; }}
        impl All for Vec<Result<(), E>> {{ fn all_good(&self) -> Result<(), E> {{ look(self) }} }}
        async fn f(x: X, d: Duration) -> Result<(), E> {{ {body} go(); Ok(()) }}"
    );
    match &*support::messages(&[("src/lib.rs", &code)], rule).remove(0) {
        "true true" => "checked",
        "false true" => "ran",
        "false false" => "no",
        _ => "checked if it is good",
    }
}

/// Everything that can happen to the future and the error of a check.
#[test]
fn a_check_counts_if_somebody_waits_for_it_and_looks_at_its_error() {
    let mut wrong = String::new();
    for (body, expected) in [
        ("check(&x).await?;", "checked"),
        ("check_now(&x)?;", "checked"),
        ("boxed(&x).await?;", "checked"),
        // Nobody waits for it.
        ("let _ = check(&x);", "no"),
        ("check(&x);", "no"),
        ("drop(check(&x));", "no"),
        ("let later = check(&x);", "no"),
        ("let _ = check(&x).boxed();", "no"),
        ("let _ = Box::pin(check(&x));", "no"),
        ("let _ = boxed(&x);", "no"),
        ("let _ = timeout(d, check(&x));", "no"),
        ("let later = check(&x); later.await?;", "checked"),
        ("let later = check(&x); let _ = later.await;", "ran"),
        (
            "let later = check(&x); tokio::pin!(later); later.await?;",
            "checked",
        ),
        // Something else gets the error.
        ("let _ = timeout(d, check(&x)).await;", "ran"),
        ("timeout(d, check(&x)).await?;", "ran"),
        ("timeout(d, check(&x)).await??;", "checked"),
        ("timeout(d, check(&x)).await.unwrap()?;", "checked"),
        ("let done = timeout(d, check(&x)).await?; done?;", "checked"),
        (
            "match timeout(d, check(&x)).await { Ok(r) => r?, Err(_) => return Err(E) }",
            "checked",
        ),
        ("tokio::spawn(check(&x));", "ran"),
        ("tokio::spawn(check(&x)).await?;", "ran"),
        ("tokio::spawn(check(&x)).await??;", "checked"),
        (
            "let task = tokio::spawn(check(&x)); task.await??;",
            "checked",
        ),
        ("let task = tokio::spawn(check(&x)); task.abort();", "ran"),
        ("rt.block_on(check(&x))?;", "checked"),
        ("rt.block_on(check(&x));", "ran"),
        ("tasks.push(check(&x));", "ran"),
        ("join_all(vec![check(&x)]).await;", "ran"),
        // With others.
        ("tokio::join!(check(&x), b());", "ran"),
        (
            "let (one, two) = tokio::join!(check(&x), b()); one?;",
            "checked",
        ),
        (
            "let (one, two) = tokio::join!(check(&x), b()); two?;",
            "ran",
        ),
        ("let (_, two) = tokio::join!(check(&x), b()); two?;", "ran"),
        ("tokio::try_join!(check(&x), b())?;", "checked"),
        ("let _ = tokio::try_join!(check(&x), b());", "ran"),
        ("let (one, two) = (check_now(&x), 1); one?;", "checked"),
        ("let (one, two) = (check_now(&x), 1); two?;", "ran"),
        ("let (.., two) = tokio::join!(check(&x), b()); two?;", "ran"),
        ("let (one, two) = check(&x).join(b()).await; two?;", "ran"),
        (
            "let (one, ..) = tokio::join!(check(&x), b()); one?;",
            "checked",
        ),
        (
            "let (.., one) = tokio::join!(b(), check(&x)); one?;",
            "checked",
        ),
        (
            "tokio::select! { r = check(&x) => r?, _ = b() => return Err(E) }",
            "checked",
        ),
        (
            "tokio::select! { _ = check(&x) => {}, _ = b() => return Err(E) }",
            "ran",
        ),
        (
            "tokio::select! { _ = check(&x) => log(), _ = b() => return Err(E) }",
            "ran",
        ),
        // Nobody looks at what is made of it.
        ("let _ = check_now(&x).is_ok();", "ran"),
        ("check_now(&x).is_ok();", "ran"),
        ("let _ = check_now(&x).map(|_| 1);", "ran"),
        ("let _ = check_now(&x).log();", "ran"),
        ("let _ = !check_now(&x).is_ok();", "ran"),
        ("let _ = { check_now(&x) };", "ran"),
        (
            "let _ = if x.y { check_now(&x) } else { check(&x).await };",
            "ran",
        ),
        (
            "let _ = match x.y { true => check_now(&x), false => check(&x).await };",
            "ran",
        ),
        ("match check_now(&x) { _ => {} }", "ran"),
        ("match check_now(&x) { Ok(_) => {} Err(_) => () }", "ran"),
        ("if let Ok(_) = check_now(&x) {}", "ran"),
        ("if check_now(&x).is_ok() {}", "ran"),
        ("let ok = check_now(&x); let _ = ok.log();", "ran"),
        ("let ok = check_now(&x).is_ok();", "ran"),
        // And here somebody does.
        ("check_now(&x).log()?;", "checked"),
        ("check_now(&x).or_stop();", "checked"),
        ("check_now(&x).unwrap_or_log();", "checked"),
        (
            "check_now(&x).unwrap_or_else(|e| std::process::exit(1));",
            "checked",
        ),
        (
            "check_now(&x).unwrap_or_else(|e| { warn!(\"no\"); panic!(\"{e}\") });",
            "checked",
        ),
        ("check_now(&x).unwrap_or_else(die);", "checked"),
        ("check_now(&x).unwrap_or_else(only_log);", "ran"),
        ("check_now(&x).unwrap_or_else(|e| warn!(\"no\"));", "ran"),
        ("if check_now(&x).is_err() { return Err(E); }", "checked"),
        ("if !check_now(&x).is_ok() { return Err(E); }", "checked"),
        ("let ok = { check_now(&x) }; ok?;", "checked"),
        (
            "match check_now(&x) { Ok(_) => {} Err(e) => return Err(e) }",
            "checked",
        ),
        (
            "if let Err(e) = check_now(&x) { return Err(e); }",
            "checked",
        ),
        (
            "let Ok(_) = check_now(&x) else { return Err(E) };",
            "checked",
        ),
        ("let ok = check_now(&x); let _ = ok.log(); ok?;", "checked"),
        ("save(check_now(&x));", "checked"),
        // The helper can end with a `None` before it checks.
        ("maybe(&x);", "no"),
        ("let _ = maybe(&x);", "no"),
        ("maybe(&x).unwrap();", "checked if it is good"),
        (
            "if maybe(&x).is_none() { return Err(E); }",
            "checked if it is good",
        ),
        ("let _ = stops(&x);", "ran"),
    ] {
        let found = checks_before(body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// The same for lists, loops, closures and things that take the error away.
#[test]
fn a_check_counts_in_a_list_or_a_closure_too() {
    let mut wrong = String::new();
    for (body, expected) in [
        ("returned(&x)?;", "checked"),
        // It is too late, or both run at the same time.
        ("tokio::try_join!(check(&x), go())?;", "no"),
        ("let (a, b) = tokio::join!(check(&x), go()); a?;", "no"),
        ("let later = check(&x); go(); later.await?;", "no"),
        (
            "let task = tokio::spawn(check(&x)); go(); task.await??;",
            "ran",
        ),
        ("let r = check_now(&x); go(); r?;", "ran"),
        ("save(check_now(&x), go());", "ran"),
        ("let r = check_now(&x); r.and(go())?;", "ran"),
        // The error of a timeout or a task is another one.
        (
            "if timeout(d, check(&x)).await.is_err() { return Err(E); }",
            "ran",
        ),
        (
            "let Ok(_) = timeout(d, check(&x)).await else { return Err(E) };",
            "ran",
        ),
        (
            "let Ok(Ok(_)) = timeout(d, check(&x)).await else { return Err(E) };",
            "checked",
        ),
        (
            "match tokio::spawn(check(&x)).await { Ok(_) => {} Err(e) => return Err(e.into()) }",
            "ran",
        ),
        (
            "match tokio::spawn(check(&x)).await { Ok(Ok(_)) => {} _ => return Err(E) }",
            "checked",
        ),
        ("check(&x).timeout(d).await?;", "ran"),
        ("check(&x).timeout(d).await??;", "checked"),
        // This one cannot fail.
        ("timeout(d, audit(&x)).await?;", "checked"),
        ("tokio::spawn(audit(&x)).await.unwrap();", "checked"),
        ("timeout(d, audit(&x)).await;", "ran"),
        ("audit(&x).await;", "checked"),
        ("let _ = audit(&x).await;", "checked"),
        ("let _ = audit(&x);", "no"),
        // Both errors are in one.
        (
            "timeout(d, check(&x)).await.map_err(E::from).and_then(|r| r)?;",
            "checked",
        ),
        (
            "timeout(d, check(&x)).await.and_then(identity)?;",
            "checked",
        ),
        ("timeout(d, check(&x)).await.and_then(|r| Ok(1))?;", "ran"),
        (
            "timeout(d, check(&x)).await.map(|r| r.is_ok()).unwrap_or(false);",
            "ran",
        ),
        (
            "if !timeout(d, check(&x)).await.is_ok_and(|r| r.is_ok()) { return Err(E); }",
            "checked",
        ),
        ("timeout(d, check(&x)).await.flatten()?;", "checked"),
        ("timeout(d, check(&x)).await.unwrap_or(Err(E))?;", "checked"),
        (
            "timeout(d, check(&x)).await.unwrap_or_else(|_| Err(E))?;",
            "checked",
        ),
        ("timeout(d, check(&x)).await.unwrap_or(Ok(()))?;", "ran"),
        ("Ok(check_now(&x))?;", "ran"),
        ("let job = Job(check(&x)); job.0.await?;", "checked"),
        ("let job = Job(check(&x)); job.0;", "ran"),
        (
            "if let Some(later) = Some(check(&x)) { later.await?; } else { return Err(E); }",
            "checked",
        ),
        ("Some(check_now(&x)).unwrap()?;", "checked"),
        // Somebody takes it away.
        ("check_now(&x).or(Ok(()))?;", "ran"),
        ("check_now(&x).or(other(&x))?;", "ran"),
        (
            "let (a, b) = (check(&x).await, other(&x).await); a.or(b)?;",
            "ran",
        ),
        ("other(&x).or(check_now(&x))?;", "ran"),
        ("check_now(&x).or_else(|_| other(&x))?;", "ran"),
        ("check(&x).or_else(|_| other(&x)).await?;", "ran"),
        ("check_now(&x).or(Err(E))?;", "checked"),
        ("check_now(&x).or(deny())?;", "checked"),
        ("check_now(&x).or_else(|_| deny())?;", "checked"),
        ("check_now(&x).or_else(|_| bail!(\"no\"))?;", "checked"),
        ("check_now(&x).or_else(|_| { return Err(E); })?;", "checked"),
        ("check_now(&x).or_else(|_| panic!(\"no\"))?;", "checked"),
        (
            "check_now(&x).or_else(|e| { log(e); other(&x) })?;",
            "checked",
        ),
        ("check_now(&x).or_else(|e| { log(e); Ok(()) })?;", "ran"),
        ("Page.or(check_now(&x))?;", "checked"),
        ("other(&x).unwrap_or(check_now(&x))?;", "ran"),
        // Both are such a check.
        ("check_now(&x).or(check_now(&d))?;", "checked"),
        ("check_now(&x).or_else(|_| check_now(&d))?;", "checked"),
        ("check(&x).or_else(|_| check(&d)).await?;", "checked"),
        ("check_now(&x).or_else(|_| returned(&d))?;", "checked"),
        ("check(&x).await.or(check(&d).await)?;", "checked"),
        (
            "check_now(&x).or_else(|_| { if y { return Err(E); } check_now(&d) })?;",
            "checked",
        ),
        (
            "check_now(&x).or_else(|_| { if y { return Ok(()); } check_now(&d) })?;",
            "ran",
        ),
        (
            "check_now(&x).or_else(|_| if y { check_now(&d) } else { Ok(()) })?;",
            "ran",
        ),
        (
            "check_now(&x).or(if y { check_now(&d) } else { Ok(()) })?;",
            "ran",
        ),
        ("check_now(&x).or(other(&x)).or(check_now(&d))?;", "ran"),
        ("let _ = check_now(&x).or_else(|_| check_now(&d));", "ran"),
        ("check_now(&x).or_else(|_| Err(E))?;", "checked"),
        ("check_now(&x).or_else(|e| Err(E::from(e)))?;", "checked"),
        (
            "check_now(&x).or_else(|e| if e.is_bad() { Err(e) } else { Ok(()) })?;",
            "checked",
        ),
        ("check_now(&x).or_else(only_if_old)?;", "checked"),
        ("check_now(&x).is_ok().then_some(1);", "ran"),
        ("check_now(&x).is_ok().then_some(1).ok_or(E)?;", "checked"),
        ("log(check_now(&x).unwrap_err());", "ran"),
        (
            "let _ = timeout(d, check(&x)).await.and_then(identity);",
            "ran",
        ),
        (
            "let _ = timeout(d, check(&x)).await.map(|r| r.unwrap());",
            "ran",
        ),
        ("check_now(&x).is_ok().then(|| go())?;", "checked"),
        // All of a list.
        (
            "let mut all = Vec::new(); all.push(check(&x)); try_join_all(all).await?;",
            "checked",
        ),
        (
            "let mut all = Vec::new(); all.push(check(&x)); join_all(all).await;",
            "ran",
        ),
        (
            "let mut all = Vec::new(); all.push(check(&x)); all.clear();",
            "ran",
        ),
        (
            "let mut all = Vec::new(); if x.old { all.push(check(&x)); } try_join_all(all).await?;",
            "no",
        ),
        (
            "for r in join_all([check(&x), b()]).await { r?; }",
            "checked",
        ),
        (
            "for r in join_all([check(&x), b()]).await { if x.y { break; } r?; }",
            "ran",
        ),
        (
            "for r in join_all([check(&x), b()]).await { if x.y { continue; } r?; }",
            "ran",
        ),
        (
            "for r in join_all([check(&x), b()]).await { log(); }",
            "ran",
        ),
        (
            "for (n, r) in join_all([check(&x)]).await.into_iter().enumerate() { r?; }",
            "checked",
        ),
        (
            "for (n, r) in join_all([check(&x)]).await.into_iter().enumerate() { n?; }",
            "ran",
        ),
        (
            "for (r, n) in join_all([check(&x)]).await.into_iter().zip(names) { r?; }",
            "checked",
        ),
        (
            "for (r, n) in join_all([check(&x)]).await.into_iter().zip(names) { n?; }",
            "ran",
        ),
        (
            "join_all([check(&x)]).await.into_iter().collect::<Result<Vec<_>, E>>()?;",
            "checked",
        ),
        (
            "if join_all([check(&x)]).await.iter().any(|r| r.is_err()) { return Err(E); }",
            "checked",
        ),
        (
            "if !join_all([check(&x)]).await.iter().all(Result::is_ok) { return Err(E); }",
            "checked",
        ),
        (
            "join_all([check(&x)]).await.into_iter().try_for_each(|r| r)?;",
            "checked",
        ),
        (
            "join_all([check(&x)]).await.into_iter().for_each(|r| r.unwrap());",
            "checked",
        ),
        (
            "join_all([check(&x)]).await.into_iter().for_each(|r| log());",
            "ran",
        ),
        (
            "join_all([check(&x)]).await.into_iter().filter(|r| r.is_ok()).count();",
            "ran",
        ),
        (
            "let all = join_all([b(), check(&x)]).await; all[1]?;",
            "checked",
        ),
        (
            "let all = join_all([b(), check(&x)]).await; all[0]?;",
            "ran",
        ),
        (
            "let all = join_all([b(), check(&x)]).await; if all.is_empty() { return Err(E); }",
            "ran",
        ),
        ("for r in smallvec![check_now(&x)] { r?; }", "checked"),
        ("for r in smallvec![check_now(&x)] { log(); }", "ran"),
        (
            "let _ = join_all([check(&x)]).await.into_iter().collect::<Result<Vec<_>, E>>().is_ok();",
            "ran",
        ),
        (
            "join_all([check(&x)]).await.into_iter().collect::<Result<Vec<_>, E>>().map_err(E::from)?;",
            "checked",
        ),
        (
            "join_all([check(&x)]).await.into_iter().for_each(|r| { assert!(x.y); r.unwrap(); });",
            "checked",
        ),
        (
            "join_all([check(&x)]).await.into_iter().try_for_each(|r| { if x.y { return Ok(()); } r })?;",
            "ran",
        ),
        (
            "let all: Vec<Result<(), E>> = join_all([check(&x)]).await; all.all_good()?;",
            "checked",
        ),
        ("[check(&x)].run_all().await?;", "checked"),
        (
            "for r in join_all([check(&x), b()]).await { x.last = r; } x.last?;",
            "ran",
        ),
        (
            "let mut all = Vec::new(); for r in join_all([check(&x), b()]).await { all.push(r); }
            for r in all { r?; }",
            "checked",
        ),
        (
            "let mut all = Vec::new();
            for r in join_all([check(&x), b()]).await { if x.y { all.push(r); } }
            for r in all { r?; }",
            "ran",
        ),
        // A set of tasks.
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            while let Some(r) = set.join_next().await { r??; }",
            "checked",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            while let Some(Ok(r)) = set.join_next().await { r?; }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            while let Some(r) = set.join_next().await { r?; }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            if let Some(r) = set.join_next().await { r??; }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x)); go();
            while let Some(r) = set.join_next().await { r??; }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            if let Some(r) = set.join_next().await { r??; } else { return Ok(()); }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            let Some(r) = set.join_next().await else { return Ok(()) }; r??;",
            "ran",
        ),
        // It waits for something else.
        ("rt.spawn(check(&x)); rt.block_on(b())?;", "ran"),
        (
            "let mut all = join_all([check(&x), b()]).await.into_iter().enumerate();
            while let Some((1, r)) = all.next() { r?; }",
            "ran",
        ),
        // Nobody knows if this one had its turn.
        (
            "let mut all = FuturesUnordered::new(); all.push(check(&x)); all.next().await;",
            "no",
        ),
        (
            "let mut all = FuturesUnordered::new(); all.push(check(&x));
            while let Some(_) = all.next().await {}",
            "ran",
        ),
        (
            "let mut all = FuturesUnordered::new(); all.push(check(&x));
            while let Some(r) = all.next().await { r?; }",
            "checked",
        ),
        // Other code around it.
        ("unsafe { check_now(&x) }?;", "checked"),
        ("let _ = unsafe { check_now(&x) };", "ran"),
        ("async { check(&x).await }.await?;", "checked"),
        ("dbg!(check_now(&x))?;", "checked"),
        ("dbg!(check_now(&x));", "ran"),
        ("debug!(\"{:?}\", check_now(&x));", "no"),
        ("info!(\"{:?}\", check_now(&x));", "no"),
        ("println!(\"{:?}\", check_now(&x));", "checked"),
        ("let r = check_now(&x); debug!(\"{r:?}\");", "checked"),
        ("assert!(check_now(&x).is_ok());", "checked"),
        (
            "if matches!(check_now(&x), Err(_)) { return Err(E); }",
            "checked",
        ),
        ("matches!(check_now(&x), Err(_));", "ran"),
        (
            "if check_now(&x).is_ok() && x.y {} else { return Err(E); }",
            "checked",
        ),
        ("if x.y && check_now(&x).is_ok() { return Ok(()); }", "no"),
        (
            "if check_now(&x).is_ok() && go() { return Ok(()); }",
            "checked",
        ),
        (
            "(x.y && check_now(&x).is_ok()).then_some(1).ok_or(E)?;",
            "no",
        ),
        (
            "let ok = check_now(&x).is_ok() && x.y; go(); if !ok { return Err(E); }",
            "ran",
        ),
        ("while check_now(&x).is_err() && go() {}", "checked"),
        (
            "match x.n { _ if check_now(&x).is_ok() && go() => {} _ => return Err(E) }",
            "checked",
        ),
        ("(if x.y { check_now(&x) } else { Ok(()) })?;", "no"),
        (
            "(match x.y { true => check_now(&x), false => Ok(()) })?;",
            "no",
        ),
        ("let _ = &check_now(&x);", "ran"),
        ("save(Job { later: check(&x) });", "no"),
        (
            "while check_now(&x).is_err() { sleep(d).await; }",
            "checked",
        ),
        ("loop { if check_now(&x).is_ok() { break; } }", "checked"),
        (
            "match x.n { _ if check_now(&x).is_ok() => {} _ => return Err(E) }",
            "checked",
        ),
        // A variable that changes.
        ("let mut r = Ok(()); r = check_now(&x);", "ran"),
        ("let mut r = Ok(()); r = check_now(&x); r?;", "checked"),
        ("let mut r = check_now(&x); r = b(); r?;", "ran"),
        ("let mut r = check_now(&x); r?; r = b();", "checked"),
        ("let mut r = check_now(&x); if x.y { r = b(); } r?;", "ran"),
        (
            "let r; if x.y { r = check_now(&x); } else { return Ok(()); } r?;",
            "checked",
        ),
        ("_ = check_now(&x);", "ran"),
        ("x.last = check_now(&x); x.last?;", "checked"),
        ("x.last = check_now(&x); x.last = b(); x.last?;", "ran"),
        ("x.last?; x.last = check_now(&x);", "ran"),
        ("x.last = check_now(&x);", "ran"),
        (
            "let r = if x.y { check_now(&x) } else { check(&x).await }; r?;",
            "checked",
        ),
        (
            "let r = if x.y { check_now(&x) } else { Ok(()) }; r?;",
            "no",
        ),
    ] {
        let found = checks_before(body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// A rule can want one check or the other.
#[test]
fn one_of_two_checks_can_say_yes() {
    for (body, expected) in [
        ("check_admin(&x)?;", true),
        ("check_admin(&x).or_else(|_| check_owner(&x))?;", true),
        ("check_admin(&x).or(check_owner(&x))?;", true),
        ("check_admin(&x).or_else(|_| find(&x))?;", false),
    ] {
        let rule = |cx: &ProjectCx, out: &mut Findings| {
            let checks = cx.always(|code| code.name().starts_with("check_"));
            let go = cx.calls("go")[0];
            let is_checked = go.is_always_after(|code| checks.done_by(code));
            out.report(go, is_checked.to_string());
        };
        let code = format!("fn f(x: X) -> R {{ {body} go() }}");
        let run = zeroday::check(ForProject(rule)).file("src/lib.rs", &code);
        assert_eq!(run.run()[0].message(), expected.to_string(), "{body}");
    }
}

/// Each of these has a way to get to the `go()` without a check that went well.
#[test]
fn a_check_does_not_count_if_there_is_a_way_around_its_answer() {
    let mut wrong = String::new();
    for (body, expected) in [
        // It runs right after the check, before somebody looks.
        ("try_join_all([check(&x), go()]).await?;", "no"),
        (
            "let (Ok(_), Ok(_)) = (check_now(&x), go()) else { return Err(E) };",
            "ran",
        ),
        (
            "match (check_now(&x), go()) { (Ok(_), b) => {} _ => return Err(E) }",
            "ran",
        ),
        ("if check_now(&x).is_ok() & go() { a() }", "ran"),
        ("Pair { one: check_now(&x), two: go() }.one?;", "ran"),
        // Another branch says that it is fine.
        ("slow(&x).await?;", "ran"),
        (
            "let r = check_now(&x); let v = if y { r } else { Ok(()) }; v?;",
            "ran",
        ),
        (
            "let r = check_now(&x); let v = if y { Ok(()) } else { r }; v?;",
            "ran",
        ),
        (
            "let r = check_now(&x); let v = match y { 1 => r, 2 => return Err(E), _ => b() }; v?;",
            "ran",
        ),
        (
            "let v = match timeout(d, check(&x)).await { Ok(r) => r, Err(_) => Ok(()) }; v?;",
            "ran",
        ),
        (
            "let v = tokio::select! { r = check(&x) => r, _ = b() => Ok(()) }; v?;",
            "no",
        ),
        (
            "let ok = check_now(&x).is_ok(); let v = y || ok; if !v { return Err(E); }",
            "ran",
        ),
        (
            "let ok = check_now(&x).is_ok(); let v = y || (ok && z); if !v { return Err(E); }",
            "ran",
        ),
        (
            "let ok = check_now(&x).is_ok(); if !(y || ok) { return Err(E); }",
            "ran",
        ),
        // Here each of the other branches is fine.
        ("too_slow(&x).await?;", "checked"),
        (
            "let r = check_now(&x); let v = if y { r } else { return Err(E) }; v?;",
            "checked",
        ),
        (
            "let r = check_now(&x); let v = if y { r } else { log(); return Err(E); }; v?;",
            "checked",
        ),
        (
            "let r = check_now(&x); let v = match y { 1 => r, 2 => Err(E), _ => panic!() }; v?;",
            "checked",
        ),
        (
            "let v = tokio::select! { r = check(&x) => r, _ = b() => Err(E) }; v?;",
            "no",
        ),
        (
            "let ok = check_now(&x).is_ok(); let v = ok && y; if !v { return Err(E); }",
            "checked",
        ),
        (
            "let ok = check_now(&x).is_ok(); if !(y && ok) { return Err(E); }",
            "checked",
        ),
        (
            "let ok = check_now(&x).is_ok(); let v = y | ok; if !v { return Err(E); }",
            "ran",
        ),
        (
            "let ok = check_now(&x).is_ok(); let v = ok & y; if !v { return Err(E); }",
            "checked",
        ),
        (
            "let ok = check_now(&x).is_ok(); let bad = !ok || y; if bad { return Err(E); }",
            "checked",
        ),
        (
            "let ok = check_now(&x).is_ok(); let bad = !ok && y; if bad { return Err(E); }",
            "ran",
        ),
        (
            "let ok = check_now(&x).is_ok(); let bad = !ok | y; if bad { return Err(E); }",
            "checked",
        ),
        (
            "let ok = check_now(&x).is_ok(); let bad = !ok & y; if bad { return Err(E); }",
            "ran",
        ),
        (
            "let bad = check_now(&x).is_err() && y; if bad { return Err(E); }",
            "ran",
        ),
        (
            "let bad = check_now(&x).is_err() || y; if bad { return Err(E); }",
            "checked",
        ),
        (
            "let ok = matches!(check_now(&x), Ok(_)) && y; if !ok { return Err(E); }",
            "checked",
        ),
        (
            "let bad = matches!(check_now(&x), Err(_)) && y; if bad { return Err(E); }",
            "ran",
        ),
        (
            "let bad = matches!(check_now(&x), Err(_)) || y; if bad { return Err(E); }",
            "checked",
        ),
        // Nobody hears that the task or the time ended before the check.
        (
            "if let Ok(Err(e)) = timeout(d, check(&x)).await { return Err(e); }",
            "ran",
        ),
        (
            "match tokio::spawn(check(&x)).await { Ok(Err(e)) => return Err(e), _ => {} }",
            "ran",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(check(&x));
            while let Some(r) = set.join_next().await { if let Ok(Err(e)) = r { return Err(e); } }",
            "ran",
        ),
        (
            "let mut all = FuturesUnordered::new(); all.push(check(&x));
            while let Some(Err(e)) = all.next().await { return Err(e); }",
            "ran",
        ),
        (
            "if let Err(_) = timeout(d, check(&x)).await { return Err(E); }",
            "ran",
        ),
        (
            "match timeout(d, check(&x)).await { Ok(Err(e)) => return Err(e), Err(_) => return Err(E), Ok(Ok(_)) => {} }",
            "checked",
        ),
        // It is in something that nobody looks into.
        ("let s = Page { ok: check_now(&x), n: 1 };", "ran"),
        ("let s = Page { ok: check_now(&x), n: 1 }; s.ok?;", "ran"),
        ("let r = loop { break check_now(&x); }; go(); r?;", "ran"),
        ("save(Page { ok: check_now(&x) });", "ran"),
        // An own `push` can do more than one of a list.
        ("let all = Vec::new(); all.push(check_now(&x));", "ran"),
        ("let page = Page; page.push(check_now(&x));", "checked"),
        // It can fail, whatever the type is called.
        ("let _ = allowed(&x).await;", "ran"),
        ("let r = allowed(&x).await; go(); r?;", "ran"),
        ("allowed(&x).await?;", "checked"),
        ("start(x);", "ran"),
        ("start(x).await?;", "ran"),
        ("start_redis(x);", "ran"),
        ("start_redis(x).await??;", "checked"),
        ("login(&x)?;", "checked"),
        ("both(&x);", "ran"),
        ("both(&x).0?;", "ran"),
        ("both(&x).1?;", "checked"),
        ("started(x).1.await?;", "ran"),
        ("started(x).1.await??;", "checked"),
        ("later_all(&x);", "no"),
        ("join_all(later_all(&x)).await;", "ran"),
        ("for r in join_all(later_all(&x)).await { r?; }", "checked"),
        ("all_of(&x);", "ran"),
        ("for r in all_of(&x) { r?; }", "checked"),
        ("start_later(&x).await?;", "ran"),
        ("start_later(&x).await??;", "checked"),
        ("start_later(&x).await.unwrap_or(Ok(()))?;", "ran"),
        // A closure makes something good of it.
        (
            "check_now(&x).unwrap_or_else(|e| { warn!(\"no\"); User::guest() });",
            "ran",
        ),
        (
            "check_now(&x).unwrap_or_else(|e| { if e.is_bad() { exit(1) } User::guest() });",
            "ran",
        ),
        (
            "check_now(&x).unwrap_or_else(|e| { warn!(\"no\"); return; });",
            "ran",
        ),
        ("check_now(&x).or_else(|_| Ok(()))?;", "ran"),
        (
            "check_now(&x).or_else(|e| if e.is_bad() { Err(e) } else { Ok(()) })?;",
            "checked",
        ),
        (
            "check_now(&x).or_else(|e| { if e.is_old() { return Ok(()); } Err(e) })?;",
            "checked",
        ),
        ("check_now(&x).or_else(|e| Err(E::from(e)))?;", "checked"),
        // The first arm is for any answer.
        (
            "match (check_now(&x), y) { (_, true) => go(), (Ok(_), _) => a(), _ => return Err(E) }",
            "ran",
        ),
        (
            "match check_now(&x) { _ if y => go(), Ok(_) => a(), Err(e) => return Err(e) }",
            "ran",
        ),
        (
            "match check_now(&x) { r if y => go(), Ok(_) => a(), Err(e) => return Err(e) }",
            "ran",
        ),
        (
            "match (check_now(&x), y) { (_, true) => return Err(E), (Ok(_), _) => go(), _ => return Err(E) }",
            "checked",
        ),
        (
            "match timeout(d, check(&x)).await { Err(_) => a(), Ok(Err(e)) => return Err(e), Ok(Ok(_)) => go() }",
            "checked",
        ),
        (
            "match timeout(d, check(&x)).await { Err(e) => return Err(e), Ok(Ok(_)) => go(), _ => return Err(E) }",
            "checked",
        ),
        (
            "match (check_now(&x), y) { (Ok(_), _) => go(), (_, true) => a(), _ => return Err(E) }",
            "checked",
        ),
    ] {
        let found = checks_before(body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// Code in a closure, or in a block that runs later.
#[test]
fn a_check_counts_for_code_that_only_runs_after_a_yes() {
    let mut wrong = String::new();
    for (body, expected) in [
        ("check_now(&x).and_then(|_| go())?;", "checked"),
        ("check(&x).and_then(|_| go()).await?;", "checked"),
        ("if check_now(&x).is_ok_and(|_| go()) { a() }", "checked"),
        ("let _ = check_now(&x).map(|_| go());", "checked"),
        ("check_now(&x).ok().map(|_| go());", "checked"),
        (
            "check_now(&x).map_or_else(|e| log(e), |_| go());",
            "checked",
        ),
        ("check_now(&x).map_or(1, |_| go());", "checked"),
        ("check_now(&x).err().map(|e| go());", "ran"),
        (
            "check_now(&x).err().filter(|e| e.is_bad()).map(|e| go());",
            "ran",
        ),
        ("check_now(&x).map_or_else(|e| go(), |_| 1);", "ran"),
        ("check_now(&x).or_else(|e| go())?;", "ran"),
        ("timeout(d, check(&x)).await.map(|r| go());", "ran"),
        ("let _ = check_now(&x).map(|_| 1);", "ran"),
        ("check(&x).map(|r| go()).await;", "no"),
        // An own one can do anything.
        ("check_now(&x).inspect(|_| go());", "ran"),
        ("in_task(&x).await?;", "checked"),
        // A block is like a function without a name.
        ("async { check(&x).await }.await?;", "checked"),
        ("async { check(&x).await?; Ok(()) }.await?;", "checked"),
        (
            "async { check(&x).await?; go(); Ok(()) }.await?;",
            "checked",
        ),
        (
            "let later = async { check(&x).await }; go(); later.await?;",
            "no",
        ),
        ("let _ = async { check(&x).await }.await;", "ran"),
        ("let _ = async { check(&x).await?; Ok(()) }.await;", "ran"),
        (
            "async { x.repo.save(&check(&x).await?).await }.await?;",
            "checked",
        ),
        (
            "async { if y { return check(&x).await; } retry(check(&x)).await }.await?;",
            "checked",
        ),
        (
            "async { if y { return retry(check(&x)).await; } check(&x).await }.await?;",
            "checked",
        ),
        ("let _ = async { check(&x).await };", "no"),
        ("async { let _ = check(&x).await; Ok(()) }.await?;", "ran"),
        (
            "async { if y { return Ok(()); } check(&x).await }.await?;",
            "no",
        ),
        ("timeout(d, async { check(&x).await }).await?;", "ran"),
        ("timeout(d, async { check(&x).await }).await??;", "checked"),
        (
            "tokio::try_join!(async { check(&x).await }, b())?;",
            "checked",
        ),
        (
            "async { async { check(&x).await }.await }.await?;",
            "checked",
        ),
        ("in_span(&x).await?;", "checked"),
        ("spawn_blocking(move || check_now(&x)).await??;", "checked"),
        ("spawn_blocking(move || check_now(&x)).await?;", "ran"),
        ("spawn_blocking(move || check_now(&x));", "ran"),
        (
            "std::thread::spawn(move || check_now(&x)).join().unwrap()?;",
            "checked",
        ),
        (
            "spawn_blocking(move || { return check_now(&x); }).await.unwrap()?;",
            "checked",
        ),
        (
            "spawn_blocking(move || { return check_now(&x); }).await.unwrap();",
            "ran",
        ),
        (
            "spawn_blocking(move || check_now(&x).unwrap()).await?;",
            "checked",
        ),
        (
            "spawn_blocking(move || { check_now(&x).unwrap(); }).await;",
            "ran",
        ),
        (
            "tokio::spawn(async move { check(&x).await.unwrap(); });",
            "ran",
        ),
        ("async { all_of(&x) }.await;", "ran"),
        (
            "tokio::spawn(async move { match check(&x).await { Ok(_) => Some(1), Err(_) => None } }).await?;",
            "ran",
        ),
        (
            "tokio::spawn(async move { match check(&x).await { Ok(_) => 200, Err(_) => 403 } }).await?;",
            "ran",
        ),
        (
            "tokio::spawn(async move { if check(&x).await.is_ok() { Some(1) } else { None } }).await?;",
            "ran",
        ),
        (
            "tokio::spawn(async move { if check(&x).await.is_err() { return None; } Some(1) }).await?;",
            "ran",
        ),
        // What comes after the check can be anything, and the error is not in it.
        (
            "async { check(&x).await?; x.repo.save(&x).await }.await?;",
            "checked",
        ),
        (
            "async { check(&x).await?; timeout(d, other(&x)).await }.await?;",
            "checked",
        ),
        (
            "tokio::spawn(async move { check(&x).await?; x.repo.save(&x).await }).await??;",
            "checked",
        ),
        (
            "tokio::spawn(async move { check(&x).await?; x.repo.save(&x).await }).await?;",
            "ran",
        ),
        (
            "tokio::spawn(async move { check(&x).await.unwrap(); other(&x).await }).await?;",
            "checked",
        ),
        (
            "let r = if y { async { check(&x).await }.await } else { b() }; r?;",
            "no",
        ),
        (
            "tokio::spawn(async move { loop { b(); } }); go(); check(&x).await?;",
            "no",
        ),
        ("async { check(&x).await.unwrap(); }.await;", "checked"),
        ("async { timeout(d, check(&x)).await }.await?;", "ran"),
        ("async { timeout(d, check(&x)).await }.await??;", "checked"),
        ("async { retry(check(&x)).await }.await?;", "ran"),
        // Nobody knows whether these run what they get.
        ("block_in_place(|| check_now(&x))?;", "no"),
        ("retry(|| async { check(&x).await }).await?;", "no"),
        ("later(move || check_now(&x)).await??;", "no"),
    ] {
        let found = checks_before(body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// A task runs on its own, so its handle says nothing about the check.
#[test]
fn a_check_in_a_task_counts_if_somebody_waits_for_the_task() {
    let mut wrong = String::new();
    for (body, expected) in [
        // Something looks at the handle, and not at what the task gives.
        (
            "let h = tokio::spawn(check(&x)); info!(\"started {}\", h.id());",
            "ran",
        ),
        (
            "let h = tokio::spawn(async move { check(&x).await }); info!(\"started {}\", h.id());",
            "ran",
        ),
        ("let h = start(x); info!(\"started {}\", h.id());", "ran"),
        (
            "let (n, h) = started(x); info!(\"started {}\", h.id());",
            "ran",
        ),
        (
            "let h = start_soon(&x).await; info!(\"started {}\", h.id());",
            "ran",
        ),
        (
            "let h = tokio::spawn(check(&x)); save(h.abort_handle());",
            "ran",
        ),
        (
            "let h = tokio::spawn(check(&x)); if h.is_finished() { a() }",
            "ran",
        ),
        (
            "let h = tokio::spawn(check(&x)); while !h.is_finished() {}",
            "ran",
        ),
        (
            "let guard = AbortOnDrop(tokio::spawn(check(&x))); if guard.is_done() { a() }",
            "ran",
        ),
        (
            "if let Err(e) = try_start(x) { save(e); } else { return Err(E); }",
            "ran",
        ),
        ("let _ = start_soon(&x);", "no"),
        ("start_all(x);", "ran"),
        ("let hs = start_all(x); info!(\"{}\", hs.len());", "ran"),
        ("for h in start_all(x) { h.await; }", "ran"),
        ("for h in start_all(x) { h.await?; }", "checked"),
        ("start_maybe(x).await?;", "ran"),
        (
            "let h = tokio::spawn(check(&x)); match h.is_finished() { true => a(), false => b() }",
            "ran",
        ),
        (
            "let h = tokio::spawn(check(&x)); if let Some(id) = h.try_id() { save(id); } else { return Err(E); }",
            "ran",
        ),
        ("let guard = AbortOnDrop(tokio::spawn(check(&x)));", "ran"),
        (
            "let guard = AbortOnDrop(tokio::spawn(check(&x))); guard.0.abort();",
            "ran",
        ),
        (
            "let guard = AbortOnDrop(tokio::spawn(check(&x))); let AbortOnDrop(h) = guard; save(h.id());",
            "ran",
        ),
        (
            "let h = tokio::spawn(check(&x)); let r = timeout(d, h).await;",
            "ran",
        ),
        (
            "let hs = vec![tokio::spawn(check(&x)), tokio::spawn(b())]; join_all(hs).await;",
            "ran",
        ),
        (
            "tokio::select! { r = tokio::spawn(check(&x)) => r?, _ = b() => return Err(E) }",
            "ran",
        ),
        // The `?` is about the start of the thread.
        (
            "std::thread::Builder::new().spawn(move || { check_now(&x).unwrap(); })?;",
            "ran",
        ),
        (
            "std::thread::Builder::new().spawn(move || { check_now(&x).unwrap(); }).unwrap();",
            "ran",
        ),
        (
            "if let Err(e) = std::thread::Builder::new().spawn(move || check_now(&x)) { return Err(e); }",
            "ran",
        ),
        (
            "let h = std::thread::Builder::new().spawn(move || check_now(&x))?; h.join().unwrap()?;",
            "checked",
        ),
        (
            "let h = match std::thread::Builder::new().spawn(move || check_now(&x)) { Ok(h) => h, Err(e) => return Err(e) }; h.join().unwrap()?;",
            "checked",
        ),
        (
            "let h = tokio::spawn(audit(&x)); x.store.save(h.abort_handle()).await?;",
            "ran",
        ),
        (
            "let h = tokio::spawn(audit(&x)); x.tasks.add(h).await?;",
            "ran",
        ),
        ("start_audit(x);", "ran"),
        ("start_audit(x).await;", "ran"),
        ("try_start(x)?;", "ran"),
        ("if let Err(e) = try_start(x) { return Err(e); }", "ran"),
        (
            "let h = tokio::spawn(check(&x)); tokio::select! { _ = h => {}, _ = b() => return Err(E) }",
            "ran",
        ),
        (
            "let hs = vec![tokio::spawn(check(&x)), tokio::spawn(b())]; try_join_all(hs).await?;",
            "ran",
        ),
        // Here somebody waits.
        ("start_audit(x).await?;", "checked"),
        ("try_start(x)?.await??;", "checked"),
        (
            "let Ok(h) = try_start(x) else { return Err(E) }; h.await??;",
            "checked",
        ),
        (
            "let hs = vec![tokio::spawn(check(&x)), tokio::spawn(b())]; for r in try_join_all(hs).await? { r?; }",
            "checked",
        ),
        (
            "let h = tokio::spawn(check(&x)); tokio::pin!(h); (&mut h).await??;",
            "checked",
        ),
        (
            "let h = std::thread::spawn(move || check_now(&x)); h.join().map_err(|_| E)??;",
            "checked",
        ),
        (
            "let h = std::thread::spawn(move || check_now(&x).unwrap()); h.join().expect(\"no\");",
            "checked",
        ),
        (
            "tokio::select! { Ok(Ok(_)) = tokio::spawn(check(&x)) => {}, _ = b() => return Err(E) }",
            "checked",
        ),
        ("let h = start(x); h.await??;", "checked"),
        ("let h = start_soon(&x).await; h.await??;", "checked"),
        ("let (n, h) = started(x); h.await??;", "checked"),
        (
            "let guard = AbortOnDrop(tokio::spawn(check(&x))); guard.0.await??;",
            "checked",
        ),
        (
            "let h = tokio::spawn(check(&x)); timeout(d, h).await???;",
            "checked",
        ),
        (
            "let h = tokio::spawn(check(&x)); timeout(d, h).await??;",
            "ran",
        ),
        (
            "let hs = vec![tokio::spawn(check(&x)), tokio::spawn(b())]; for h in hs { h.await??; }",
            "checked",
        ),
        (
            "let hs = vec![tokio::spawn(check(&x)), tokio::spawn(b())]; for r in join_all(hs).await { r??; }",
            "checked",
        ),
        (
            "let (h1, h2) = (tokio::spawn(check(&x)), tokio::spawn(b())); let (a, b) = tokio::try_join!(h1, h2)?; a?; b?;",
            "checked",
        ),
        (
            "let (h1, h2) = (tokio::spawn(check(&x)), tokio::spawn(b())); tokio::try_join!(h1, h2)?;",
            "ran",
        ),
        (
            "let (h1, h2) = (tokio::spawn(check(&x)), tokio::spawn(b())); let (a, b) = tokio::join!(h1, h2); a??;",
            "checked",
        ),
        (
            "tokio::select! { r = tokio::spawn(check(&x)) => r??, _ = b() => return Err(E) }",
            "checked",
        ),
        // The check has no error of its own, so that of the task says it all.
        (
            "let h = tokio::spawn(async move { check(&x).await.unwrap() }); if let Err(e) = h.await { return Err(e); }",
            "checked",
        ),
        (
            "let h = tokio::spawn(async move { check(&x).await.unwrap() }); if h.await.is_err() { return Err(E); }",
            "checked",
        ),
        (
            "let h = tokio::spawn(audit(&x)); match h.await { Ok(_) => {} Err(e) => return Err(e) }",
            "checked",
        ),
        (
            "if let Err(e) = tokio::try_join!(tokio::spawn(audit(&x)), b()) { return Err(e); }",
            "checked",
        ),
        ("let h = tokio::spawn(audit(&x)); let _ = h.await;", "ran"),
        (
            "let mut set = JoinSet::new(); set.spawn(audit(&x)); while let Some(r) = set.join_next().await { r?; }",
            "checked",
        ),
        (
            "let mut set = JoinSet::new(); set.spawn(audit(&x)); while let Some(r) = set.join_next().await { if r.is_err() { return Err(E); } }",
            "checked",
        ),
        (
            "if start_audit(x).await.is_err() { return Err(E); }",
            "checked",
        ),
        (
            "if let Err(e) = timeout(d, tokio::spawn(audit(&x))).await { return Err(e); }",
            "ran",
        ),
        (
            "tokio::try_join!(tokio::spawn(audit(&x)), b()).record()?;",
            "checked",
        ),
        (
            "if timeout(d, audit(&x)).await.is_err() { return Err(E); }",
            "checked",
        ),
        (
            "let h = tokio::spawn(check(&x)); if let Err(e) = h.await { return Err(e); }",
            "ran",
        ),
    ] {
        let found = checks_before(body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// If nobody knows the type, there is most likely no error, and it is no future.
#[test]
fn a_call_of_a_library_counts_without_a_type() {
    let mut wrong = String::new();
    for (body, expected) in [
        ("lib::ping();", "checked"),
        ("lib::ping().await;", "checked"),
        ("let _ = lib::ping();", "ran"),
        ("_ = lib::ping();", "ran"),
        (
            "let ok = lib::ping(); go(); if ok { return Ok(()); }",
            "checked",
        ),
        ("x.path.join(lib::ping());", "checked"),
        ("x.limit.unwrap_or(lib::ping());", "checked"),
        ("x.all.push(lib::ping()); x.all.len();", "checked"),
        ("matches!(lib::ping(), State::Ready);", "checked"),
        // Somebody asks for an error, so there can be one.
        ("lib::ping()?;", "checked"),
        ("let r = lib::ping(); go(); r?;", "ran"),
        ("let r = lib::ping(); log(&r); go(); r?;", "ran"),
        ("lib::ping().is_err();", "ran"),
        // Somebody waits for it, so it is a future.
        ("let later = lib::ping(); go(); later.await;", "no"),
        ("timeout(d, lib::ping()).await;", "ran"),
        ("timeout(d, lib::ping()).await??;", "checked"),
        ("tokio::spawn(lib::ping());", "ran"),
    ] {
        let found = before_go("lib::ping", body);
        if found != expected {
            wrong += &format!("{body}\n  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
    // It does not run before the `.await`, also if nobody knows the type.
    for later in [
        "let t = timeout(d, lib::probe(&x));",
        "let t = join_all([lib::probe(&x)]);",
    ] {
        assert_eq!(before_go("lib::probe", later), "no", "{later}");
    }
    // A `None` is no error.
    assert_eq!(before_go("crate::find", "find(&x);"), "checked");
    assert_eq!(before_go("crate::find", "find(&x).is_some();"), "checked");
}

/// A rule can also ask only one call, or a function.
#[test]
fn a_call_did_it_if_nothing_runs_before_its_error_counts() {
    for (body, expected) in [
        ("check_now(&x)?;", true),
        ("if check_now(&x).is_err() { return Err(E); }", true),
        ("let r = check_now(&x); go(); r?;", false),
        ("save(check_now(&x), go());", false),
        ("let _ = check_now(&x);", false),
        ("assert!(check_now(&x).is_ok());", true),
        ("debug_assert!(check_now(&x).is_ok());", true),
        ("trace!(\"{}\", check_now(&x).is_ok());", false),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let calls = cx.calls("check_now");
            let did_it = calls[0].always_calls("crate::check_now");
            out.report(calls[0], did_it.to_string());
        };
        let code = format!(
            "fn check_now(x: &X) -> Result<(), E> {{ x.old() }} fn f(x: X) -> R {{ {body} go() }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.to_string()], "{body}");
    }
}

/// A way to get to what a check gives. `early()` always runs before somebody can look at that.
struct Form {
    start: &'static str,
    value: &'static str,
    end: &'static str,
    /// Whether the value is in one more `Result`, which only says if there was enough time or if a
    /// task got to its end.
    is_in_other: bool,
    /// Whether we follow the answer up to the end. If not, a rule has to hear that.
    is_followed: bool,
}

impl Form {
    fn new(start: &'static str, value: &'static str) -> Self {
        Form {
            start,
            value,
            end: "",
            is_in_other: false,
            is_followed: true,
        }
    }

    fn in_other(self) -> Self {
        Form {
            is_in_other: true,
            ..self.not_followed()
        }
    }

    fn not_followed(self) -> Self {
        Form {
            is_followed: false,
            ..self
        }
    }

    fn in_loop(self) -> Self {
        Form {
            end: "}",
            ..self.not_followed()
        }
    }
}

/// Every way to wait for a check and get to its error.
fn forms() -> Vec<Form> {
    vec![
        Form::new("", "check_now(&x)"),
        Form::new("", "check(&x).await"),
        Form::new("let later = check(&x); early();", "later.await"),
        Form::new("let later = Box::pin(check(&x)); early();", "later.await"),
        Form::new("let (r, _) = tokio::join!(check(&x), b());", "r"),
        Form::new("let (.., r) = tokio::join!(b(), c(), check(&x));", "r"),
        Form::new("let all = tokio::join!(b(), check(&x));", "all.1").not_followed(),
        Form::new("", "tokio::try_join!(check(&x), b())"),
        Form::new("", "timeout(d, check(&x)).await").in_other(),
        Form::new("let later = timeout(d, check(&x)); early();", "later.await").in_other(),
        Form::new("", "tokio::spawn(check(&x)).await").in_other(),
        Form::new("let task = tokio::spawn(check(&x)); early();", "task.await").in_other(),
        Form::new(
            "let r = tokio::select! {
                r = check(&x) => r,
                _ = b() => return Err(StatusCode::GONE),
            };",
            "r",
        )
        .not_followed(),
        Form::new(
            "let mut all = Vec::new(); all.push(check(&x)); early();",
            "try_join_all(all).await",
        )
        .not_followed(),
        Form::new(
            "let all = join_all([check(&x)]).await; early(); for r in all {",
            "r",
        )
        .in_loop(),
        Form::new(
            "let mut set = JoinSet::new(); set.spawn(check(&x)); early();
            while let Some(r) = set.join_next().await {",
            "r",
        )
        .in_other()
        .in_loop(),
    ]
}

/// What somebody does with a `Result`, which is the `$`, and whether the code after that only runs if it was good.
const USES: [(&str, bool); 9] = [
    ("$?;", true),
    ("$.unwrap();", true),
    ("if $.is_err() { return Err(StatusCode::GONE); }", true),
    ("let Ok(_) = $ else { return Err(StatusCode::GONE) };", true),
    ("match $ { Ok(_) => {} Err(e) => return Err(e) }", true),
    ("if let Err(e) = $ { return Err(e); }", true),
    ("let done = $; log(); done?;", true),
    ("let _ = $;", false),
    ("$;", false),
];

/// What we say about the `go()` after some use of a check. `None` if that is right.
fn wrong_about(form: &Form, used: &str, is_checked: bool) -> Option<String> {
    let rule = |cx: FileCx, out: &mut Findings| {
        let is_check = |code: Code| code.always_calls("crate::check");
        let check = cx.find(|code| code.is_call() && code.name().starts_with("check"));
        let check = check
            .into_iter()
            .rfind(|code| !code.text().contains("rt()"));
        let check = check.unwrap();
        let go = cx.calls("go")[0];
        let mut early = cx.calls("early").into_iter();
        let is_too_soon = early.any(|early| early.is_always_after(is_check));
        let no = check.if_it_says(false);
        let goes_on = no.code_after(|_| false).contains(&go);
        let exits = cx.functions().into_iter().find(|one| one.name() == "f");
        let exits = exits.unwrap().exits_without(|_| false).into_iter();
        let statuses = exits.filter_map(|exit| exit.possible_statuses());
        let is_403 = statuses.flatten().any(|status| status == 403);
        let found = [
            is_too_soon,
            go.is_always_after(is_check),
            no.is_known(),
            goes_on,
            is_403,
        ];
        out.report(go, found.map(|one| if one { "1" } else { "0" }).concat());
    };
    let body = format!("{} {used} {}", form.start, form.end);
    let code = format!(
        "use axum::http::StatusCode;
        async fn check(x: &X) -> Result<(), StatusCode> {{ Err(StatusCode::FORBIDDEN) }}
        fn check_now(x: &X) -> Result<(), StatusCode> {{ rt().block_on(check(x)) }}
        async fn f(x: X, d: Duration) -> Result<StatusCode, StatusCode> {{
            {body} go(); Ok(StatusCode::OK)
        }}"
    );
    let found = support::messages(&[("src/lib.rs", &code)], rule).remove(0);
    let says: Vec<bool> = found.chars().map(|one| one == '1').collect();
    let [is_too_soon, says_checked, is_known, goes_on, is_403] = says[..] else {
        panic!("{found}");
    };
    let mut wrong = Vec::new();
    if is_too_soon {
        wrong.push("the early one is checked");
    }
    if says_checked != is_checked {
        wrong.push(if is_checked { "not checked" } else { "checked" });
    }
    if is_known && goes_on == is_checked {
        wrong.push("the answer is known, but wrong");
    }
    if form.is_followed && !is_known {
        wrong.push("the answer is not known");
    }
    if is_403 && !is_checked {
        wrong.push("nobody gets that status");
    }
    (!wrong.is_empty()).then(|| format!("{body}\n  {}\n", wrong.join(", ")))
}

/// All forms with all uses, for every question that has to know where an error goes.
#[test]
fn an_error_is_followed_in_every_form() {
    let mut wrong = String::new();
    for form in forms() {
        for (used, is_checked) in USES {
            let here = used.replace('$', form.value);
            let is_seen = is_checked && !form.is_in_other;
            wrong.extend(wrong_about(&form, &here, is_seen));
            if form.is_in_other {
                let inside = used.replace('$', &format!("{}?", form.value));
                wrong.extend(wrong_about(&form, &inside, is_checked));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// Written by somebody who wants us to be slow.
#[test]
fn many_checks_are_no_problem() {
    let many = |line: &str| line.repeat(3_000);
    let copies = |copy: &dyn Fn(usize) -> String| (0..3_000).map(copy).collect::<String>();
    let deep = |start: &str, end: &str| format!("{}check(&x){}", start.repeat(50), end.repeat(50));
    for (body, is_checked) in [
        (many("check(&x)?; "), true),
        (many("let _ = check(&x).is_ok(); "), false),
        (many("let r = check(&x); let _ = r; "), false),
        (many("let r = check(&x); r?; "), true),
        (
            many("let r = check(&x); if r.is_err() { return r; } "),
            true,
        ),
        // The same list for all of them is too much as well.
        (many("all.push(check(&x)); "), false),
        (
            format!(
                "{} try_join_all(all).await?;",
                many("all.push(check(&x)); ")
            ),
            false,
        ),
        (
            many("let r = check(&x); all.push(r); for r in all { r?; } "),
            false,
        ),
        (many("r = check(&x); r?; "), false),
        (many("x.r = check(&x); x.r?; "), false),
        (many("async { check(&x) }.await?; "), true),
        (many("check(&x).map(|r| 1); "), false),
        (
            format!(
                "{} check(&x) {}?;",
                "async { ".repeat(50),
                " }.await".repeat(50)
            ),
            true,
        ),
        (
            format!(
                "let r = check(&x); let v = match y {{ {} {} _ => r }}; v?;",
                many("1 => Err(E), "),
                many("1 => r, ")
            ),
            false,
        ),
        (
            format!("try_join_all([{}]).await?;", many("later(&x), ")),
            true,
        ),
        (format!("tokio::try_join!({})?;", many("later(&x), ")), true),
        // This is too much to follow, so we do not say that somebody looks at it.
        (format!("let r = check(&x); {}", many("r.is_ok(); ")), false),
        (
            format!(
                "let r0 = check(&x); {}",
                copies(&|n| format!("let r{} = r{n}.log(); ", n + 1))
            ),
            false,
        ),
        (format!("let _ = {};", deep("{ ", " }")), false),
        (format!("{}?;", deep("own(", ")")), true),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let go = cx.calls("go")[0];
            let is_it = |code: Code| code.always_calls("crate::check");
            out.report(go, go.is_always_after(is_it).to_string());
        };
        let code = format!(
            "fn check(x: &X) -> Result<(), E> {{ x.old() }}
            async fn later(x: &X) -> Result<(), E> {{ check(x) }}
            async fn f(x: X) -> R {{ let mut all = Vec::new(); let mut r = Ok(()); {body} go() }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [is_checked.to_string()], "{}", &body[..50]);
    }
}

/// What decides about the first `a()`, with what each question is about if that is not the same.
fn conditions(body: &str) -> String {
    let rule = |cx: FileCx, out: &mut Findings| {
        let first = cx.calls("a")[0];
        let shown = first.conditions().into_iter().map(|one| {
            let no = if one.is { "" } else { "not " };
            match one.about == one.code {
                true => format!("{no}{}", one.code.text()),
                false => format!("{no}{} of {}", one.code.text(), one.about.text()),
            }
        });
        out.report(first, shown.collect::<Vec<_>>().join(", "));
    };
    let code = format!("async fn f(x: X, y: Y) {{ {body} }}");
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

/// `check(x)?;` can mean that somebody forgot to look at what it gave.
#[test]
fn a_check_can_only_say_that_there_was_no_error() {
    for (body, expected) in [
        ("x.check()?; a();", true),
        ("let _ = x.check()?; a();", true),
        ("let ok = x.check()?; log(ok); a();", true),
        ("if x.check()? { a(); }", false),
        ("if !x.check()? { return; } a();", false),
        ("let ok = x.check()?; if !ok { return; } a();", false),
        ("assert!(x.check()?); a();", false),
        ("if x.check().is_ok() { a(); }", false),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let first = cx.calls("a")[0];
            let conditions = first.conditions();
            let is_only = conditions.iter().any(|one| one.is_only_no_error());
            out.report(first, is_only.to_string());
        };
        let code = format!("async fn f(x: X) {{ {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.to_string()], "{body}");
    }
}

#[test]
fn what_decides_about_some_code() {
    for (body, expected) in [
        ("a();", ""),
        ("if x.ok() { a(); }", "x.ok()"),
        ("if x.ok() { return; } a();", "not x.ok()"),
        ("if x.ok() { log(); } a();", ""),
        // A variable has the value that it got.
        ("let ok = x.ok(); if ok { a(); }", "ok, x.ok()"),
        ("let ok = !x.ok(); if ok { return; } a();", "not ok, x.ok()"),
        ("let ok = x.ok() && y; if ok { a(); }", "ok, x.ok(), y"),
        ("let ok = x.ok() || y; if ok { a(); }", "ok, x.ok() || y"),
        (
            "let ok = x.ok() || y; if !ok { a(); }",
            "not ok, not x.ok(), not y",
        ),
        ("let mut ok = x.ok(); ok = y; if ok { a(); }", "ok"),
        ("if y { a(); }", "y"),
        ("let y = y; if y { a(); }", "y, y"),
        // Another build does not have the first arm.
        ("match x { #[cfg(unix)] _ if y => {} _ => a() }", ""),
        ("match y { #[cfg(unix)] true => {} _ => a() }", ""),
        ("match x { _ if y => {} _ => a() }", "not y"),
        // It says what a pattern is for.
        (
            "if let Some(z) = x.get() { a(); }",
            "let Some(z) = x.get() of x.get()",
        ),
        (
            "match x.get() { Some(z) => a(), None => {} }",
            "Some(z) of x.get()",
        ),
        (
            "match x.get() { None => {} z => a() }",
            "not None of x.get()",
        ),
        ("x.check()?; a();", "x.check()? of x.check()"),
        ("match x.ok() { true => a(), false => {} }", "x.ok()"),
        (
            "match x.ok() { true => return, false => {} } a();",
            "not x.ok()",
        ),
        ("match x.ok() { false => {} _ => a() }", "x.ok()"),
        (
            "if matches!(x.get(), Some(z) if z) { a(); }",
            "Some(z) of x.get(), z",
        ),
        (
            "let ok = matches!(y, 1 | 2); if !ok { a(); }",
            "not ok, not 1 | 2 of y",
        ),
        // Its value says more than that it went well.
        ("if x.ok()? { a(); }", "x.ok()? of x.ok()"),
        ("if x.ok()? { return; } a();", "not x.ok()? of x.ok()"),
        (
            "let ok = x.ok()?; if !ok { a(); }",
            "not ok, not x.ok()? of x.ok()",
        ),
        // Closures and blocks are only made if the code around them runs.
        ("if y { x.each(|z| if z { a() }); }", "y, z"),
        (
            "if y { return; } spawn(async move { x.go().await?; a() });",
            "not y, x.go().await? of x.go().await",
        ),
        ("let go = || { if y { return; } a(); }; go();", "not y"),
        ("x.ok().then(|| a());", "x.ok()"),
        ("if y { (x.ok() && !z).then(|| a()); }", "y, x.ok(), not z"),
        // The `then` of a future always runs.
        ("x.go().then(|z| a());", ""),
        ("x.ok().map(|| a());", ""),
    ] {
        assert_eq!(conditions(body), expected, "{body}");
    }
}

/// Written by somebody who wants us to be slow.
#[test]
fn many_conditions_are_no_problem() {
    let count = 3_000;
    let twice = (1..count).map(|n| format!("let b{n} = b{0} && b{0}; ", n - 1));
    let twice = format!("let b0 = x.ok(); {}", twice.collect::<String>());
    for body in [
        format!("{twice} if b{} {{ a(); }}", count - 1),
        format!("{} a();", "if x.ok() { return; } ".repeat(count)),
        format!("a(); {}", "if x.ok() { return; } b(); ".repeat(count)),
        format!("match x {{ {} _ => a() }}", "1 => b(), ".repeat(count)),
    ] {
        assert!(conditions(&body).len() < 100 * count, "{}", &body[..50]);
    }
}

/// `join!` and `select!` have an `.await` in them that nobody sees.
#[test]
fn some_macros_also_wait() {
    for (body, expected) in [
        ("x.await;", true),
        ("tokio::join!(a, b);", true),
        ("use tokio::select; select! { _ = a => {} }", true),
        // One with another name does not change it.
        (
            "macro_rules! select { ($a:expr) => { $a } } tokio::select! { _ = a => {} }",
            true,
        ),
        ("futures::try_join!(a, b)?;", true),
        (
            "use crossbeam::select; select! { recv(a) -> x => {} }",
            false,
        ),
        ("macro_rules! join { () => {}; } join!();", false),
        ("tokio::pin!(a);", false),
        ("a.join();", false),
    ] {
        let code = format!("async fn f() {{ {body} }}");
        let found = messages(&code, |cx, out| {
            for code in cx.find(|code| code.is_await()) {
                out.report(code, "");
            }
        });
        assert_eq!(found.len(), usize::from(expected), "{body}");
    }
}

#[test]
fn a_name_only_has_the_ways_out_after_it_got_a_value() {
    let rule = |cx: FileCx, out: &mut Findings| {
        for name in cx.find(|code| code.name() == "made" && code.parent().is_some()) {
            if !matches!(name.kind(), Kind::Binding { .. }) {
                continue;
            }
            for exit in name.exits_without(|code| code.is_call_to("clean")) {
                out.report(exit.code, exit.code.text().to_owned());
            }
        }
    };
    for (body, expected) in [
        (
            "let made = make()?; if x { return early(); } clean(made)",
            &["return early()"][..],
        ),
        (
            "if let Ok(made) = make() { if x { return early(); } clean(made) } else { late() }",
            &["return early()"],
        ),
        (
            "let Ok(made) = make() else { return never() }; clean(made); done()",
            &[],
        ),
        (
            "match make() { Ok(made) => done(), Err(e) => return never() }",
            &["done()"],
        ),
    ] {
        let code = format!("fn f(x: bool) -> Result<(), E> {{ {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, expected, "{body}");
    }
}

/// The exits after the last code in `f` with this text, without an `audit` in between.
fn exits_after(body: &str, wanted: &'static str) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let mut all = cx.find(|code| code.text() == wanted);
        all.sort_by_key(|code| code.around().count());
        for exit in all
            .last()
            .unwrap()
            .exits_without(|code| code.is_call_to("audit"))
        {
            out.report(exit.code, format!("{:?} {}", exit.kind, exit.code.text()));
        }
    };
    let code = format!("fn f(x: X) {body}");
    support::messages(&[("src/lib.rs", &code)], rule)
}

/// What the function gives at each of its ends, or `-`.
#[test]
fn a_way_out_has_a_value() {
    let rule = |cx: FileCx, out: &mut Findings| {
        for exit in cx.functions()[0].exits_without(|_| false) {
            let value = exit.value().map_or("-", |value| value.text());
            out.report(exit.code, value.to_owned());
        }
    };
    for (body, expected) in [
        ("if x { return one(); } two()", &["one()", "two()"][..]),
        ("if x { return Err(1); } Ok(2)", &["Err(1)", "Ok(2)"]),
        ("load()?; Ok(2)", &["-", "Ok(2)"]),
        (
            "return match x { 1 => one(), _ => two() }",
            &["one()", "two()"],
        ),
        ("if x { bail!(\"no\"); } panic!(\"no\")", &["-", "-"]),
        ("if x { return; } save();", &["-", "-"]),
        ("if x { return bail!(\"no\"); } two()", &["-", "two()"]),
        // These have no value, also without a `;`.
        ("for a in x { save(a) }", &["-"]),
        ("while x { save() }", &["-"]),
        ("n = x", &["-"]),
        ("if x { save(); }", &["-"]),
        ("if x { one() } else { two() }", &["one()", "two()"]),
    ] {
        let code = format!("fn f(x: X) -> Y {{ {body} }}");
        let mut found = support::messages(&[("src/lib.rs", &code)], rule);
        found.sort_by_key(|value| code.find(value.as_str()));
        assert_eq!(found, expected, "{body}");
    }
}

#[test]
fn a_block_can_end_the_function_too() {
    for (body, code, expected) in [
        // All of the function is the same as the function.
        (
            "{ change(); done() }",
            "{ change(); done() }",
            &["End done()"][..],
        ),
        (
            "{ change(); audit(); done() }",
            "{ change(); audit(); done() }",
            &[],
        ),
        (
            "{ load()?; audit() }",
            "{ load()?; audit() }",
            &["Error load()?"],
        ),
        (
            "{ go(|| { a(); b() }); audit() }",
            "{ a(); b() }",
            &["End b()"],
        ),
        (
            "{ go(async { a(); audit(); b() }); }",
            "{ a(); audit(); b() }",
            &[],
        ),
        // The function ends with a value in here.
        ("{ a(); { b(); c() } }", "{ b(); c() }", &["End c()"]),
        (
            "{ a(); if x { b() } else { c() } }",
            "if x { b() } else { c() }",
            &["End b()", "End c()"],
        ),
        ("{ if x { b() } else { c() } }", "{ b() }", &["End b()"]),
        (
            "{ match x { 1 => b(), 2 => Err(1), 3 => load()?, 4 => return, _ => panic!() } }",
            "match x { 1 => b(), 2 => Err(1), 3 => load()?, 4 => return, _ => panic!() }",
            &["End b()", "Error Err(1)", "End load()?"],
        ),
        (
            "{ return match x { 1 => b(), _ => c() }; }",
            "match x { 1 => b(), _ => c() }",
            &["Return b()", "Return c()"],
        ),
        // Something comes after it.
        (
            "{ let y = { b(); c() }; d(y) }",
            "{ b(); c() }",
            &["End d(y)"],
        ),
        ("{ let y = { b(); c() }; audit() }", "{ b(); c() }", &[]),
        // It never gets to its end.
        ("{ if x { a(); return; } b() }", "{ a(); return; }", &[]),
    ] {
        assert_eq!(exits_after(body, code), expected, "{body}");
    }
}

#[test]
fn everything_that_can_leave_some_code() {
    let own = "macro_rules! out { () => { break } } macro_rules! stop { () => { return } }
        macro_rules! plain { () => { b() } } macro_rules! next { () => { continue } }
        macro_rules! skip { ($e:expr) => { match $e { Ok(x) => x, Err(e) => { warn(e); continue; } } } }
        macro_rules! either { () => { if c() { continue } else { break } } }";
    // What can leave the first loop or block after `a();`.
    for (code, expected) in [
        ("loop { b(); }", ""),
        ("loop { b()?; }", "Error b()?"),
        ("loop { if y { return; } }", "Return return"),
        ("loop { if y { return Err(1); } }", "Error return Err(1)"),
        ("loop { if y { return Ok(1); } }", "Return return Ok(1)"),
        ("loop { if y { break; } }", "Break break"),
        ("loop { if y { continue; } }", ""),
        ("loop { if y { bail!(1); } plain!(); }", "Error bail!(1)"),
        ("loop { ensure!(y); }", "Error ensure!(y)"),
        ("loop { assert!(y); }", "Panic assert!(y)"),
        (
            "loop { std::process::exit(1) }",
            "Panic std::process::exit(1)",
        ),
        ("while y { b(); }", ""),
        ("while y { if z { break; } }", "Break break"),
        ("while b()? { c(); }", "Error b()?"),
        ("for z in y { if z { break; } }", "Break break"),
        // Loops in loops.
        ("loop { loop { break; } }", ""),
        ("'o: loop { loop { break 'o; } }", "Break break 'o"),
        ("'o: loop { loop { continue 'o; } }", ""),
        ("loop { for z in y { if z { return; } } }", "Return return"),
        ("loop { 'i: { break 'i; } }", ""),
        ("loop { 'i: loop { loop { if y { break 'i; } } } }", ""),
        // What is around it is another question.
        ("'b: { if y { break 'b; } b(); }", "Break break 'b"),
        ("{ if y { return; } b()?; }", "Return return, Error b()?"),
        // A closure and a block are not left with the code around them.
        ("loop { each(|z| { if z { return; } z.b()? }); }", ""),
        ("loop { spawn(async move { b()?; return; }); }", ""),
        ("loop { fn g() { return; } }", ""),
        // Macros of your own.
        ("loop { if y { out!(); } }", "Break out!()"),
        ("loop { if y { stop!(); } }", "Return stop!()"),
        ("loop { loop { if y { out!(); } } }", ""),
        ("loop { let z = skip!(y.next()); b(z); }", ""),
        ("loop { if y { next!(); } b(); }", ""),
        ("loop { if y { either!(); } b(); }", "Break either!()"),
        // Each of these is one way out.
        (
            "loop { if y { return match z { 1 => b(), 2 => format!(1), _ => Err(1) }; } }",
            "Return return match z { 1 => b(), 2 => format!(1), _ => Err(1) }",
        ),
        ("loop { let Some(z) = y else { break }; }", "Break break"),
        (
            "loop { select! { _ = b() => break, _ = c() => {} } }",
            "Break break",
        ),
        // It never gets there.
        ("loop { continue; break; }", ""),
        ("loop { return; b()?; }", "Return return"),
    ] {
        assert_eq!(
            ways_out(&format!("{own} fn f(y: Y) {{ a(); {code} }}")),
            expected,
            "{code}"
        );
    }
    // The body of a loop is also left with a `continue` for a loop further outside.
    let inner = "fn f(y: Y) { 'o: loop { a(); { if y { continue 'o; } if z { break; } } } }";
    assert_eq!(ways_out(inner), "Continue continue 'o, Break break");
    let inner = "macro_rules! next { () => { continue } }
        fn f(y: Y) { loop { a(); { if y { next!(); } b(); } } }";
    assert_eq!(ways_out(inner), "Continue next!()");
}

/// What can leave the first loop or block after `a();`.
fn ways_out(code: &str) -> String {
    let found = messages(code, |cx, out| {
        let line = cx.calls("a")[0];
        let Some(Kind::Block { body, value, .. }) = line.parent().map(Code::kind) else {
            return;
        };
        let mut lines = body.iter().chain(value).map(|&node| line.at(node));
        let code = lines.find(|code| line.is_written_before(*code)).unwrap();
        let ways = code.ways_out().into_iter();
        let ways = ways.map(|way| format!("{:?} {}", way.kind, way.code.text()));
        out.report(code, ways.collect::<Vec<_>>().join(", "));
    });
    found.concat()
}
