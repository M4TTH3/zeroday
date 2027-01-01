//! Where a variable gets its first value.

use zeroday_ast::{CreatedFrom, Creation, File, Kind, NodeId, Project, Span, Takes, TreeBuilder};

/// Runs something with the file, and the last `it` in there.
fn with<T>(code: &str, run: impl Fn(&File, NodeId) -> T) -> T {
    let tree = zeroday_rust::read(code.to_owned());
    let project = Project::new(
        vec![("src/lib.rs".to_owned(), tree)],
        Vec::new(),
        zeroday_libraries::known(),
    );
    let (_, file) = project.files().next().unwrap();
    let is_it = |id: &NodeId| file.tree.last_name(*id) == Some("it") && file.tree.is_name(*id);
    let last = file.tree.nodes().filter(is_it).last();
    run(file, last.unwrap())
}

/// A creation as `from takes pattern`.
fn shown(file: &File, creation: &Creation) -> String {
    let text = |id: NodeId| file.tree.text(file.tree.node(id).span);
    let from = match creation.from {
        CreatedFrom::Let(None) => "nothing".to_owned(),
        CreatedFrom::Let(Some(code)) => format!("let {}", text(code)),
        CreatedFrom::Test(code) => format!("test {}", text(code)),
        CreatedFrom::Case(code) => format!("case {}", text(code)),
        CreatedFrom::Loop(code) => format!("loop {}", text(code)),
        CreatedFrom::Input(input) => format!("input {}", text(input)),
    };
    format!("{from}, {:?} {}", creation.takes, text(creation.pattern))
}

/// All creations of the `it` that some code uses.
fn creations(code: &str) -> Vec<String> {
    with(code, |file, name| {
        file.creations(name).map(|one| shown(file, &one)).collect()
    })
}

fn creation(code: &str) -> String {
    let code = format!("fn f() {{ {code} }}");
    let [only] = &creations(&code)[..] else {
        panic!("{code}");
    };
    only.clone()
}

#[test]
fn what_it_gets_the_value_from() {
    for (code, expected) in [
        ("let it = load(); use_it(it);", "let load(), All it"),
        ("let it; it = 1;", "nothing, All it"),
        (
            "if let Some(it) = load() { it; }",
            "test load(), Part Some(it)",
        ),
        (
            "while let Some(it) = all.next() { it; }",
            "test all.next(), Part Some(it)",
        ),
        (
            "match load() { Some(it) => it, _ => {} }",
            "case load(), Part Some(it)",
        ),
        ("for it in all { it; }", "loop all, All it"),
        ("all.map(|it| it);", "input it, All it"),
    ] {
        assert_eq!(creation(code), expected, "{code}");
    }
    assert_eq!(
        creations("fn f(it: &str) { it; }"),
        ["input it: &str, All it"]
    );
}

#[test]
fn how_much_it_gets() {
    for (pattern, takes) in [
        ("it", "All"),
        ("mut it", "All"),
        ("(it, b)", "Part"),
        ("User { it, .. }", "Part"),
        ("User { name: it }", "Part"),
        ("Some((_, it))", "Part"),
        ("(A(it) | B(it))", "Unclear"),
        ("all @ Some(it)", "Unclear"),
    ] {
        let code = format!("fn f() {{ let {pattern} = load() else {{ return }}; it; }}");
        let takes = format!(", {takes} ");
        let found = creations(&code);
        assert!(found[0].contains(&takes), "{pattern}: {found:?}");
    }
}

#[test]
fn a_variable_that_can_change() {
    for (code, can_change) in [("let it = 1; it;", false), ("let mut it = 1; it;", true)] {
        let code = format!("fn f() {{ {code} }}");
        let only = with(&code, |file, name| file.only_creation(name).unwrap());
        assert_eq!(only.can_change, can_change, "{code}");
    }
}

#[test]
fn only_all_of_a_let_is_its_value() {
    for (code, has_one) in [
        ("let it = load(); it;", true),
        ("let Some(it) = load() else { return }; it;", false),
        ("let it; it = 1;", false),
        ("for it in all { it; }", false),
    ] {
        let code = format!("fn f() {{ {code} }}");
        let value = with(&code, |file, name| {
            file.only_creation(name).unwrap().value()
        });
        assert_eq!(value.is_some(), has_one, "{code}");
    }
}

#[test]
fn another_one_in_each_build() {
    let code = "fn f() {
        #[cfg(unix)]
        let it = 1;
        #[cfg(windows)]
        let it = 2;
        it;
    }";
    assert_eq!(creations(code), ["let 2, All it", "let 1, All it"]);
    assert!(with(code, |file, name| file.only_creation(name).is_none()));
}

#[test]
fn a_constant_is_not_created_there() {
    assert!(creations("const it: u8 = 1; fn f() { it; }").is_empty());
}

#[test]
fn the_variable_for_a_value() {
    let name_of = |code: &str| {
        let tree = zeroday_rust::read(format!("fn f() {{ {code} }}"));
        let call = tree.nodes().find(|&id| tree.call(id).is_some()).unwrap();
        let pattern = tree.created_with(call)?.pattern;
        assert!(matches!(tree.kind(pattern), Kind::Binding { .. }));
        Some(tree.text(tree.node(pattern).span).to_owned())
    };
    assert_eq!(name_of("let a = load();").as_deref(), Some("a"));
    for code in [
        "let Some(a) = load() else { return };",
        "let a = &load();",
        "load();",
        "let a = if b { c } else { d }; load();",
    ] {
        assert_eq!(name_of(code), None, "{code}");
    }
    assert!(with("fn f() { let it = 1; it; }", |file, name| {
        file.tree.creation(name).is_none()
    }));
}

#[test]
fn takes_is_part_of_the_answer() {
    let only = with("fn f() { let it = 1; it; }", |file, name| {
        file.only_creation(name).unwrap()
    });
    assert_eq!(only.takes, Takes::All);
    assert_eq!(only.from.code(), only.value());
}

/// As the `e` in `var x = () -> { try { .. } catch (Error e) { .. } }`, in a language that has that.
#[test]
fn a_name_in_a_closure_is_not_created_outside_of_it() {
    let text = "val x = || { catch e }";
    let mut tree = TreeBuilder::default();
    let span = |code: &str| {
        let start = text.find(code).unwrap() as u32;
        let end = start + code.len() as u32;
        Span { start, end }
    };
    let mut name = |code| {
        let (name, mutable, inner) = (span(code), false, None);
        let binding = Kind::Binding {
            name,
            mutable,
            inner,
        };
        tree.add(binding, name)
    };
    let (outside, inside) = (name("x"), name("e"));
    let children = vec![inside];
    let catch = Kind::Other {
        name: "catch",
        children,
    };
    let body = tree.add(catch, span("catch e"));
    let (params, result) = (Vec::new(), None);
    let closure = Kind::Closure {
        params,
        result,
        body,
    };
    let value = Some(tree.add(closure, span("|| { catch e }")));
    let (pattern, ty, otherwise) = (outside, None, None);
    let line = Kind::Let {
        pattern,
        ty,
        value,
        otherwise,
    };
    let items = vec![tree.add(line, span(text))];
    let file = tree.add(Kind::File { items }, span(text));
    let tree = tree.finish(file, text.to_owned());
    assert!(tree.creation(inside).is_none());
    assert!(tree.creation(outside).is_some());
}
