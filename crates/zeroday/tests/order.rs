//! Checks what a rule can find out about the order in which code runs.

mod support;

use zeroday::sdk::{Code, FileCx, Findings, Kind};

/// The names of the calls that `find` gives for the first `a()` in a function.
fn calls(
    body: &str,
    find: impl for<'a> Fn(Code<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> String {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let is_call =
            |code: &Code| matches!(code.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
        let all = cx.find(|code| is_call(&code));
        let first = all.iter().find(|call| call.name() == "a").unwrap();
        for call in find(*first).into_iter().filter(is_call) {
            out.report(call, call.name());
        }
    };
    let code = format!("async fn f(x: X, m: M) {{ {body} }}");
    messages(&code, rule).join(" ")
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

#[test]
fn a_value_is_alive() {
    for (body, expected) in [
        // It has a name.
        ("let g = m.a().unwrap(); b(); c();", "unwrap b c"),
        ("{ let g = m.a(); b(); } c();", "b"),
        ("if x { let g = m.a().await?; b(); } c();", "b"),
        ("let g = m.a(); b(); drop(g); c();", "b"),
        ("let g = m.a(); b(); other(g).await; c();", "b"),
        ("let g = m.a(); if x { drop(g); } c();", "c"),
        ("let g = m.a(); if x { drop(g); return; } c();", "c"),
        ("let g = m.a(); g.b(); c(&g); d();", "b c d"),
        ("let g = Some(m.a()); b(); c();", "Some b c"),
        ("let Ok(g) = m.a() else { return b(); }; c();", "b c"),
        ("let g = match x { 1 => m.a(), _ => b() }; c();", "c"),
        ("let (g, h) = (m.a(), b()); c();", "b c"),
        ("let g; g = m.a(); b();", "b"),
        ("loop { b(); let g = m.a(); if x { continue; } c(); }", "c"),
        (
            "loop { b(); let g = m.a(); while x { c(); continue; } }",
            "c",
        ),
        // It has none, so it is gone at the end of the line.
        ("m.a().unwrap().push(b()); c();", "unwrap b push"),
        ("let n = m.a().unwrap().len(); c();", "unwrap len"),
        ("let _ = m.a(); c();", ""),
        ("save(m.a().unwrap().name, b()); c();", "unwrap b save"),
        ("drop(m.a()); c();", ""),
        ("if m.a().is_empty() { b(); } c();", "is_empty"),
        ("while m.a().is_empty() { b(); } c();", "is_empty"),
        ("return m.a().get(); c();", "get"),
        // Here it stays longer than most people think.
        ("match m.a().get() { 1 => b(), _ => c() } d();", "get b c"),
        ("if let Some(y) = m.a().get() { b(); } c();", "get b"),
        ("while let Some(y) = m.a().pop() { b(); } c();", "pop b"),
        (
            "while let Some(y) = m.a().pop() { b(); if y { continue; } c(); }",
            "pop b c",
        ),
        (
            "for y in m.a().iter() { b(); if y { continue; } c(); }",
            "iter b c",
        ),
        ("for y in m.a().iter() { b(); } c();", "iter b"),
        // A closure has its own.
        ("let f = |y| { let g = m.a(); b(); }; c();", "b"),
        ("let f = |y| m.a().get(); c();", "get"),
        ("let g = m.a(); let f = || b(); c();", "c"),
    ] {
        assert_eq!(calls(body, |a| a.code_while_alive()), expected, "{body}");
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
        ("if x {\nreturn save(); }\naudit();", vec!["3 Return"]),
        ("save()?;\naudit();", vec!["2 Error"]),
        ("audit();\nsave()?;", vec![]),
        // Each branch at the end is a way out of its own.
        (
            "match x {\n1 => audit(),\n2 => save(),\n3 => Err(1),\n_ => return }",
            vec!["4 End", "5 Error", "6 Return"],
        ),
        // The name alone does not call it.
        ("let f = audit;", vec!["3 End"]),
    ] {
        assert_eq!(silent(body), expected, "{body}");
    }
}

/// Whether the `a()` in a function is always after a `z()`.
fn is_always_after(body: &str) -> bool {
    let found = calls(body, |a| {
        let is_wanted = |code: Code| code.is_call_to("z");
        let is_after = a.is_always_after(is_wanted);
        // The faster way for many calls says the same.
        assert_eq!(Code::without_before([a], is_wanted).is_empty(), is_after);
        Vec::from_iter(is_after.then_some(a))
    });
    !found.is_empty()
}

#[test]
fn a_check_has_to_be_on_every_way() {
    for body in [
        "z(); a();",
        "if !z() { return; } a();",
        "if x { z(); } else { std::process::exit(1); } a();",
        "match x { 1 => z(), _ => return } a();",
        "loop { if z() { break; } } a();",
        "a(z());",
    ] {
        assert!(is_always_after(body), "{body}");
    }
    for body in [
        "a(); z();",
        "if x { z(); } a();",
        "let f = || z(); a();",
        "while x { z(); } a();",
        "loop { a(); z(); }",
        "z(); let f = || a();",
        // The names come first, but nothing runs there.
        "z(a());",
        "let f = z; a();",
    ] {
        assert!(!is_always_after(body), "{body}");
    }
}

/// The messages of a rule for one file.
fn messages(
    code: &str,
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<String> {
    support::messages(&[("src/lib.rs", code)], rule)
}

/// Somebody who asks about a type or about the function itself has to hear "no", because "yes"
/// would hide a missing check.
#[test]
fn code_that_does_not_run_is_not_checked() {
    let code = "fn f() -> R { let y: T = b(); z(); let y: U = c(); }";
    let found = messages(code, |cx, out| {
        let is_wanted = |code: Code| code.is_call_to("z");
        let has_order =
            |code: &Code| matches!(code.kind(), Kind::NamedType { .. } | Kind::Function { .. });
        for code in cx.find(|code| has_order(&code)) {
            let is_after = code.is_always_after(is_wanted);
            assert_eq!(Code::without_before([code], is_wanted).is_empty(), is_after);
            out.report(code, format!("{} {is_after}", code.name()));
        }
    });
    assert_eq!(found, ["f false", "R false", "T false", "U true"]);
}

#[test]
fn a_block_can_always_leave() {
    let own = "macro_rules! own_bail { () => {} } fn stop() -> ! { loop {} }";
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
        ("exit(1);", false),
    ] {
        let code = format!("{own} fn f() {{ loop {{ if x {{ {block} }} a(); }} }}");
        let found = messages(&code, |cx, out| {
            for code in cx.find(|code| matches!(code.kind(), Kind::If { .. })) {
                if let Kind::If { then, .. } = *code.kind() {
                    out.report(code, format!("{}", code.at(then).always_leaves()));
                }
            }
        });
        assert_eq!(found[0], expected.to_string(), "{block}");
    }
}

/// One rule that asks about each call has to stay fast in a very long function.
#[test]
fn many_calls_in_one_function_are_fast() {
    let count = 20_000;
    let code = format!("fn f() {{ {} z(); a(); }}", "a(); ".repeat(count));
    let found = messages(&code, |cx, out| {
        let calls = cx.find(|code| code.is_call_to("a"));
        let left = Code::without_before(calls, |code| code.is_call_to("z"));
        out.report(left[0], left.len().to_string());
    });
    assert_eq!(found, [count.to_string()]);
}

/// Whether the calls of `delete` always come after a `check`, also in a helper.
fn is_checked(more: &str, body: &str) -> bool {
    let rule = |cx: FileCx, out: &mut Findings| {
        for delete in cx.calls("crate::delete") {
            if !delete.is_always_after(|code| code.always_calls("crate::check")) {
                out.report(delete, "nobody checked it");
            }
        }
    };
    let code = format!(
        "fn check(x: X) -> Result<(), E> {{ go(x) }} fn delete() {{}}
        fn first(x: X) -> Result<(), E> {{ log(); check(x)?; Ok(()) }}
        fn second(x: X) -> Result<(), E> {{ if x.old {{ return Err(E); }} first(x) }}
        fn either(x: X) {{ if x.old {{ check(x); }} else {{ second(x); }} }}
        fn maybe(x: X) -> Result<(), E> {{ if x.old {{ return Ok(()); }} check(x) }}
        fn later(x: X) {{ spawn(|| check(x)); }}
        fn again(x: X, n: u8) {{ if n > 0 {{ again(x, n - 1); }} else {{ check(x); }} }}
        {more} fn f(x: X, h: impl Has) {{ {body} delete(); }}"
    );
    support::messages(&[("src/lib.rs", &code)], rule).is_empty()
}

#[test]
fn a_check_in_a_helper_counts() {
    for (body, expected) in [
        ("check(x)?;", true),
        ("first(x)?;", true),
        ("second(x)?;", true),
        ("either(x);", true),
        ("if x.old { first(x); } else { second(x); }", true),
        ("maybe(x)?;", false),
        ("later(x);", false),
        ("if x.old { first(x); }", false),
        ("other::first(x);", false),
        // We only know that it does it if it comes back, and here it does not matter.
        ("again(x, 1);", false),
    ] {
        assert_eq!(is_checked("", body), expected, "{body}");
    }
    let has = "trait Has { fn has(&self); } struct A; struct B;
        impl Has for A { fn has(&self) { check(self); } }";
    let with_b = |body: &str| format!("{has} impl Has for B {{ fn has(&self) {{ {body} }} }}");
    assert!(is_checked(&with_b("first(self);"), "h.has();"));
    assert!(!is_checked(&with_b("log();"), "h.has();"));
}
