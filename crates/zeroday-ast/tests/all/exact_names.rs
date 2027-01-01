//! Names that are surely the one that a user wrote into a library file.

use crate::support;
use zeroday_ast::{Kind, Package, Place, Project};

/// Whether the last call in the first file is exactly this one.
fn is_exact(files: &[(&str, &str)], wanted: &str) -> bool {
    let project = support::project(files);
    project.is_exactly_named(last_call(&project), wanted)
}

fn last_call(project: &Project) -> Place {
    let (file, code) = project.files().next().unwrap();
    let is_call = |&node: &_| {
        let kind = code.tree.kind(node);
        matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. })
    };
    let node = code.tree.nodes().filter(is_call).last().unwrap();
    Place { file, node }
}

#[test]
fn the_whole_name_is_compared() {
    for (code, wanted, expected) in [
        ("fn a() { billing::quote(1); }", "billing::quote", true),
        (
            "fn a() { acme::billing::quote(1); }",
            "billing::quote",
            false,
        ),
        ("fn a() { quote(1); }", "billing::quote", false),
        (
            "use billing::quote as q; fn a() { q(1); }",
            "billing::quote",
            true,
        ),
        (
            "use billing::*; fn a() { quote(1); }",
            "billing::quote",
            true,
        ),
        (
            "use billing::*; use other::*; fn a() { quote(1); }",
            "billing::quote",
            false,
        ),
        (
            "#[cfg(a)] use billing::quote; #[cfg(not(a))] use other::quote; fn a() { quote(1); }",
            "billing::quote",
            false,
        ),
        (
            "mod b { pub fn f() {} } fn a() { b::f(); }",
            "crate::b::f",
            true,
        ),
        (
            "mod b { pub fn f() {} } fn a() { b::f(); }",
            "crate::f",
            false,
        ),
        (
            "fn a() { core::convert::identity(1); }",
            "std::convert::identity",
            true,
        ),
        (
            "fn a(c: billing::Client) { c.fetch(1); }",
            "billing::Client::fetch",
            true,
        ),
        (
            "fn a(c: x::billing::Client) { c.fetch(1); }",
            "billing::Client::fetch",
            false,
        ),
        (
            "fn a(c: Arc<billing::Client>) { c.fetch(1); }",
            "billing::Client::fetch",
            true,
        ),
        // That is the one of the `Option`.
        (
            "fn a(c: Option<billing::Client>) { c.take(); }",
            "billing::Client::take",
            false,
        ),
        (
            "fn a(c: billing::Client) { c.take(); }",
            "billing::Client::take",
            true,
        ),
    ] {
        assert_eq!(
            is_exact(&[("src/lib.rs", code)], wanted),
            expected,
            "{code} {wanted}"
        );
    }
}

#[test]
fn a_name_of_several_packages_is_for_none_of_them() {
    let code = "pub fn load() {} fn a() { load(); }";
    let package = |name: &str| Package {
        name: name.to_owned(),
        folder: name.to_owned(),
        ..Package::default()
    };
    let of = |files: &[(&str, &str)]| {
        let read = files
            .iter()
            .map(|&(path, code)| (path.to_owned(), zeroday_rust::read(code.to_owned())));
        let packages = vec![package("one"), package("two")];
        Project::new(read.collect(), packages, zeroday_libraries::known())
    };
    let both = of(&[("one/src/lib.rs", code), ("two/src/lib.rs", code)]);
    assert!(both.is_in_several_packages("crate::load"));
    assert!(!both.is_exactly_named(last_call(&both), "crate::load"));
    assert!(both.is_exactly_named(last_call(&both), "one::load"));
    assert_eq!(both.exactly_named("crate::load"), []);
    assert_eq!(both.exactly_named("two::load").len(), 1);

    let only = of(&[("one/src/lib.rs", code), ("two/src/lib.rs", "fn b() {}")]);
    assert!(!only.is_in_several_packages("crate::load"));
    assert!(only.is_exactly_named(last_call(&only), "crate::load"));
    assert!(!only.is_in_several_packages("billing::load"));
}

#[test]
fn every_file_knows_where_its_program_starts() {
    let project = support::project(&[
        ("src/main.rs", "mod a; mod shared;"),
        ("src/lib.rs", "mod shared;"),
        ("src/a.rs", "mod b;"),
        ("src/a/b.rs", ""),
        ("src/shared.rs", ""),
    ]);
    let path = |id| project.file(id).path.as_str();
    let starts = |wanted: &str| {
        let (id, _) = project.files().find(|&(id, _)| path(id) == wanted).unwrap();
        let mut starts: Vec<_> = project.starts_of(id).into_iter().map(path).collect();
        starts.sort_unstable();
        starts
    };
    assert_eq!(starts("src/a/b.rs"), ["src/main.rs"]);
    assert_eq!(starts("src/shared.rs"), ["src/lib.rs", "src/main.rs"]);
    assert_eq!(starts("src/main.rs"), ["src/main.rs"]);
}

#[test]
fn a_macro_has_the_name_of_its_module() {
    let names = |code: &str| {
        let project = support::project(&[("src/lib.rs", code)]);
        let at = project.macros("clean")[0];
        let names = project.names_of_macro("clean", at);
        names
            .iter()
            .map(|name| project.is_exactly(name, "crate::text::clean"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names("mod text { macro_rules! clean { () => {} } }"),
        [true]
    );
    assert_eq!(
        names("macro_rules! clean { () => {} } mod text {}"),
        [false]
    );
    // Everybody gets this one from the top of the package.
    let exported = "mod text { #[macro_export] macro_rules! clean { () => {} } }";
    assert_eq!(names(exported), [false]);
}
