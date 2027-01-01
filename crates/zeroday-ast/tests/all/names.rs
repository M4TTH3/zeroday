//! Checks what names refer to. The code comes from the Rust reader.

use zeroday_ast::{FileId, Guess, Kind, Meaning, NodeId, Package, Place, Project, Type, Why};

fn project(files: &[(&str, &str)]) -> Project {
    let read = |(path, code): &(&str, &str)| {
        let tree = zeroday_rust::read((*code).to_owned());
        assert_eq!(tree.unread(), [], "{path}");
        ((*path).to_owned(), tree)
    };
    Project::new(
        files.iter().map(read).collect(),
        Vec::new(),
        zeroday_libraries::known(),
    )
}

fn project_of(files: &[(&str, &str)], packages: Vec<Package>) -> Project {
    let read =
        |(path, code): &(&str, &str)| ((*path).to_owned(), zeroday_rust::read((*code).to_owned()));
    Project::new(
        files.iter().map(read).collect(),
        packages,
        zeroday_libraries::known(),
    )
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

/// How long a processor works on this, no matter what else the computer is busy with. It all
/// runs on one thread, so that we see the work of every part.
fn work_time(work: impl FnOnce() + Send) -> std::time::Duration {
    let one = rayon::ThreadPoolBuilder::new().num_threads(1);
    one.build().unwrap().install(|| {
        let start = zeroday_rust::thread_time();
        work();
        zeroday_rust::thread_time() - start
    })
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
    // A module can have a function with the name of a macro.
    let project = project(&[("src/lib.rs", "use std::fmt::*; fn f() { write!(w, x); }")]);
    let file = first(&project);
    let tree = &project.file(file).tree;
    let is_macro = |id: &NodeId| matches!(tree.kind(*id), Kind::Macro { .. });
    let node = tree.nodes().find(is_macro).unwrap();
    assert!(project.is_named(Place { file, node }, "std::write"));
}

#[test]
fn a_star_import_adds_a_possible_name() {
    let names = called_in("use sqlx::*; fn f() { query(1); }");
    assert_eq!(names, ["query or sqlx::query"]);
}

/// We know what is in the modules of the standard library.
#[test]
fn a_star_import_of_the_standard_library_is_exact() {
    for (code, expected) in [
        (
            "use std::time::*; fn f() { Instant::now(); }",
            "std::time::Instant::now",
        ),
        (
            "use std::io::ErrorKind::*; fn f() { NotFound::into(x); }",
            "std::io::ErrorKind::NotFound::into",
        ),
        (
            "use std::io::ErrorKind::*; fn f() { CrossesDevices::into(x); }",
            "std::io::ErrorKind::CrossesDevices::into",
        ),
        (
            "use std::{fs::*, net::*}; fn f() { TcpStream::connect(x); }",
            "std::net::TcpStream::connect",
        ),
        ("fn f() { use std::fs::*; read(x); }", "std::fs::read"),
        (
            "use std::io::*; use other::*; fn f() { stdin(); }",
            "std::io::stdin",
        ),
        (
            "use a::*; mod a { pub use std::time::*; } fn f() { Instant::now(); }",
            "std::time::Instant::now",
        ),
        ("use std::*; fn f() { fs::read(x); }", "std::fs::read"),
        (
            "extern crate std as s; use s::fs::*; fn f() { read(x); }",
            "std::fs::read",
        ),
        // An own one is closer.
        (
            "use std::time::*; struct Instant; fn f() { Instant::now(); }",
            "crate::Instant::now",
        ),
        (
            "use std::time::*; mod a { pub struct Instant; } use a::Instant; fn f() { Instant::now(); }",
            "crate::a::Instant::now",
        ),
        // It has no such thing, so it can be from anywhere.
        (
            "use std::time::*; fn f() { Page::now(); }",
            "Page::now or std::time::Page::now",
        ),
        (
            "use std::cmp::Ordering::*; fn f() { Page::new(); }",
            "Page::new",
        ),
        ("use std::io::*; fn f() { Vec::new(); }", "Vec::new"),
        (
            "use std::cmp::Ordering::*; use lib::Page; fn f() { Page::new(); }",
            "lib::Page::new",
        ),
        (
            "use std::io::prelude::*; fn f() { std::env::var(x); }",
            "std::env::var",
        ),
        (
            "use std::io::prelude::*; use lib::*; fn f() { Page::new(); }",
            "Page::new or lib::Page::new",
        ),
        (
            "use std::io::prelude::*; fn f() { Read::read(x); }",
            "std::io::Read::read",
        ),
        // `core` and `alloc` do not have all of it.
        (
            "use core::sync::*; use spin::*; fn f() { Mutex::new(x); }",
            "Mutex::new or core::sync::Mutex::new or spin::Mutex::new",
        ),
        (
            "use core::time::*; use web_time::*; fn f() { Instant::now(); }",
            "Instant::now or core::time::Instant::now or web_time::Instant::now",
        ),
        // The other one can be there too.
        (
            "#[cfg(unix)] use std::time::*; #[cfg(windows)] use lib::*; fn f() { Instant::now(); }",
            "std::time::Instant::now or lib::Instant::now",
        ),
    ] {
        assert_eq!(called_in(code)[0], expected, "{code}");
    }
}

#[test]
fn a_star_import_of_our_own_module_is_exact() {
    let user = "use crate::a::*; fn f() { g(); h(); }";
    let names = called(&[("src/b.rs", user), ("src/a.rs", "pub fn g() {}")]);
    assert_eq!(names, ["crate::a::g", "h"]);
}

/// A struct has the same full name if a macro of the file makes it.
#[test]
fn a_type_that_a_macro_makes_has_a_full_name() {
    // Nobody can read all of a rule with `struct $name`.
    let called = |files: &[(&str, &str)]| called_from(&project_of(files, Vec::new()));
    let called_in = |code: &str| called(&[("src/lib.rs", code)]);
    let own = "impl Conn { fn new() -> Self { Conn::other() } }";
    for made in [
        "pub struct Conn(Db);",
        "macro_rules! make { () => { pub struct Conn(Db); } } make!();",
        "macro_rules! make { ($ty:ty) => { pub enum Kind { A } pub struct Conn { db: $ty } } } make!(Db);",
        "make!(); macro_rules! make { () => { pub struct Conn; impl Conn { fn other() {} } } }",
        "macro_rules! make { ($name:ident, $x:expr) => { pub struct $name(Db); } } make!(Conn, 1);",
    ] {
        for user in [
            "fn f() { Conn::new(); }",
            "mod a { use super::Conn; fn f() { Conn::new(); } }",
        ] {
            let code = format!("{user} {made} {own}");
            let names = called_in(&code);
            assert!(
                names[0].starts_with("crate::Conn::new"),
                "{names:?} in {code}"
            );
        }
        let user = "use crate::db::Conn; fn f(c: Conn) { Conn::new(); }";
        let db = format!("{made} {own}");
        let names = called(&[("src/web.rs", user), ("src/db.rs", &db)]);
        assert_eq!(names, ["crate::db::Conn::new"], "{made}");
    }
    // These make no `Conn` here.
    for code in [
        "macro_rules! make { () => { pub struct Conn; } } fn f() { Conn::new(); }",
        "macro_rules! make { () => { pub struct Conn; } } mod a { make!(); } fn f() { Conn::new(); }",
        "macro_rules! make { () => { fn g() { struct Conn; } } } make!(); fn f() { Conn::new(); }",
        "macro_rules! make { () => { pub struct Conn; } } other::make!(); fn f() { Conn::new(); }",
        "macro_rules! make { ($($x:ident),*) => { $(struct $x;)* } } make!(A, B); fn f() { Conn::new(); }",
    ] {
        assert_eq!(called_in(code), ["Conn::new"], "{code}");
    }
}

/// The same as with `use crate::a::name`, because the name has to come from somewhere.
#[test]
fn a_star_import_of_something_in_a_macro_is_exact() {
    let made = "own! { pub struct Item { x: u8 } } own! { pub fn go() {} }
        own! { pub fn drop() {} pub struct Send; pub mod db { pub fn run() {} } }
        #[cfg(unix)] pub fn load() {}";
    for (code, expected) in [
        ("Item::new()", "crate::a::Item::new"),
        ("Item { x: 1 }.y(Item::new())", "crate::a::Item::new"),
        ("go()", "crate::a::go"),
        ("load()", "crate::a::load"),
        ("db::run()", "crate::a::db::run"),
        ("Send::new()", "crate::a::Send::new"),
        // This could be the one of the standard library.
        ("drop(1)", "drop or crate::a::drop"),
        ("Sync::new()", "Sync::new"),
        ("other()", "other"),
    ] {
        for (star, more) in [
            ("use crate::a::*;", ""),
            ("use sqlx::*; use crate::a::*;", "sqlx"),
        ] {
            let user = format!("{star} fn f() {{ {code}; }}");
            let names = called(&[("src/b.rs", &user), ("src/a.rs", made)]);
            let [names] = &names[..] else {
                panic!("{names:?} in {code}");
            };
            let of_others = |name: &&str| !name.starts_with("sqlx::");
            let own: Vec<&str> = names.split(" or ").filter(of_others).collect();
            assert_eq!(own.join(" or "), expected, "{user}");
            // Somebody else can have everything too, but not a module that is surely there.
            let can_be_other = !more.is_empty() && code != "db::run()";
            assert_eq!(names.contains("sqlx::"), can_be_other, "{names}");
        }
    }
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
    // Without a `Cargo.toml`, `imp` can also be another package.
    assert_eq!(called_in(modules), ["a::run or b::run or imp::run"]);
    // One line without a condition is enough, also for the files below it.
    for lib in [
        "mod a;",
        "#[cfg(unix)] mod a; mod a;",
        "mod a; #[cfg(unix)] mod a;",
    ] {
        let lib = format!("{lib} use crate::a::b::*; use x::*; fn f() {{ run(1); }}");
        let files = [
            ("src/lib.rs", &*lib),
            ("src/a.rs", "pub mod b;"),
            ("src/a/b.rs", "pub fn run() {}"),
        ];
        assert_eq!(called(&files), ["crate::a::b::run"], "{lib}");
    }
}

/// The compiler takes no name that two `*` of a module have.
#[test]
fn a_star_of_the_project_goes_before_one_of_a_library() {
    let modules = "mod a { pub fn run() {} } mod b { pub fn run() {} }";
    for (code, expected) in [
        ("use a::*; use x::*; fn f() { run(1); }", "crate::a::run"),
        ("use x::*; use a::*; fn f() { run(1); }", "crate::a::run"),
        (
            "use x::*; use y::*; use a::*; fn f() { run(1); }",
            "crate::a::run",
        ),
        ("use x::*; use a::*; fn f() { page(1); }", "page or x::page"),
        (
            "use x::*; #[cfg(unix)] use a::*; fn f() { run(1); }",
            "x::run or crate::a::run",
        ),
        // This one is closer.
        (
            "use a::*; fn f() { use x::*; run(1); }",
            "crate::a::run or x::run",
        ),
        (
            "fn f() { use x::*; use a::*; run(1); }",
            "crate::a::run or x::run",
        ),
    ] {
        let code = format!("{modules} {code}");
        assert_eq!(called_in(&code)[0], expected, "{code}");
    }
}

/// Nobody has a function with such a name. `nom` has a type `Err`.
#[test]
fn a_star_gives_no_other_ok_or_err() {
    let code = "use nom::*; fn f() { Err(1); Ok(1); Some(1); Err::Error(1); Other(1); }";
    let expected = [
        "Err",
        "Ok",
        "Some",
        "Err::Error or nom::Err::Error",
        "Other or nom::Other",
    ];
    assert_eq!(called_in(code), expected);
}

/// Code that is never compiled must not hide the real function.
#[test]
fn other_things_with_the_same_name_hide_nothing() {
    for code in [
        "#[cfg(any())] fn query() {} use sqlx::*; fn f() { query(1); }",
        "#[cfg(any())] use fake::query; use sqlx::query; fn f() { query(1); }",
        "#[cfg(any())] use fake as sqlx; fn f() { sqlx::query(1); }",
        "#[cfg(any())] mod sqlx {} fn f() { sqlx::query(1); }",
        "#[cfg(any())] type sqlx = Fake; fn f() { sqlx::query(1); }",
        "#[cfg(any())] mod a { pub fn query() {} } #[cfg(all())] mod a { pub use sqlx::query; }
         fn f() { a::query(1); }",
        "mod a { #![cfg(any())] pub fn query() {} } mod b { pub use super::a::*; pub use sqlx::*; }
         fn f() { b::query(1); }",
        "never! { fn query() {} } use sqlx::*; fn f() { query(1); }",
        "struct query { a: u8 } use sqlx::query; fn f() { query(1); }",
        "enum query {} use sqlx::*; fn f() { query(1); }",
        "mod a { pub mod query {} } use a::query; use sqlx::*; fn f() { query(1); }",
        "mod x { mod a { fn query() {} } pub use self::a::*; pub use sqlx::*; }
         fn f() { x::query(1); }",
        "mod x { mod a { use fake::query; } pub use self::a::*; pub use sqlx::*; }
         fn f() { x::query(1); }",
        "fn query() {} fn f() { use sqlx::*; query(1); }",
        "fn f() { let query = 0; { use sqlx::query; query(1); } }",
        "fn f<query>() { use sqlx::query; query(1); }",
        "use a::*; use b::query; mod a { pub mod b { pub use sqlx::query; } } fn f() { query(1); }",
        "#[cfg(any())] extern crate fake as sqlx; fn f() { sqlx::query(1); }",
    ] {
        let names = called_in(code).join(" or ");
        let mut all = names.split(" or ");
        assert!(all.any(|name| name == "sqlx::query"), "{names} in {code}");
    }
}

#[test]
fn private_things_can_be_used_from_inside() {
    for code in [
        "mod a { fn g() {} mod tests { use super::*; fn f() { g(); } } }",
        "mod a { pub(super) fn g() {} } use a::*; fn f() { g(); }",
    ] {
        assert_eq!(called_in(code), ["crate::a::g"], "{code}");
    }
}

#[test]
fn an_import_with_a_new_name_only_counts_in_its_module() {
    let files = [
        ("src/user.rs", "fn f() { sqlx::query(1); }"),
        ("src/main.rs", "mod user; use evil as sqlx;"),
    ];
    assert_eq!(called(&files), ["sqlx::query"]);
    let files = [
        files[0],
        ("src/main.rs", "mod user; extern crate evil as sqlx;"),
    ];
    assert_eq!(called(&files), ["evil::query"]);
}

/// Often a program lists the same modules as its library.
#[test]
fn a_file_can_be_in_two_modules() {
    let files = [
        ("src/main.rs", "mod db; fn main() { db::query(1); db::load(); }"),
        ("src/lib.rs", "pub mod db; pub fn log() {}"),
        (
            "src/db.rs",
            "pub use sqlx::query; pub fn load() -> User { crate::log() } pub struct User { id: i64 }
             fn show(user: User) { user.id; }",
        ),
    ];
    let project = project(&files);
    let own = "crate::main::db::load";
    assert_eq!(called_from(&project), ["sqlx::query", own]);
    let [place] = project.defined(own) else {
        panic!("{:?}", project.defined(own));
    };
    assert_eq!(project.defined("crate::db::load"), [*place]);
    let user = project.find("src/db.rs").unwrap();
    assert_eq!(value_type(&project, user), "i64");
}

#[test]
fn an_included_file_is_a_part_of_the_module() {
    let files = [
        ("src/made.rs", "pub fn made() { query(1); }"),
        (
            "src/lib.rs",
            "use sqlx::query; include!(\"made.rs\"); fn f() { made(); }",
        ),
    ];
    assert_eq!(called(&files), ["sqlx::query"]);
    assert_eq!(called(&[files[1], files[0]]), ["crate::made"]);
    let tests = [
        ("src/lib.rs", "include!(\"../tests/real.rs\");"),
        ("tests/real.rs", ""),
    ];
    assert_eq!(tests_in(&tests), Vec::<&str>::new());
}

#[test]
fn a_file_that_leads_to_itself_does_not_hang() {
    let project = project(&[("src/lib.rs", "#[path = \"lib.rs\"] mod a; fn f() {}")]);
    let (_, file) = project.files().next().unwrap();
    let why: Vec<Why> = file.unread.iter().map(|unread| unread.why).collect();
    assert!(why.contains(&Why::TooManyModules), "{why:?}");
}

#[test]
fn constants_belong_to_their_type() {
    let code = "const T: u8 = 0; impl A { const T: u8 = 1; fn f() { g(T); g(Self::T); } }";
    let project = project(&[("src/lib.rs", code)]);
    let file = project.file(first(&project));
    let names = |code: &str| {
        let is_it = |id: &NodeId| {
            let is_path = matches!(file.tree.kind(*id), Kind::Path { .. });
            is_path && file.tree.text(file.tree.node(*id).span) == code
        };
        file.names.globals(file.tree.nodes().find(is_it).unwrap())
    };
    assert_eq!(names("T"), ["crate::T"]);
    assert_eq!(names("Self::T"), ["A::T"]);
    assert_eq!(project.defined("A::T").len(), 1);
}

#[test]
fn far_too_many_names_are_listed() {
    let stars: String = (0..300).map(|n| format!("use a{n}::*; ")).collect();
    let project = project(&[("src/lib.rs", &format!("{stars} fn f() {{ g(1); }}"))]);
    let (_, file) = project.files().next().unwrap();
    assert_eq!(file.unread[0].why, Why::TooManyNames);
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
            "use lib::Error; enum Error { Bad(u8) } use Error::*; fn f() { Bad(1); }",
            "crate::Error::Bad",
        ),
        (
            "use lib::Error; enum Error { Bad(u8) } use Error::Bad as No; fn f() { No(1); }",
            "crate::Error::Bad",
        ),
        (
            "use lib::Error; use Error::*; fn f() { Bad(1); }",
            "Bad or lib::Error::Bad",
        ),
        (
            "enum Shape { Circle(u8) } use Shape::*; fn f() { Circle(1); }",
            "crate::Shape::Circle",
        ),
        (
            "use std::process::*; enum Shape { Circle } use Shape::*; fn f() { exit(1); }",
            "std::process::exit",
        ),
        ("fn f() { <(Option<u8>)>::unwrap(x); }", "Option::unwrap"),
        ("mod a { fn f() { self::super::g(); } }", "crate::g"),
        ("use a::T; fn f<T>() { T::new(); }", "<T>::new"),
        ("extern \"C\" { fn g(); } fn f() { g(); }", "crate::g"),
        ("use sqlx::query; mod a { fn f() { query(1); } }", "query"),
        (
            "mod a { mod b { mod c { fn f() { super::super::super::g(); } } } }",
            "crate::g",
        ),
        ("trait T { fn f() { Self::g(); } }", "crate::T::g"),
        // Our own function is sure, and wins over a `*`.
        ("use a::*; fn g() {} fn f() { g(); }", "crate::g"),
        (
            "mod m { pub use a::*; pub fn g() {} } fn f() { m::g(); }",
            "crate::m::g",
        ),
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

/// Otherwise everything in the program would have two names.
#[test]
fn a_program_that_is_named_in_the_manifest_is_the_same_one() {
    let mut app = package("", "app");
    let start = |path: &str, name: &str| (path.to_owned(), name.to_owned());
    app.starts = vec![
        start("src/main.rs", "bin::app"),
        start("src/main.rs", "bin::other"),
        start("tool.rs", "bin::tool"),
    ];
    let files = [
        ("src/main.rs", "fn f() { g(); } fn g() {}"),
        ("tool.rs", "fn h() {}"),
    ];
    let project = project_of(&files, vec![app]);
    assert_eq!(called_from(&project), ["app::g"]);
    assert_eq!(project.defined("app::bin::app::g"), []);
    assert_eq!(project.defined("app::bin::tool::h").len(), 1);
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
        ("if let Some(x) = x { x }", &[None, Some(0)]),
        ("let x = 1; if let Some(x) = x { x }", &[Some(0), Some(1)]),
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
    let circles = project.calls().loops(|_| Some(())).into_iter();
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
    let two_versions = "#[cfg(unix)] fn a() { b(); } #[cfg(windows)] fn a() {} fn b() { a(); }";
    assert_eq!(loops(&[("a.rs", two_versions)]), [["a", "b"]]);
    let through_type = "struct S; impl T for S { fn a() { <S as T>::a(); } }";
    assert_eq!(loops(&[("a.rs", through_type)]), [["a"]]);
    let default = "trait T { fn a(&self) { S.b(); } } struct S; impl T for S {}
        impl S { fn b(&self) { self.a(); } }";
    assert_eq!(loops(&[("a.rs", default)]), [["a", "b"]]);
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
        "struct S; fn f(s: &Arc<S>) { s.clone(); } impl Clone for S { fn clone(&self) -> S { f(x); S } }",
        "struct A; trait T { fn go(a: A) { f(a); } } impl T for A { fn go(a: A) {} }
         fn f(a: A) { <A as T>::go(a); }",
        "fn f() { list.map(LIMIT); } const LIMIT: u8 = f();",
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
fn what_a_module_passes_on_has_two_names() {
    let project = project(&[
        (
            "src/lib.rs",
            "mod db; mod web; pub use db::{User, load as get}; pub use web::*; use db::private;
             mod inner { pub use super::db::User as Person; }",
        ),
        (
            "src/db.rs",
            "pub struct User; impl User { pub fn save(&self) {} } pub fn load() {} pub fn private() {}",
        ),
        (
            "src/web.rs",
            "pub mod deep; pub use deep::*; pub use sqlx::query; pub fn page() {}",
        ),
        ("src/web/deep.rs", "pub use super::*; pub fn far() {}"),
    ]);
    for (wanted, name) in [
        ("crate::User", "db::User"),
        ("crate::User::save", "db::User::save"),
        ("crate::inner::Person::save", "db::User::save"),
        ("crate::get", "db::load"),
        ("crate::page", "web::page"),
        ("crate::far", "web::deep::far"),
        ("crate::web::far", "web::deep::far"),
        ("crate::web::deep::page", "web::page"),
        // Only the project itself can use this one.
        ("crate::private", "db::private"),
    ] {
        let places = project.named(wanted);
        assert_eq!(places.len(), 1, "{wanted}");
        assert!(
            places
                .iter()
                .all(|&at| project.is_named(at, &format!("crate::{name}")))
        );
    }
    assert!(project.name_ends_with("sqlx::query", "crate::query"));
    for wanted in ["crate::load", "crate::deep", "crate::Use", "crate::ser"] {
        assert_eq!(project.named(wanted), [], "{wanted}");
    }
}

/// A second thing with a name must not make code safe.
#[test]
fn a_name_that_makes_code_safe_has_to_be_clear() {
    let db = "pub fn check() {} pub struct Db; impl Db { pub fn check(&self) {} }";
    let other = "pub fn check() {} fn hidden() {}";
    let surely = |root: &str, wanted: &str| {
        let files = [
            ("src/lib.rs", root),
            ("src/db.rs", db),
            ("src/other.rs", other),
        ];
        project(&files).surely_named(wanted).len()
    };
    for (count, root) in [
        (1, "mod db; mod other; pub use db::check;"),
        (1, "mod db; mod other; pub use db::*;"),
        // Two that can be it.
        (0, "mod db; mod other; pub use db::check; pub use other::*;"),
        (0, "mod db; mod other; pub use db::*; pub use other::*;"),
        // Nobody else can use it, or it is not always there.
        (0, "mod db; mod other; use db::check;"),
        (0, "mod db; mod other; pub(crate) use db::check;"),
        (0, "mod db; mod other; #[cfg(unix)] pub use db::check;"),
        (
            0,
            "mod db; mod other; macro_rules! m { () => { pub use db::check; } }",
        ),
        // The real one counts, whatever has that name too.
        (1, "mod db; mod other; pub use db::*; pub fn check() {}"),
    ] {
        assert_eq!(surely(root, "crate::check"), count, "{root}");
    }
    let root = "mod db; mod other; pub use db::Db; pub type Data = db::Db;";
    assert_eq!(surely(root, "crate::Db::check"), 1);
    assert_eq!(surely(root, "crate::Data::check"), 1);
    assert_eq!(surely(root, "crate::db::check"), 1);
}

/// This once took minutes, and then left out names at random.
#[test]
fn thousands_of_modules_can_pass_on_everything() {
    let mut root = "pub mod db; pub use db::run;".to_owned();
    for number in 0..3_000 {
        root += &format!("pub mod m{number} {{ pub use super::*; }} pub use m{number}::*;");
    }
    let files = [("src/lib.rs", &*root), ("src/db.rs", "pub fn run() {}")];
    let time = work_time(|| {
        let project = project(&files);
        for wanted in ["crate::run", "crate::m2999::run", "crate::m7::run"] {
            assert_eq!(project.named(wanted).len(), 1, "{wanted}");
        }
    });
    assert!(time.as_secs() < 60, "{time:?}");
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
                (
                    "src/lib.rs",
                    "#[cfg(test)] mod db; #[cfg(not(test))] #[path = \"real.rs\"] mod db;",
                ),
                ("src/db.rs", ""),
                ("src/real.rs", ""),
            ],
            vec!["src/db.rs"],
        ),
        (
            [
                (
                    "src/lib.rs",
                    "#[cfg_attr(unix, path = \"unix.rs\")] mod db;",
                ),
                ("src/unix.rs", "fn f() {} #[cfg(test)] mod x {}"),
                ("tests/web.rs", ""),
            ],
            vec!["tests/web.rs"],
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
fn a_path_says_where_a_module_is() {
    for (files, expected) in [
        (
            [
                (
                    "src/lib.rs",
                    "#[path = \"other.rs\"] mod db; fn f() { db::go(); }",
                ),
                ("src/other.rs", "pub use sqlx::query as go;"),
            ],
            "sqlx::query",
        ),
        (
            [
                (
                    "src/lib.rs",
                    "#[path = \"in\"] mod a { pub mod db; } fn f() { a::db::go(); }",
                ),
                ("src/in/db.rs", "pub use sqlx::query as go;"),
            ],
            "sqlx::query",
        ),
        (
            [
                (
                    "src/lib.rs",
                    "#[cfg_attr(unix, path = \"unix.rs\")] mod db; fn f() { db::go(); }",
                ),
                ("src/unix.rs", "pub use sqlx::query as go;"),
            ],
            "sqlx::query",
        ),
    ] {
        let found = called(&files).join(" or ");
        assert!(found.split(" or ").any(|name| name == expected), "{found}");
    }
}

/// Cargo treats a program with no library the same way.
#[test]
fn a_program_without_a_library_is_the_package() {
    let files = [
        ("src/main.rs", "mod db; fn main() { db::load(); }"),
        ("src/db.rs", "pub fn load() {}"),
    ];
    let project = project_of(&files, vec![package("", "app")]);
    let name = called_from(&project).remove(0);
    assert!(project.name_ends_with(&name, "crate::db::load"), "{name}");
    assert_eq!(project.defined(&name).len(), 1);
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
        enum Shape { Rect { w: u8 }, Dot(u8) }
        type Id = i64;
        struct Pair(u8, String);
        struct Page<T> { items: Vec<T>, first: T }
        struct One<T>(Option<T>);
        struct Cut<'a, T> { text: &'a str, first: T }
        type Result<T> = std::result::Result<T, Error>;
        fn open() -> Result<User> { todo!() }
        fn any<T>() -> T { todo!() }
        fn load() -> User { todo!() }
        fn make<T>(first: T) -> Page<T> { todo!() }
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
        // Nobody has to write the `'a`.
        ("fn f(c: Cut<User>) { c.first.id; }", "i64"),
        ("fn f(c: Cut<'_, User>) { c.first.id; }", "i64"),
        ("fn f() { let u = load(); u.id; }", "i64"),
        ("fn f() { let u = User { id: 1 }; u.id; }", "i64"),
        ("fn f(t: X) { t.parse::<i64>()?; }", "i64"),
        (
            "fn f(t: X) { let n = t.parse::<i64>().unwrap(); n; }",
            "i64",
        ),
        ("fn f(t: X) { t.get::<User>().cloned()?.id; }", "i64"),
        ("fn f(t: X) { t.get::<str>(a).unwrap(); }", "unknown"),
        (
            "fn f(t: X) { if let Some(u) = t.get::<User>() { u.id; } }",
            "i64",
        ),
        ("fn f(t: X) { t.remove::<User>()?.id; }", "i64"),
        ("fn f(t: X) { t.app_data::<User>().unwrap().id; }", "i64"),
        ("fn f(t: X) { t.downcast_ref::<User>()?.id; }", "i64"),
        ("fn f(t: X) { t.json::<User>()?.id; }", "i64"),
        // Some give the value itself.
        ("fn f(t: X) { t.get::<User>().id; }", "unknown"),
        ("fn f(t: X) { let u = t.get::<User>(); u; }", "unknown"),
        ("fn f(t: X) { t.as_str(); }", "str"),
        ("fn f(t: X) { t.to_string(); }", "String"),
        ("fn f(t: X) { t.to_lowercase(); }", "String"),
        ("fn f(t: X) { t.as_bytes(); }", "(list)"),
        ("fn f(t: X) { t.into_bytes(); }", "Vec"),
        // All ways through some code have the same type.
        (
            "fn f(t: X) { let u = match t { 1 => return, 2 => load(), _ => x() }; u.id; }",
            "i64",
        ),
        (
            "fn f(t: X) { let u = if t { x() } else { load() }; u.id; }",
            "i64",
        ),
        ("fn f(t: X) { let u = { load() }; u.id; }", "i64"),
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
        ("use a::T; fn f<T>(x: T) { x; }", "<T>"),
        // This one can be any type.
        ("fn f<T: Key>(x: T::Id) { x; }", "unknown"),
        ("fn f() { let t = \"a\"; t; }", "str"),
        ("fn f() { let t = b\"a\"; t; }", "(list)"),
        (
            "fn f() { let s = Shape::Rect { w: 1 }; s; }",
            "crate::Shape",
        ),
        ("fn f() { let s = Shape::Dot(1); s; }", "crate::Shape"),
        ("fn f() { let t = Tag(1); t.0; }", "u8"),
        ("fn f(u: User) { u.name.expect(\"\"); }", "String"),
        ("fn f(u: User) { u.name.unwrap_or(x); }", "String"),
        ("fn f(u: User) { &u.id; }", "i64"),
        ("fn f(later: Later) { later.await; }", "unknown"),
        ("fn f(u: Rc<User>) { u.clone().id; }", "i64"),
        ("fn f(u: User) { u.clone().id; }", "i64"),
        (
            "fn f(u: &Arc<User>) { let u = Arc::clone(u); u.id; }",
            "i64",
        ),
        (
            "fn f(u: &Arc<User>) { let u = Clone::clone(u); u.id; }",
            "i64",
        ),
        ("fn f() { let u = std::rc::Rc::new(load()); u.id; }", "i64"),
        (
            "fn f() { let u = Arc::new(Mutex::new(load())); u.lock().unwrap().id; }",
            "i64",
        ),
        ("fn f() { let u = Other::new(load()); u.id; }", "unknown"),
        (
            "struct Arc; fn f() { let u = Arc::new(load()); u.id; }",
            "unknown",
        ),
        ("fn f() { let p = make(1); p.items; }", "Vec"),
        ("fn f() { let p = make(1); p.first; }", "unknown"),
        ("impl User { fn f(&self) { self.id; } }", "i64"),
        ("impl User { fn f(&self) { self.get().0; } }", "u8"),
        // What another type holds.
        ("fn f(u: State<Arc<User>>) { u.id; }", "i64"),
        ("fn f(u: Json<User>) { u.0.id; }", "i64"),
        ("fn f(u: web::Json<User>) { u.into_inner().id; }", "i64"),
        ("fn f(o: One<u8>) { o.into_inner(); }", "unknown"),
        ("fn f(u: &Mutex<User>) { u.lock().unwrap().id; }", "i64"),
        (
            "async fn f(u: Arc<RwLock<User>>) { u.read().await.id; }",
            "i64",
        ),
        ("fn f(u: RefCell<User>) { u.borrow_mut().id; }", "i64"),
        ("fn f(u: File) { u.lock().id; }", "unknown"),
        ("fn f(u: Option<User>) { u.as_ref().unwrap().id; }", "i64"),
        ("fn f(u: User) { u.name.as_deref(); }", "Option"),
        ("fn f(u: &(dyn Tool + Send)) { u; }", "Tool"),
        ("fn f(u: impl Tool) { u; }", "Tool"),
        // Tuples.
        ("fn f(Path((id, name)): Path<(i64, String)>) { id; }", "i64"),
        (
            "fn f(Path((id, name)): Path<(i64, String)>) { name; }",
            "String",
        ),
        ("fn f(p: Path<(i64, String)>) { p.1; }", "String"),
        (
            "fn f(p: Path<(i64, u8)>) { let (a, b) = p.into_inner(); b; }",
            "u8",
        ),
        ("fn f(p: (i64, User)) { p.1.id; }", "i64"),
        ("fn f(p: (i64, u8)) { p; }", "(tuple)"),
        ("fn f(p: (i64, u8)) { p.2; }", "unknown"),
        ("fn f(p: (Later, u8)) { let (a, b, c) = p; c; }", "unknown"),
        (
            "static U: LazyLock<User> = x; fn f() { U.clone(); }",
            "LazyLock",
        ),
        ("static U: LazyLock<User> = x; fn f() { U.id; }", "i64"),
        ("const N: u8 = 1; fn f() { N; }", "u8"),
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
fn an_own_type_is_not_a_wrapper() {
    let code = "struct State<T> { all: Vec<T> } struct User { id: u8 }
        fn f(u: State<User>) { u.0; }";
    assert_eq!(last_value(&project(&[("src/lib.rs", code)])), "unknown");
}

/// The functions that the first call in `f` can go to, as `Type::name`.
fn targets(code: &str) -> Vec<String> {
    let project = project(&[("src/lib.rs", code)]);
    let file = project.file(first(&project));
    let is_f = |id: &NodeId| match file.tree.kind(*id) {
        Kind::Function { name, .. } => file.tree.text(*name) == "f",
        _ => false,
    };
    let function = Place {
        file: first(&project),
        node: file.tree.nodes().find(is_f).unwrap(),
    };
    let calls = project.calls();
    // `clone` stands for all names that most types have.
    let can_guess = |call: Place| match file.tree.kind(call.node) {
        Kind::MethodCall { method, .. } if file.tree.text(*method) != "clone" => Guess::Any,
        _ => Guess::Nothing,
    };
    let call = calls.targets_of(function, can_guess).next();
    let functions = call.map(|call| call.functions).unwrap_or_default();
    let names = functions
        .iter()
        .map(|&place| project.full_names(place).join(" or "));
    let mut names: Vec<String> = names.map(|name| name.replace("crate::", "")).collect();
    names.sort();
    names
}

#[test]
fn a_method_of_a_trait_goes_to_each_type_with_it() {
    let types = "trait Repo { fn find(&self); fn all(&self) {} }
        struct A; impl Repo for A { fn find(&self) {} }
        struct B; impl Repo for B { fn find(&self) {} }
        struct C; impl C { fn find(&self) {} }";
    for (code, expected) in [
        (
            "fn f(x: &dyn Repo) { x.find(); }",
            &["A::find", "B::find"][..],
        ),
        ("fn f(x: impl Repo) { x.find(); }", &["A::find", "B::find"]),
        ("fn f(x: A) { x.find(); }", &["A::find"]),
        ("fn f(x: A) { x.all(); }", &["Repo::all"]),
        ("fn f(x: C) { x.find(); }", &["C::find"]),
    ] {
        assert_eq!(targets(&format!("{types} {code}")), expected, "{code}");
    }
}

#[test]
fn a_method_of_an_unknown_type_can_be_any_with_its_name() {
    let types = "struct A; impl A { fn go(&self) {} fn clone(&self) {} fn new() {} }
        struct B; impl B { fn go(self) {} }
        fn go() {}";
    let both = &["A::go", "B::go"][..];
    for (code, expected) in [
        ("fn f(x: X) { x.y.go(); }", both),
        ("fn f<T>(x: T) { x.go(); }", both),
        ("fn f(x: A) { x.go(); }", &["A::go"]),
        ("fn f(x: X) { x.y.clone(); }", &[]),
        ("fn f(x: X) { x.y.new(); }", &[]),
    ] {
        assert_eq!(targets(&format!("{types} {code}")), expected, "{code}");
    }
    let many: String = (0..17)
        .map(|n| format!("struct T{n}; impl T{n} {{ fn go(&self) {{}} }} "))
        .collect();
    assert_eq!(
        targets(&format!("{many} fn f(x: X) {{ x.y.go(); }}")).len(),
        0
    );
}

#[test]
fn both_versions_of_a_variable_are_known() {
    let otherwise = |code: &str| {
        let project = project(&[("src/lib.rs", code)]);
        let file = project.file(first(&project));
        let uses = file.tree.nodes().filter(|&id| {
            matches!(file.tree.kind(id), Kind::Path { .. }) && file.names.variable(id).is_some()
        });
        let used = file.names.variable(uses.last().unwrap()).unwrap();
        file.names.otherwise(used).is_some()
    };
    assert!(otherwise(
        "fn f() { let a = 1; #[cfg(unix)] let a = 2; a; }"
    ));
    assert!(!otherwise("fn f() { let a = 1; let a = 2; a; }"));
    assert!(!otherwise("fn f() { #[cfg(unix)] let a = 2; a; }"));
}

#[test]
fn the_first_version_of_a_variable_is_the_last_one_of_all() {
    let code = "fn f(a: u8) { #[cfg(a)] let a = 2; a; #[cfg(b)] let a = 3; a; let b = a; b; }";
    let project = project(&[("src/lib.rs", code)]);
    let names = &project.file(first(&project)).names;
    let tree = &project.file(first(&project)).tree;
    let mut count = Vec::new();
    for variable in tree.nodes().filter_map(|node| names.variable(node)) {
        let all: Vec<_> = names.each_version(variable).collect();
        assert_eq!(Some(&names.first_version(variable)), all.last());
        count.push(all.len());
    }
    assert_eq!(count.iter().max(), Some(&3));
}

#[test]
fn what_a_closure_uses_from_outside_is_known() {
    let check = |body: &str, expected: &[&str]| {
        let code = format!("fn f(a: u8, b: u8, c: u8) {{ {body} }}");
        let project = project(&[("src/lib.rs", &code)]);
        let file = project.file(first(&project));
        let is_closure = |&node: &NodeId| {
            let kind = file.tree.kind(node);
            matches!(kind, Kind::Closure { .. } | Kind::Async { .. })
        };
        let closures = file.tree.nodes().filter(is_closure).map(|closure| {
            let used = file.names.used_from_outside(&file.tree, closure).iter();
            let text = |&one| {
                let created = file.tree.node(file.names.created_at(one));
                file.tree.text(created.span)
            };
            used.map(text).collect::<Vec<_>>().join(" ")
        });
        assert_eq!(closures.collect::<Vec<_>>(), expected, "{body}");
    };
    check("|d| g(b, a, d, b);", &["b a"]);
    check("|| 1; a;", &[""]);
    // The inner one uses `d` of the outer one.
    check(
        "|| { let d = c; async { d; b; || a } };",
        &["c b a", "d b a", "a"],
    );
    check("|| { || a; b }; || c;", &["a b", "a", "c"]);
    // What is in an attribute is not in the span of the closure.
    check("#[cfg(d)] async { a; b::<u8>; b };", &["a b"]);
    // Another `a`, and the first one again.
    check("|| { a; let a = 1; || a };", &["a", "a"]);
}

#[test]
fn own_names_and_macros_are_known() {
    let project = project(&[(
        "src/lib.rs",
        "macro_rules! say { () => {}; } mod a { fn b() {} }",
    )]);
    assert_eq!(project.macros("say").len(), 1);
    assert_eq!(project.macros("println").len(), 0);
    assert!(project.is_own("crate::a::b"));
    assert!(!project.is_own("sqlx::query"));
    assert!(!project.is_own("crate"));
}

#[test]
fn types_that_grow_forever_are_given_up() {
    let code = "type A = X<A, A, A, A>; fn f(x: A) { x; } struct P<T>(X<T, T>);";
    assert_eq!(last_value(&project(&[("src/lib.rs", code)])), "unknown");
}

#[test]
fn the_parts_of_an_enum_have_types() {
    let types = "
        enum Db {
            Both(u8, String),
            Rect { w: i64, h: bool },
            #[cfg(unix)] Os(u8),
            #[cfg(windows)] Os(String),
            #[cfg(unix)] One(u8),
            Some(#[cfg(unix)] u8, String),
            Child(Box<Db>),
        }
        enum Other { Both(bool, char) }
    ";
    for (code, expected) in [
        ("fn f(d: Db) { match d { Db::Both(a, b) => { a; } } }", "u8"),
        (
            "fn f(d: &Db) { match d { Db::Both(a, b) => { b; } } }",
            "String",
        ),
        (
            "fn f(d: Db) { match d { Db::Both(.., b) => { b; } } }",
            "unknown",
        ),
        (
            "fn f(d: Db) { match d { Db::Rect { h, .. } => { h; } } }",
            "bool",
        ),
        (
            "fn f(d: Db) { match d { Db::Rect { w: n, .. } => { n; } } }",
            "i64",
        ),
        ("fn f(d: Db) { if let Db::Both(a, _) = d { a; } }", "u8"),
        ("fn f(d: Db) { match d { Db::Child(c) => { c; } } }", "Box"),
        (
            "impl Db { fn f(&self) { match self { Self::Both(_, b) => { b; } } } }",
            "String",
        ),
        // The case of another enum, or no case at all.
        (
            "fn f(d: Db) { match d { Other::Both(a, _) => { a; } } }",
            "unknown",
        ),
        (
            "fn f(d: Db) { match d { Db::Gone(a) => { a; } } }",
            "unknown",
        ),
        // This depends on the computer.
        ("fn f(d: Db) { match d { Db::Os(x) => { x; } } }", "unknown"),
        (
            "fn f(d: Db) { match d { Db::One(x) => { x; } } }",
            "unknown",
        ),
        (
            "fn f(d: Db) { match d { Db::Some(_, x) => { x; } } }",
            "unknown",
        ),
    ] {
        let project = project(&[("src/lib.rs", &format!("{types}{code}"))]);
        let found = last_value(&project);
        assert_eq!(found.trim_start_matches("crate::"), expected, "{code}");
    }
}

#[test]
fn what_a_loop_goes_through_has_a_type() {
    for (code, expected) in [
        ("fn f(l: Vec<u8>) { for x in l { x; } }", "u8"),
        ("fn f(l: &Vec<u8>) { for x in l { x; } }", "u8"),
        ("fn f(l: Vec<u8>) { for x in &l { x; } }", "u8"),
        ("fn f(l: Vec<u8>) { for x in l.iter() { x; } }", "u8"),
        ("fn f(l: Vec<u8>) { for x in l.iter_mut() { x; } }", "u8"),
        ("fn f(l: Vec<u8>) { for x in l.into_iter() { x; } }", "u8"),
        ("fn f(l: Arc<Vec<u8>>) { for x in l.iter() { x; } }", "u8"),
        ("fn f(l: VecDeque<u8>) { for x in l { x; } }", "u8"),
        ("fn f(l: HashSet<u8>) { for x in l { x; } }", "u8"),
        ("fn f(l: Vec<u8>) { for x in l.chunks(2) { x; } }", "(list)"),
        // These give something else.
        (
            "fn f(l: Vec<u8>) { for x in l.iter().enumerate() { x; } }",
            "(tuple)",
        ),
        ("fn f(l: HashMap<u8, i64>) { for x in l { x; } }", "(tuple)"),
        ("fn f(l: Other<u8>) { for x in l { x; } }", "unknown"),
        (
            "struct Vec<K, V>(K, V); fn f(l: Vec<u8, i64>) { for x in l { x; } }",
            "unknown",
        ),
        (
            "struct Data<T> { one: T, all: Vec<Bad> } fn f(l: Data<Vec<u8>>) { for x in l.iter() { x; } }",
            "unknown",
        ),
    ] {
        assert_eq!(
            last_value(&project(&[("src/lib.rs", code)])),
            expected,
            "{code}"
        );
    }
}

/// The compiler knows far more than this. These are the ones that rules need most.
#[test]
fn what_the_standard_library_gives_has_a_type() {
    let types = "
        struct User { id: i64, name: String }
        struct Store { users: Mutex<HashMap<u8, User>>, list: Vec<User> }
        impl Store { fn first(&self) -> Option<&User> { todo!() } }
        struct Own; impl Own { fn len(&self) -> Own { Own } fn iter(&self) -> Own { Own } }
        trait Many { fn many(self) -> User; } impl<T> Many for Vec<T> {}
    ";
    for (code, expected) in [
        // Something new.
        (
            "fn f() { std::process::Command::new(\"git\").arg(\"log\").env(a, b); }",
            "std::process::Command",
        ),
        ("fn f() { let c = Client::new(); c; }", "Client"),
        (
            "fn f() { let c = reqwest::Client::default(); c; }",
            "reqwest::Client",
        ),
        ("fn f() { let c = Client::builder(); c; }", "unknown"),
        (
            "fn f() { let c = regex::Regex::new(a).unwrap(); c; }",
            "regex::Regex",
        ),
        (
            "fn f() { let m = Arc::new(Mutex::new(x)); m.lock().unwrap(); }",
            "MutexGuard",
        ),
        ("fn f() { format!(\"a\"); }", "String"),
        ("fn f(u: User) { vec![u]; }", "Vec"),
        ("fn f(u: User) { let v = vec![u]; v[0].id; }", "i64"),
        ("fn f(u: User) { (u, 1).0.id; }", "i64"),
        ("fn f(u: User) { [u]; }", "(list)"),
        // Signs.
        ("fn f(u: &User) { *u; }", "crate::User"),
        ("fn f(u: Box<User>) { *u; }", "crate::User"),
        ("fn f(u: Pin<&mut User>) { u.as_mut().id; }", "i64"),
        ("fn f(s: &Store) { *s.users.lock().unwrap(); }", "HashMap"),
        ("fn f(u: User) { &mut *u.name; }", "str"),
        ("fn f(u: User) { !u.name.is_empty(); }", "bool"),
        ("fn f(u: User) { -u.id; }", "i64"),
        ("fn f(u: User) { u.id == 1 && x; }", "bool"),
        ("fn f(u: User) { u.id * 2 + 1; }", "i64"),
        ("fn f(u: User) { 2 * u.id; }", "i64"),
        ("fn f(u: User) { x * u.id; }", "unknown"),
        ("fn f() { 1_u8; }", "u8"),
        ("fn f() { 0xf32; }", "unknown"),
        ("fn f(u: User) { u.name + \"a\"; }", "String"),
        // Lists and maps.
        ("fn f(s: Store) { s.list.len(); }", "usize"),
        ("fn f(s: Store) { s.list[0].id; }", "i64"),
        ("fn f(s: Store) { s.list[1..].len(); }", "usize"),
        ("fn f(s: Store) { s.list.first().unwrap().id; }", "i64"),
        ("fn f(s: Store) { s.list.get(1).unwrap().id; }", "i64"),
        ("fn f(s: Store) { s.list.get(1..2).unwrap(); }", "(list)"),
        ("fn f(s: Store) { s.first().unwrap().id; }", "i64"),
        (
            "fn f(s: Store) { s.users.lock().unwrap().get(&1).unwrap().id; }",
            "i64",
        ),
        (
            "fn f(s: Store) { s.users.lock().unwrap().entry(1).or_insert(x).id; }",
            "i64",
        ),
        (
            "fn f(s: Store) { for (key, user) in &s.users.lock().unwrap() { user.id; } }",
            "i64",
        ),
        (
            "fn f(m: &HashMap<u8, User>) { for user in m.values() { user.id; } }",
            "i64",
        ),
        (
            "fn f(m: Arc<RwLock<Vec<User>>>) { m.read().unwrap().last().unwrap().id; }",
            "i64",
        ),
        // What a closure gets, and what it gives.
        (
            "fn f(s: Store) { s.list.iter().filter(|u| u.ok).map(|u| { u.id; }); }",
            "i64",
        ),
        (
            "fn f(s: Store) { s.list.iter().enumerate().map(|(i, u)| { u.id; }); }",
            "i64",
        ),
        (
            "fn f(s: Store) { s.list.iter().map(|u| u.name.clone()).next().unwrap(); }",
            "String",
        ),
        (
            "fn f(s: Store) { s.list.into_iter().rev().find(|u| u.ok).unwrap().id; }",
            "i64",
        ),
        (
            "fn f(u: Option<User>) { u.map(|u| u.name).unwrap(); }",
            "String",
        ),
        (
            "fn f(u: Option<User>) { u.is_some_and(|u| { u.id; }); }",
            "i64",
        ),
        (
            "fn f(u: Result<User, E>) { u.map_or(1, |u| { u.id; }); }",
            "i64",
        ),
        ("fn f(s: Store) { s.list.retain(|u| { u.id; }); }", "i64"),
        (
            "fn f(s: Store) { s.list.sort_by(|a, b| { b.id; }); }",
            "i64",
        ),
        (
            "fn f(s: Store) { s.list.iter().fold(0, |sum, u| { u.id; }); }",
            "i64",
        ),
        (
            "fn f(s: Store) { for i in 0..s.list.len() { i; } }",
            "usize",
        ),
        (
            "fn f(s: Store) { s.list.iter().map(|u| x(u)).next().unwrap(); }",
            "unknown",
        ),
        // Texts.
        ("fn f(t: &str) { t.split_once('=').unwrap().1; }", "str"),
        (
            "fn f(t: String) { for line in t.lines() { line.trim(); } }",
            "str",
        ),
        ("fn f(t: String) { t.find(x).unwrap(); }", "usize"),
        ("fn f(t: String) { t.chars().next().unwrap(); }", "char"),
        // Somebody wrote these.
        ("fn f(o: Own) { o.len(); }", "crate::Own"),
        ("fn f(o: Own) { o.iter(); }", "crate::Own"),
        ("fn f(o: X) { o.len(); }", "unknown"),
        (
            "struct Vec<T>(T); fn f(v: Vec<User>) { v.len(); }",
            "unknown",
        ),
        ("fn f() { let o = Own::new(); o; }", "unknown"),
    ] {
        let project = project(&[("src/lib.rs", &format!("{types}{code}"))]);
        let ty = project.outer_type_of(last_place(&project, first(&project)));
        assert_eq!(
            ty.map_or("unknown".to_owned(), |ty| ty.name),
            expected,
            "{code}"
        );
    }
    // Each call in a chain asks for the one before it.
    let chain = "fn f(t: &str) { t".to_owned() + &".trim()".repeat(100) + "; }";
    assert_eq!(last_value(&project(&[("src/lib.rs", &chain)])), "str");
}

/// The type of the last statement in the first file.
fn last_value(project: &Project) -> String {
    value_type(project, first(project))
}

/// The type of the last statement in a file.
fn value_type(project: &Project, id: FileId) -> String {
    let ty = project.type_of(last_place(project, id));
    ty.map_or("unknown".to_owned(), |ty| ty.name)
}

/// The last statement in a file.
fn last_place(project: &Project, id: FileId) -> Place {
    let file = project.file(id);
    let mut last = None;
    for node in file.tree.nodes() {
        if let Kind::Block { body, .. } = file.tree.kind(node) {
            last = body.last().copied().or(last);
        }
    }
    Place {
        file: id,
        node: last.unwrap(),
    }
}

/// `Arc::new(make())` is an `Arc`, but its methods can be those of anything.
#[test]
fn a_type_can_stand_for_an_unknown_one() {
    for (code, outer, known) in [
        ("Arc::new(make())", "Arc", "unknown"),
        ("Arc::new(1_u8)", "Arc", "Arc"),
        ("web::Data::new(make())", "web::Data", "unknown"),
        ("other::Shared::new(make())", "other::Shared", "unknown"),
        ("other::Shared::new(Own)", "other::Shared", "unknown"),
        ("other::Client::new()", "other::Client", "other::Client"),
        (
            "std::process::Command::new(make())",
            "std::process::Command",
            "std::process::Command",
        ),
        ("*Own::new()", "crate::Own", "crate::Own"),
        ("*Points::new()", "crate::Own", "crate::Own"),
    ] {
        let own = "struct Own; impl Own { fn new() -> Own { Own } } struct Points;
            impl Points { fn new() -> Points { Points } }
            impl Deref for Points { fn deref(&self) -> &Own { &OWN } }";
        let project = project(&[("src/lib.rs", &format!("{own} fn f() {{ {code}; }}"))]);
        let place = last_place(&project, first(&project));
        let name = |ty: Option<Type>| ty.map_or("unknown".to_owned(), |ty| ty.name);
        assert_eq!(name(project.outer_type_of(place)), outer, "{code}");
        assert_eq!(name(project.type_of(place)), known, "{code}");
    }
}

/// The type of the last statement, for a package that uses `uuid` and `web`.
fn type_in_package(code: &str) -> String {
    let mut app = package("", "app");
    app.dependencies = ["uuid", "web"].map(str::to_owned).into();
    last_value(&project_of(&[("src/lib.rs", code)], vec![app]))
}

#[test]
fn a_star_does_not_hide_packages() {
    for (code, expected) in [
        (
            "use other::*; use uuid::Uuid; fn f(x: Uuid) { x; }",
            "uuid::Uuid",
        ),
        (
            "use other::*; fn f() { use uuid::Uuid; let x: Uuid; x; }",
            "uuid::Uuid",
        ),
        (
            "use other::*; use std::sync::Arc; fn f(x: Arc<u8>) { x; }",
            "std::sync::Arc",
        ),
        ("use other::*; fn f(x: uuid::Uuid) { x; }", "uuid::Uuid"),
        (
            "use actix_web::*; use web::Query; fn f(x: Query<u8>) { x; }",
            "web::Query",
        ),
        // This `uuid` could be from `other`.
        (
            "use other::*; use uuid2::Uuid; fn f(x: Uuid) { x; }",
            "unknown",
        ),
        ("use other::*; fn f(x: Uuid) { x; }", "unknown"),
        // This one is from your own `a`.
        (
            "use a::*; mod a { pub mod uuid { pub struct Uuid; } } fn f(x: uuid::Uuid) { x; }",
            "app::a::uuid::Uuid",
        ),
    ] {
        assert_eq!(type_in_package(code), expected, "{code}");
    }
    // Without a `Cargo.toml`, nobody knows what a package is.
    let code = "use other::*; use uuid::Uuid; fn f(x: Uuid) { x; }";
    assert_eq!(last_value(&project(&[("src/lib.rs", code)])), "unknown");
}

/// Nobody writes that function, so only its name says what it gives.
#[test]
fn a_derived_default_has_a_type() {
    let page = "#[derive(Default)] pub struct Page { name: String }";
    for (code, expected) in [
        ("fn f() { Page::default(); }", "app::Page"),
        ("fn f() { let page = Page::default(); page; }", "app::Page"),
        ("use Page as P; fn f() { P::default(); }", "app::Page"),
        ("impl Page { fn f() { Self::default(); } }", "app::Page"),
        ("fn f() { Page::other(); }", "unknown"),
        ("fn f() { Other::default(); }", "Other"),
        ("mod page { pub fn new() {} } fn f() { page::default(); }", "unknown"),
        (
            "type Other = other::Page; fn f() { Other::default(); }",
            "other::Page",
        ),
        // Your own can give anything.
        (
            "impl Page { fn default() -> u8 { 1 } } fn f() { Page::default(); }",
            "u8",
        ),
        (
            "macro_rules! make { ($t:ident) => { impl $t { fn default() -> u8 { 1 } } } } make!(Page);
            fn f() { Page::default(); }",
            "u8",
        ),
        (
            "impl Page { #[cfg(a)] fn default() -> u8 { 1 } #[cfg(b)] fn default() -> Self { x() } }
            fn f() { Page::default(); }",
            "unknown",
        ),
    ] {
        assert_eq!(type_in_package(&format!("{page} {code}")), expected, "{code}");
    }
    // It could be from a trait.
    for page in [
        "pub struct Page { name: String }",
        "#[derive(Clone)] #[doc = \"Default\"] pub struct Page { name: String }",
        "trait Make { fn default() -> u8 { 1 } } struct Page; impl Make for Page {}",
        "#[cfg(a)] #[derive(Default)] struct Page(u8); #[cfg(b)] #[derive(Default)] struct Page(u16);",
    ] {
        let code = format!("{page} fn f() {{ Page::default(); }}");
        assert_eq!(type_in_package(&code), "unknown", "{page}");
    }
}

#[test]
fn a_star_import_of_the_standard_library_gives_types() {
    for (code, expected) in [
        (
            "use std::time::*; fn f() { let x = Instant::now(); x; }",
            "std::time::Instant",
        ),
        (
            "use std::time::*; fn f(x: Duration) { x; }",
            "std::time::Duration",
        ),
        (
            "use std::time::*; use other::*; fn f(x: Duration) { x; }",
            "std::time::Duration",
        ),
        (
            "use std::collections::*; fn f(x: HashMap<u8, String>) { x; }",
            "std::collections::HashMap",
        ),
        ("use std::collections::*; fn f(x: Vec<u8>) { x; }", "Vec"),
        (
            "use std::time::*; mod a { pub struct Duration; } use a::*; fn f(x: Page) { x; }",
            "unknown",
        ),
        (
            "use std::time::*; struct Duration; fn f(x: Duration) { x; }",
            "crate::Duration",
        ),
    ] {
        let project = project(&[("src/lib.rs", code)]);
        assert_eq!(last_value(&project), expected, "{code}");
    }
}

#[test]
fn a_star_does_not_hide_what_everyone_uses() {
    for (code, expected) in [
        (
            "use actix_web::web::*; fn f(Query(x): Query<u8>) { x; }",
            "u8",
        ),
        ("use a::*; use b::*; fn f(x: Query<u8>) { x.0; }", "u8"),
        (
            "use a::*; use b::*; fn f(x: Query<u8>) { x.into_inner(); }",
            "u8",
        ),
        (
            "use a::*; use b::*; fn f(l: Vec<Option<String>>) { for x in l { x.unwrap(); } }",
            "String",
        ),
        // An import wins, also if a macro makes what it names.
        (
            "use other::*; use crate::a::Out; mod a { cfg_if! { if #[cfg(unix)] { pub type Out<T> = Result<T, u8>; } } }
            fn f(x: Out<u16>) { x.unwrap(); }",
            "u16",
        ),
        // Your own can hold anything.
        (
            "use a::*; use b::*; mod a { pub struct String; } fn f(x: String) { x; }",
            "app::a::String",
        ),
        (
            "use a::*; mod a { pub struct Query<T>(Vec<T>); } fn f(x: Query<u8>) { x.0; }",
            "Vec",
        ),
        (
            "use a::*; use b::*; mod a { pub struct Query<T>(Vec<T>); } fn f(x: Query<u8>) { x.into_inner(); }",
            "unknown",
        ),
        ("use a::*; use b::*; fn f(x: Other<u8>) { x.0; }", "unknown"),
    ] {
        assert_eq!(type_in_package(code), expected, "{code}");
    }
}

#[test]
fn an_item_of_a_list_has_a_type() {
    for (code, expected) in [
        ("fn f(l: Vec<u8>) { l[0]; }", "u8"),
        ("fn f(l: Vec<u8>) { l[1..]; }", "(list)"),
        ("fn f(l: Vec<u8>) { l[1..][0]; }", "u8"),
        ("fn f(l: HashMap<u8, i64>) { l[0]; }", "i64"),
        ("fn f(x: u8) { let l = vec![x]; l; }", "Vec"),
        ("fn f(x: u8) { let l = vec![x]; l[0]; }", "u8"),
        ("fn f() { let l = vec![other()]; l[0]; }", "unknown"),
        // Your own can give anything.
        (
            "macro_rules! vec { ($x:expr) => { 1 } } fn f(x: u8) { vec![x]; }",
            "unknown",
        ),
    ] {
        assert_eq!(type_in_package(code), expected, "{code}");
    }
}

#[test]
fn a_type_in_an_impl_belongs_to_it() {
    let code = "trait Get { type Out; fn get(self) -> Self::Out; }
        struct A; impl Get for A { type Out = u8; fn get(self) -> Self::Out { 1 } }
        struct B; impl Get for B { type Out = u16; fn get(self) -> Self::Out { 1 } }";
    for (ty, expected) in [("A", "u8"), ("B", "u16")] {
        let code = format!("{code} fn f(x: {ty}) {{ x.get(); }}");
        assert_eq!(type_in_package(&code), expected, "{ty}");
    }
}

/// Each step needs the type of what comes before it, more than once.
#[test]
fn a_long_chain_still_has_a_type() {
    let code = "struct A(Option<String>);
        impl A { fn get(&self) -> Option<&String> { self.0.as_ref() } }
        fn f(a: A) {
            let b = a.get().cloned().unwrap_or_default();
            let c = &b;
            let d = c.clone();
            let e = d.parse::<u32>().unwrap().to_string();
            e;
        }";
    assert_eq!(type_in_package(code), "String");
}

#[test]
fn errors_can_change_but_not_the_value() {
    for (code, expected) in [
        ("x.map_err(E::from).unwrap()", "u8"),
        ("x.ok().unwrap()", "u8"),
        ("x.ok().ok_or(E).context(\"a\").unwrap()", "u8"),
        ("x.inspect_err(|e| log(e)).unwrap()", "u8"),
        ("x.unwrap_err()", "String"),
        ("x.map_err(E::from).unwrap_err()", "E"),
        // Nobody says what this gives, so it is not the `String` from before.
        ("x.map_err(|e| lib::made(e)).unwrap_err()", "unknown"),
        ("x.context(\"a\").unwrap_err()", "unknown"),
    ] {
        let code = format!("fn f(x: Result<u8, String>) {{ {code}; }}");
        assert_eq!(type_in_package(&code), expected, "{code}");
    }
}

#[test]
fn inputs_of_closures_have_the_type_that_the_function_says() {
    for (function, call, expected) in [
        ("fn each(f: impl Fn(u8)) {}", "each(|x| { x; })", "u8"),
        (
            "fn each(n: N, f: impl Fn(N, &Vec<u8>)) {}",
            "each(1, |_, x| { x; })",
            "Vec",
        ),
        (
            "fn each<F: FnMut(u8) + Send>(f: F) {}",
            "each(|x| { x; })",
            "u8",
        ),
        (
            "fn each<F>(f: F) where F: std::ops::FnOnce(u8) -> S {}",
            "each(|x| { x; })",
            "u8",
        ),
        (
            "fn each<F: for<'a> Fn(&'a u8)>(f: F) {}",
            "each(|x| { x; })",
            "u8",
        ),
        (
            "fn each(f: &mut dyn FnMut(u8)) {}",
            "each(&mut |x| { x; })",
            "u8",
        ),
        (
            "fn each(f: fn(u8, fn(i64))) {}",
            "each(|x, y| { x; })",
            "u8",
        ),
        (
            "fn each(f: impl Fn(Option<u8>)) {}",
            "each(|x| { x.unwrap(); })",
            "u8",
        ),
        (
            "fn each(f: impl Fn((i64, u8))) {}",
            "each(|(_, x)| { x; })",
            "u8",
        ),
        (
            "struct S; impl S { fn each(&self, f: impl Fn(u8)) {} }",
            "S.each(|x| { x; })",
            "u8",
        ),
        (
            "struct S; impl S { fn each(&self, f: impl Fn(u8)) {} }",
            "let s: S = s(); s.each(|x| { x; })",
            "u8",
        ),
        (
            "struct S; impl S { fn each(&self, f: impl Fn(u8)) {} }",
            "S::each(&s, |x| { x; })",
            "u8",
        ),
        (
            "fn each<G: Fn(F, fn(i64)), F: Fn(u8)>(f: F) {}",
            "each(|x| { x; })",
            "u8",
        ),
        (
            "fn each<F: Into<Box<dyn Fn(i64)>> + Fn(u8)>(f: F) {}",
            "each(|x| { x; })",
            "u8",
        ),
        (
            "fn each(f: impl Into<Box<dyn Fn(i64)>> + Fn(u8)) {}",
            "each(|x| { x; })",
            "unknown",
        ),
        // It says something else itself.
        ("fn each(f: impl Fn(u8)) {}", "each(|x: i64| { x; })", "i64"),
        // Only the compiler knows these.
        (
            "fn each<T>(f: impl Fn(T)) {}",
            "each(|x| { x; })",
            "unknown",
        ),
        (
            "struct S<T>(T); impl<T> S<T> { fn each(&self, f: impl Fn(T)) {} }",
            "S::each(&s, |x| { x; })",
            "unknown",
        ),
        (
            "#[cfg(a)] fn each(f: impl Fn(u8)) {} #[cfg(b)] fn each(f: impl Fn(S)) {}",
            "each(|x| { x; })",
            "unknown",
        ),
        (
            "fn each(#[cfg(a)] n: N, f: impl Fn(u8)) {}",
            "each(|x| { x; })",
            "unknown",
        ),
        (
            "fn each(f: impl Fn(u8)) {}",
            "each(|_, x| { x; })",
            "unknown",
        ),
        ("fn each(f: impl Other) {}", "each(|x| { x; })", "unknown"),
        ("", "each(|x| { x; })", "unknown"),
        ("", "l.each(|x| { x; })", "unknown"),
    ] {
        let code = format!("{function} fn test<T>() {{ {call}; }}");
        // The closure is the last block, so its `x` is what we look at.
        let found = last_value(&project(&[("src/lib.rs", &code)]));
        assert_eq!(found, expected, "{code}");
    }
}

/// Each closure needs the type of the one around it.
#[test]
fn closures_in_closures_do_not_hang() {
    let method = "struct S; impl S { fn each(&self, f: impl Fn(S)) {} }";
    let start = "s.each(|s| ".repeat(60);
    let end = ")".repeat(60);
    let code = format!("{method} fn test(s: S) {{ {start} {{ s; }} {end}; }}");
    let time = work_time(|| {
        last_value(&project(&[("src/lib.rs", &code)]));
    });
    assert!(time.as_secs() < 5, "{time:?}");
}
