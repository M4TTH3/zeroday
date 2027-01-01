use zeroday_ast::{Kind, NodeId, Tree, Unread, Why};

use crate::read;
use crate::translate::MAX_DEPTH;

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
        ("'a: loop { break 'a; }", "Loop(Block(Break))"),
        ("loop { break &x; }", "Loop(Block(Break(Borrow(Path x))))"),
        ("loop { break 'a -x; }", "Loop(Block(Break(Unary(Path x))))"),
        ("loop { break (x); }", "Loop(Block(Break(Path x)))"),
        (
            "loop { break (x, y); }",
            "Loop(Block(Break(List(Path x, Path y))))",
        ),
        ("return x;", "Return(Path x)"),
        (
            "let x: &(dyn A + B) = y;",
            "Let(Binding x, bounded_type(dyn(NamedType A), NamedType B), Path y)",
        ),
        (
            "let x: (A,) = y;",
            "Let(Binding x, tuple_type(NamedType A), Path y)",
        ),
    ]);
}

#[test]
fn expressions() {
    check(&[
        ("run(&mut x)", "Call(Path run, Borrow(Path x))"),
        ("a.b(1)?.await", "Await(OrReturn(MethodCall b(Path a, 1)))"),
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
        ("[0; n]", "Repeat(0, Path n)"),
        ("[a, /* ; */ n]", "List(Path a, Path n)"),
        ("[(0, n)]", "List(List(0, Path n))"),
        ("[[0; 4]; n]", "Repeat(Repeat(0, 4), Path n)"),
        ("[0; n /* a, b */]", "Repeat(0, Path n)"),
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
        ("unsafe { x }", "unsafe(Block(Path x))"),
    ]);
}

/// The grammar has no `..=b`, and reads the sign in `..*b` as if it was in `a * b`.
#[test]
fn ranges_have_the_right_end() {
    check(&[
        ("t[..=199]", "Index(Path t, range(199))"),
        ("t[..*n]", "Index(Path t, range(Unary(Path n)))"),
        ("t[a..*n]", "Index(Path t, range(Path a, Unary(Path n)))"),
        ("t[..&x]", "Index(Path t, range(Borrow(Path x)))"),
        ("t[..&&x]", "Index(Path t, range(Borrow(Borrow(Path x))))"),
        ("t[..&mut x]", "Index(Path t, range(Borrow(Path x)))"),
        ("t[..-1]", "Index(Path t, range(Unary(1)))"),
        ("t[..!x]", "Index(Path t, range(Unary(Path x)))"),
        ("t[..=-1]", "Index(Path t, range(Unary(1)))"),
        ("t[..= /* - */ *n]", "Index(Path t, range(Unary(Path n)))"),
        (
            "t[..*n as usize * 2 + 1]",
            "Index(Path t, range(Binary(Binary(Cast(Unary(Path n), NamedType usize), 2), 1)))",
        ),
        (
            "t[..=a][..=b]",
            "Index(Index(Path t, range(Path a)), range(Path b))",
        ),
        (
            "(..=3).contains(&x)",
            "MethodCall contains(range(3), Borrow(Path x))",
        ),
        ("run(..=3, a)", "Call(Path run, range(3), Path a)"),
        (
            "run!(a, t[..=3])",
            "Macro(Path run, Path a, Index(Path t, range(3)))",
        ),
        ("run!(..*n)", "Macro(Path run, range(Unary(Path n)))"),
        ("a = ..=3;", "Assign(Path a, range(3))"),
        (
            "for x in 0..*n {}",
            "For(Binding x, range(0, Unary(Path n)), Block)",
        ),
        ("for x in a.. {}", "For(Binding x, range(Path a), Block)"),
        ("a..=b", "range(Path a, Path b)"),
        ("t[..]", "Index(Path t, range)"),
        (
            "if let ..=3 = x {}",
            "If(LetCondition(range_pattern(3), Path x), Block)",
        ),
        ("break &&a", "Break(Borrow(Borrow(Path a)))"),
        ("break &mut a", "Break(Borrow(Path a))"),
        ("break 'a -a + b", "Break(Binary(Unary(Path a), Path b))"),
        ("return &&a", "Return(Borrow(Borrow(Path a)))"),
    ]);
}

#[test]
fn signs_after_a_range_keep_their_text() {
    let code = "fn f() { t[..=&mut x]; }";
    let tree = tree(code);
    let borrow = tree.nodes().find_map(|id| match tree.kind(id) {
        Kind::Borrow { mutable, .. } => Some((*mutable, tree.text(tree.node(id).span))),
        _ => None,
    });
    assert_eq!(borrow, Some((true, "&mut x")));
    let words = tree.tokens(tree.node(tree.root()).span);
    let words: Vec<&str> = words.iter().map(|&word| tree.text(word)).collect();
    assert!(words.contains(&"=") && words.contains(&"mut"), "{words:?}");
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
            "Let(Binding whole(Pattern(Path Some, Pattern)), Path x)",
        ),
        ("let _ = x;", "Let(Pattern, Path x)"),
        (
            "let Pair(_, name) = x;",
            "Let(Pattern(Path Pair, Pattern, Binding name), Path x)",
        ),
        ("let N = 5;", "Let(Binding N, 5)"),
        (
            "|_, x| x",
            "Closure(Param(Pattern), Param(Binding x), Path x)",
        ),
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
            "Macro(Path vec, Repeat(MethodCall unwrap(Path a), 3))",
        ),
        (
            "vec![(a.unwrap(), 3)]",
            "Macro(Path vec, List(MethodCall unwrap(Path a), 3))",
        ),
        (
            "a::log!(vec![x.go()])",
            "Macro(Path a::log, Macro(Path vec, MethodCall go(Path x)))",
        ),
        (
            "matches!(x.get(), Some(_) | None if y)",
            "Macro(Path matches, Match(MethodCall get(Path x), Arm(AnyOf(Pattern(Path Some, Pattern), Path None), Path y, missing)))",
        ),
        (
            "matches!(x, A,)",
            "Macro(Path matches, Match(Path x, Arm(Path A, missing)))",
        ),
        ("todo!()", "Macro(Path todo)"),
        (
            "{ a; macro_rules! b { () => {} } }",
            "Block(Path a, macro_rules)",
        ),
    ]);
}

#[test]
fn objects_in_macros_are_read_like_lists() {
    check(&[
        (
            "json!({ \"a\": x.go(), key: null, (k): -1, })",
            "Macro(Path json, List(\"a\", MethodCall go(Path x), Path key, Path null, Path k, Unary(1)))",
        ),
        (
            "json!({ \"a\": { \"b\": [1, { \"c\": x.go() }] }, \"d\": {} })",
            "Macro(Path json, List(\"a\", List(\"b\", List(1, List(\"c\", MethodCall go(Path x)))), \"d\", Block))",
        ),
        (
            "json!([{ \"a\": 1 }, x])",
            "Macro(Path json, List(List(\"a\", 1), Path x))",
        ),
        (
            "doc! { \"a\": 1, /* : { */ \"b\": m!({ \"c\": x }) }",
            "Macro(Path doc, \"a\", 1, \"b\", Macro(Path m, List(\"c\", Path x)))",
        ),
    ]);
}

#[test]
fn marks_for_printing_are_left_out() {
    check(&[
        (
            "warn!(?error, \"a\", x.go())",
            "Macro(Path warn, Path error, \"a\", MethodCall go(Path x))",
        ),
        (
            "info!(target: \"a\", %user.id, name = ?x.go(), \"b\")",
            "Macro(Path info, Named target(\"a\"), Field id(Path user), Named name(MethodCall go(Path x)), \"b\")",
        ),
        (
            "tracing::info!(file.path = %x.name, \"a\")",
            "Macro(Path tracing::info, Named file.path(Field name(Path x)), \"a\")",
        ),
        // Another macro can change a value.
        (
            "set!(file.path = x)",
            "Macro(Path set, Assign(Field path(Path file), Path x))",
        ),
        // These are real operators.
        (
            "m!(a % b, c?, d = e % f)",
            "Macro(Path m, Binary(Path a, Path b), OrReturn(Path c), Named d(Binary(Path e, Path f)))",
        ),
    ]);
}

/// `target: "a"` is one argument, as `id = 1` is.
#[test]
fn a_log_can_start_with_where_it_goes() {
    check(&[
        (
            "tracing::info!(target: \"audit\", event = \"a\", \"gone\")",
            "Macro(Path tracing::info, Named target(\"audit\"), Named event(\"a\"), \"gone\")",
        ),
        (
            "event!(name: \"a\", target: AUDIT, parent: &span, Level::INFO, id)",
            "Macro(Path event, Named name(\"a\"), Named target(Path AUDIT), Named parent(Borrow(Path span)), Path Level::INFO, Path id)",
        ),
        (
            "debug_span!(parent: None, \"a\", id = x.id)",
            "Macro(Path debug_span, Named parent(Path None), \"a\", Named id(Field id(Path x)))",
        ),
        (
            "log::log!(target: \"a\", Level::Warn, \"{} {x}\", y)",
            "Macro(Path log::log, Named target(\"a\"), Path Level::Warn, \"{} {x}\", Path y, Path x)",
        ),
        (
            "log_enabled!(target: \"a\", Level::Warn)",
            "Macro(Path log_enabled, Named target(\"a\"), Path Level::Warn)",
        ),
        (
            "warn! { target : \"a\" }",
            "Macro(Path warn, Named target(\"a\"))",
        ),
        // These are variables.
        (
            "info!(target, name, \"a\")",
            "Macro(Path info, Path target, Path name, \"a\")",
        ),
        (
            "info!(target = 1, \"{target}\")",
            "Macro(Path info, Named target(1), \"{target}\", Path target)",
        ),
        ("info!(name)", "Macro(Path info, Path name)"),
        // Nobody knows what this one does.
        (
            "send!(target: \"a\", b)",
            "Macro(Path send, Path target, \"a\", Path b)",
        ),
    ]);
}

#[test]
fn normal_code_in_an_object_stays_as_it_is() {
    check(&[
        (
            "json!({ \"a\": b::<C, D>(x), \"e\": |f: u8| f })",
            "Macro(Path json, List(\"a\", Call(Path b(NamedType C, NamedType D), Path x), \"e\", Closure(Param(Binding f, NamedType u8), Path f)))",
        ),
        (
            "json!({ \"a\": S { b: { let c: u8 = 1; c } } })",
            "Macro(Path json, List(\"a\", New(NamedType S, Named b(Block(Let(Binding c, NamedType u8, 1), Path c)))))",
        ),
        (
            "json!({ \"a\": { x.go() } })",
            "Macro(Path json, List(\"a\", Block(MethodCall go(Path x))))",
        ),
        (
            "m!(|x: u8| x)",
            "Macro(Path m, Closure(Param(Binding x, NamedType u8), Path x))",
        ),
        (
            "m!(a: 1, |x: u8, y: u8| x)",
            "Macro(Path m, Path a, 1, Closure(Param(Binding x, NamedType u8), Param(Binding y, NamedType u8), Path x))",
        ),
        (
            "m! { \"a\": |x: u8, y: u8| x }",
            "Macro(Path m, \"a\", Closure(Param(Binding x, NamedType u8), Param(Binding y, NamedType u8), Path x))",
        ),
    ]);
}

/// Reading them as an object would change what the code around them means.
#[test]
fn macros_that_only_look_like_an_object_stay_unread() {
    for code in [
        "m!(a: 1, return: 0)",
        "m!({ \"a\": { yield: 0 } })",
        "m!(sort: String = \"name\")",
        "m!({ \"a\" => x, \"b\": y })",
        "m!(a: x | y, b: z)",
        "m!(a: Vec<String>)",
    ] {
        let tree = tree(&format!("fn f() {{ {code}; }}"));
        let unread = tree.unread();
        assert!(
            matches!(
                unread[..],
                [Unread {
                    why: Why::Macro(_),
                    ..
                }]
            ),
            "{code}"
        );
    }
}

#[test]
fn deeply_nested_objects_do_not_stop_the_scan() {
    let code = format!(
        "fn f() {{ json!({}1{}) }}",
        "{\"a\":".repeat(20_000),
        "}".repeat(20_000)
    );
    assert!(!tree(&code).unread().is_empty());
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
            "error!(target: \"{no}\", \"{yes}\")",
            "Macro(Path error, Named target(\"{no}\"), \"{yes}\", Path yes)",
        ),
        (
            "info! { target: \"a\", \"{target}\" }",
            "Macro(Path info, Named target(\"a\"), \"{target}\", Path target)",
        ),
        (
            "println!(\"{:→w$} {:0n$}\", 1)",
            "Macro(Path println, \"{:→w$} {:0n$}\", 1, Path w, Path n)",
        ),
        (
            "assert_eq!(a, \"{no}\", \"{yes}\")",
            "Macro(Path assert_eq, Path a, \"{no}\", \"{yes}\", Path yes)",
        ),
        (
            "println!(r\"\\u{x}\")",
            "Macro(Path println, r\"\\u{x}\", Path x)",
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

    let code = "fn f() {\n json!({ \"é\": {\n \"ü\": id.unwrap() } })\n}";
    let tree = self::tree(code);
    assert_eq!(tree.unread(), []);
    let is_unwrap = |&id: &NodeId| tree.outline(id) == "MethodCall unwrap(Path id)";
    let call = tree.nodes().find(is_unwrap).unwrap();
    assert_eq!(tree.text(tree.node(call).span), "id.unwrap()");
}

#[test]
fn code_that_was_added_to_parse_a_macro_has_no_place() {
    let tree = tree("fn f() { matches!(x, Some(1)); g(y); matches!(x, None) } // é");
    let text = |id| tree.text(tree.node(id).span);
    let matches = tree
        .nodes()
        .filter(|&id| matches!(tree.kind(id), Kind::Match { .. }));
    let texts: Vec<_> = matches.map(text).collect();
    assert_eq!(texts, ["x, Some(1)", "x, None"]);
    let blocks = tree
        .nodes()
        .filter(|&id| matches!(tree.kind(id), Kind::Block { .. }));
    assert_eq!(blocks.count(), 1);
}

#[test]
fn an_input_of_a_macro_can_be_a_pattern() {
    for body in [
        "let $x = $a; $x.unwrap()",
        "match $a { A($x) => $x.unwrap(), $y => 1 }",
    ] {
        let tree = tree(&format!(
            "macro_rules! m {{ ($a:expr, $x:ident) => {{ {body} }}; }}"
        ));
        assert_eq!(tree.unread(), [], "{body}");
        let is_call = |id: &NodeId| matches!(tree.kind(*id), Kind::MethodCall { .. });
        let call = tree.nodes().find(is_call).unwrap();
        assert_eq!(tree.text(tree.node(call).span), "$x.unwrap()");
    }
}

#[test]
fn bodies_of_macro_rules_are_read() {
    let tree = tree("macro_rules! get { ($x:expr) => { $x.unwrap() }; () => { a.go() }; }");
    assert_eq!(tree.unread(), []);
    let outline = tree.outline(tree.root());
    assert!(outline.contains("MethodCall unwrap"), "{outline}");
    assert!(outline.contains("MethodCall go(Path a)"), "{outline}");
}

/// An input after the name of a type or macro is what is in its brackets.
#[test]
fn an_input_of_a_macro_can_have_the_brackets() {
    for (body, expected) in [
        ("log(Event $e)", "Call(Path log, New(NamedType Event))"),
        ("a::Event   $e", "New(NamedType a::Event)"),
        (
            "return Err(E::new($x).with(b::Event $e));",
            "New(NamedType b::Event)",
        ),
    ] {
        let tree = tree(&format!(
            "macro_rules! m {{ ($x:expr, $e:tt) => {{{{ {body} }}}} }}"
        ));
        assert_eq!(tree.unread(), [], "{body}");
        let outline = tree.outline(tree.root());
        assert!(outline.contains(expected), "{body}: {outline}");
    }
}

/// Each rule that cannot be read has a note of its own, because the others are still fine.
#[test]
fn a_rule_that_cannot_be_read_is_noted() {
    let tree =
        tree("macro_rules! m { (a) => { a() }; (b) => { b => => c }; ($f:ident) => { $f!() } }");
    let spans = tree.unread().iter().map(|unread| tree.text(unread.span));
    let spans: Vec<&str> = spans.collect();
    assert_eq!(spans, ["(b) => { b => => c }", "($f:ident) => { $f!() }"]);
}

#[test]
fn both_sides_of_cfg_if_are_read() {
    let branches = "if #[cfg(all(unix, a))] { a.go(); } else if #[cfg(b)] { b() } else { c() }";
    let inside = format!("fn f() {{ cfg_if! {{ {branches} }} g(); }}");
    let items = "cfg_if::cfg_if! {
        // Which system it is.
        if #[cfg(unix)] { mod a; pub fn é() { x.unwrap(); } } else { use b::c; fn é() {} }
    } fn g() {}";
    let empty = "cfg_if! { if #[cfg(a)] {} }";
    for (code, parts) in [
        (
            inside.as_str(),
            &[
                "If(",
                "MethodCall go(Path a)",
                "Call(Path b)",
                "Call(Path c)",
            ][..],
        ),
        (
            items,
            &[
                "Module a",
                "Function é",
                "MethodCall unwrap(Path x)",
                "Import b::c",
            ],
        ),
        (empty, &[]),
    ] {
        let tree = tree(code);
        assert_eq!(tree.unread(), [], "{code}");
        let outline = tree.outline(tree.root());
        for part in parts {
            assert!(outline.contains(part), "{part} is not in {outline}");
        }
    }
    let tree = tree(items);
    let is_condition = |id: &NodeId| matches!(tree.kind(*id), Kind::Attribute { .. });
    let condition = tree.nodes().find(is_condition).unwrap();
    assert_eq!(tree.text(tree.node(condition).span), "#[cfg(unix)]");
    let is_unwrap = |&id: &NodeId| tree.outline(id) == "MethodCall unwrap(Path x)";
    let call = tree.nodes().find(is_unwrap).unwrap();
    assert_eq!(tree.text(tree.node(call).span), "x.unwrap()");
    // Half of one is no reason to stop.
    for code in [
        "cfg_if! { if #[cfg(a)] { fn f( } }",
        "cfg_if! { else",
        "cfg_if!()",
        "cfg_if!{é}",
    ] {
        self::tree(code);
    }
}

#[test]
fn the_conditions_of_cfg_if_are_in_the_tree() {
    let fast = "if #[cfg(feature = \"é\")]";
    let both = "Attribute(Path cfg, Named feature(\"é\")), Attribute(Path cfg, Path unix)";
    for (code, expected) in [
        (
            format!("cfg_if! {{ {fast} {{ fn f() {{}} }} else if #[cfg(unix)] {{}} else {{}} }}"),
            format!("Macro(Path cfg_if, {both}, Block(Function f(Block)))"),
        ),
        (
            format!("fn f() {{ cfg_if! {{ {fast} {{ a() }} else if #[cfg(unix)] {{ b() }} }} }}"),
            format!("Macro(Path cfg_if, {both}, If("),
        ),
    ] {
        let tree = tree(&code);
        assert_eq!(tree.unread(), [], "{code}");
        let outline = tree.outline(tree.root());
        assert!(
            outline.contains(&expected),
            "{expected} is not in {outline}"
        );
    }
}

#[test]
fn a_macro_with_its_own_grammar_is_listed() {
    let tree = tree("fn f() { choose! { a = b.go() => { c.unwrap(); } } }");
    assert_eq!(tree.unread().len(), 1);
    let Why::Macro(name) = tree.unread()[0].why else {
        panic!("{:?}", tree.unread());
    };
    assert_eq!(tree.text(name), "choose");
    assert!(tree.outline(tree.root()).contains("MethodCall unwrap"));
}

/// The words around the blocks are no Rust.
#[test]
fn blocks_of_such_a_macro_are_read_by_themselves() {
    let see = |code: &str| {
        let tree = tree(&format!("fn f() {{ {code} }}"));
        assert_eq!(tree.unread().len(), 1, "{code}");
        let is_macro = |id: &NodeId| matches!(tree.kind(*id), Kind::Macro { .. });
        let node = tree.nodes().find(is_macro).unwrap();
        tree.outline(node)
    };
    let outline =
        see("run! { db: sqlite, mysql { all(a).get(b) } postgresql { let c = d; e(c) } }");
    for part in [
        "Block(MethodCall get(Call(Path all, Path a), Path b))",
        "Call(Path e, Path c)",
    ] {
        assert!(outline.contains(part), "{outline}");
    }
    assert!(!outline.contains("New"), "{outline}");
    // This one needs what is before it.
    let outline = see("run! { with a fn b(c: D) -> E { f(c) } }");
    let function = "NamedType E, Block(Call(Path f, Path c))";
    assert!(outline.contains(function), "{outline}");
    // After 1,000 blocks, the others are read together, and not all of that works.
    let outline = see(&format!("run! {{ {} }}", "a { b(); c() } ".repeat(3_000)));
    let found = outline.matches("Call(Path b)").count();
    assert!((1_000..3_000).contains(&found), "{found}");
}

/// The macro can use them as the types of fields. As values, `Vec<u8>` is no Rust. For a `&str`, only
/// the `str` is a type of its own.
#[test]
fn types_in_such_a_macro_are_read_by_themselves() {
    let types = |body: &str| {
        let tree = tree(&format!("/* é */ config! {{ {body} }}"));
        let is_macro = |id: &NodeId| matches!(tree.kind(*id), Kind::Macro { .. });
        let node = tree.nodes().find(is_macro).unwrap();
        let extra = tree.extra(node).iter();
        let types = extra.map(|&id| tree.text(tree.node(id).span).to_owned());
        types.collect::<Vec<_>>()
    };
    let nested = |levels: usize| {
        let (open, close) = ("{ a: ".repeat(levels), " }".repeat(levels));
        format!("{open} Vec<u8> {close}")
    };
    for (body, expected) in [
        (
            "Mail { hosts: Vec<(u8, String)>, port: u16 }",
            &["Vec<(u8, String)>"][..],
        ),
        (
            "Mail { name: &'static str = \"a\"; all: std::vec::Vec<Vec<u8>>, }",
            &["str", "std::vec::Vec<Vec<u8>>"],
        ),
        ("a: Box<dyn Fn(u8) -> u8>", &["Box<dyn Fn(u8) -> u8>"]),
        // These are no types.
        ("a: u8 = b < c", &[]),
        ("a => b { c: if d < e { f } }", &[]),
        ("a: Vec<u8 b> c: fn(", &[]),
        // Real macros have a few levels.
        (&nested(7), &["Vec<u8>"]),
        (&nested(8), &[]),
    ] {
        assert_eq!(types(body), expected, "{body}");
    }
    assert_eq!(types(&"a: Vec<u8>, ".repeat(1_500)).len(), 1_000);
}

#[test]
fn select_has_branches() {
    let see = |body: &str| {
        let tree = tree(&format!("fn f() {{ tokio::select! {{ {body} }} }}"));
        assert_eq!(tree.unread(), [], "{body}");
        let is_macro = |id: &NodeId| matches!(tree.kind(*id), Kind::Macro { .. });
        let node = tree.nodes().find(is_macro).unwrap();
        let Kind::Macro { args, .. } = tree.kind(node) else {
            unreachable!()
        };
        let outlines = args.iter().map(|&arg| tree.outline(arg));
        for id in tree.inside(node) {
            if let Kind::Path { segments, .. } = tree.kind(id) {
                let name = segments.last().map(|&name| tree.text(name));
                assert!(name.is_some_and(|name| body.contains(name) || name == "select"));
            }
        }
        outlines.collect::<Vec<_>>()
    };
    let normal = |code: &str| {
        let tree = tree(&format!("fn f() {{ {code} }}"));
        let is_it = |id: &NodeId| matches!(tree.kind(*id), Kind::If { .. } | Kind::Match { .. });
        let node = tree.nodes().find(is_it).unwrap();
        tree.outline(node)
    };
    // Between the branches there can be a comma or not.
    for body in [
        "a = b.go() => c.unwrap(), Some(d) = e => { g(d) }",
        "a = b.go() => c.unwrap(), Some(d) = e => { g(d) },",
        "biased; a = b.go() => c.unwrap(), /* é */ Some(d) = e => { g(d) }",
    ] {
        let found = see(body);
        assert_eq!(found.len(), 2, "{body}");
        assert_eq!(
            found[1],
            normal("if let Some(d) = e { { g(d) } }"),
            "{body}"
        );
    }
    assert_eq!(
        see("a = b(), if c => d, else => e")[0],
        normal("if let a = b() && c { d }")
    );
    assert_eq!(see("_ = a => b, else => c.unwrap()").len(), 2);
    assert_eq!(see("default(t) => b, complete => c").len(), 2);
    let found = see("recv(a) -> b => c(b), default => d");
    assert_eq!(found[0], normal("match (a) { b => c(b) }"));
    // Not broken, only something else.
    for code in [
        "a",
        "a =>",
        "=> b",
        "a = => b",
        "a b -> => c",
        "é = 1 => \"",
        "a -> b => c",
    ] {
        tree(&format!("fn f() {{ select! {{ {code} }} }}"));
    }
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
        "#[cfg(any(test, all(test, unix)))] fn f() { x }",
        "#[cfg(not(any(unix, not(test))))] fn f() { x }",
        "#[cfg_attr(all(), cfg(test))] fn f() { x }",
        "#[cfg(unix)] #[cfg(test)] fn f() { x }",
        "fn f() { #![cfg(test)] x }",
        "#![cfg(test)] fn f() { x }",
        "mod a { #![cfg(test)] fn f() { x } }",
        "#[test] #[case(x)] fn f() {}",
        "#[case(x)] #[test] fn f() {}",
        "#[rstest] fn f() { x }",
        "#[bench] fn f() { x }",
        "fn f() { match a { #[cfg(test)] 1 => x, _ => {} } }",
        "fn f() { A { #[cfg(test)] b: x } }",
        "use tokio::test as test; #[test] fn f() { x }",
        "use rstest::{fixture, rstest}; #[rstest] fn f() { x }",
        "mod test { #[test] fn f() { x } }",
        "#[cfg(test)] mod t { #[test] fn a() {} fn f() { x } }",
    ] {
        assert!(is_test(code), "{code}");
    }
    for code in [
        "fn f() { x }",
        "#[test] fn a() {} fn f() { x }",
        "#[test] fn a() {} fn f() { x } #[test] fn b() {}",
        "#[cfg(not(test))] fn f() { x }",
        "#[cfg(any(test, unix))] fn f() { x }",
        "#[cfg(feature = \"test\")] fn f() { x }",
        "#[cfg(test = \"on\")] fn f() { x }",
        "#[cfg(any(test, true))] fn f() { x }",
        "#[cfg(any())] fn f() { x }",
        "#[cfg(test, unix)] fn f() { x }",
        "#[cfg_attr(unix, cfg(test))] fn f() { x }",
        "#[cfg_attr(test, allow(a))] fn f() { x }",
        "macro_rules! m { ($test:ident) => { #[cfg($test)] fn f() { x } } }",
        "#[rustfmt::test] fn f() { x }",
        "use evil::attribute as test; #[test] fn f() { x }",
        "use evil::{test}; #[test] fn f() { x }",
        "use evil::rstest; #[rstest] fn f() { x }",
        "use evil as tokio; #[tokio::test] fn f() { x }",
        "extern crate evil as tokio; #[tokio::test] fn f() { x }",
        "mod tokio { pub use evil::test; } #[tokio::test] fn f() { x }",
        "drop! { #[cfg(test)] fn f() { x } }",
    ] {
        assert!(!is_test(code), "{code}");
    }
}

/// Compares the outlines of definitions. All of them can be fully read.
#[track_caller]
fn check_items(pairs: &[(&str, &str)]) {
    for (code, expected) in pairs {
        assert_eq!(item(code), *expected, "{code}");
    }
}

/// The grammar only knows one attribute in front of a parameter, and none in a closure.
#[test]
fn parameters_can_have_many_attributes() {
    let two = "Param(Attribute(Path a), Attribute(Path b, Path c), Binding x, NamedType u8)";
    check_items(&[
        (
            "fn f(#[a] #[b(c)] x: u8) {}",
            &format!("Function f({two}, Block)"),
        ),
        (
            "fn f(#[z] me: u8, #[a] /* why */ #[b(c)] x: u8) {}",
            &format!(
                "Function f(Param(Attribute(Path z), Binding me, NamedType u8), {two}, Block)"
            ),
        ),
        (
            "trait T { fn f(#[a] #[b] &self, #[c] x: u8); }",
            "Interface T(Function f(Param(Attribute(Path a), Attribute(Path b), Binding self), Param(Attribute(Path c), Binding x, NamedType u8)))",
        ),
        // The brackets in a text are no brackets.
        (
            "fn f(#[a = \"]\"] #[b(r#\"\"]\"#, ']', r#type)] (x, y): P) {}",
            "Function f(Param(Attribute(Path a, \"]\"), Attribute(Path b, r#\"\"]\"#, ']', Path type), Pattern(Binding x, Binding y), NamedType P), Block)",
        ),
        (
            "fn f(#[a(default @ 0)] #[b] x: u8) {}",
            "Function f(Param(Attribute(Path a, Path default), Attribute(Path b), Binding x, NamedType u8), Block)",
        ),
        (
            "type F = fn(#[a] #[b] u8);",
            "TypeAlias F(function_type(parameters(NamedType u8(Attribute(Path a), Attribute(Path b)))))",
        ),
    ]);
    check(&[(
        "|#[a] #[b] x, #[c] y: u8| x;",
        "Closure(Param(Attribute(Path a), Attribute(Path b), Binding x), Param(Attribute(Path c), Binding y, NamedType u8), Path x)",
    )]);
}

#[test]
fn fields_in_a_pattern_can_have_attributes() {
    check(&[
        (
            "let User { #[cfg(unix)] id, #[a] #[b] name: n, #[c] .. } = u;",
            "Let(Pattern(NamedType User, Named id(Attribute(Path cfg, Path unix), Binding id), Named name(Attribute(Path a), Attribute(Path b), Binding n), Pattern(Attribute(Path c))), Path u)",
        ),
        // Those in front of the whole pattern are about the arm.
        (
            "match x { #[a] User { #[b] ref id } => 1, #[c] _ => 2 }",
            "Match(Path x, Arm(Attribute(Path a), Pattern(NamedType User, Named id(Attribute(Path b), Binding id)), 1), Arm(Attribute(Path c), Pattern, 2))",
        ),
        // Here the grammar knows them.
        (
            "User { #[a] #[b] id: 1, #[c] name };",
            "New(NamedType User, Named id(Attribute(Path a), Attribute(Path b), 1), Named name(Attribute(Path c), Path name))",
        ),
    ]);
    check_items(&[(
        "fn f(User { #[a] id, .. }: User) {}",
        "Function f(Param(Pattern(NamedType User, Named id(Attribute(Path a), Binding id), Pattern), NamedType User), Block)",
    )]);
}

/// Other attributes in the same file are read by the grammar, and have to stay.
#[test]
fn unknown_attributes_change_no_others() {
    let around = "#[a] struct S { #[b] #[c] x: u8 } #[d] enum E { #[e] A(#[f] u8) } #![g]";
    let tree = tree(&format!("fn f(#[y] #[z] x: u8) {{}} {around}"));
    assert_eq!(tree.unread(), []);
    let all = tree.outline(tree.root());
    let expected = self::tree(around);
    let expected = expected.outline(expected.root());
    assert!(all.ends_with(&expected["File(".len()..]), "{all}");
}

/// What `#[cfg(..)]` says has to be known for these too.
#[test]
fn unknown_attributes_say_when_code_is_there() {
    let code = "fn f(#[a] #[cfg(unix)] x: u8, y: u8) { let U { #[cfg(test)] v, w } = u; }";
    let tree = tree(code);
    let is_built = |name: &str| {
        let is_it = |id: &NodeId| tree.outline(*id) == format!("Binding {name}");
        let node = tree.nodes().find(is_it).expect("every name is there");
        let ask = |option: &str, _: Option<&str>| (option == "unix").then_some(false);
        (tree.is_built(node, &ask), tree.is_test(node))
    };
    assert_eq!(is_built("x"), (Some(false), false));
    assert_eq!(is_built("y"), (Some(true), false));
    assert_eq!(is_built("v"), (None, true));
    assert_eq!(is_built("w"), (Some(true), false));
}

#[test]
fn a_trait_object_can_start_with_a_lifetime() {
    let object = "bounded_type(dyn(NamedType A), NamedType Send)";
    check_items(&[
        (
            "type T<'a> = Box<dyn 'a + A + Send>;",
            &format!("TypeAlias T(type_parameters(lifetime_parameter), NamedType Box({object}))"),
        ),
        (
            "fn f(x: &(dyn 'a + /* b */ 'static + A + Send));",
            &format!("Function f(Param(Binding x, {object}))"),
        ),
        (
            "type T = Box<dyn 'static + Fn(u8) -> u8>;",
            "TypeAlias T(NamedType Box(dyn(function_type(NamedType Fn, parameters(NamedType u8), NamedType u8))))",
        ),
        (
            "fn f(x: Box<dyn A + 'a>);",
            "Function f(Param(Binding x, NamedType Box(bounded_type(dyn(NamedType A)))))",
        ),
    ]);
}

#[test]
fn names_that_mean_something_else_can_be_bound() {
    check(&[(
        "match n { default @ 0 => default, bool @ 1 => bool, n @ 3 => n }",
        "Match(Path n, Arm(Binding default(0), Path default), Arm(Binding bool(1), Path bool), Arm(Binding n(3), Path n))",
    )]);
}

#[test]
fn a_type_can_have_the_signs_of_a_value() {
    let arc = "Binding y, Cast(Path x, NamedType Arc(NamedType Log))";
    let code = |text: &str| format!("let y = x as {text};");
    for text in [
        "Arc::<Log>",
        "Arc :: <Log>",
        "&Arc::<Log>",
        "&mut Arc::<Log>",
    ] {
        check(&[(&code(text), &format!("Let({arc})"))]);
    }
    check(&[
        (
            "let y = x as std::Arc::<Log>;",
            "Let(Binding y, Cast(Path x, NamedType std::Arc(NamedType Log)))",
        ),
        (
            "let mut y: Vec::<Log> = z;",
            "Let(Binding y, NamedType Vec(NamedType Log), Path z)",
        ),
        // A value next to it stays as it is.
        (
            "f(x as Arc::<Log>, Vec::<u8>::new());",
            "Call(Path f, Cast(Path x, NamedType Arc(NamedType Log)), Call(Path Vec::new(NamedType u8)))",
        ),
    ]);
}

#[test]
fn a_function_can_have_the_name_of_a_type() {
    check(&[
        (
            "char::<_, E>('+')(x);",
            "Call(Call(Path char(NamedType _, NamedType E), '+'), Path x)",
        ),
        (
            "alt((char::<_, E>('+'), char('-')));",
            "Call(Path alt, List(Call(Path char(NamedType _, NamedType E), '+'), Call(Path char, '-')))",
        ),
    ]);
}

/// Looking for attributes must not read the rest of the file for each one.
#[test]
fn a_macro_can_have_the_name_of_a_type() {
    check(&[
        ("str![\"a\"];", "Macro(Path str, \"a\")"),
        (
            "check(str![\"a\"], x.y());",
            "Call(Path check, Macro(Path str, \"a\"), MethodCall y(Path x))",
        ),
        (
            "let a = char ! ('b');",
            "Let(Binding a, Macro(Path char, 'b'))",
        ),
        (
            "u8!(1) + i128![2];",
            "Binary(Macro(Path u8, 1), Macro(Path i128, 2))",
        ),
        (
            "vec![str![a], bool!{b}];",
            "Macro(Path vec, Macro(Path str, Path a), Macro(Path bool, Path b))",
        ),
        ("my::str![a];", "Macro(Path my::str, Path a)"),
        (
            "print(str![[r#\"a\"#]]);",
            "Call(Path print, Macro(Path str, List(r#\"a\"#)))",
        ),
        // Not every sign after such a name is one of a macro.
        (
            "x as u8 != y;",
            "Binary(Cast(Path x, NamedType u8), Path y)",
        ),
        ("str::from(a);", "Call(Path str::from, Path a)"),
    ]);
}

#[test]
fn unknown_attributes_are_found_fast() {
    for code in [
        "#[".repeat(30_000),
        "#[a(r#\"".repeat(20_000),
        format!("fn f({}x: u8) {{}}", "#[a] ".repeat(10_000)),
        format!("fn f({}) {{}}", "#[a] #[b] x: u8, ".repeat(5_000)),
        format!("fn f(x: Box<dyn {} A>) {{}}", "'a + ".repeat(30_000)),
        format!("struct S {{ {} }} +", "#[a] x: u8, ".repeat(10_000)),
        format!("fn f() {{ {}x }} +", "x as Arc::<A> as ".repeat(10_000)),
        format!("fn f() {{ a::{}::<A> }} +", "b::".repeat(100_000)),
        format!("fn f() {{ x as {}Arc::<A> }} +", "&".repeat(100_000)),
    ] {
        let start = crate::thread_time();
        tree(&code);
        let time = crate::thread_time() - start;
        assert!(time.as_secs() < 5, "{time:?} for {}", &code[..20]);
    }
}

/// The arrow is no minus and no "greater than".
#[test]
fn arrows_in_macros_are_between_two_values() {
    check(&[
        (
            "map! { \"a\" => x.go(), 'b' => y, };",
            "Macro(Path map, \"a\", MethodCall go(Path x), 'b', Path y)",
        ),
        (
            "m!(\"text\", K::A => 1, x.name() => 2, NAME => |a| a > b);",
            "Macro(Path m, \"text\", Path K::A, 1, MethodCall name(Path x), 2, Path NAME, Closure(Param(Binding a), Binary(Path a, Path b)))",
        ),
        (
            "m!(a > b, c - d);",
            "Macro(Path m, Binary(Path a, Path b), Binary(Path c, Path d))",
        ),
        (
            "m!(|a| -> u8 { a });",
            "Macro(Path m, Closure(Param(Binding a), NamedType u8, Block(Path a)))",
        ),
    ]);
    // Only the macro knows if these are values, or names for something new.
    for (code, expected) in [
        ("row => row.len()", "Path row, MethodCall len(Path row)"),
        ("Some(x) => x", "Call(Path Some, Path x), Path x"),
        ("x if x.a => x", "Binary"),
        ("id -> Integer", "Path id, Path Integer"),
    ] {
        let tree = tree(&format!("fn f() {{ m!({code}); }}"));
        assert_eq!(tree.unread().len(), 1, "{code}");
        let all = tree.outline(tree.root());
        let is_right = match expected {
            "Binary" => !all.contains("Binary"),
            _ => all.contains(&format!("(Path m, {expected})")),
        };
        assert!(is_right, "{all}");
    }
}

/// A setting looks the same at each level.
#[test]
fn settings_in_attributes_are_no_assignments() {
    check_items(&[
        (
            "#[cfg(any(target_os = \"a\", not(b = \"c\")))] fn f();",
            "Function f(Attribute(Path cfg, Call(Path any, Named target_os(\"a\"), Call(Path not, Named b(\"c\")))))",
        ),
        (
            "#[case({ n = 1; n })] fn f();",
            "Function f(Attribute(Path case, Block(Assign(Path n, 1), Path n)))",
        ),
    ]);
    check(&[
        (
            "cfg!(all(a = \"b\"));",
            "Macro(Path cfg, Call(Path all, Named a(\"b\")))",
        ),
        ("go(a = b);", "Call(Path go, Assign(Path a, Path b))"),
    ]);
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
        "let a: ".to_owned() + &"V<".repeat(50_000) + "u8" + &">".repeat(50_000) + ";",
        "x::<y>::".repeat(50_000) + "z",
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

/// Each `&&` is a level of the tree, so a few long ones in each other can be very deep.
#[test]
fn long_let_chains_in_each_other_are_not_too_deep() {
    let chain = |first: &str| format!("if let a = {first}{} {{}}", " && let b = c".repeat(90));
    let depth = |code: &str| {
        let tree = tree(&format!("fn f() {{ {code} }}"));
        let depths = tree.nodes().map(|node| tree.around(node).count());
        let is_chain = tree.outline(tree.root()).contains("LetCondition");
        (depths.max().unwrap(), is_chain)
    };
    let (one, is_chain) = depth(&chain("c"));
    assert!((90..MAX_DEPTH).contains(&one) && is_chain, "{one}");
    let all = (0..40).fold("c".to_owned(), |inner, _| chain(&format!("({inner})")));
    let (all, is_chain) = depth(&all);
    assert!((one..MAX_DEPTH + 20).contains(&all) && is_chain, "{all}");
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

#[test]
fn long_imports_are_cut_off() {
    let nested = format!("use {}a{};", "{".repeat(100_000), "}".repeat(100_000));
    let long = format!("use {}{{{}}};", "a::".repeat(20_000), "b,".repeat(20_000));
    for code in [nested, long] {
        assert!(!tree(&code).unread().is_empty());
    }
}

#[test]
fn a_path_can_start_with_two_colons() {
    check(&[
        ("::a::b()", "Call(Path ::a::b)"),
        (
            "<(Option<u8>)>::unwrap",
            "Path Option::unwrap(NamedType u8)",
        ),
    ]);
    for code in ["use ::a::b;", "use ::a::{b};", "use ::{a::b};"] {
        assert_eq!(item(code), "Import ::a::b", "{code}");
    }
}

#[test]
fn broken_macros_do_not_stop_the_scan() {
    for code in ["fn f() { m!(é }", "#[a(é]", "m!(é", "#!\u{2003}['"] {
        let tree = tree(code);
        assert!(!tree.unread().is_empty(), "{code}");
        for id in tree.nodes() {
            tree.signature(tree.node(id).span);
        }
    }
}

#[test]
fn code_in_files_that_are_not_scanned_is_listed() {
    for code in [
        "include!(\"a.txt\");",
        "std::include!(\"a.txt\");",
        "include!(concat!(\"a\", \".rs\"));",
        "#[path = \"a.txt\"] mod a;",
        "#[cfg_attr(unix, path = \"a.txt\")] mod a;",
    ] {
        let whys: Vec<_> = tree(code)
            .unread()
            .iter()
            .map(|unread| unread.why)
            .collect();
        assert_eq!(whys, [Why::OtherFile], "{code}");
    }
    for code in [
        "include!(\"a.rs\");",
        "#[path = \"a.rs\"] mod a;",
        "#[path = \"a\"] /* a */ #[cfg(x)] mod a {}",
    ] {
        assert_eq!(tree(code).unread(), [], "{code}");
    }
}

#[test]
fn every_name_we_rename_is_in_the_grammar() {
    for (name, _) in crate::translate::OWN_NAMES {
        assert_ne!(
            crate::parser::RUST.id_for_node_kind(name, true),
            0,
            "{name}"
        );
    }
}

#[test]
fn words_before_a_definition_are_kept() {
    let tree =
        tree("pub async fn a() {} pub(crate) unsafe fn b() {} // é\nfn c<T, const N: u8>() {}");
    let functions = tree
        .nodes()
        .filter(|&id| matches!(tree.kind(id), Kind::Function { .. }));
    let [a, b, c] = functions.collect::<Vec<_>>()[..] else {
        panic!("there are three");
    };
    assert!(tree.marks(a).public && tree.marks(a).asynchronous);
    assert!(!tree.marks(b).public && tree.marks(b).not_safe);
    let generics = tree.generics(c).iter().map(|&name| tree.text(name));
    assert_eq!(generics.collect::<Vec<_>>(), ["T", "N"]);
    assert_eq!(tree.comments().len(), 1);
}

#[test]
fn what_can_change_is_marked() {
    let mutable = |code: &str| {
        let tree = tree(code);
        let nodes = tree.nodes().filter_map(|id| match *tree.kind(id) {
            Kind::Param { mutable, .. } | Kind::Binding { mutable, .. } => Some(mutable),
            _ => None,
        });
        nodes.collect::<Vec<_>>()
    };
    assert_eq!(mutable("fn f(a: &mut A) {}"), [true, false]);
    assert_eq!(mutable("fn f(mut a: A) {}"), [false, true]);
    assert_eq!(mutable("fn f(&mut self) {}"), [true, false]);
    assert_eq!(mutable("fn f(mut self) {}"), [false, true]);
    assert_eq!(
        mutable("fn f() { let mut a = 1; let b = 1; }"),
        [true, false]
    );
}

#[test]
fn code_as_deep_as_real_code_is_read() {
    let code = format!("fn f() {{ {}x{}; }}", "(".repeat(130), ")".repeat(130));
    assert_eq!(tree(&code).unread(), []);
}

#[test]
fn a_change_far_into_the_code_changes_the_signature() {
    let signature = |last: &str| {
        let tree = tree(&format!("const A: &[u8] = &[{}{last}];", "1, ".repeat(500)));
        tree.signature(tree.node(tree.root()).span)
    };
    assert_ne!(signature("2"), signature("3"));
}

#[test]
fn text_and_names_have_different_signatures() {
    let signature = |code: &str| {
        let tree = tree(code);
        tree.signature(tree.node(tree.root()).span)
    };
    assert_ne!(
        signature("const A: &str = r\"a\";"),
        signature("const A: &str = a;")
    );
    assert_eq!(
        signature("fn f(a: Vec<u8,>,) {}"),
        signature("fn f(a: Vec<u8>) {}")
    );
}

#[test]
fn a_repeated_part_of_a_macro_is_read() {
    for body in [
        "$( log($a); )*",
        "$( log($a) );*",
        "[$( $a ),+]",
        "vec![$($a),* $(, $b)?]",
        "x$( .field(stringify!($name), $a) )*",
        "$( let $name = $a; )* run($($name),*)",
        "$( $($a)* ; )+",
    ] {
        let tree = tree(&format!("macro_rules! m {{ (x) => {{ {body} }} }}"));
        assert_eq!(tree.unread(), [], "{body}");
        let is_input = |id| tree.text(tree.node(id).span) == "$a";
        assert!(tree.nodes().any(is_input), "{body}");
    }
}

/// Nobody can see here what it calls, so somebody has to look.
#[test]
fn a_macro_that_calls_its_input_is_not_fully_read() {
    for (is_read, body) in [
        (true, "run($a)"),
        (true, "$crate::run($a)"),
        (true, "$a.run()"),
        (false, "$run($a)"),
        (false, "db.$run($a)"),
        (false, "sqlx::$run($a)"),
        (false, "$db::run($a)"),
        (false, "$run!($a)"),
        (false, "impl $tr for A { fn f() {} }"),
    ] {
        let tree = tree(&format!("macro_rules! m {{ (x) => {{ {body} }} }}"));
        assert_eq!(tree.unread().is_empty(), is_read, "{body}");
    }
}
