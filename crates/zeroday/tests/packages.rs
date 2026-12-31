//! Checks what a rule can ask about a package.

mod support;

use support::{messages, run_once};
use zeroday::sdk::{Code, FileCx, Findings, Package, ProjectCx};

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
