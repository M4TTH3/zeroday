//! Checks what we know about code that is only part of some builds, and about derives.

use zeroday_ast::{Kind, NodeId, Place, Project, Tree};

fn read(code: &str) -> Tree {
    zeroday_rust::read(code.to_owned())
}

fn name_of(tree: &Tree, id: NodeId) -> &str {
    tree.kind(id).name().map_or("", |name| tree.text(name))
}

/// Whether code is there if `on` is on, `off` is off, and nobody knows about the others.
fn ask(name: &str, value: Option<&str>) -> Option<bool> {
    match (name, value) {
        ("on", None) => Some(true),
        ("off", None) => Some(false),
        ("feature", Some(value)) => Some(value == "on"),
        _ => None,
    }
}

#[test]
fn a_file_is_not_its_only_item() {
    for (code, file, item) in [
        ("fn f() {}", Some(true), Some(true)),
        ("#[cfg(off)] fn f() {}", Some(true), Some(false)),
        ("#![cfg(off)] fn f() {}", Some(false), Some(false)),
        ("#![cfg(x)] #[cfg(off)] fn f() {}", None, Some(false)),
        ("#![cfg(on)] #[cfg(x)] fn f() {}", Some(true), None),
        ("#![cfg(on)] #![cfg(x)] fn f() {}", None, None),
        (
            "#![cfg(x)]\n#![cfg(off)] fn f() {}",
            Some(false),
            Some(false),
        ),
    ] {
        let tree = read(code);
        let mut nodes = tree.nodes();
        let function = nodes.find(|&id| matches!(tree.kind(id), Kind::Function { .. }));
        assert_eq!(tree.is_built(tree.root(), &ask), file, "{code}");
        assert_eq!(tree.is_built(function.unwrap(), &ask), item, "{code}");
    }
}

#[test]
fn a_test_is_only_there_for_tests() {
    for (code, without_tests, nobody_knows) in [
        ("fn f() {}", Some(true), Some(true)),
        ("#[test] fn f() {}", Some(false), None),
        ("#[tokio::test] async fn f() {}", Some(false), None),
        (
            "mod a { #[cfg(test)] mod b { fn f() {} } }",
            Some(false),
            None,
        ),
        ("#[cfg(off)] #[test] fn f() {}", Some(false), Some(false)),
    ] {
        let tree = read(code);
        let mut nodes = tree.nodes();
        let function = nodes.find(|&id| matches!(tree.kind(id), Kind::Function { .. }));
        let is_built = |test: Option<bool>| {
            let ask = |name: &str, _: Option<&str>| match name {
                "off" => Some(false),
                _ => test,
            };
            tree.is_built(function.unwrap(), &ask)
        };
        assert_eq!(is_built(Some(true)), nobody_knows.or(Some(true)), "{code}");
        assert_eq!(is_built(Some(false)), without_tests, "{code}");
        assert_eq!(is_built(None), nobody_knows, "{code}");
    }
}

/// The names of everything in the code that has a condition of its own.
#[test]
fn a_condition_is_about_one_piece_of_code() {
    for (code, expected) in [
        ("#[cfg(x)] mod a { fn b() {} } fn c() {}", "a"),
        ("mod a { #![cfg(x)] fn b() {} } fn c() {}", "a"),
        ("fn a() { #![cfg(x)] b(); }", "a"),
        ("#[cfg_attr(x, cfg(y))] #[inline] fn a() {} fn b() {}", "a"),
        ("#[cfg(x)] #[cfg(y)] fn a() {}", "a"),
        ("#[cfg_attr(docs, doc(cfg(x)))] fn a() {}", ""),
        ("#[doc = \"cfg(x)\"] fn a() {}", ""),
        ("fn a(#[cfg(x)] b: u8, c: u8) {}", "b"),
        ("struct A { #[cfg(x)] b: u8, c: u8 }", "b"),
        ("enum A { #[cfg(x)] B(u8), C }", "B"),
        ("fn a() { #[cfg(x)] b(); c(); }", "b"),
        ("fn a() { S { #[cfg(x)] b: 1, c: 1 }; }", "b"),
        ("#[cfg(x)] use a::b;", "b"),
        // The `if` around `a()` says so already.
        (
            "fn f() { cfg_if! { if #[cfg(x)] { a(); } else { b(); } } }",
            "",
        ),
        (
            "cfg_if! { if #[cfg(x)] { fn a() {} } else { fn b() {} fn c() {} } }",
            "a b c",
        ),
        ("cfg_net! { fn a() {} } other! { fn b() {} }", "block"),
    ] {
        let tree = read(code);
        let is_code = |id: &NodeId| {
            !matches!(tree.kind(*id), Kind::Attribute { .. }) && tree.is_conditional(*id)
        };
        let name = |id: NodeId| match tree.kind(id) {
            Kind::Param { pattern, .. } => name_of(&tree, *pattern),
            Kind::Block { .. } => "block",
            _ => name_of(&tree, tree.name_node(id)),
        };
        // What is in a `#[cfg_attr(..)]` has a condition too, but it has no name here.
        let is_in_attribute = |id: &NodeId| {
            let mut around = tree.around(*id);
            around.any(|id| matches!(tree.kind(id), Kind::Attribute { .. }))
        };
        let found = tree
            .nodes()
            .filter(is_code)
            .filter(|id| !is_in_attribute(id));
        let found: Vec<&str> = found.map(name).collect();
        assert_eq!(found.join(" "), expected, "{code}");
    }
}

/// Whether the one function in `src/f.rs` is there.
fn is_built(files: &[(&str, &str)]) -> Option<bool> {
    let files = files
        .iter()
        .map(|(path, code)| ((*path).to_owned(), read(code)));
    let project = Project::new(files.collect(), Vec::new(), zeroday_libraries::known());
    let mut files = project.files();
    let (file, found) = files.find(|(_, file)| file.path == "src/f.rs").unwrap();
    let is_function = |id: &NodeId| matches!(found.tree.kind(*id), Kind::Function { .. });
    let node = found.tree.nodes().find(is_function).unwrap();
    let at = Place { file, node };
    let nothing = project.is_built(at, &|_, _| None);
    let is_always_there = nothing == Some(true) && !found.is_test(node);
    assert_eq!(project.is_always_there(at), is_always_there);
    project.is_built(at, &ask)
}

#[test]
fn every_way_to_a_file_counts() {
    let deep = [
        ("src/a.rs", "#[path = \"b.rs\"] mod b;"),
        ("src/b.rs", "#[path = \"f.rs\"] mod f;"),
    ];
    for (lib, expected) in [
        ("mod a;", Some(true)),
        ("#[cfg(off)] mod a;", Some(false)),
        ("#[cfg(off)] mod a; #[cfg(on)] mod a;", Some(true)),
        ("#[cfg(on)] mod a; #[cfg(off)] mod a;", Some(true)),
        ("#[cfg(off)] mod a; #[cfg(x)] mod a;", None),
        ("#[cfg(x)] mod a; #[cfg(off)] mod f;", None),
        ("#[cfg(x)] mod a; #[cfg(on)] mod f;", Some(true)),
        ("#[cfg(off)] mod a; include!(\"b.rs\");", Some(true)),
        ("cfg_net! { mod a; }", None),
        (
            "mod x { #![cfg(off)] #[path = \"../a.rs\"] mod a; }",
            Some(false),
        ),
    ] {
        let files = [
            ("src/lib.rs", lib),
            deep[0],
            deep[1],
            ("src/f.rs", "fn f() {}"),
        ];
        assert_eq!(is_built(&files), expected, "{lib}");
        let own = [
            files[0],
            files[1],
            files[2],
            ("src/f.rs", "#[cfg(x)] fn f() {}"),
        ];
        let expected = expected.filter(|built| !built);
        assert_eq!(is_built(&own), expected, "{lib}");
    }
}

/// If there is too much to look at, nobody knows. A helper of many tests is no such case.
#[test]
fn one_question_has_a_limit() {
    let unix = "off, ".repeat(10_000);
    let code = format!("#[cfg(all({unix}))] fn f() {{}}");
    assert_eq!(is_built(&[("src/f.rs", &code)]), None);
    let code = "#[cfg(off)] ".repeat(10_000) + "fn f() {}";
    assert_eq!(is_built(&[("src/f.rs", &code)]), None);
    let lib = "#[cfg(off)] mod f; ".repeat(10_000);
    let function = ("src/f.rs", "fn f() {}");
    assert_eq!(is_built(&[("src/lib.rs", &lib), function]), None);

    let tests: Vec<String> = (0..2_000).map(|n| format!("tests/t{n}.rs")).collect();
    let line = "#[path = \"../src/f.rs\"] mod f;";
    let mut files: Vec<_> = tests.iter().map(|path| (&**path, line)).collect();
    files.push(function);
    assert_eq!(is_built(&files), Some(true));
}

#[test]
fn files_that_lead_to_each_other_have_an_end() {
    let files = [
        ("src/lib.rs", "#[cfg(off)] mod f;"),
        ("src/f.rs", "#[path = \"b.rs\"] mod b; fn f() {}"),
        (
            "src/b.rs",
            "#[path = \"f.rs\"] mod f; #[cfg(x)] #[path = \"b.rs\"] mod b;",
        ),
    ];
    assert_eq!(is_built(&files), Some(false));
}

#[test]
fn an_attribute_can_choose_the_file() {
    for (line, expected) in [
        ("#[cfg_attr(on, path = \"f.rs\")] mod a;", Some(true)),
        ("#[cfg_attr(off, path = \"f.rs\")] mod a;", Some(false)),
        ("#[cfg_attr(x, path = \"f.rs\")] mod a;", None),
        ("#[cfg_attr(on, path = \"a.rs\")] mod f;", Some(false)),
        ("#[cfg_attr(off, path = \"a.rs\")] mod f;", Some(true)),
        ("#[cfg_attr(x, path = \"a.rs\")] mod f;", None),
        (
            "#[cfg(off)] #[cfg_attr(off, path = \"a.rs\")] mod f;",
            Some(false),
        ),
        ("#[cfg_attr(on, inline)] mod f;", Some(true)),
    ] {
        let files = [
            ("src/lib.rs", line),
            ("src/a.rs", ""),
            ("src/f.rs", "fn f() {}"),
        ];
        assert_eq!(is_built(&files), expected, "{line}");
    }
}

#[test]
fn derives_are_found_in_every_form() {
    for (code, expected) in [
        (
            "#[derive(Debug, serde::Serialize)] #[derive(Clone)] struct A;",
            "Debug Serialize Clone",
        ),
        (
            "#[cfg_attr(feature = \"x\", derive(Debug), serde(Default))] enum A {}",
            "Debug",
        ),
        (
            "#[cfg_attr(a, cfg_attr(b, derive(Debug)), derive(Clone))] struct A;",
            "Debug Clone",
        ),
        ("#[cfg_attr(derive(Debug), inline)] struct A;", ""),
        ("#[derive_more::derive(Debug)] struct A;", "Debug"),
        (
            "#[derivative(Debug(bound = \"\"), Default)] struct A;",
            "Debug Default",
        ),
        (
            "#[derivative(Debug = \"transparent\")] union A { a: u8 }",
            "Debug",
        ),
        (
            "#[derive_where(Clone, Debug; T::Item, S: Copy)] struct A<T, S>(T, S);",
            "Clone Debug",
        ),
        ("#[doc = \"derive(Debug)\"] #[serde(Debug)] struct A;", ""),
        ("struct A { #[derivative(Debug = \"ignore\")] a: u8 }", ""),
        ("#[derive(Debug)] fn a() {}", ""),
    ] {
        let tree = read(code);
        let all = tree.nodes().flat_map(|id| tree.derived(id));
        let names: Vec<&str> = all.map(|id| name_of(&tree, id)).collect();
        assert_eq!(names.join(" "), expected, "{code}");
    }
}
