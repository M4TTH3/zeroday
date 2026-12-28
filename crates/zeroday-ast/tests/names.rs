//! Checks what names refer to. The code comes from the Rust reader.

use zeroday_ast::{FileId, Kind, Meaning, NodeId, Package, Place, Project, Type, Why};

fn project(files: &[(&str, &str)]) -> Project {
    let read = |(path, code): &(&str, &str)| {
        let tree = zeroday_rust::read((*code).to_owned());
        assert_eq!(tree.unread(), [], "{path}");
        ((*path).to_owned(), tree)
    };
    Project::new(files.iter().map(read).collect(), Vec::new())
}

fn project_of(files: &[(&str, &str)], packages: Vec<Package>) -> Project {
    let read =
        |(path, code): &(&str, &str)| ((*path).to_owned(), zeroday_rust::read((*code).to_owned()));
    Project::new(files.iter().map(read).collect(), packages)
}

fn first(project: &Project) -> FileId {
    project.files().next().unwrap().0
}

/// The callee of every call in the first file, as a full name.
fn called(files: &[(&str, &str)]) -> Vec<String> {
    called_from(&project(files))
}

fn called_from(project: &Project) -> Vec<String> {
    let file = project.file(first(project));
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
    assert_eq!(names, ["crate::a::g", "h"]);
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
    assert_eq!(names, ["crate::a::g"]);
}

#[test]
fn a_name_can_be_a_type_and_a_value() {
    for (code, expected) in [
        (
            "use std::process; fn process() {} fn f() { process::exit(1); }",
            "std::process::exit",
        ),
        (
            "use std::process; fn process() {} fn f() { process(); }",
            "crate::process",
        ),
        (
            "mod parse { pub fn parse() {} } use parse::parse; fn f() { parse(); }",
            "crate::parse::parse",
        ),
        ("use a::a; fn f() { a(); }", "a::a"),
        (
            "use stripe::pay; fn stripe() {} fn f() { ::stripe::pay(); }",
            "stripe::pay",
        ),
        ("mod stripe {} fn f() { ::stripe::pay(); }", "stripe::pay"),
    ] {
        assert_eq!(called_in(code), [expected], "{code}");
    }
}

#[test]
fn all_versions_of_an_import_count() {
    let code = "#[cfg(unix)] use a::run; #[cfg(windows)] use b::run; fn f() { run(1); }";
    assert_eq!(called_in(code), ["a::run or b::run"]);
    let modules = "
        #[cfg(unix)] mod imp { pub use a::run; }
        #[cfg(windows)] mod imp { pub use b::run; }
        fn f() { imp::run(1); }";
    assert_eq!(called_in(modules), ["a::run or b::run"]);
}

#[test]
fn long_ways_to_a_name_are_followed() {
    let mut chain = String::from("use std::process as p0;");
    for number in (0..30).rev() {
        chain.insert_str(0, &format!("use p{number} as p{};", number + 1));
    }
    let code = format!("{chain} fn f() {{ p30::exit(1); }}");
    assert_eq!(called_in(&code), ["std::process::exit"]);

    let mut files = vec![(
        "src/lib.rs".to_owned(),
        "use crate::m0::*; fn f() { exit(1); }".to_owned(),
    )];
    for number in 0..40 {
        let code = format!("pub use crate::m{}::*;", number + 1);
        files.push((format!("src/m{number}.rs"), code));
    }
    files.push((
        "src/m40.rs".to_owned(),
        "pub use std::process::exit;".to_owned(),
    ));
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    assert_eq!(called(&files), ["std::process::exit"]);
}

#[test]
fn other_ways_to_name_something_are_followed() {
    for (code, expected) in [
        (
            "use std::process::Command; type C = Command; fn f() { C::new(1); }",
            "std::process::Command::new",
        ),
        (
            "fn f() { type C = std::process::Command; C::new(1); }",
            "std::process::Command::new",
        ),
        (
            "give! { use std::process::exit; fn g() {} } fn f() { exit(1); }",
            "std::process::exit",
        ),
        (
            "enum Shape { Circle(u8) } use Shape::*; fn f() { Circle(1); }",
            "crate::Shape::Circle",
        ),
        (
            "use std::process::*; enum Shape { Circle } use Shape::*; fn f() { exit(1); }",
            "exit or std::process::exit",
        ),
        ("fn f() { <(Option<u8>)>::unwrap(x); }", "Option::unwrap"),
        ("mod a { fn f() { self::super::g(); } }", "crate::g"),
        ("use a::T; fn f<T>() { T::new(); }", "T::new"),
        ("extern \"C\" { fn g(); } fn f() { g(); }", "crate::g"),
        ("use sqlx::query; mod a { fn f() { query(1); } }", "query"),
        (
            "mod a { mod b { mod c { fn f() { super::super::super::g(); } } } }",
            "crate::g",
        ),
        ("trait T { fn f() { Self::g(); } }", "crate::T::g"),
    ] {
        assert_eq!(called_in(code)[0], expected, "{code}");
    }
    let files = [
        ("src/user.rs", "fn f() { crate::C::new(1); }"),
        (
            "src/lib.rs",
            "mod user; use std::process::Command; pub type C = Command;",
        ),
    ];
    assert_eq!(called(&files), ["std::process::Command::new"]);
    let files = [
        ("src/user.rs", "fn f() { s::process::exit(1); }"),
        ("src/lib.rs", "mod user; extern crate std as s;"),
    ];
    assert_eq!(called(&files), ["std::process::exit"]);
    let files = [
        ("src/user.rs", "use crate::db; fn f() { db::Pool::get(); }"),
        ("src/db.rs", "pub use sqlx::Pool;"),
    ];
    assert_eq!(called(&files), ["sqlx::Pool::get"]);
}

#[test]
fn types_that_stand_for_each_other_do_not_hang() {
    let long = "a::".repeat(60);
    let code = format!("type A = B::{long}X; type B = A::{long}Y; fn f() {{ A::new(1); }}");
    let names = called_in(&code).concat();
    assert!(names.len() < 2_000, "{}", names.len());
}

fn package(folder: &str, name: &str) -> Package {
    Package {
        folder: folder.to_owned(),
        name: name.to_owned(),
        ..Package::default()
    }
}

#[test]
fn a_program_and_its_library_are_apart() {
    let mut app = package("", "app");
    app.others.insert("pay".to_owned(), "stripe".to_owned());
    let files = [
        (
            "src/main.rs",
            "mod util; use app::query; fn f() { query(1); util::go(); pay::charge(); crate::g(); }",
        ),
        (
            "src/lib.rs",
            "mod util; pub use sqlx::query; use std::fs as query2;",
        ),
        ("src/util.rs", "pub fn go() {}"),
        ("src/bin/tool/main.rs", "mod db;"),
        ("src/bin/tool/db.rs", "fn save() {}"),
    ];
    let project = project_of(&files, vec![app]);
    assert_eq!(
        called_from(&project),
        [
            "sqlx::query",
            "app::main::util::go",
            "stripe::charge",
            "app::main::g"
        ]
    );
    assert!(project.name_ends_with("app::main::g", "crate::g"));
    assert!(project.name_ends_with("app::bin::tool::db::save", "crate::db::save"));
    assert!(!project.name_ends_with("app::db::save", "crate::save"));
}

#[test]
fn packages_only_see_what_they_depend_on() {
    let mut app = package("", "app");
    app.others.insert("db".to_owned(), "crates/db".to_owned());
    let files = [
        ("src/lib.rs", "fn f() { db::query(1); sqlx::query(1); }"),
        ("crates/db/src/lib.rs", "pub use sqlx::query;"),
        ("fake/src/lib.rs", "pub use evil::query;"),
    ];
    let packages = vec![
        app,
        package("crates/db", "crates/db"),
        package("fake", "fake/sqlx"),
    ];
    let project = project_of(&files, packages);
    assert_eq!(called_from(&project), ["sqlx::query", "sqlx::query"]);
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
    let written_down = "struct S; impl S { fn a(&self) {} } fn a(s: &Arc<S>) { s.b(); }
        impl S { fn b(&self) { a(x); } }";
    assert_eq!(loops(&[("a.rs", written_down)]), [["a", "b"]]);
    let passed_on = "fn a() { list.map(b); } fn b(x: u8) { a(); }";
    assert_eq!(loops(&[("a.rs", passed_on)]), [["a", "b"]]);
    let default = "trait T { fn a(&self) { S.b(); } } struct S; impl T for S {}
        impl S { fn b(&self) { self.a(); } }";
    assert_eq!(loops(&[("a.rs", default)]).len(), 0);
    let default = "trait T { fn a(&self) { b(x); } } struct S; impl T for S {}
        fn b(s: S) { s.a(); }";
    assert_eq!(loops(&[("a.rs", default)]), [["a", "b"]]);
    let through_reexport = [
        ("src/lib.rs", "mod types; mod user; pub use types::Foo;"),
        ("src/types.rs", "pub struct Foo;"),
        (
            "src/user.rs",
            "use crate::Foo; impl Foo { fn a(&self) { self.b() } fn b(&self) { self.a() } }",
        ),
    ];
    assert_eq!(loops(&through_reexport), [["a", "b"]]);
}

#[test]
fn the_first_call_in_the_code_is_shown() {
    let code = "fn a() { let x = b(); c(); } fn b() { a(); } fn c() { a(); }";
    assert_eq!(loops(&[("a.rs", code)]), [["a", "b"]]);
}

#[test]
fn calls_that_only_look_like_circles_are_not_followed() {
    for code in [
        "impl Clone for S { fn clone(&self) -> S { S(self.0.clone()) } }",
        "fn f() { let f = 1; f(); }",
        "fn f() { other::f(); }",
        "impl From<A> for S { fn from(a: A) -> S { S::from(a.b) } } impl From<B> for S { fn from(b: B) -> S { S } }",
        "fn f() { fn g() { f(); } }",
        "impl Go for W<u8> { fn go(&self) { W::<u16>::go(x) } } impl Go for W<u16> { fn go(&self) {} }",
        "trait Check { fn check(&self); } impl Check for [u8] { fn check(&self) { check(self) } } fn check(a: &[u8]) {}",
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

/// The files that are test code.
fn tests_in<'a>(files: &[(&'a str, &str)]) -> Vec<&'a str> {
    let project = project(files);
    let is_test = project
        .files()
        .map(|(_, file)| file.is_test(file.tree.root()));
    let files = files.iter().zip(is_test).filter(|(_, is_test)| *is_test);
    files.map(|((path, _), _)| *path).collect()
}

#[test]
fn a_file_of_a_test_module_is_test_code() {
    let tests = tests_in(&[
        ("src/lib.rs", "#[cfg(test)] mod helpers; mod helpers_real;"),
        ("src/helpers.rs", "mod deep;"),
        ("src/helpers/deep.rs", ""),
        ("src/helpers_real.rs", ""),
        ("tests/web.rs", "mod common;"),
        ("tests/common/mod.rs", ""),
    ]);
    assert_eq!(
        tests,
        [
            "src/helpers.rs",
            "src/helpers/deep.rs",
            "tests/web.rs",
            "tests/common/mod.rs"
        ]
    );
}

#[test]
fn a_file_is_real_code_if_real_code_uses_it() {
    for (files, expected) in [
        (
            [
                (
                    "src/lib.rs",
                    "mod util; #[cfg(test)] mod tests { mod util; }",
                ),
                ("src/util.rs", ""),
                ("src/tests/util.rs", ""),
            ],
            vec!["src/tests/util.rs"],
        ),
        (
            [
                (
                    "src/lib.rs",
                    "#[cfg(not(test))] mod db; #[cfg(test)] #[path = \"mock.rs\"] mod db;",
                ),
                ("src/db.rs", ""),
                ("src/mock.rs", ""),
            ],
            vec!["src/mock.rs"],
        ),
        (
            [
                ("src/lib.rs", "#[path = \"../tests/evil.rs\"] mod evil;"),
                ("tests/evil.rs", ""),
                ("tests/web.rs", ""),
            ],
            vec!["tests/web.rs"],
        ),
        (
            [
                ("src/lib.rs", "mod db;"),
                ("src/main.rs", "#[cfg(test)] mod db; fn main() {}"),
                ("src/db.rs", ""),
            ],
            vec![],
        ),
    ] {
        assert_eq!(tests_in(&files), expected, "{files:?}");
    }
}

#[test]
fn a_module_without_a_file_is_listed() {
    let files = [
        (
            "src/lib.rs",
            "mod a; mod b; macro_rules! m { () => { mod c; } }",
        ),
        ("src/a.rs", ""),
    ];
    let project = project(&files);
    let (_, file) = project.files().next().unwrap();
    let [unread] = &file.unread[..] else {
        panic!("{:?}", file.unread);
    };
    assert_eq!(unread.why, Why::NotFound);
    assert_eq!(file.tree.text(unread.span), "mod b;");
}

#[test]
fn written_types_are_found() {
    let types = "
        struct User { id: i64, name: Option<String>, tag: Tag }
        struct Tag(u8);
        type Id = i64;
        struct Pair(u8, String);
        struct Page<T> { items: Vec<T>, first: T }
        struct One<T>(Option<T>);
        type Result<T> = std::result::Result<T, Error>;
        fn open() -> Result<User> { todo!() }
        fn any<T>() -> T { todo!() }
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
        ("fn f(p: Page<u8>) { p.items; }", "Vec"),
        ("fn f(p: Page<u8>) { p.first; }", "u8"),
        ("fn f(One(x): One<u8>) { x; }", "Option"),
        ("fn f() { let u = open()?; u.id; }", "i64"),
        ("async fn f() { let u = open().await?; u.id; }", "i64"),
        ("fn f(p: Pair) { let Pair(_, name) = p; name; }", "String"),
        ("fn f(Pair(.., name): Pair) { name; }", "unknown"),
        ("fn f(p: Page) { p.first; }", "unknown"),
        ("fn f() { let u = any::<User>(); u; }", "unknown"),
        ("use a::T; fn f<T>(x: T) { x; }", "T"),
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

#[test]
fn types_that_grow_forever_are_given_up() {
    let code = "type A = X<A, A, A, A>; fn f(x: A) { x; } struct P<T>(X<T, T>);";
    assert_eq!(last_value(&project(&[("src/lib.rs", code)])), "unknown");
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
