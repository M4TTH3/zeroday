//! Checks what a rule can find out about a definition: its docs, attributes, parts and more.

mod support;

use zeroday::sdk::{Code, FileCx, Findings, Kind};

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
    ] {
        assert_eq!(on_windows(&[("src/lib.rs", code)]), [expected], "{code}");
    }
    // Somebody can write more than we want to look at.
    let deep = format!(
        "#[cfg({}unix{})] fn it() {{}}",
        "not(".repeat(100),
        ")".repeat(100)
    );
    assert_eq!(on_windows(&[("src/lib.rs", &deep)]), ["no"]);
}

#[test]
fn definitions_and_parts() {
    let code = "
        use crate::shop::{User, State};
        type Users = Vec<User>;
        struct A { it: Option<Box<User>> }
        fn it(a: u8, (b, c): (u8, u8)) -> Users { State::Open; loop { } }";
    let shop = "pub struct User { id: u8, name: String }
        pub enum State { Open, Closed(u8) }";
    let files = [("src/lib.rs", code), ("src/shop.rs", shop)];
    let tell = |cx: FileCx, code: Code| {
        let names = |all: Vec<Code>| {
            all.iter()
                .map(|one| one.name().to_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let used = code.inside().flat_map(Code::definitions).collect();
        let parts = cx
            .project()
            .definitions_of("crate::shop::State")
            .into_iter()
            .flat_map(Code::parts);
        let result = code.result().map_or("", Code::text);
        format!(
            "{} | {} | {} {result}",
            names(used),
            names(parts.collect()),
            code.params().len()
        )
    };
    let found = about_it(&files, tell);
    assert_eq!(
        found,
        [
            "User | Open Closed | 0 ",
            "Users Open | Open Closed | 2 Users"
        ]
    );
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
        (
            "struct A { #[serde(rename = \"b\", skip)] it: u8 }",
            "rename skip b ---",
        ),
    ] {
        assert_eq!(about(code, names), expected, "{code}");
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
fn a_condition_can_be_in_another_file() {
    let project = |lines: &str, path: &str| {
        on_windows(&[
            ("src/main.rs", lines),
            (path, "mod b;"),
            ("src/lib.rs", "fn it() {}"),
        ])
    };
    assert_eq!(project("", "src/a.rs"), ["yes"]);

    let rule = |main: &str| {
        let is_built = |cx: FileCx, out: &mut Findings| {
            for function in cx.project().functions() {
                let unix = |name: &str, _: Option<&str>| Some(name != "unix");
                out.report(function, format!("{:?}", function.is_built(unix)));
            }
        };
        let files = [
            ("src/lib.rs", main),
            ("src/a.rs", "mod b;"),
            ("src/a/b.rs", "fn f() {}"),
        ];
        support::messages(&files, is_built).remove(0)
    };
    assert_eq!(rule("mod a;"), "Some(true)");
    assert_eq!(rule("#[cfg(unix)] mod a;"), "Some(false)");
    assert_eq!(
        rule("cfg_if! { if #[cfg(unix)] { mod a; } }"),
        "Some(false)"
    );
    // One way is enough.
    assert_eq!(
        rule("#[cfg(unix)] mod a; #[cfg(windows)] mod a;"),
        "Some(true)"
    );
}
