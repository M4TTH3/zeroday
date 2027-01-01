//! Checks which pieces of code can be in one build, and that calls go by it.

mod support;

use support::{goes_to, project, targets};
use zeroday_ast::{Kind, Package, Place, Project};

/// Where the function with this name is.
fn function(project: &Project, wanted: &str) -> Place {
    let mut found = None;
    for (id, file) in project.files() {
        let tree = &file.tree;
        for node in tree.nodes() {
            if let Kind::Function { name, .. } = tree.kind(node)
                && tree.text(*name) == wanted
            {
                found = Some(Place { file: id, node });
            }
        }
    }
    found.unwrap()
}

/// Whether the functions `a` and `b` can be in one build, asked from both sides.
fn are_together(files: &[(&str, &str)]) -> Option<bool> {
    let project = project(files);
    let (a, b) = (function(&project, "a"), function(&project, "b"));
    let found = project.are_together(a, b);
    assert_eq!(project.are_together(b, a), found);
    // The answer for all code with the same conditions is kept.
    assert_eq!(project.are_together(a, b), found);
    found
}

#[test]
fn some_code_is_never_in_one_build() {
    for (a, b, expected) in [
        ("", "", Some(true)),
        ("feature = \"x\"", "", Some(true)),
        ("feature = \"x\"", "feature = \"y\"", Some(true)),
        ("feature = \"x\"", "not(feature = \"x\")", Some(false)),
        ("not(feature = \"x\")", "not(feature = \"x\")", Some(true)),
        (
            "all(feature = \"x\", feature = \"y\")",
            "not(feature = \"y\")",
            Some(false),
        ),
        (
            "any(feature = \"x\", feature = \"y\")",
            "not(feature = \"y\")",
            Some(true),
        ),
        ("unix", "windows", Some(false)),
        ("unix", "not(windows)", Some(true)),
        ("not(unix)", "not(windows)", Some(true)),
        ("target_family = \"unix\"", "windows", Some(false)),
        (
            "target_os = \"linux\"",
            "target_os = \"macos\"",
            Some(false),
        ),
        ("target_os = \"linux\"", "unix", Some(true)),
        ("target_os = \"linux\"", "windows", Some(false)),
        ("target_os = \"windows\"", "unix", Some(false)),
        ("target_os = \"windows\"", "windows", Some(true)),
        ("windows", "not(target_os = \"windows\")", Some(false)),
        (
            "target_vendor = \"apple\"",
            "target_os = \"linux\"",
            Some(false),
        ),
        (
            "target_vendor = \"apple\"",
            "target_os = \"ios\"",
            Some(true),
        ),
        ("target_vendor = \"apple\"", "windows", Some(false)),
        ("target_vendor = \"apple\"", "not(unix)", Some(false)),
        (
            "target_arch = \"x86\"",
            "target_arch = \"arm\"",
            Some(false),
        ),
        (
            "target_feature = \"sse2\"",
            "target_feature = \"avx\"",
            Some(true),
        ),
        ("target_os = \"new\"", "windows", Some(true)),
        ("test", "not(test)", Some(false)),
        // This is in no build at all.
        ("any()", "", Some(false)),
        // With more options than we try, both sides still ask for the same one.
        (
            "all(a, b, c, d, e, f, g, h, i, feature = \"x\")",
            "all(j, k, l, not(feature = \"x\"))",
            Some(false),
        ),
        (
            "all(a, b, c, d, e, f, g, h, i)",
            "all(j, k, l, not(m))",
            Some(true),
        ),
        // Nobody tries all ways for ten of them.
        (
            "all(any(a, not(b)), any(c, not(d)), any(e, not(f)), any(g, not(h)), any(i, not(j)))",
            "not(all(a, b, c, d, e, f, g, h, i, j))",
            None,
        ),
    ] {
        let line = |condition: &str| match condition {
            "" => String::new(),
            _ => format!("#[cfg({condition})]"),
        };
        let code = format!("{} fn a() {{}} {} fn b() {{}}", line(a), line(b));
        assert_eq!(are_together(&[("src/lib.rs", &code)]), expected, "{code}");
    }
}

#[test]
fn everything_around_the_code_counts() {
    let lib = "#[cfg(unix)] mod sys; #[cfg(windows)] #[path = \"win.rs\"] mod sys; mod all;";
    let sys = "pub fn a() {}";
    for (all, expected) in [
        ("fn b() {}", Some(true)),
        ("#[cfg(windows)] mod inner { fn b() {} }", Some(false)),
        (
            "#[cfg(unix)] mod inner { #[cfg(test)] fn b() {} }",
            Some(true),
        ),
        (
            "cfg_if! { if #[cfg(unix)] { fn c() {} } else { fn b() {} } }",
            Some(false),
        ),
        ("cfg_net! { fn b() {} }", None),
    ] {
        let files = [
            ("src/lib.rs", lib),
            ("src/sys.rs", sys),
            ("src/all.rs", all),
        ];
        assert_eq!(are_together(&files), expected, "{all}");
    }
}

#[test]
fn a_call_goes_to_what_is_there_with_it() {
    let make = "#[cfg(feature = \"new\")] fn make() {} #[cfg(not(feature = \"new\"))] mod old { pub fn make() {} }
        #[cfg(not(feature = \"new\"))] use old::make;";
    for (code, name, expected) in [
        (
            "#[cfg(feature = \"new\")] fn f() { make(); }",
            "make",
            &["sure make"][..],
        ),
        (
            "#[cfg(not(feature = \"new\"))] fn f() { make(); }",
            "make",
            &["sure old::make"],
        ),
        (
            "fn f() { #[cfg(feature = \"new\")] make(); }",
            "make",
            &["sure make"],
        ),
        (
            "fn f() { make(); }",
            "make",
            &["sure make", "sure old::make"],
        ),
        // The import leads there through another one.
        (
            "mod a { pub use super::b::*; } mod b { pub fn g() {} }
            #[cfg(unix)] use a::g; #[cfg(windows)] use b::g; #[cfg(unix)] fn f() { g(); }",
            "g",
            &["sure b::g"],
        ),
        (
            "mod a { pub use super::m::*; } mod m { pub use super::c::*; } mod c { pub use super::b::*; } mod b { pub fn g() {} }
            #[cfg(unix)] use a::g; #[cfg(windows)] use b::g; #[cfg(unix)] fn f() { g(); }",
            "g",
            &["sure b::g"],
        ),
        (
            "mod a { pub use super::m::g; } mod m { pub use super::c::h as g; } mod c { pub use super::b::g as h; } mod b { pub fn g() {} }
            #[cfg(unix)] use a::*; #[cfg(windows)] use b::g; #[cfg(unix)] fn f() { g(); }",
            "g",
            &["sure b::g"],
        ),
        // What `a` calls `g` has another name where it is.
        (
            "mod a { pub use super::m::g; } mod m { pub use super::c::i as g; } mod c { pub use super::b::h as i; } mod b { pub fn h() {} }
            #[cfg(unix)] use a::g; #[cfg(windows)] use b::h as g; #[cfg(unix)] fn f() { g(); }",
            "g",
            &["sure b::h"],
        ),
        // `use a::h as g` never leads to the `g` in there, and the other import is not there.
        (
            "mod a { #[cfg(windows)] pub use lib::*; #[cfg(unix)] pub use self::b::*; #[cfg(unix)] mod b { pub fn g() {} pub fn h() {} } }
            #[cfg(windows)] use a::g; #[cfg(unix)] use a::h as g; fn f() { g(); }",
            "g",
            &["sure a::b::h"],
        ),
        // It is right there, and needs no import.
        (
            "mod a { pub fn g() {} #[cfg(windows)] pub use super::a::*; #[cfg(unix)] fn f() { g(); } }",
            "g",
            &["sure a::g"],
        ),
        // Another package decides for itself.
        (
            "#[cfg(unix)] fn g() {} #[cfg(windows)] fn f() { g(); }",
            "g",
            &[],
        ),
    ] {
        assert_eq!(goes_to(&format!("{make} {code}"), name), expected, "{code}");
    }
}

/// A feature can be off in the package that somebody uses, and on in the one that uses it.
#[test]
fn a_feature_is_only_for_one_package() {
    let read = |path: &str, code: &str| (path.to_owned(), zeroday_rust::read(code.to_owned()));
    for (condition, other, expected) in [
        ("feature = \"x\"", "not(feature = \"x\")", Some(true)),
        ("unix", "windows", Some(false)),
    ] {
        let files = vec![
            read(
                "one/src/lib.rs",
                &format!("#[cfg({condition})] pub fn a() {{}}"),
            ),
            read(
                "two/src/lib.rs",
                &format!("#[cfg({other})] pub fn b() {{}}"),
            ),
        ];
        let package = |name: &str| Package {
            folder: name.to_owned(),
            name: name.to_owned(),
            ..Package::default()
        };
        let project = Project::new(
            files,
            vec![package("one"), package("two")],
            zeroday_libraries::known(),
        );
        let (a, b) = (function(&project, "a"), function(&project, "b"));
        assert_eq!(project.are_together(a, b), expected, "{condition}");
    }
}

/// Tests in `tests/` and in `main.rs` use the library the way everybody else does, so it is
/// built without `test` for them.
#[test]
fn the_tests_of_another_crate_use_the_normal_library() {
    let lib = "#[cfg(not(test))] pub fn a() {} #[cfg(test)] mod tests { fn c() {} }";
    let test = "#[test] fn b() { app::a(); }";
    let app = Package {
        name: "app".to_owned(),
        ..Package::default()
    };
    for (path, expected) in [
        ("tests/all.rs", Some(true)),
        ("src/main.rs", Some(true)),
        ("src/inner.rs", Some(false)),
    ] {
        let lib = match path {
            "src/inner.rs" => format!("mod inner; {lib}"),
            _ => lib.to_owned(),
        };
        let files = [("src/lib.rs", lib.as_str()), (path, test)];
        let read =
            |(path, code): (&str, &str)| (path.to_owned(), zeroday_rust::read(code.to_owned()));
        let files = files.into_iter().map(read).collect();
        let project = Project::new(files, vec![app.clone()], zeroday_libraries::known());
        let (a, b) = (function(&project, "a"), function(&project, "b"));
        assert_eq!(project.are_together(a, b), expected, "{path}");
    }
}

/// Two files can be the same module, and only one of them says when its imports are there.
#[test]
fn every_file_of_a_module_can_bring_a_function() {
    let lib = "mod a { pub fn go() {} } #[cfg(unix)] #[path = \"unix.rs\"] mod sys;
        #[cfg(windows)] #[path = \"win.rs\"] mod sys;";
    let call = |system: &str| format!("{lib} #[cfg({system})] fn f() {{ sys::go(); }}");
    for (unix, windows, system, expected) in [
        ("pub use crate::a::go;", "", "unix", 1),
        ("pub use crate::a::go;", "", "windows", 0),
        (
            "pub use crate::a::go;",
            "#[cfg(x)] pub use crate::a::go;",
            "unix",
            1,
        ),
        (
            "pub use crate::a::go;",
            "#[cfg(x)] pub use crate::a::go;",
            "windows",
            1,
        ),
    ] {
        let lib = call(system);
        let project = project(&[
            ("src/lib.rs", &lib),
            ("src/unix.rs", unix),
            ("src/win.rs", windows),
        ]);
        let (file, tree) = project
            .files()
            .next()
            .map(|(id, file)| (id, &file.tree))
            .unwrap();
        let is_call = |&node: &zeroday_ast::NodeId| matches!(tree.kind(node), Kind::Call { .. });
        let node = tree.nodes().find(is_call).unwrap();
        let found = project
            .calls()
            .targets_of_call(&project, Place { file, node });
        assert_eq!(found.functions.len(), expected, "{unix} {windows} {system}");
    }
}

/// Each of the calls has the name of each function, and all have their own condition.
#[test]
fn many_conditions_are_compared_fast() {
    let functions = (0..200).map(|x| format!("#[cfg(target_arch = \"a{x}\")] fn go() {{}}\n"));
    let calls = (0..600).map(|x| {
        let (arch, other) = (x % 200, x % 7);
        format!("#[cfg(all(target_arch = \"a{arch}\", not(feature = \"g{other}\")))] go();\n")
    });
    let (functions, calls): (String, String) = (functions.collect(), calls.collect());
    let found = targets(
        &[("src/lib.rs", &format!("{functions} fn f() {{ {calls} }}"))],
        "go",
    );
    assert_eq!(found, ["sure go 200"]);
}
