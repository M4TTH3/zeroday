//! Checks what a rule can find out about a definition: its docs, attributes, parts and more.

use crate::support;
use zeroday::check;
use zeroday::sdk::{Code, FileCx, Findings, Kind, Plugin, ProjectCx, TextHit};

/// What `tell` says about everything with the name `it` in `src/lib.rs`.
fn about_it(
    files: &[(&str, &str)],
    tell: impl for<'a> Fn(FileCx<'a>, Code<'a>) -> String + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let is_it = |code: Code| {
            let has_name = !matches!(code.kind(), Kind::Path { .. } | Kind::NamedType { .. });
            has_name && code.name() == "it"
        };
        for code in cx.find(is_it) {
            out.report(code, tell(cx, code));
        }
    };
    support::messages(files, rule)
}

fn about(code: &str, tell: impl for<'a> Fn(Code<'a>) -> String + Send + Sync + 'static) -> String {
    about_it(&[("src/lib.rs", code)], move |_, code| tell(code)).join(", ")
}

#[test]
fn docs() {
    for (code, expected) in [
        ("/// Loads.\nfn it() {}", "Loads."),
        (
            "/// Loads.\n///\n/// # Errors\nfn it() {}",
            "Loads.\n\n# Errors",
        ),
        (
            "/// Loads.\n#[inline]\n/// Fast.\n#[must_use]\npub fn it() {}",
            "Loads.\nFast.",
        ),
        ("/// Loads.\n\nfn it() {}", "Loads."),
        (
            "/** Loads.\n * All of it.\n */\nfn it() {}",
            "Loads.\nAll of it.",
        ),
        ("#[doc = \"Loads.\"]\nfn it() {}", "Loads."),
        // At the end of a line, they are still about the next one.
        ("trait A { /// Loads.\n fn it(); }", "Loads."),
        ("enum A { b, /// Loads.\n it }", "Loads."),
        ("fn f() {} // Not this.\nfn it() {}", ""),
        (
            "mod it {\n    #![doc = \"Inside.\"]\n    mod b {}\n}",
            "Inside.",
        ),
        ("#[doc = \"A.\\nB.\"]\nfn it() {}", "A.\nB."),
        ("/// A.\n#[doc = \"B.\"]\n/// C.\nfn it() {}", "A.\nB.\nC."),
        ("struct A {\n    /// The id.\n    it: u8,\n}", "The id."),
        (
            "enum A {\n    /// The first.\n    #[default]\n    it,\n}",
            "The first.",
        ),
        (
            "/// Outside.\nmod it {\n    //! Inside.\n    mod b { //! Not this.\n }\n}",
            "Outside.\nInside.",
        ),
        ("// Loads.\nfn it() {}", ""),
        ("//// Loads.\nfn it() {}", ""),
        ("/// About a.\nfn a() {}\nfn it() {}", ""),
        ("fn it() {\n    /// Not this.\n    fn b() {}\n}", ""),
        (
            "macro_rules! a { () => {\n    /// Loads.\n    fn it() {}\n} }",
            "Loads.",
        ),
    ] {
        assert_eq!(about(code, |code| code.docs()), expected, "{code}");
    }
}

#[test]
fn comments_above() {
    for (code, expected) in [
        (
            "fn f() {\n    // One.\n    // Two.\n    it();\n}",
            "// One. // Two.",
        ),
        ("fn f() {\n    // One.\n    let x = a(it()?);\n}", "// One."),
        (
            "fn f() {\n    // One.\n    let x = a(\n        // Two.\n        it()?,\n    );\n}",
            "// Two.",
        ),
        ("fn f() {\n    /* One. */ it();\n}", "/* One. */"),
        (
            "fn f() {\n    // One.\n    #[allow(x)]\n    // Two.\n    it();\n}",
            "// One. // Two.",
        ),
        (
            "fn f() {\n    match x {\n        // One.\n        1 => it(),\n    }\n}",
            "// One.",
        ),
        ("/// One.\nfn it() {}", "/// One."),
        ("fn f() {\n    // One.\n\n    it();\n}", ""),
        ("fn f() {\n    a(); // One.\n    it();\n}", ""),
        ("fn f() {\n    // One.\n    a();\n    it();\n}", ""),
        ("// One.\nfn f() {\n    it();\n}", ""),
        (
            "fn f() {\n    // One.\n    if x {\n        it();\n    }\n}",
            "",
        ),
    ] {
        let tell = |code: Code| {
            let comments = code.comments_above();
            let comments: Vec<&str> = comments
                .iter()
                .map(|comment| comment.text().trim())
                .collect();
            comments.join(" ")
        };
        assert_eq!(about(code, tell), expected, "{code}");
    }
}

#[test]
fn comments_beside() {
    for (code, expected) in [
        ("fn f() {\n    it(); // One.\n}", "// One."),
        (
            "fn f() {\n    let a = b(it()?); // One.\n    c();\n}",
            "// One.",
        ),
        (
            "fn f() {\n    // One.\n    it(); // Two.\n}",
            "// One. // Two.",
        ),
        (
            "fn f() {\n    it(\n        1,\n    ); // One.\n}",
            "// One.",
        ),
        ("fn f() {\n    it(1) // One.\n}", "// One."),
        ("fn f() { it() /* One. */ }", "/* One. */"),
        ("fn f() { /* One. */ it() }", "/* One. */"),
        // In a chain.
        (
            "fn f() {\n    a\n        .b()\n        // One.\n        .it();\n}",
            "// One.",
        ),
        (
            "fn f() {\n    a\n        .b()\n        // One.\n        // Two.\n        .it()\n        .c();\n}",
            "// One. // Two.",
        ),
        (
            "fn f() {\n    a\n        .it() // One.\n        .c();\n}",
            "// One.",
        ),
        (
            "fn f() {\n    a\n        // One.\n        .it;\n}",
            "// One.",
        ),
        (
            "fn f() {\n    a\n        .b() // One.\n        .it();\n}",
            "",
        ),
        (
            "fn f() {\n    a\n        .b() // One.\n        // Two.\n        .it();\n}",
            "// Two.",
        ),
        ("fn f() {\n    a.b() /* One. */ .it();\n}", "/* One. */"),
        (
            "fn f() {\n    a\n        .b() /* One.\n        */ .it();\n}",
            "",
        ),
        // Right after a bracket, it is about what the bracket belongs to.
        (
            "fn f() {\n    it( // One.\n        1,\n    );\n}",
            "// One.",
        ),
        ("fn it() { // One.\n    a(); // Two.\n}", "// One."),
        ("fn f() {\n    it(a, // One.\n        1);\n}", ""),
        // These are about something else.
        ("fn f() {\n    a(); // One.\n    it();\n}", ""),
        ("fn f() {\n    it();\n    a(); // One.\n}", ""),
        (
            "fn f() {\n    a\n        .b() // One.\n        .c()\n        .it();\n}",
            "",
        ),
        ("fn f() { it(); b() /* One. */ }", ""),
        ("fn f() { a() /* One. */; it() }", ""),
        ("fn f() {\n    it(\"// One.\");\n}", ""),
    ] {
        let tell = |code: Code| {
            let comments = code.comments();
            let comments = comments.iter().map(|comment| comment.text().trim());
            comments.collect::<Vec<&str>>().join(" ")
        };
        assert_eq!(about(code, tell), expected, "{code}");
    }
}

/// A closure or an `unsafe` block with one thing in it is no other statement.
#[test]
fn comments_above_a_closure() {
    let one = "// One.";
    for (code, expected) in [
        // Above the statement.
        (
            "fn f() {\n    // One.\n    let a = b.map(|x| x.it());\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    let a = b.map(|x| { x.it() });\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    let a = b.map(|x| { x.it()?; });\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    let a = b.map(|x| x.c(|y| y.it()));\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    b.map(|x| unsafe { x.it() });\n}",
            one,
        ),
        (
            "// One.\nstatic A: Lazy<u8> = Lazy::new(|| b(\"a\").it());",
            one,
        ),
        (
            "fn f() {\n    // One.\n    let a = unsafe { b.it() };\n}",
            one,
        ),
        ("fn f() {\n    // One.\n    unsafe { b.it(); }\n}", one),
        (
            "fn f() {\n    // One.\n    unsafe {\n        b.it()\n    }\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    spawn(async move { b.it().await });\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    #[cfg(unix)]\n    a(|| it());\n}",
            one,
        ),
        (
            "fn f() {\n    // One.\n    assert!(b.all(|x| x.it()));\n}",
            one,
        ),
        ("fn f() {\n    // One.\n    if b.any(|x| x.it()) {}\n}", one),
        (
            "fn f() -> A {\n    A {\n        // One.\n        a: b.map(|x| x.it()),\n    }\n}",
            one,
        ),
        // Above the part of the chain.
        (
            "fn f() {\n    a\n        // One.\n        .b(|x| x.it())\n        .c();\n}",
            one,
        ),
        (
            "fn f() {\n    a\n        // One.\n        .b(|x| { x.it() })\n        .c();\n}",
            one,
        ),
        (
            "fn f() {\n    a\n        // One.\n        .b(it());\n}",
            one,
        ),
        (
            "fn f() {\n    // Two.\n    a\n        // One.\n        .b(|x| x.it());\n}",
            "// Two. // One.",
        ),
        (
            "fn f() {\n    a\n        .b() // Two.\n        // One.\n        .c(|x| x.it());\n}",
            one,
        ),
        (
            "fn f() {\n    // Two.\n    a.b(|x| {\n        // One.\n        x.it()\n    });\n}",
            one,
        ),
        (
            "fn f() {\n    a.b(|x| {\n        c(x);\n        // One.\n        x.it()\n    });\n}",
            one,
        ),
        // About another part of the chain.
        (
            "fn f() {\n    a\n        // One.\n        .b(|x| x.c())\n        .d(|x| x.it());\n}",
            "",
        ),
        (
            "fn f() {\n    a\n        .b(|x| x.it())\n        // One.\n        .c();\n}",
            "",
        ),
        (
            "fn f() {\n    a\n        .b() // One.\n        .c(|x| x.it());\n}",
            "",
        ),
        // About another statement, or nobody knows about which one.
        (
            "fn f() {\n    a.b(|x| {\n        // One.\n        c(x);\n        x.it()\n    });\n}",
            "",
        ),
        (
            "fn f() {\n    // One.\n    a.b(|x| {\n        c(x);\n        x.it()\n    });\n}",
            "",
        ),
        (
            "fn f() {\n    // One.\n    unsafe {\n        a();\n        it();\n    }\n}",
            "",
        ),
        (
            "fn f() {\n    // One.\n    a(|x| {\n        if x { it() }\n    });\n}",
            "",
        ),
        ("fn f() {\n    // One.\n    for x in y { it(); }\n}", ""),
        (
            "fn f() {\n    // One.\n    a(|| b());\n    a(|| it());\n}",
            "",
        ),
        ("// One.\nfn f() { a(|| it()) }", ""),
    ] {
        let tell = |comments: Vec<TextHit>| {
            let comments = comments.iter().map(|comment| comment.text().trim());
            comments.collect::<Vec<&str>>().join(" ")
        };
        assert_eq!(
            about(code, move |code| tell(code.comments())),
            expected,
            "{code}"
        );
        assert_eq!(
            about(code, move |code| tell(code.comments_above())),
            expected,
            "{code}"
        );
    }
}

/// Written by somebody who wants us to be slow. A rule asks for each function.
#[test]
fn a_lot_of_comments_are_no_problem() {
    let rule = |cx: FileCx, out: &mut Findings| {
        let lines = cx.functions().into_iter();
        let lines = lines.flat_map(|one| [one.comments_above(), one.comments()]);
        let lines = lines.flatten().map(|comment| comment.line());
        out.report(cx.code(), format!("{:?}", lines.max()));
    };
    let lines = "// One.\nfn it() {}\n".repeat(20_000);
    let found = support::messages(&[("src/lib.rs", &lines)], rule);
    assert_eq!(found, ["Some(39999)"]);
    let chain = format!("fn it() {{ a{} }}", "\n// One.\n.b(|x| x.c())".repeat(100));
    let rule = |cx: FileCx, out: &mut Findings| {
        let calls = cx.method_calls("c").into_iter();
        let count = calls.filter(|call| call.comments().len() == 1).count();
        out.report(cx.code(), count.to_string());
    };
    assert_eq!(support::messages(&[("src/lib.rs", &chain)], rule), ["100"]);
}

#[test]
fn a_lot_of_comments_in_a_line_are_no_problem() {
    let rule = |cx: FileCx, out: &mut Findings| {
        let lines = cx.functions().into_iter();
        let lines = lines.flat_map(|one| [one.comments_above(), one.comments()]);
        let lines = lines.flatten().map(|comment| comment.line());
        out.report(cx.code(), format!("{:?}", lines.max()));
    };
    let one_line = "/* One. */ fn it() {} ".repeat(20_000);
    let found = support::messages(&[("src/lib.rs", &one_line)], rule);
    assert_eq!(found, ["Some(1)"]);
}

/// Whether `it` is compiled for Windows, without knowing about features.
fn on_windows(files: &[(&str, &str)]) -> Vec<String> {
    about_it(files, |_, code| {
        let built = code.is_built(|name, value| match name {
            "windows" => Some(true),
            "unix" | "test" => Some(false),
            "target_os" => Some(value == Some("windows")),
            _ => None,
        });
        built
            .map_or("maybe", |yes| if yes { "yes" } else { "no" })
            .to_owned()
    })
}

#[test]
fn conditions() {
    for (code, expected) in [
        ("fn it() {}", "yes"),
        ("#[cfg(windows)] fn it() {}", "yes"),
        ("#[cfg(unix)] fn it() {}", "no"),
        ("#[cfg(not(unix))] fn it() {}", "yes"),
        ("#[cfg(target_os = \"linux\")] fn it() {}", "no"),
        (
            "#[cfg(any(target_os = \"linux\", target_os = \"windows\"))] fn it() {}",
            "yes",
        ),
        ("#[cfg(all(unix, feature = \"a\"))] fn it() {}", "no"),
        ("#[cfg(any(unix, feature = \"a\"))] fn it() {}", "maybe"),
        (
            "#[cfg(all(windows, not(feature = \"a\")))] fn it() {}",
            "maybe",
        ),
        ("#[cfg(any())] fn it() {}", "no"),
        ("#[cfg(all())] fn it() {}", "yes"),
        ("#[cfg(true)] fn it() {}", "yes"),
        ("#[cfg(all( any(unix , ), /* a */ ))] fn it() {}", "no"),
        ("#[cfg(version(\"1.90\"))] fn it() {}", "maybe"),
        // A comment is no option.
        ("#[cfg(all(windows /* unix */))] fn it() {}", "yes"),
        ("#[cfg(all(windows, // unix\n))] fn it() {}", "yes"),
        ("#[cfg(any(/* windows, */ unix))] fn it() {}", "no"),
        ("#[cfg(/* unix */ windows)] fn it() {}", "yes"),
        ("#[cfg(not(unix /* windows */))] fn it() {}", "yes"),
        (
            "cfg_if! { /* a */ if #[cfg(unix)] {} /* b */ else { fn it() {} } }",
            "yes",
        ),
        ("#[cfg(windows)] #[cfg(unix)] fn it() {}", "no"),
        ("#[cfg(unix)] mod a { fn it() {} }", "no"),
        ("mod a { #![cfg(unix)] fn it() {} }", "no"),
        ("#![cfg(unix)] fn it() {}", "no"),
        ("fn f() { #[cfg(unix)] it(); }", "no"),
        ("fn f() { #[cfg(unix)] let a = 1; it(); }", "yes"),
        ("fn f() { if cfg!(unix) { it(); } }", "yes"),
        ("struct A { #[cfg(unix)] it: u8 }", "no"),
        ("cfg_if! { if #[cfg(unix)] { fn it() {} } }", "no"),
        (
            "cfg_if! { if #[cfg(unix)] { fn a() {} } else { fn it() {} } }",
            "yes",
        ),
        (
            "cfg_if::cfg_if! { if #[cfg(windows)] { fn a() {} } else { fn it() {} } }",
            "no",
        ),
        (
            "cfg_if! { if #[cfg(unix)] {} else if #[cfg(windows)] { fn it() {} } else {} }",
            "yes",
        ),
        (
            "fn f() { cfg_if! { if #[cfg(unix)] { it(); } else { b(); } } }",
            "no",
        ),
        (
            "cfg_if! { if #[cfg(a)] { mod b { cfg_if! { if #[cfg(unix)] { fn it() {} } } } } }",
            "no",
        ),
        ("fn f() { #![cfg(unix)] it(); }", "no"),
        ("#[cfg_attr(windows, cfg(unix))] fn it() {}", "no"),
        ("#[cfg_attr(unix, cfg(unix))] fn it() {}", "yes"),
        (
            "#[cfg_attr(feature = \"a\", cfg(unix))] fn it() {}",
            "maybe",
        ),
        (
            "#[cfg_attr(windows, inline, cfg_attr(all(), cold, cfg(unix)))] fn it() {}",
            "no",
        ),
        ("#[cfg_attr(windows, doc(cfg(unix)))] fn it() {}", "yes"),
        ("#[cfg_attr(unix, it(a))] fn f() {}", "no"),
        (
            "mod a { #![cfg_attr(windows, cfg(unix))] fn it() {} }",
            "no",
        ),
        // Nobody can say what these are.
        ("#[cfg(windows, unix)] fn it() {}", "maybe"),
        ("#[cfg(not(windows, unix))] fn it() {}", "maybe"),
        ("#[cfg(windows::unix)] fn it() {}", "maybe"),
        ("#[cfg(any(\"windows\"))] fn it() {}", "maybe"),
        ("#[cfg] fn it() {}", "maybe"),
        (
            "macro_rules! m { ($unix:ident) => { #[cfg($unix)] fn it() {} } }",
            "maybe",
        ),
        ("cfg_net! { fn it() {} }", "maybe"),
        ("cfg_net! { #[cfg(unix)] fn it() {} }", "no"),
        (
            "fn f() { cfg_select! { unix => { it() } _ => {} } }",
            "maybe",
        ),
        ("fn f() { println!(\"{}\", it()); }", "yes"),
        ("fn f() { assert!(cfg!(unix), it()); }", "yes"),
    ] {
        assert_eq!(on_windows(&[("src/lib.rs", code)]), [expected], "{code}");
    }
    let os = |name: &str| on_windows(&[("src/lib.rs", &format!("#[cfg({name})] fn it() {{}}"))]);
    for windows in [
        "target_os = \"windows\"",
        "target_os = r\"windows\"",
        "target_os = r#\"windows\"#",
        "r#target_os = \"windows\"",
        "/* a */ target_os /* = */ = /* \"linux\" */ \"windows\",",
    ] {
        assert_eq!(os(windows), ["yes"], "{windows}");
    }
    // Somebody can write more than we want to look at.
    let deep = format!(
        "#[cfg({}unix{})] fn it() {{}}",
        "not(".repeat(100),
        ")".repeat(100)
    );
    assert_eq!(on_windows(&[("src/lib.rs", &deep)]), ["no"]);
    let parts = |count: usize, last: &str| {
        let parts = "if #[cfg(unix)] { } else ".repeat(count);
        let code = format!("cfg_if! {{ {parts} {last} }}");
        on_windows(&[("src/lib.rs", &code)])
    };
    assert_eq!(parts(40, "{ fn it() {} }"), ["yes"]);
    assert_eq!(parts(100, "{ fn it() {} }"), ["maybe"]);
    assert_eq!(parts(100, "if #[cfg(unix)] { fn it() {} }"), ["no"]);
}

/// What `get` finds for each piece of code, if we put it in a function.
fn inside_of(
    code: &str,
    get: impl for<'a> Fn(Code<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> String {
    about(&format!("fn it() {{ {code} }}"), move |function| {
        let inside = function.inside().filter(|code| code.name() != "it");
        let found = inside.flat_map(&get);
        let found: Vec<&str> = found.map(Code::text).collect();
        found.join(" | ")
    })
}

#[test]
fn parts() {
    for (code, expected) in [
        ("struct A { a: u8, pub b: B }", "a: u8 | pub b: B"),
        ("struct A(u8, B);", "u8 | B"),
        ("enum A { B, C(u8) }", "B | C(u8) | u8"),
        ("struct A;", ""),
        ("fn f(a: u8) {}", ""),
        ("fn f() { (1, a) }", "1 | a"),
        ("fn f() { [a, b()] }", "a | b()"),
        ("fn f() { [0; 8] }", ""),
    ] {
        assert_eq!(inside_of(code, |code| code.parts()), expected, "{code}");
    }
}

#[test]
fn params() {
    for (code, expected) in [
        ("fn f(a: u8, (b, c): B) {}", "a: u8 | (b, c): B"),
        ("impl A { fn f(&self, a: u8) {} }", "&self | a: u8"),
        ("|a, b: u8| c;", "a | b: u8"),
        ("|| a;", ""),
        ("f(a);", ""),
    ] {
        assert_eq!(inside_of(code, |code| code.params()), expected, "{code}");
    }
}

#[test]
fn result() {
    for (code, expected) in [
        ("fn f() -> Vec<A> {}", "Vec<A>"),
        ("|| -> A { a };", "A"),
        ("fn f() {}", ""),
        ("|| a;", ""),
    ] {
        assert_eq!(
            inside_of(code, |code| Vec::from_iter(code.result())),
            expected,
            "{code}"
        );
    }
}

#[test]
fn body() {
    for (code, expected) in [
        ("fn f() { a }", "{ a }"),
        ("trait A { fn f(); }", ""),
        ("|a| b;", "b"),
        ("async { a };", "{ a }"),
        ("loop { a }", "{ a }"),
        ("while a { b }", "{ b }"),
        ("for a in b { c }", "{ c }"),
        ("match a { b if c => d, _ => e }", "d | e"),
        ("if a { b }", ""),
    ] {
        assert_eq!(
            inside_of(code, |code| Vec::from_iter(code.body())),
            expected,
            "{code}"
        );
    }
}

#[test]
fn value() {
    for (code, expected) in [
        ("let a = b;", "b"),
        ("let a;", ""),
        ("const A: u8 = 1;", "1"),
        ("a = b;", "b"),
        ("if let Some(a) = b {}", "b"),
        ("while let Some(a) = b {}", "b"),
        ("A { a: b, c };", "b | c"),
        ("f(a);", ""),
    ] {
        assert_eq!(
            inside_of(code, |code| Vec::from_iter(code.value())),
            expected,
            "{code}"
        );
    }
}

#[test]
fn definitions() {
    for (code, expected) in [
        ("struct A; struct B { b: Option<Box<A>> }", "struct A;"),
        ("enum A { B, C(u8) } A::C;", "C(u8)"),
        ("type A = u8; fn f() -> A {}", "type A = u8;"),
        ("struct A { a: Vec<u8> }", ""),
        // Both the call and the name in it are the function.
        (
            "struct A; trait B { fn b() { 1 } } impl B for A {} fn f() { A::b(); }",
            "trait B { fn b() { 1 } } | struct A; | fn b() { 1 } | fn b() { 1 }",
        ),
    ] {
        assert_eq!(
            inside_of(code, |code| code.definitions()),
            expected,
            "{code}"
        );
    }
}

#[test]
fn contains() {
    let lib = "fn it() { a(b(c())); d(); }";
    let calls = |code: &Code| matches!(code.kind(), Kind::Call { .. });
    let tell = move |cx: FileCx, function: Code| {
        let all: Vec<Code> = function.inside().filter(calls).collect();
        let pairs = all
            .iter()
            .flat_map(|one| all.iter().map(move |other| (one, other)));
        let pairs = pairs.filter(|(one, other)| one.contains(**other));
        let pairs: Vec<String> = pairs
            .map(|(one, other)| format!("{}{}", one.name(), other.name()))
            .collect();
        let functions = cx.project().functions().into_iter();
        let same = functions.filter(|other| function.contains(*other)).count();
        format!("{} {same}", pairs.join(" "))
    };
    // The other file has the same code in it, at the same place.
    let files = [("src/lib.rs", lib), ("src/a.rs", lib)];
    assert_eq!(about_it(&files, tell), ["aa ab ac bb bc cc dd 1"]);
}

/// Looks up names in a rule, as `kind name` for each definition.
#[test]
fn a_name_leads_to_its_definition() {
    let code = "
        use axum::extract::State;
        use std::collections::hash_map::Entry;
        struct Entry2; struct User { id: u8 }
        enum Shape { Round(u8), Empty }
        mod other { pub struct Entry; pub struct State; pub fn save() {} }
        impl User { fn name(&self) {} }
        fn f(a: State<User>, b: Entry<u8>, c: User) {
            other::save();
            User { id: 1 };
            Shape::Round(1);
            Shape::Empty;
            c.name();
            println!(\"{}\", 1);
        }";
    let tell = |cx: FileCx, code: Code| {
        let names = |all: Vec<Code>| Vec::from_iter(all.iter().map(|one| one.name())).join(",");
        let lines = code.body().into_iter().flat_map(|body| match body.kind() {
            Kind::Block { body: lines, .. } => lines.iter().map(|&line| body.at(line)).collect(),
            _ => Vec::new(),
        });
        let lines: Vec<String> = lines.map(|line| names(line.definitions())).collect();
        let params = code.params().into_iter().map(|param| {
            let ty = param.type_of();
            names(ty.map_or(Vec::new(), |ty| cx.project().definitions_of_type(&ty)))
        });
        let case = names(cx.project().definitions_of("Shape::Round"));
        format!(
            "{} | {} | {case}",
            lines.join(" "),
            Vec::from_iter(params).join(" ")
        )
    };
    let code = code.replace("fn f(", "fn it(");
    // The types of a library have none, although we have others with these names.
    assert_eq!(
        about_it(&[("src/lib.rs", &code)], tell),
        ["save User Round Empty name  |   User | Round"]
    );
    // The derive has the name of the enum.
    let code =
        "use thiserror::Error; #[derive(Debug, Error)] pub enum Error { #[error(\"a\")] A, B(u8) }
        use Error::*; fn it(e: Error) { match e { A => 1, B(x) => 2 } }";
    let cases = |_: FileCx, code: Code| {
        let arms = code.inside().filter_map(|code| match *code.kind() {
            Kind::Arm { pattern, .. } => Some(code.at(pattern)),
            _ => None,
        });
        let paths = arms.map(|pattern| match *pattern.kind() {
            Kind::Pattern {
                path: Some(path), ..
            } => pattern.at(path),
            _ => pattern,
        });
        let names = paths
            .flat_map(Code::definitions)
            .map(|one| one.name().to_owned());
        Vec::from_iter(names).join(" ")
    };
    assert_eq!(about_it(&[("src/lib.rs", code)], cases), ["A B"]);
}

#[test]
fn attributes() {
    let names = |code: Code| {
        let all = code.attribute_args("serde");
        let all: Vec<&str> = all.iter().map(|one| one.name()).collect();
        let name = code
            .attribute_value("serde", "rename")
            .and_then(Code::quoted);
        let derives = ["Debug", "serde::Serialize", "Clone"];
        let derives = derives.map(|name| if code.derives(name) { "+" } else { "-" });
        format!(
            "{} {} {}",
            all.join(" "),
            name.unwrap_or("none"),
            derives.concat()
        )
    };
    for (code, expected) in [
        (
            "#[derive(Debug, serde::Serialize)] #[serde(default)] #[serde(rename = \"a\")] struct it;",
            "default rename a ++-",
        ),
        (
            "use serde::Serialize; #[derive(Clone)] #[derive(Serialize)] struct it;",
            " none -++",
        ),
        (
            "#[cfg_attr(feature = \"x\", derive(Debug), serde(skip))] struct it;",
            "skip none +--",
        ),
        // Other macros write these for a type too. This one is no `serde::Serialize`.
        (
            "#[derivative(Debug = \"transparent\")] #[educe(Clone, Serialize)] struct it;",
            " none +-+",
        ),
        (
            "struct A { #[serde(rename = \"b\", skip)] it: u8 }",
            "rename skip b ---",
        ),
        // The first one in a `cfg_attr` is the condition.
        (
            "#[cfg_attr(serde(no), serde(skip))] #[cfg_attr(derive(Debug), derive(Clone))] struct it;",
            "skip none --+",
        ),
    ] {
        assert_eq!(about(code, names), expected, "{code}");
    }
}

#[test]
fn whether_an_attribute_is_there() {
    let has = |code: Code| code.has_attribute("deprecated").to_string();
    for (code, expected) in [
        ("#[deprecated] fn it() {}", "true"),
        ("#[inline] #[deprecated(note = \"a\")] fn it() {}", "true"),
        ("#[deprecated = \"a\"] fn it() {}", "true"),
        ("#[cfg_attr(a, deprecated)] fn it() {}", "true"),
        (
            "#[cfg_attr(a, inline, deprecated(note = \"a\"))] fn it() {}",
            "true",
        ),
        ("#[cfg_attr(deprecated, inline)] fn it() {}", "false"),
        ("#[doc = \"deprecated\"] fn it() {}", "false"),
        ("#[inline] fn it() {}", "false"),
        ("#[unsafe(deprecated)] fn it() {}", "true"),
        ("#[unsafe(deprecated = \"a\")] fn it() {}", "true"),
        ("#[cfg_attr(a, unsafe(deprecated))] fn it() {}", "true"),
        ("#[unsafe(inline)] fn it() {}", "false"),
        (
            "#[unsafe(link_section = \"deprecated\")] fn it() {}",
            "false",
        ),
        ("fn it() { #![deprecated] }", "true"),
        ("#[deprecated] fn a() {} fn it() {}", "false"),
    ] {
        assert_eq!(about(code, has), expected, "{code}");
    }
}

#[test]
fn the_value_of_an_attribute() {
    let value = |code: Code| {
        let value = code.attribute_value("serde", "skip");
        value.map_or("none", Code::text).to_owned()
    };
    for (settings, expected) in [
        ("skip = \"a\"", "\"a\""),
        ("skip = false", "false"),
        ("default, skip = 1", "1"),
        // A word without a value stands for itself.
        ("skip", "skip"),
        ("skip(a)", "skip(a)"),
        ("default", "none"),
        ("default = \"skip\"", "none"),
        ("", "none"),
    ] {
        let code = format!("#[serde({settings})] struct it;");
        assert_eq!(about(&code, value), expected, "{code}");
        let code = format!("#[cfg_attr(a, serde({settings}))] struct it;");
        assert_eq!(about(&code, value), expected, "{code}");
    }
    let args = |code: Code| {
        let args = code.attribute_args("export_name").into_iter();
        args.map(Code::text).collect::<Vec<_>>().join(", ")
    };
    for attribute in [
        "export_name = \"x\"",
        "unsafe(export_name = \"x\")",
        "cfg_attr(a, export_name = \"x\")",
        "cfg_attr(a, unsafe(export_name = \"x\"))",
    ] {
        let code = format!("#[{attribute}] fn it() {{}}");
        assert_eq!(about(&code, args), "\"x\"", "{code}");
    }
}

#[test]
fn uses_of_a_variable() {
    let lines = |code: Code| {
        let created = code.function().and_then(|f| {
            let mut all = f.inside();
            all.find(|part| matches!(part.kind(), Kind::Let { .. } | Kind::Param { .. }))
        });
        let uses = created.map_or(Vec::new(), Code::variable_uses);
        let lines: Vec<String> = uses.iter().map(|code| code.line().to_string()).collect();
        lines.join(" ")
    };
    for (body, expected) in [
        ("let x = 1;\nit(x);\nx + 1;", "2 3"),
        ("let x = 1;\nlet x = it(x);\nx;", "2"),
        ("let (x, y) = a;\nit(x);\nlet f = || y;", "2 3"),
        (
            "let x = 1;\nit();\n{ let x = 2; x; }\nformat!(\"{x}\");",
            "4",
        ),
        ("let x = 1;\nit();", ""),
        // On other systems, the first one is used.
        ("let x = 1;\n#[cfg(unix)] let x = 2;\nit(x);", "3"),
        // What a `let` creates is not what its value uses.
        ("let x = y + it(y);\ny;\nx;", "3"),
    ] {
        assert_eq!(
            about(&format!("fn f() {{ {body} }}"), lines),
            expected,
            "{body}"
        );
    }
}

#[test]
fn changes_of_a_variable() {
    let changes = |code: Code| {
        let created = code.function().and_then(|f| {
            let mut all = f.inside();
            all.find(|part| matches!(part.kind(), Kind::Let { .. } | Kind::Param { .. }))
        });
        let changes = created.map_or(Vec::new(), Code::variable_changes);
        let texts: Vec<&str> = changes.iter().map(|code| code.text()).collect();
        texts.join(" and ")
    };
    let own = "struct Page { size: u8 } impl Page { fn grow(&mut self) { self.size += 1; } fn show(&self) {} }";
    for (body, expected) in [
        ("let x = 1; it(x);", ""),
        (
            "let mut x = false; for key in keys { if it(key) { x = true; } }",
            "x = true",
        ),
        ("let mut x = 1; x += 1; it(); x = 3;", "x += 1 and x = 3"),
        (
            "let mut x = a; x.b.c = 1; x[0] = it();",
            "x.b.c = 1 and x[0] = it()",
        ),
        ("let mut x = [0; 12]; it(&mut x);", "&mut x"),
        (
            "let mut x = [0; 12]; it(); x[4..].copy_from_slice(&y);",
            "x[4..].copy_from_slice(&y)",
        ),
        (
            "let mut x = vec![1]; x.push(it()); y(x.len());",
            "x.push(it())",
        ),
        ("let (a, mut x) = it(); x = 1; a.b(x);", "x = 1"),
        ("let mut x = 1; let f = || x = it();", "x = it()"),
        // Of our own methods, only those that change it.
        (
            "let mut x = Page { size: 1 }; x.grow(); x.show(); it();",
            "x.grow()",
        ),
        // Another variable with the same name.
        ("let x = 1; let mut x = it(x); x = 2;", ""),
        (
            "let mut x = 1; { let mut x = 2; x = 3; } it(); x = 4;",
            "x = 4",
        ),
    ] {
        let code = format!("{own} fn f() {{ {body} }}");
        assert_eq!(about(&code, changes), expected, "{body}");
    }
    let code = "fn f(list: &mut Vec<u8>) { it(); list.clear(); more(list); }";
    assert_eq!(about(code, changes), "list.clear() and more(list)");
}

/// Whether the functions in the other files are compiled for Windows.
fn others_on_windows(lib: &str, others: &[(&str, &str)]) -> Vec<String> {
    let is_built = |cx: FileCx, out: &mut Findings| {
        for function in cx.project().functions() {
            let ask = |name: &str, _: Option<&str>| match name {
                "windows" => Some(true),
                "unix" => Some(false),
                _ => None,
            };
            let built = function.is_built(ask);
            let built = built.map_or("maybe", |yes| if yes { "yes" } else { "no" });
            out.report(function, format!("{} {built}", function.name()));
        }
    };
    let mut files = vec![("src/lib.rs", lib)];
    files.extend(others);
    let mut found = support::messages(&files, is_built);
    found.sort();
    found
}

#[test]
fn a_condition_can_be_in_another_file() {
    let others = [
        ("src/a.rs", "mod b; fn a() {}"),
        ("src/a/b.rs", "mod c;"),
        ("src/a/b/c.rs", "fn c() {}"),
    ];
    for (lib, expected) in [
        ("mod a;", "yes"),
        ("#[cfg(unix)] mod a;", "no"),
        ("#[cfg(x)] mod a;", "maybe"),
        ("#![cfg(unix)] mod a;", "no"),
        ("cfg_if! { if #[cfg(unix)] { mod a; } }", "no"),
        ("cfg_if! { if #[cfg(unix)] { } else { mod a; } }", "yes"),
        // One way is enough, no matter which one comes first.
        ("#[cfg(unix)] mod a; #[cfg(windows)] mod a;", "yes"),
        ("#[cfg(windows)] mod a; #[cfg(unix)] mod a;", "yes"),
        ("#[cfg(unix)] mod a; #[cfg(x)] mod a;", "maybe"),
        ("#[cfg(x)] mod a; #[cfg(unix)] mod a;", "maybe"),
        ("#[cfg(x)] mod a; #[cfg(windows)] mod a;", "yes"),
        ("#[cfg(unix)] mod a; #[cfg(any())] mod a;", "no"),
        ("#[path = \"a.rs\"] mod x; #[cfg(unix)] mod a;", "yes"),
    ] {
        let expected = [format!("a {expected}"), format!("c {expected}")];
        assert_eq!(others_on_windows(lib, &others), expected, "{lib}");
    }
    // The way in between can have a condition too.
    let others = [
        ("src/a.rs", "#[cfg(unix)] mod b;"),
        ("src/a/b.rs", "fn b() {}"),
        ("src/c.rs", "#[cfg(x)] #[path = \"a/b.rs\"] mod b;"),
    ];
    assert_eq!(others_on_windows("mod a;", &others), ["b no"]);
    assert_eq!(others_on_windows("mod a; mod c;", &others), ["b maybe"]);
}

#[test]
fn a_condition_can_choose_the_file() {
    let others = [
        ("src/a.rs", "fn usual() {}"),
        ("src/unix.rs", "fn unix() {}"),
        ("src/windows.rs", "fn windows() {}"),
    ];
    for (lib, expected) in [
        (
            "#[cfg_attr(unix, path = \"unix.rs\")] mod a; mod windows;",
            "unix no, usual yes, windows yes",
        ),
        (
            "#[cfg_attr(unix, path = \"unix.rs\")]
             #[cfg_attr(windows, path = \"windows.rs\")] mod a;",
            "unix no, usual no, windows yes",
        ),
        (
            "#[cfg_attr(x, path = \"unix.rs\")] mod a; #[cfg(unix)] mod windows;",
            "unix maybe, usual maybe, windows no",
        ),
        (
            "#[cfg(unix)] #[cfg_attr(x, path = \"unix.rs\")] mod a; mod windows;",
            "unix no, usual no, windows yes",
        ),
    ] {
        assert_eq!(
            others_on_windows(lib, &others).join(", "),
            expected,
            "{lib}"
        );
    }
}

/// The files with an `it` that others can use, or `none`.
fn exported(files: &[(&str, &str)]) -> String {
    struct Exported;
    impl Plugin for Exported {
        fn id(&self) -> &'static str {
            "exported"
        }
        fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
            let is_it = |code: Code| {
                let is_name = matches!(code.kind(), Kind::Path { .. } | Kind::Import { .. });
                !is_name && code.name() == "it"
            };
            let mut all = cx.find(is_it);
            assert!(!all.is_empty());
            all.retain(|it| it.is_exported());
            all.into_iter().for_each(|it| {
                out.report(it, it.file());
            });
        }
    }
    let add = |check: zeroday::Check, (path, text): &(&str, &str)| check.file(path, text);
    let findings = files.iter().fold(check(Exported), add).run();
    let mut found: Vec<&str> = findings.iter().map(|f| f.message()).collect();
    if found.is_empty() {
        found.push("none");
    }
    found.join(" ")
}

#[test]
fn what_others_can_use() {
    for (code, expected) in [
        ("pub fn it() {}", "src/lib.rs"),
        ("fn it() {}", "none"),
        ("pub(crate) fn it() {}", "none"),
        ("pub mod a { pub fn it() {} }", "src/lib.rs"),
        ("mod a { pub fn it() {} }", "none"),
        ("pub mod a { mod b { pub fn it() {} } }", "none"),
        ("pub fn f() { pub fn it() {} }", "none"),
        // It is passed on.
        ("mod a { pub fn it() {} pub fn b() {} } pub use a::it;", "src/lib.rs"),
        ("mod a { pub fn it() {} pub fn b() {} } pub use a::b;", "none"),
        ("mod a { pub fn it() {} } use a::it;", "none"),
        ("mod a { pub fn it() {} } pub(crate) use a::it;", "none"),
        ("mod a { pub fn it() {} fn b() {} } pub use a::*;", "src/lib.rs"),
        ("mod a { fn it() {} } pub use a::*;", "none"),
        ("mod a { pub mod b { pub fn it() {} } } pub use a::b;", "src/lib.rs"),
        ("mod a { pub mod b { pub fn it() {} } } pub use a::b as c;", "src/lib.rs"),
        ("mod a { pub fn it() {} } mod b { pub use crate::a::it; } pub use b::it as c;", "src/lib.rs"),
        ("mod a { pub fn it() {} } mod b { pub use crate::a::it; }", "none"),
        ("mod a { pub fn it() {} } mod b { pub use super::a::*; } pub use b::*;", "src/lib.rs"),
        // What belongs to a type.
        ("pub struct A; impl A { pub fn it(&self) {} }", "src/lib.rs"),
        ("pub struct A; impl A { fn it(&self) {} }", "none"),
        ("struct A; impl A { pub fn it(&self) {} }", "none"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } }", "none"),
        ("mod a { pub struct A; } pub use a::A; mod b { impl crate::A { pub fn it(&self) {} } }", "src/lib.rs"),
        ("pub struct A { pub it: u8 }", "src/lib.rs"),
        ("pub struct A { it: u8 }", "none"),
        ("mod a { pub struct A { pub it: u8 } }", "none"),
        ("pub enum A { it }", "src/lib.rs"),
        ("pub enum A { B { it: u8 } }", "src/lib.rs"),
        ("enum A { it }", "none"),
        // Traits.
        ("pub trait A { fn it(&self); }", "src/lib.rs"),
        ("trait A { fn it(&self); }", "none"),
        ("pub struct A; impl Clone for A { fn it(&self) {} }", "src/lib.rs"),
        ("struct A; impl Clone for A { fn it(&self) {} }", "none"),
        ("pub struct A; trait B {} impl B for A { fn it(&self) {} }", "none"),
        ("pub trait B {} impl B for Vec<u8> { fn it(&self) {} }", "src/lib.rs"),
        ("pub trait B {} impl<T> B for T { fn it(&self) {} }", "src/lib.rs"),
        // Only our own tests have it.
        ("#[cfg(test)] pub fn it() {}", "none"),
        ("#[cfg(test)] pub mod a { pub fn it() {} }", "none"),
        ("pub struct A; #[cfg(test)] impl A { pub fn it(&self) {} }", "none"),
        ("#[cfg(any(test, feature = \"a\"))] pub fn it() {}", "src/lib.rs"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } #[cfg(test)] pub fn b() -> a::A {}", "none"),
        // Others get a value of it.
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub fn b() -> Option<a::A> {}", "src/lib.rs"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } fn b() -> a::A {}", "none"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub fn b() { a::A; }", "none"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub struct B; impl B { pub fn b(&self) -> a::A {} }", "src/lib.rs"),
        // Nobody else can call this method.
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub struct B; impl B { fn b(&self) -> a::A {} }", "none"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub type B = a::A;", "src/lib.rs"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub struct B { pub a: a::A }", "src/lib.rs"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub struct B { a: a::A }", "none"),
        ("mod a { pub struct A; impl A { pub fn it(&self) {} } } pub enum B { C(a::A) }", "src/lib.rs"),
        (
            "mod a { pub struct A; impl A { pub fn it(&self) {} } pub struct B; impl B { pub fn a(&self) -> A { A } } }
            pub fn b() -> a::B {}",
            "src/lib.rs",
        ),
        (
            "mod a { pub struct A; impl A { pub fn it(&self) {} } } pub struct B;
            impl Iterator for B { type Item = a::A; }",
            "src/lib.rs",
        ),
        // These need no module.
        ("mod a { #[no_mangle] extern \"C\" fn it() {} }", "src/lib.rs"),
        ("mod a { #[unsafe(no_mangle)] pub extern \"C\" fn it() {} }", "src/lib.rs"),
        ("mod a { #[inline] pub fn it() {} }", "none"),
        // One for each system.
        ("#[cfg(unix)] mod a { pub fn it() {} } #[cfg(unix)] pub use a::it; #[cfg(windows)] pub fn it() {}", "src/lib.rs src/lib.rs"),
    ] {
        assert_eq!(exported(&[("src/lib.rs", code)]), expected, "{code}");
    }
}

#[test]
fn others_only_use_libraries() {
    let it = "pub fn it() {}";
    for (files, expected) in [
        (&[("src/lib.rs", it)][..], "src/lib.rs"),
        (&[("src/main.rs", it)], "none"),
        (&[("src/main.rs", it), ("src/lib.rs", it)], "src/lib.rs"),
        (&[("src/main.rs", it), ("src/lib.rs", "")], "none"),
        (
            &[("src/lib.rs", "pub mod a;"), ("src/a.rs", it)],
            "src/a.rs",
        ),
        (&[("src/lib.rs", "mod a;"), ("src/a.rs", it)], "none"),
        (
            &[("src/lib.rs", "mod a; pub use a::*;"), ("src/a.rs", it)],
            "src/a.rs",
        ),
        // Another package of the project has it in its own library.
        (
            &[
                ("src/lib.rs", "pub use other::it;"),
                ("other/Cargo.toml", "[package]\nname = \"other\""),
                (
                    "other/src/lib.rs",
                    "pub mod a { pub fn it() {} } pub use a::it;",
                ),
            ],
            "other/src/lib.rs",
        ),
        (&[("src/lib.rs", ""), ("tests/a.rs", it)], "none"),
    ] {
        let manifest = ("Cargo.toml", "[package]\nname = \"app\"");
        let files: Vec<_> = std::iter::once(manifest)
            .chain(files.iter().copied())
            .collect();
        assert_eq!(exported(&files), expected, "{files:?}");
    }
}

#[test]
fn everything_in_a_signature() {
    let types = |code: Code<'_>| {
        let types = code.signature().into_iter();
        let types = types.filter(|part| matches!(part.kind(), Kind::NamedType { .. }));
        types.map(Code::text).collect::<Vec<_>>().join(" ")
    };
    for (code, expected) in [
        ("fn it() {}", ""),
        (
            "fn it(a: A, b: &[B]) -> Result<C, D> { let e: E; }",
            "A B Result<C, D> C D",
        ),
        ("fn it<T: From<a::Error>>() {}", "T From<a::Error> a::Error"),
        (
            "fn it<T>() where T: From<a::Error> {}",
            "T T From<a::Error> a::Error",
        ),
        (
            "fn it(a: impl Fn(A) -> B, c: Box<dyn C>) {}",
            "Fn A B Box<dyn C> C",
        ),
        ("#[a(B)] fn it() { fn c(d: D) {} }", ""),
        (
            "pub trait A { fn it(&self, b: B) -> Self::C; }",
            "B Self::C",
        ),
        ("struct it { pub a: A, b: B }", "A"),
        ("enum it { A(A), B { b: B } }", "A B"),
        ("trait it: A { fn b(c: C) { let d: D; } }", "A C"),
        ("const it: A = B { c: 1 };", "A"),
    ] {
        assert_eq!(about(code, types), expected, "{code}");
    }
}

/// What `find` gives for `src/lib.rs`, as text.
fn found(
    code: &str,
    find: impl for<'a> Fn(FileCx<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        for code in find(cx) {
            out.report(code, code.text());
        }
    };
    support::messages(&[("src/lib.rs", code)], rule)
}

#[test]
fn a_macro_that_passes_everything_on() {
    let uses = |rules: &str| {
        let code = format!("macro_rules! it {{ {rules} }} fn f() {{ it!(1); }}");
        let macros = found(&code, |cx| cx.macros("log::error!"));
        macros.contains(&"it!(1)".to_owned())
    };
    for (rules, expected) in [
        ("($($all:tt)*) => { log::error!($($all)*) }", true),
        ("($($all:tt)*) => { log::error!($($all)*); };", true),
        ("($($all:tt)*) => {{ ::log::error!($($all)*); }};", true),
        ("($x:expr) => { log::error!($x) }", true),
        (
            "($x:expr $(, $y:expr)* $(,)?) => { log::error!($x $(, $y)*) }",
            true,
        ),
        // These do more, or something else.
        ("($($all:tt)*) => { log::warn!($($all)*) }", false),
        (
            "($($all:tt)*) => { log::error!(target: \"a\", $($all)*) }",
            false,
        ),
        ("($($all:tt)*) => { save(); log::error!($($all)*) }", false),
        ("($($all:tt)*) => { return log::error!($($all)*) }", false),
        ("($($all:tt)*) => { log::error!($($all)*).save() }", false),
        (
            "($x:expr) => { log::error!($x) }; ($x:expr, $y:expr) => { save($x) }",
            false,
        ),
        ("($x:expr) => { log::error!(\"{}\", $x) }", false),
        ("($x:expr) => { !($x) }", false),
        ("() => {}", false),
        ("", false),
    ] {
        assert_eq!(uses(rules), expected, "{rules}");
    }
    // Through several, and in a circle.
    let several = "macro_rules! a { ($($all:tt)*) => { crate::b!($($all)*) } }
        macro_rules! b { ($($all:tt)*) => { log::error!($($all)*) } }
        macro_rules! c { ($($all:tt)*) => { d!($($all)*) } }
        macro_rules! d { ($($all:tt)*) => { c!($($all)*) } }
        fn f() { a!(1); b!(2); c!(3); log::error!(4); other::a!(5); }";
    let macros = found(several, |cx| cx.macros("log::error"));
    let calls: Vec<&str> = macros
        .iter()
        .map(String::as_str)
        .filter(|text| !text.contains('$'))
        .collect();
    assert_eq!(calls, ["a!(1)", "b!(2)", "log::error!(4)"]);
}

#[test]
fn a_macro_has_a_definition() {
    let code = "macro_rules! fail { () => {} } mod a { macro_rules! stop { () => {} } }
        fn f() { fail!(); crate::fail!(); stop!(); println!(); log::fail!(); }";
    let names = found(code, |cx| {
        let macros = cx.find(|code| matches!(code.kind(), Kind::Macro { .. }));
        macros.into_iter().flat_map(Code::definitions).collect()
    });
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names[0].starts_with("macro_rules! fail"));
}

#[test]
fn a_call_is_written_in_a_library() {
    for (code, expected) in [
        ("use std::fs; fn f(p: P) { fs::read(p); }", "fs::read(p)"),
        ("use std::fs::read; fn f(p: P) { read(p); }", "read(p)"),
        ("use std::fs::read as get; fn f(p: P) { get(p); }", "get(p)"),
        (
            "fn f(p: P) { std::fs::File::open(p); }",
            "std::fs::File::open(p)",
        ),
        ("use std::fs::*; fn f(p: P) { read(p); }", "read(p)"),
        // If both had a `read`, this would not compile.
        (
            "use std::fs::*; use other::*; fn f(p: P) { read(p); }",
            "read(p)",
        ),
        // `std` has no such function, so this is from somewhere else.
        ("use std::fs::*; use other::*; fn f(p: P) { load(p); }", ""),
        ("use std::fs::*; fn read() {} fn f(p: P) { read(p); }", ""),
        ("fn f(p: P) { std::fs::log!(p); }", "std::fs::log!(p)"),
        ("mod fs { pub fn read() {} } fn f() { fs::read(); }", ""),
        (
            "use std::fs; mod b { use super::*; fn f(p: P) { fs::read(p); } }",
            "fs::read(p)",
        ),
        // One module only passes it on, and in the other there are two.
        (
            "mod a { pub use std::fs; } mod b { use crate::a::*; fn f(p: P) { fs::read(p); } }",
            "",
        ),
        (
            "use other::*; mod b { use super::*; fn f(p: P) { fs::read(p); } }",
            "",
        ),
        ("fn f(p: P) { p.read(); std::fsx::read(p); }", ""),
        // Only the name counts, and not what goes into it.
        ("fn f() { save(std::fs::A); }", ""),
    ] {
        let calls = found(code, |cx| {
            cx.find(|code| {
                let is_call = !matches!(code.kind(), Kind::Path { .. } | Kind::Import { .. });
                is_call && code.is_from("std::fs")
            })
        });
        assert_eq!(calls.join(", "), expected, "{code}");
    }
}

/// `user.email` is the `email` of a `User`, however the code gets there.
#[test]
fn a_field_has_the_name_of_its_type() {
    let types = "use std::{ops::Deref, sync::{Arc, Mutex}}; use lib::Other;
        struct User { it: u8 } struct Pair(u8, u8); enum Way { One { it: u8 } }
        struct App { user: Arc<User>, own: Holder, other: Other, more: Mutex<User> }
        struct Holder(User); impl Deref for Holder { type Target = User; fn deref(&self) -> &User { &self.0 } }";
    let names = |body: &str| {
        let code = format!(
            "{types} fn f(app: &App, user: &User, pair: Pair, x: X<u8>, t: (u8, u8)) {{ {body}; }}"
        );
        let found = found(&code, |cx| {
            // Not the one in the `Deref` above.
            let mut fields = cx.find(|code| matches!(code.kind(), Kind::Field { .. }));
            fields.retain(|field| {
                !field.text().starts_with("self") && !field.full_names().is_empty()
            });
            // The first one is the whole `app.user.it`.
            fields.truncate(1);
            fields
        });
        found.join(" ")
    };
    for body in [
        "user.it",
        "app.user.it",
        "app.own.it",
        "app.more.lock().unwrap().it",
    ] {
        let code = format!("{types} fn f(app: &App, user: &User) {{ {body}; }}");
        let is_it = |code: Code| {
            let is_field = matches!(code.kind(), Kind::Field { .. });
            assert!(!is_field || !code.is_named("crate::Pair::it"));
            is_field && code.is_named("crate::User::it")
        };
        assert_eq!(found(&code, move |cx| cx.find(is_it)), [body], "{code}");
    }
    for (body, expected) in [
        ("pair.1", "pair.1"),
        ("app.other.it", "app.other.it"),
        ("lib::make().it", ""),
        ("x.it", ""),
        ("t.0", ""),
        ("user.no", ""),
    ] {
        assert_eq!(names(body), expected, "{body}");
    }
    let defined = found(types, |cx| cx.find(|code| code.is_named("crate::User::it")));
    assert_eq!(defined, ["it: u8"]);
}

/// Also where somebody sets the field, or takes it out.
#[test]
fn a_field_in_braces_has_a_name() {
    let types = "struct User { it: u8, id: u8 } enum Way { One { it: u8 } } type Person = User;
        impl User { fn new(it: u8) -> Self { Self { it, id: 0 } } }";
    let has = |body: &str, name: &'static str| {
        let code = format!("{types} fn f(user: User, way: Way, it: u8) {{ {body}; }}");
        let all = found(&code, move |cx| {
            let is_it = |code: Code| code.is_named(name) && code.is_surely_named(name);
            let is_in_f = |code: &Code| code.function().is_some_and(|f| f.name() == "f");
            let mut all = cx.find(is_it);
            all.retain(is_in_f);
            all
        });
        all.join(" ")
    };
    for (body, user, way) in [
        ("User { it: 3, id: 1 }", "it: 3", ""),
        ("User { it, id: 1 }", "it", ""),
        ("User { it: 3, ..user }", "it: 3", ""),
        ("Person { it: 3, id: 1 }", "it: 3", ""),
        ("let User { it, .. } = user", "it", ""),
        ("let User { it: other, .. } = user", "it: other", ""),
        ("if let Way::One { it } = way {}", "", "it"),
        ("Way::One { it: 3 }", "", "it: 3"),
        ("let it = 3", "", ""),
        ("println!(\"{it}\", it = 3)", "", ""),
        ("lib::User { it: 3 }", "", ""),
    ] {
        assert_eq!(has(body, "crate::User::it"), user, "{body}");
        assert_eq!(has(body, "crate::Way::One::it"), way, "{body}");
    }
    let sets = found(types, |cx| {
        cx.find(|code| {
            matches!(code.kind(), Kind::Named { .. }) && code.is_named("crate::User::it")
        })
    });
    assert_eq!(sets, ["it"]);
}

/// `#![a]` is about the code around it, and everything else is about what is below it.
#[test]
fn attributes_can_be_inside() {
    // What has attributes, and which ones.
    let see = |code: &str| {
        let has_some = |code: &Code| !code.attributes().is_empty();
        let rule = move |cx: FileCx, out: &mut Findings| {
            for code in cx.find(|code| has_some(&code)) {
                let names: Vec<&str> = code.attributes().iter().map(|a| a.name()).collect();
                let kind = code.outline();
                let kind = kind.split([' ', '(']).next().unwrap_or_default();
                out.report(code, format!("{kind} {}: {}", code.name(), names.join(" ")));
            }
        };
        support::messages(&[("src/lib.rs", code)], rule).join(", ")
    };
    for (code, expected) in [
        ("#![a] #![b] #[c] fn f() {}", "File : a b, Function f: c"),
        ("#[a] mod m { #![b] fn f() {} }", "Module m: a b"),
        ("mod m { #[a] fn f() {} }", "Function f: a"),
        ("struct S; impl S { #![a] fn f() {} }", "Impl : a"),
        ("trait T { #![a] fn f(); }", "Interface T: a"),
        ("extern \"C\" { #![a] fn f(); }", "extern : a"),
        // The block of a function is no other place.
        ("#[a] fn f() { #![b] g(); }", "Function f: a b"),
        ("fn f() { let c = || { #![a] g() }; }", "Closure : a"),
        ("fn f() { { #![a] g(); } }", "Block : a"),
        ("fn f() { #[a] g(); }", "Call g: a"),
        ("fn f() { #[a] }", ""),
    ] {
        assert_eq!(see(code), expected, "{code}");
    }
}

/// The reader has already noted what they say about tests and builds. The call in `a` is not
/// listed, because it is only there for tests.
#[test]
fn attributes_inside_count_once() {
    let code =
        "mod a { #![cfg(test)] fn f() { it(); } } mod b { #![cfg(not(unix))] fn f() { it(); } }
        mod c { fn f() { it(); } }";
    let rule = |cx: FileCx, out: &mut Findings| {
        let is_call = |code: Code| matches!(code.kind(), Kind::Call { .. }) && code.name() == "it";
        for call in cx.find(is_call) {
            let is_unix = |name: &str, _: Option<&str>| (name == "unix").then_some(true);
            let modules = call
                .around()
                .filter(|code| matches!(code.kind(), Kind::Module { .. }));
            let count: usize = modules.map(|module| module.attributes().len()).sum();
            out.report(
                call,
                format!("{count} {} {:?}", call.is_test(), call.is_built(is_unix)),
            );
        }
    };
    let expected = ["1 false Some(false)", "0 false Some(true)"];
    assert_eq!(support::messages(&[("src/lib.rs", code)], rule), expected);
}

/// Many methods of a library give the same type again, and nobody says so.
#[test]
fn a_library_may_give_the_same_type_again() {
    let start = "use axum::Router; use lib::{Client, ClientBuilder, Other}; struct Own;
        impl Own { fn new() -> Own { Own } fn part(&self) -> Own { Own } }";
    let has = |body: &str, name: &'static str| {
        let code = format!("{start} async fn f(x: X, app: Router<S>) -> R {{ {body} }}");
        let named = found(&code, move |cx| {
            let is_it = |code: Code| matches!(code.kind(), Kind::MethodCall { .. });
            cx.find(|code| is_it(code) && code.is_named(name))
        });
        let surely = found(&code, move |cx| {
            let is_it = |code: Code| matches!(code.kind(), Kind::MethodCall { .. });
            let found = cx.find(|code| is_it(code) && code.is_surely_named(name));
            // A rule can use this one for a check.
            assert_eq!(found, cx.find(|code| is_it(code) && code.is_call_to(name)));
            found
        });
        (named.len(), surely.len())
    };
    for (body, name) in [
        ("Router::new().route(1).nest(x)", "axum::Router::nest"),
        ("app.layer(1).nest(x)", "axum::Router::nest"),
        (
            "let a = app.route(1); let b = a.route(2); b.nest(x)",
            "axum::Router::nest",
        ),
        (
            "Client::builder().timeout(1).build()?.get(x)",
            "lib::Client::get",
        ),
        (
            "let c = Client::builder().build().unwrap(); c.get(x)",
            "lib::Client::get",
        ),
        (
            "ClientBuilder::new().timeout(1).build().map_err(e)?.get(x)",
            "lib::Client::get",
        ),
        (
            "ClientBuilder::new().timeout(1).pool(x)",
            "lib::ClientBuilder::pool",
        ),
        ("Client::connect(1).await?.get(x)", "lib::Client::get"),
    ] {
        assert_eq!(has(body, name), (1, 0), "{body}");
    }
    // The first method is no guess.
    assert_eq!(has("app.nest(x)", "axum::Router::nest"), (1, 1));
    for (body, name) in [
        ("Other::new().route(1).nest(x)", "axum::Router::nest"),
        ("make().route(1).nest(x)", "axum::Router::nest"),
        ("Own::new().part().nest(x)", "axum::Router::nest"),
        ("app.name().to_string().len()", "axum::Router::len"),
        (
            "Client::builder().build()?.get(x)",
            "lib::ClientBuilder::get",
        ),
        ("vec![app].split(1).nest(x)", "axum::Router::nest"),
        // These give a part, or something else.
        ("Client::new().headers().get(x)", "lib::Client::get"),
        ("Client::new().get_part(1).get(x)", "lib::Client::get"),
        ("Client::new().into_pool(1).get(x)", "lib::Client::get"),
    ] {
        assert_eq!(has(body, name), (0, 0), "{body}");
    }
}

/// So a type that is only a guess says nothing about where a call goes.
#[test]
fn a_guess_gives_no_type_and_no_sure_target() {
    let code =
        "use lib::Client; struct Own; impl Own { fn send(&self) {} } trait More { fn more(&self); }
        impl More for Client { fn more(&self) {} }
        fn f() { Client::new().part(1).send(); Client::new().part(1).more(); Client::new().more(); }";
    let rule = |cx: ProjectCx, out: &mut Findings| {
        let calls = cx.find(|code| ["send", "more"].contains(&code.name()));
        for call in calls
            .into_iter()
            .filter(|code| matches!(code.kind(), Kind::MethodCall { .. }))
        {
            let sure = call.sure_targets().len();
            let possible = call.possible_targets().len();
            let ty = call
                .receiver()
                .and_then(|on| on.type_of())
                .map(|ty| ty.name);
            out.report(call, format!("{sure} {possible} {ty:?}"));
        }
    };
    let found = support::run_once(&[("src/lib.rs", code)], rule).into_iter();
    assert_eq!(
        found
            .map(|one| one.message().to_owned())
            .collect::<Vec<_>>(),
        ["0 1 None", "0 1 None", "1 1 Some(\"lib::Client\")"]
    );
}
