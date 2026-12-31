//! Checks what a rule can ask about a package.

mod support;

use support::{messages, run_once};
use zeroday::check;
use zeroday::sdk::{Code, FileCx, Findings, Package, Plugin, ProjectCx};

const SHOP: &str = r#"
[package]
name = "my-shop"
[features]
default = ["web"]
web = ["dep:axum"]
"fast-hash" = []
[dependencies]
axum = { version = "0.8", optional = true }
redis = { version = "1", optional = true }
tokio-util = "0.7"
kit = { path = "kit" }
[target.'cfg(unix)'.dependencies]
libc = "0.2"
[dev-dependencies]
insta = "1"
[build-dependencies]
cc = "1"
"#;

const FILES: &[(&str, &str)] = &[
    ("Cargo.toml", SHOP),
    ("src/lib.rs", "pub mod a { pub fn it() {} }"),
    ("build.rs", "fn it() {}"),
    ("src/bin/tool.rs", "fn it() {}"),
    (
        "kit/Cargo.toml",
        "[package]\nname = \"kit\"\n[lib]\nname = \"core_kit\"",
    ),
    ("kit/src/lib.rs", "pub fn it() {}"),
];

/// What `tell` says for each `it`, with its file.
fn about_it(files: &[(&str, &str)], tell: fn(Option<Package>) -> String) -> Vec<String> {
    let rule = move |cx: ProjectCx, out: &mut Findings| {
        for function in cx.functions() {
            let told = tell(function.package());
            out.report(function, format!("{} {told}", function.file()));
        }
    };
    let found = run_once(files, rule).into_iter();
    let mut found: Vec<String> = found.map(|one| one.message().to_owned()).collect();
    found.sort();
    found
}

#[test]
fn code_is_in_a_package() {
    let name = |package: Option<Package>| {
        package.map_or("none".to_owned(), |package| {
            format!("{} in '{}'", package.name(), package.folder())
        })
    };
    let expected = [
        "build.rs my-shop in ''",
        "kit/src/lib.rs kit in 'kit'",
        "src/bin/tool.rs my-shop in ''",
        "src/lib.rs my-shop in ''",
    ];
    assert_eq!(about_it(FILES, name), expected);
    assert_eq!(
        about_it(&[("src/lib.rs", "fn it() {}")], name),
        ["src/lib.rs none"]
    );
    // This is only a list of packages.
    let files = [("Cargo.toml", "[workspace]"), ("src/lib.rs", "fn it() {}")];
    assert_eq!(about_it(&files, name), ["src/lib.rs none"]);
}

/// Says the folder of the package for each function, also in tests.
struct Folders;

impl Plugin for Folders {
    fn id(&self) -> &'static str {
        "folders"
    }

    fn include_tests(&self) -> bool {
        true
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for function in cx.functions() {
            let folder = function.package().map_or("none", Package::folder);
            out.report(function, format!("{} {folder}", function.file()));
        }
    }
}

fn folders(files: &[(&str, &str)]) -> Vec<String> {
    let add = |check: zeroday::Check, (path, text): &(&str, &str)| check.file(path, text);
    let found = files.iter().fold(check(Folders), add).run().into_iter();
    let mut found: Vec<String> = found.map(|one| one.message().to_owned()).collect();
    found.sort();
    found
}

/// Some put their tests in a package of their own, in the folder `tests` of another one.
#[test]
fn a_package_can_be_in_the_folder_of_another() {
    let app = |line: &str| format!("[package]\nname = \"app\"\n{line}");
    let tests = "[package]\nname = \"app-tests\"\n[[test]]\nname = \"all\"\npath = \"all.rs\"";
    let listed = "autotests = false\n[[test]]\nname = \"all\"\npath = \"tests/all.rs\"";
    let own = "app/tests";
    for (line, inner, expected) in [
        ("autotests = false", Some(tests), own),
        ("", Some(tests), own),
        (listed, Some(tests), own),
        // Here cargo does not know the file, but somebody can still forget the line for it.
        (
            "autotests = false",
            Some("[package]\nname = \"app-tests\""),
            own,
        ),
        ("autotests = false", None, "app"),
        ("autotests = false\n[[test]]\nname = \"all\"", None, "app"),
        ("", None, "app"),
    ] {
        let app = app(line);
        let mut files = vec![
            ("app/Cargo.toml", app.as_str()),
            ("app/src/lib.rs", ""),
            ("app/tests/all.rs", "mod help; fn it() {}"),
            ("app/tests/help/mod.rs", "pub fn help() {}"),
        ];
        files.extend(inner.map(|inner| ("app/tests/Cargo.toml", inner)));
        let expected = [
            format!("app/tests/all.rs {expected}"),
            format!("app/tests/help/mod.rs {expected}"),
        ];
        assert_eq!(folders(&files), expected, "{line} {inner:?}");
    }
    // The library uses a file of the other package too.
    let files = [
        ("a/Cargo.toml", "[package]\nname = \"a\""),
        (
            "a/src/lib.rs",
            "#[path = \"../../b/src/shared.rs\"] mod shared;",
        ),
        ("b/Cargo.toml", "[package]\nname = \"b\""),
        ("b/src/lib.rs", "mod shared;"),
        ("b/src/shared.rs", "pub fn it() {}"),
    ];
    assert_eq!(folders(&files), ["b/src/shared.rs b"]);
}

/// With `autobins = false`, only the programs in the `Cargo.toml` count.
#[test]
fn programs_can_be_listed() {
    let names = |line: &str| {
        let rule = |cx: ProjectCx, out: &mut Findings| {
            for function in cx.functions() {
                out.report(function, function.full_names().join(" "));
            }
        };
        let app = format!("[package]\nname = \"app\"\n{line}");
        let files = [
            ("Cargo.toml", app.as_str()),
            ("src/lib.rs", ""),
            ("src/bin/tool.rs", "mod part;"),
            ("src/bin/part.rs", "pub fn it() {}"),
        ];
        let found = run_once(&files, rule).into_iter();
        found
            .map(|one| one.message().to_owned())
            .collect::<Vec<_>>()
    };
    let tool = "[[bin]]\nname = \"tool\"";
    // Each file in `src/bin` is a program, and here it is a part of another one too.
    assert_eq!(names(""), ["app::bin::part::it app::bin::tool::part::it"]);
    assert_eq!(
        names(&format!("autobins = false\n{tool}")),
        ["app::bin::tool::part::it"]
    );
}

#[test]
fn a_package_says_what_it_needs() {
    let rule = |cx: ProjectCx, out: &mut Findings| {
        let packages = cx.packages();
        assert_eq!(packages.len(), 2);
        assert_ne!(packages[0], packages[1]);
        let shop = packages[0];
        let lists = [
            shop.features(),
            shop.dependencies(),
            shop.dev_dependencies(),
            shop.build_dependencies(),
            packages[1].dependencies(),
        ];
        let lists = lists.map(|list| list.join(" "));
        out.report(cx.functions()[0], lists.join(" | "));
    };
    let expected = "default fast-hash redis web | axum kit libc redis tokio_util | insta | cc | ";
    assert_eq!(run_once(FILES, rule)[0].message(), expected);
}

/// The one thing that nobody could ask before: whether a feature is there.
#[test]
fn a_feature_can_have_the_wrong_name() {
    let rule = |cx: FileCx, out: &mut Findings| {
        for code in cx.find(|code| code.name() == "feature") {
            let name = code.value().and_then(Code::quoted);
            let known = code.package().map(Package::features);
            let is_known = |(name, known): (&str, &[String])| known.iter().any(|one| one == name);
            if !name.zip(known).is_some_and(is_known) {
                out.report(code, name.unwrap_or("none"));
            }
        }
    };
    let code = "#![cfg(feature = \"wbe\")] #[cfg(feature = \"web\")] fn a() {}
        #[cfg(any(unix, feature = \"axum\"))] fn b() {} #[cfg(not(feature = \"redis\"))] fn c() {}";
    let files = [("Cargo.toml", SHOP), ("src/lib.rs", code)];
    assert_eq!(messages(&files, rule), ["wbe", "axum"]);
}
