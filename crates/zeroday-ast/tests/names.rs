//! Checks what names refer to. The code comes from the Rust reader.

use zeroday_ast::{FileId, Kind, Meaning, NodeId, Place, Project, Type};

fn project(files: &[(&str, &str)]) -> Project {
    let read = |(path, code): &(&str, &str)| {
        let tree = zeroday_rust::read((*code).to_owned());
        assert_eq!(tree.unread(), [], "{path}");
        ((*path).to_owned(), tree)
    };
    Project::new(files.iter().map(read).collect(), Vec::new())
}

fn first(project: &Project) -> FileId {
    project.files().next().unwrap().0
}

/// The callee of every call in the first file, as a full name.
fn called(files: &[(&str, &str)]) -> Vec<String> {
    let project = project(files);
    let file = project.file(first(&project));
    let calls = file.tree.nodes().filter_map(|id| match file.tree.kind(id) {
        Kind::Call { callee, .. } => Some(match file.names.meaning(*callee) {
            Some(Meaning::Global(names)) => names.join(" or "),
            Some(Meaning::Variable(_)) => "a variable".to_owned(),
            None => "unknown".to_owned(),
        }),
        _ => None,
    });
    calls.collect()
}

fn called_in(code: &str) -> Vec<String> {
    called(&[("src/lib.rs", code)])
}

#[test]
fn imports_give_the_full_name() {
    for (code, expected) in [
        ("use sqlx::query as run; fn f() { run(1); }", "sqlx::query"),
        ("fn f() { use sqlx::query; query(1); }", "sqlx::query"),
        (
            "use sqlx as s; use s::query; fn f() { query(1); }",
            "sqlx::query",
        ),
        (
            "use sqlx::{self as s}; fn f() { s::query(1); }",
            "sqlx::query",
        ),
        (
            "fn f() { stripe::Charge::create(1); }",
            "stripe::Charge::create",
        ),
        ("fn f() { g(); } fn g() {}", "crate::g"),
        ("mod a { fn f() { super::g(); } }", "crate::g"),
        (
            "mod a { mod b { fn f() { super::super::g(); } } }",
            "crate::g",
        ),
        (
            "mod a { fn f() { self::g(); g(); } fn g() {} }",
            "crate::a::g",
        ),
        ("mod a { use x::g; } fn f() { g(); }", "g"),
        ("struct S; impl S { fn f() { Self::g(); } }", "crate::S::g"),
        (
            "extern crate sqlx as s; fn f() { s::query(1); }",
            "sqlx::query",
        ),
    ] {
        assert_eq!(called_in(code)[0], expected, "{code}");
    }
}

#[test]
fn a_star_import_adds_a_possible_name() {
    let names = called_in("use sqlx::*; fn f() { query(1); }");
    assert_eq!(names, ["query or sqlx::query"]);
}

#[test]
fn a_star_import_of_our_own_module_is_exact() {
    let user = "use crate::a::*; fn f() { g(); h(); }";
    let names = called(&[("src/b.rs", user), ("src/a.rs", "pub fn g() {}")]);
    assert_eq!(names, ["g or crate::a::g", "h"]);
}

#[test]
fn a_name_that_is_passed_on_is_followed() {
    let user = "use crate::db::{run, all}; fn f() { run(1); all(1); }";
    let db = "mod inner; pub use sqlx::query as run; pub use inner::*;";
    let inner = "pub use sqlx::fetch as all;";
    let names = called(&[
        ("src/a.rs", user),
        ("src/db/mod.rs", db),
        ("src/db/inner.rs", inner),
    ]);
    assert_eq!(names, ["sqlx::query", "sqlx::fetch"]);
}

#[test]
fn modules_that_import_each_other_do_not_hang() {
    let names = called(&[
        ("src/a.rs", "pub use crate::b::*; fn f() { crate::b::g(); }"),
        ("src/b.rs", "pub use crate::a::*; pub use crate::a::g;"),
    ]);
    assert_eq!(names, ["crate::b::g"]);
}

/// For each use of `x`, which one it is, counting from 0.
fn uses_of_x(code: &str) -> Vec<Option<usize>> {
    let project = project(&[("src/lib.rs", code)]);
    let file = project.file(first(&project));
    let mut created = Vec::new();
    let mut uses = Vec::new();
    for id in file.tree.nodes() {
        let is_x = |id| {
            let name = file.tree.kind(id).name();
            name.is_some_and(|name| file.tree.text(name) == "x")
        };
        match file.tree.kind(id) {
            Kind::Binding { .. } if is_x(id) => {
                let variable = file.names.variable(id).unwrap();
                if !created.contains(&variable) {
                    created.push(variable);
                }
            }
            Kind::Path { .. } if is_x(id) => uses.push(file.names.variable(id)),
            _ => {}
        }
    }
    let number = |variable| created.iter().position(|&other| other == variable);
    uses.into_iter().map(|u| u.and_then(number)).collect()
}

#[test]
fn a_name_means_the_nearest_variable_above() {
    for (code, expected) in [
        ("let x = 1; let x = 2; x", &[Some(1)][..]),
        ("let x = x.trim(); x", &[None, Some(0)]),
        ("let x = 1; { let x = 2; x } x", &[Some(1), Some(0)]),
        ("let x = 1; |x| x", &[Some(1)]),
        ("let x = 1; || x", &[Some(0)]),
        ("let x = 1; fn g() { x }", &[None]),
        (
            "if let Some(x) = y && x { x } else { x }",
            &[Some(0), Some(0), None],
        ),
        ("while let Some(x) = y { x } x", &[Some(0), None]),
        ("for x in x { x }", &[None, Some(0)]),
        (
            "match y { A(x) | B(x) if x => x, C => x }",
            &[Some(0), Some(0), None],
        ),
        ("let Some(x) = y else { x };", &[None]),
        ("let S { x, .. } = y; x", &[Some(0)]),
        ("let x = 1; format!(\"{x}\")", &[Some(0)]),
    ] {
        let uses = uses_of_x(&format!("fn f() {{ {code} }}"));
        assert_eq!(uses, expected, "{code}");
    }
    assert_eq!(uses_of_x("fn f(x: u8) { x }"), [Some(0)]);
}

#[test]
fn a_macro_is_not_a_variable() {
    let project = project(&[("src/lib.rs", "fn f(x: u8) { x!(1); }")]);
    let file = project.file(first(&project));
    let is_macro = |id: &NodeId| matches!(file.tree.kind(*id), Kind::Macro { .. });
    let id = file.tree.nodes().find(is_macro).unwrap();
    let Kind::Macro { path, .. } = file.tree.kind(id) else {
        unreachable!()
    };
    assert_eq!(file.names.globals(*path), ["x"]);
}

/// The circles of calls, as the names of the functions the calls are in.
fn loops(files: &[(&str, &str)]) -> Vec<Vec<String>> {
    let project = project(files);
    let circles = project.calls().loops().into_iter();
    circles
        .map(|circle| circle.iter().map(|&call| caller(&project, call)).collect())
        .collect()
}

fn caller(project: &Project, call: Place) -> String {
    let file = project.file(call.file);
    let is_function = |id: &NodeId| matches!(file.tree.kind(*id), Kind::Function { .. });
    let function = file.tree.around(call.node).find(is_function).unwrap();
    let name = file.tree.kind(function).name().unwrap();
    file.tree.text(name).to_owned()
}

#[test]
fn circles_of_calls_are_found() {
    assert_eq!(loops(&[("a.rs", "fn f() { f(); }")]), [["f"]]);
    let across_files = [
        ("src/a.rs", "pub fn visit() { crate::b::check(); }"),
        (
            "src/b.rs",
            "use crate::a::visit; pub fn check() { helper(); visit(); } fn helper() {}",
        ),
    ];
    assert_eq!(loops(&across_files), [["visit", "check"]]);
    let two_circles = "fn a() { b(); } fn b() { a(); } fn c() { d(); } fn d() { d(); }";
    assert_eq!(loops(&[("a.rs", two_circles)]), [vec!["a", "b"], vec!["d"]]);
    let method = "impl S { fn a(&self) { self.b(); } fn b(&self) { Self::a(self); } }";
    assert_eq!(loops(&[("a.rs", method)]), [["a", "b"]]);
}

#[test]
fn calls_that_only_look_like_circles_are_not_followed() {
    for code in [
        "impl Clone for S { fn clone(&self) -> S { S(self.0.clone()) } }",
        "fn f() { let f = 1; f(); }",
        "fn f() { other::f(); }",
        "impl From<A> for S { fn from(a: A) -> S { S::from(a.b) } } impl From<B> for S { fn from(b: B) -> S { S } }",
        "fn f() { fn g() { f(); } }",
    ] {
        assert_eq!(
            loops(&[("a.rs", code)]),
            Vec::<Vec<String>>::new(),
            "{code}"
        );
    }
}

#[test]
fn a_very_long_chain_of_calls_works() {
    let mut code = String::new();
    for index in 0..20_000 {
        code += &format!("fn f{index}() {{ f{}(); }}\n", (index + 1) % 20_000);
    }
    let circles = loops(&[("a.rs", &code)]);
    assert_eq!(circles.len(), 1);
    assert_eq!(circles[0].len(), 20_000);
}

#[test]
fn wanted_names_match_whole_parts() {
    let project = project(&[("src/lib.rs", "")]);
    assert!(project.name_ends_with("sqlx::query", "sqlx::query"));
    assert!(project.name_ends_with("sqlx::query", "query"));
    assert!(!project.name_ends_with("sqlx::my_query", "query"));
    assert!(project.name_ends_with("crate::db::run", "crate::db::run"));
    assert!(!project.name_ends_with("other::db::run", "crate::db::run"));

    assert!(project.name_starts_with("stripe::Charge", "stripe"));
    assert!(project.name_starts_with("stripe", "stripe"));
    assert!(!project.name_starts_with("striped::Charge", "stripe"));
    assert!(project.name_starts_with("crate::db::run", "crate::db"));
    assert!(!project.name_starts_with("other::db::run", "crate::db"));
}

#[test]
fn a_file_of_a_test_module_is_test_code() {
    let project = project(&[
        ("src/lib.rs", "#[cfg(test)] mod helpers; mod real;"),
        ("src/helpers.rs", ""),
        ("src/helpers/deep.rs", ""),
        ("src/real.rs", ""),
        ("tests/web.rs", ""),
    ]);
    let tests: Vec<bool> = project
        .files()
        .map(|(_, file)| file.is_test(file.tree.root()))
        .collect();
    assert_eq!(tests, [false, true, true, false, true]);
}

#[test]
fn written_types_are_found() {
    let types = "
        struct User { id: i64, name: Option<String>, tag: Tag }
        struct Tag(u8);
        type Id = i64;
        fn load() -> User { todo!() }
        impl User { fn get(&self) -> Tag { todo!() } }
    ";
    for (code, expected) in [
        ("fn f(id: &i64) { id; }", "i64"),
        ("fn f(Path(id): Path<i64>) { id; }", "i64"),
        ("fn f(id: Id) { id; }", "i64"),
        ("fn f(u: User) { u.id; }", "i64"),
        ("fn f(u: &User) { u.tag.0; }", "u8"),
        ("fn f(User { id, .. }: User) { id; }", "i64"),
        ("fn f(User { id: n, .. }: User) { n; }", "i64"),
        ("fn f(u: User) { if let Some(n) = u.name { n; } }", "String"),
        ("fn f(u: User) { let Tag(n) = u.tag; n; }", "u8"),
        ("fn f() { let u = load(); u.id; }", "i64"),
        ("fn f() { let u = User { id: 1 }; u.id; }", "i64"),
        ("fn f(t: X) { t.parse::<i64>()?; }", "i64"),
        (
            "fn f(t: X) { let n = t.parse::<i64>().unwrap(); n; }",
            "i64",
        ),
        ("fn f(t: X) { t as u64; }", "u64"),
        ("fn f() { let t = \"a\"; t; }", "str"),
        ("impl User { fn f(&self) { self.id; } }", "i64"),
        ("impl User { fn f(&self) { self.get().0; } }", "u8"),
        // The compiler knows these, but nobody wrote them down.
        ("fn f(db: Db) { db.first(); }", "unknown"),
        ("fn f(u: X) { let (a, b) = u; a; }", "unknown"),
        ("fn f() { let x = x; x; }", "unknown"),
        ("fn f() { 1; }", "unknown"),
        ("use a::*; fn f(x: Y) { x; }", "unknown"),
    ] {
        let project = project(&[("src/lib.rs", &format!("{types}{code}"))]);
        assert_eq!(last_value(&project), expected, "{code}");
    }
}

/// The type of the last statement in the first file.
fn last_value(project: &Project) -> String {
    let (id, file) = project.files().next().unwrap();
    let mut last = None;
    for node in file.tree.nodes() {
        if let Kind::Block { body, .. } = file.tree.kind(node) {
            last = body.last().copied().or(last);
        }
    }
    let place = Place {
        file: id,
        node: last.unwrap(),
    };
    let name = |ty: Type| ty.name;
    project.type_of(place).map_or("unknown".to_owned(), name)
}
