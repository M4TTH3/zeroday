use zeroday_ast::{Kind, Tree, Why};

use crate::read;

fn tree(code: &str) -> Tree {
    read(code.to_owned())
}

/// The outline of the only statement in a function.
fn outline(statement: &str) -> String {
    let tree = tree(&format!("fn f() {{ {statement} }}"));
    assert_eq!(tree.unread(), [], "{statement}");
    let all = tree.outline(tree.root());
    let body = all.strip_prefix("File(Function f(Block(").unwrap_or(&all);
    body.strip_suffix(")))").unwrap_or(body).to_owned()
}

/// The outline of the only definition in a file.
fn item(code: &str) -> String {
    let tree = tree(code);
    assert_eq!(tree.unread(), [], "{code}");
    let all = tree.outline(tree.root());
    all["File(".len()..all.len() - 1].to_owned()
}

#[track_caller]
fn check(pairs: &[(&str, &str)]) {
    for (code, expected) in pairs {
        assert_eq!(outline(code), *expected, "{code}");
    }
}

#[test]
fn statements() {
    check(&[
        (
            "let name = p.name;",
            "Let(Binding name, Field name(Path p))",
        ),
        ("let mut n: u8 = 1;", "Let(Binding n, NamedType u8, 1)"),
        (
            "let Some(x) = y else { return };",
            "Let(Pattern(Path Some, Binding x), Path y, Block(Return))",
        ),
        ("q += \"x\";", "Assign(Path q, \"x\")"),
        ("a = b;", "Assign(Path a, Path b)"),
        (
            "if a { b } else if c { d }",
            "If(Path a, Block(Path b), If(Path c, Block(Path d)))",
        ),
        (
            "if a && let Some(b) = c && d { e }",
            "If(Binary(Binary(Path a, LetCondition(Pattern(Path Some, Binding b), Path c)), Path d), Block(Path e))",
        ),
        (
            "'a: for x in y { continue 'a; }",
            "For(Binding x, Path y, Block(Continue))",
        ),
        ("while a { break; }", "While(Path a, Block(Break))"),
        ("loop { break 1; }", "Loop(Block(Break(1)))"),
        ("return x;", "Return(Path x)"),
    ]);
}

#[test]
fn expressions() {
    check(&[
        ("run(&mut x)", "Call(Path run, Borrow(Path x))"),
        ("a.b(1)?.await", "Await(Try(MethodCall b(Path a, 1)))"),
        (
            "t.parse::<i64>()",
            "MethodCall parse(Path t, NamedType i64)",
        ),
        ("(self.go)(1)", "Call(Field go(Path self), 1)"),
        ("Vec::<u8>::new()", "Call(Path Vec::new(NamedType u8))"),
        (
            "<Cache as Show>::show(c)",
            "Call(Path Show::show(NamedType Cache), Path c)",
        ),
        ("x as u64", "Cast(Path x, NamedType u64)"),
        ("a[1]", "Index(Path a, 1)"),
        ("(a, 1)", "List(Path a, 1)"),
        ("[0; n]", "List(0, Path n)"),
        ("!a", "Unary(Path a)"),
        ("a + b", "Binary(Path a, Path b)"),
        ("(a)", "Path a"),
        ("r#type", "Path type"),
        (
            "|n| run(n)",
            "Closure(Param(Binding n), Call(Path run, Path n))",
        ),
        (
            "|n: u8| -> u8 { n }",
            "Closure(Param(Binding n, NamedType u8), NamedType u8, Block(Path n))",
        ),
        ("async move { x }", "Async(Block(Path x))"),
        (
            "Order { id, total: 2, ..old }",
            "New(NamedType Order, Named id(Path id), Named total(2), Path old)",
        ),
        ("unsafe { x }", "unsafe_block(Block(Path x))"),
    ]);
}

#[test]
fn patterns() {
    check(&[
        (
            "let (a, [b, ..]) = p;",
            "Let(Pattern(Binding a, Pattern(Binding b, Pattern)), Path p)",
        ),
        (
            "let User { id, name: n, .. } = u;",
            "Let(Pattern(NamedType User, Named id(Binding id), Named name(Binding n), Pattern), Path u)",
        ),
        (
            "match x { A(n) | B(n) if n > 1 => n, _ => 0 }",
            "Match(Path x, Arm(AnyOf(Pattern(Path A, Binding n), Pattern(Path B, Binding n)), Binary(Path n, 1), Path n), Arm(Pattern, 0))",
        ),
        (
            "let whole @ Some(_) = x;",
            "Let(Binding whole(Pattern(Path Some)), Path x)",
        ),
        ("let _ = x;", "Let(Pattern, Path x)"),
        (
            "if let None = x {}",
            "If(LetCondition(Path None, Path x), Block)",
        ),
    ]);
}

#[test]
fn definitions() {
    for (code, expected) in [
        (
            "fn f<T: Show>(&self, id: &u8) -> Row where T: Clone { x }",
            "Function f(type_parameters(type_parameter(NamedType T, trait_bounds(NamedType Show))), where_clause(where_predicate(NamedType T, trait_bounds(NamedType Clone))), Param(Binding self), Param(Binding id, NamedType u8), NamedType Row, Block(Path x))",
        ),
        (
            "struct User { id: u8, name: Option<String> }",
            "TypeDef User(FieldDef id(NamedType u8), FieldDef name(NamedType Option(NamedType String)))",
        ),
        ("struct Id(pub u64);", "TypeDef Id(FieldDef(NamedType u64))"),
        (
            "struct Id(#[key] u64);",
            "TypeDef Id(FieldDef(Attribute(Path key), NamedType u64))",
        ),
        (
            "enum Shape { Dot, Circle(u8) }",
            "TypeDef Shape(Variant Dot, Variant Circle(FieldDef(NamedType u8)))",
        ),
        (
            "impl Show for Cache { fn show() {} }",
            "Impl(NamedType Show, NamedType Cache, Function show(Block))",
        ),
        ("trait Show { fn show(); }", "Interface Show(Function show)"),
        ("static mut COUNT: u8 = 1;", "Global COUNT(NamedType u8, 1)"),
        (
            "type Db = sqlx::Pool;",
            "TypeAlias Db(NamedType sqlx::Pool)",
        ),
        ("mod a { mod b; }", "Module a(Module b)"),
        (
            "#[get(\"/\")] fn f() {}",
            "Function f(Attribute(Path get, \"/\"), Block)",
        ),
    ] {
        assert_eq!(item(code), expected, "{code}");
    }
}

#[test]
fn imports_are_written_out() {
    let tree = tree("use a::{b, c::{self, d as e}, f::*}; use g; use h as i;");
    let found: Vec<_> = tree
        .nodes()
        .filter_map(|id| match tree.kind(id) {
            Kind::Import { path, alias, star } => Some(format!(
                "{} {} {star}",
                path.iter()
                    .map(|&s| tree.text(s))
                    .collect::<Vec<_>>()
                    .join("::"),
                alias.map_or("-", |alias| tree.text(alias)),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        found,
        [
            "a::b - false",
            "a::c - false",
            "a::c::d e false",
            "a::f - true",
            "g - false",
            "h i false",
        ]
    );
}

#[test]
fn macros_are_read_like_calls() {
    check(&[
        (
            "format!(\"{}\", id.unwrap())",
            "Macro(Path format, \"{}\", MethodCall unwrap(Path id))",
        ),
        (
            "vec![a.unwrap(); 3]",
            "Macro(Path vec, Block(MethodCall unwrap(Path a), 3))",
        ),
        (
            "a::log!(vec![x.go()])",
            "Macro(Path a::log, Macro(Path vec, MethodCall go(Path x)))",
        ),
        (
            "matches!(x.get(), Some(_) | None if y)",
            "Macro(Path matches, Match(MethodCall get(Path x), Arm(AnyOf(Pattern(Path Some), Path None), Path y, Block)))",
        ),
        ("todo!()", "Macro(Path todo)"),
    ]);
}

#[test]
fn names_in_format_strings_are_arguments() {
    check(&[
        (
            "format!(\"name = '{name}'\")",
            "Macro(Path format, \"name = '{name}'\", Path name)",
        ),
        (
            "println!(\"{x}\", x = 5)",
            "Macro(Path println, \"{x}\", Named x(5))",
        ),
        (
            "println!(\"{{no}} {a:?} {:>w$} {0} \\u{e9}\", b)",
            "Macro(Path println, \"{{no}} {a:?} {:>w$} {0} \\u{e9}\", Path b, Path a, Path w)",
        ),
    ]);
}

#[test]
fn places_inside_macros_point_at_the_file() {
    let code = "fn f() {\n  log!(vec![\n    \"é {name}\",\n    id.unwrap()]);\n}";
    let tree = tree(code);
    let find = |name: &str| {
        let is_named = |id| tree.kind(id).name().is_some_and(|n| tree.text(n) == name);
        let id = tree.nodes().find(|&id| is_named(id)).unwrap();
        tree.line(tree.node(id).span.start)
    };
    assert_eq!(find("name"), 3);
    assert_eq!(find("unwrap"), 4);
}

#[test]
fn a_macro_with_its_own_grammar_is_listed() {
    let tree = tree("fn f() { select! { a = b.go() => { c.unwrap(); } } }");
    assert_eq!(tree.unread().len(), 1);
    let Why::Macro(name) = tree.unread()[0].why else {
        panic!("{:?}", tree.unread());
    };
    assert_eq!(tree.text(name), "select");
    assert!(tree.outline(tree.root()).contains("MethodCall unwrap"));
}

#[test]
fn macros_inside_macros_have_a_limit() {
    let code = format!("fn f() {{ {}x{} }}", "a!(".repeat(40), ")".repeat(40));
    assert_eq!(tree(&code).unread().len(), 1);
}

#[test]
fn test_code_is_marked() {
    let is_test = |code: &str| {
        let tree = tree(code);
        let x = |id: &_| tree.outline(*id) == "Path x";
        let id = tree.nodes().find(x).unwrap();
        tree.is_test(id)
    };
    for code in [
        "#[test] fn f() { x }",
        "#[tokio::test(flavor = \"a\")] async fn f() { x }",
        "#[cfg(test)] mod tests { fn f() { x } }",
        "#[cfg(all(test, unix))] fn f() { x }",
        "#[cfg(any(test))] fn f() { x }",
        "#![cfg(test)] fn f() { x }",
        "mod a { #![cfg(test)] fn f() { x } }",
    ] {
        assert!(is_test(code), "{code}");
    }
    for code in [
        "fn f() { x }",
        "#[test] fn a() {} fn f() { x }",
        "#[cfg(not(test))] fn f() { x }",
        "#[cfg(any(test, unix))] fn f() { x }",
        "#[cfg(feature = \"test\")] fn f() { x }",
    ] {
        assert!(!is_test(code), "{code}");
    }
}

#[test]
fn broken_code_is_listed_and_the_rest_is_read() {
    let tree = tree("fn a() { x.unwrap(); }\nfn b( {\n");
    assert!(!tree.unread().is_empty());
    assert!(tree.outline(tree.root()).contains("MethodCall unwrap"));
}

#[test]
fn only_the_part_that_is_too_deep_is_skipped() {
    let nested = |n| format!("{}x{}", "(".repeat(n), ")".repeat(n));
    let deep = [
        nested(50_000),
        "x".to_owned() + &".go()".repeat(50_000),
        "x + ".repeat(50_000) + "x",
        "a::".repeat(50_000) + "x",
        "if x && let y = x ".to_owned() + &"&& let y = x ".repeat(5_000) + "{}",
        "#[cfg".to_owned() + &"(all".repeat(5_000) + &")".repeat(5_000) + "] fn f() {}",
        "a!(".repeat(300) + &")".repeat(300),
    ];
    for code in deep {
        let tree = tree(&format!("fn f() {{ {code} }} fn g() {{ y.unwrap(); }}"));
        let start: String = code.chars().take(20).collect();
        assert!(
            tree.nodes()
                .any(|id| tree.outline(id) == "MethodCall unwrap(Path y)"),
            "{start}"
        );
    }
    assert_eq!(tree(&format!("fn f() {{ {} }}", nested(100))).unread(), []);
}

#[test]
fn first_line_can_be_an_attribute() {
    for start in [
        "#! [allow(x)]",
        "#!/* a */[allow(x)]",
        "#!/*/**/*/ // b\n[allow(x)]",
    ] {
        let tree = read(format!("{start} fn f() {{ x.unwrap(); }}"));
        assert_eq!(tree.unread(), [], "{start}");
        let outline = tree.outline(tree.root());
        assert!(outline.contains("MethodCall unwrap"), "{start}: {outline}");
    }
    let script = read("#!/bin/sh [x]\nfn f() {}".to_owned());
    assert!(script.outline(script.root()).contains("Function f"));
}

#[test]
fn code_from_other_files_is_noted() {
    let is_noted = |code: &str| {
        let tree = read(code.to_owned());
        tree.unread()
            .iter()
            .any(|u| u.why == zeroday_ast::Why::OtherFile)
    };
    assert!(is_noted("include!(\"code.txt\");"));
    assert!(is_noted("#[path = \"code.txt\"] mod a;"));
    assert!(!is_noted("include!(\"code.rs\");"));
    assert!(!is_noted("#[path = \"code.rs\"] mod a;"));
}
