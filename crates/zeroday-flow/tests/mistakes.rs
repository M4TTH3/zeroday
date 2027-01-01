//! What does nothing in a library file of the user is listed, because it looks like good news.

mod support;

use support::described;
use zeroday_ast::{
    Library, Package, RUN_SQL, adds, does, empties, passes_nothing_on, passes_on, safe_for,
    sends_to,
};
use zeroday_flow::Wrong::{
    NeverSure, NoArgument, NoCall, NoType, OnlyFunction, OnlyMethod, SaidTwice, SeveralPackages,
};
use zeroday_flow::{Wrong, mistakes};

fn billing() -> Library {
    Library::rust("billing")
}

fn found(code: &str, library: Library) -> Vec<(&'static str, Wrong)> {
    let project = described(&[("src/main.rs", code)], &[], vec![library]);
    let all = mistakes(&project).into_iter();
    all.map(|mistake| {
        assert_eq!(mistake.file, "billing");
        (mistake.name, mistake.what)
    })
    .collect()
}

#[test]
fn a_typo_is_listed() {
    let library = billing()
        .method("billing::Client::fetch", sends_to(1))
        .method("billing::Client::fetsch", sends_to(1))
        .method("biling::Client::pay", sends_to(1))
        .call("billing::quote", passes_on(0))
        .call("billing::qoute", passes_on(0))
        .call("crate::save", passes_on(0))
        .call("crate::safe", passes_on(0))
        .call("crate::show", passes_nothing_on())
        .call("billing::log!", passes_nothing_on())
        .call("billing::see!", passes_nothing_on())
        .harmless_types(&["billing::Id", "billing::Idd", "billing::Day"])
        .harmless_types(&["crate::Key", "crate::Keys", "billing::Number"]);
    // Nobody calls `show` here, as a server does that.
    let code = "
        use billing::{quote as q, Id};
        struct Key;
        fn save(client: billing::Client, id: Id) {
            client.fetch(q(1));
            client.pay(1);
            billing::see!(1);
            save(client, billing::Number::new());
        }
        pub async fn show(day: billing::Day) {}
    ";
    let expected = [
        ("billing::Client::fetsch", NoCall),
        ("billing::qoute", NoCall),
        ("crate::safe", NoCall),
        ("billing::log!", NoCall),
        ("billing::Idd", NoType),
        ("crate::Keys", NoType),
    ];
    let mut all = found(code, library);
    // Without a `Cargo.toml`, the code can use every package, and `pay` has a type of another one.
    assert_eq!(all.remove(1), ("biling::Client::pay", NoCall));
    assert_eq!(all, expected);
}

/// An entry that is never sure hides nothing, and nobody would know why.
#[test]
fn a_call_that_is_never_sure_is_listed() {
    let quote = || billing().method("billing::Client::quote", safe_for(RUN_SQL));
    for (code, expected) in [
        (
            "fn a(c: billing::Client) { c.quote(1); load().quote(1); }",
            vec![],
        ),
        (
            "fn a() { let c = billing::Client::new(); c.quote(1); }",
            vec![],
        ),
        (
            "fn a() { let c = billing::connect(); c.quote(1); c.quote(2); }",
            vec![("billing::Client::quote", NeverSure(2))],
        ),
        (
            "fn a(c: billing::prelude::Client) { c.quote(1); }",
            vec![("billing::Client::quote", NeverSure(1))],
        ),
        (
            "fn a(c: other::Client) { c.quote(1); }",
            vec![("billing::Client::quote", NoCall)],
        ),
    ] {
        assert_eq!(found(code, quote()), expected, "{code}");
    }
    // What a call does also counts if nobody knows the type, but not for each `get`.
    let fetch = |name| billing().method(name, sends_to(1));
    for (code, library, expected) in [
        (
            "fn a() { let c = load(); c.fetch(1); }",
            fetch("billing::Client::fetch"),
            vec![],
        ),
        (
            "fn a(c: billing::Client) { c.fetch(1); }",
            fetch("billing::Fetch::fetch"),
            vec![],
        ),
        (
            "fn a() { let c = load(); c.get(1); }",
            fetch("billing::Client::get"),
            vec![("billing::Client::get", NeverSure(1))],
        ),
    ] {
        assert_eq!(found(code, library), expected, "{code}");
    }
}

/// A `String` has the method of a trait if the file imports that. Only its name makes it sure.
#[test]
fn a_method_of_a_trait_is_no_mistake() {
    let run = || billing().method("billing::Run::run", sends_to(0));
    let safe = || billing().method("billing::Run::safe", safe_for(RUN_SQL));
    for (before, library, expected) in [
        ("use billing::Run;", run(), vec![]),
        ("use billing::*;", run(), vec![]),
        ("", run(), vec![("billing::Run::run", NoCall)]),
        ("use billing::Run;", safe(), vec![]),
        (
            "use billing::*;",
            safe(),
            vec![("billing::Run::safe", NeverSure(1))],
        ),
        ("", safe(), vec![("billing::Run::safe", NoCall)]),
    ] {
        let code = format!("{before} fn a(b: String) {{ b.run(); b.safe(); }}");
        assert_eq!(found(&code, library), expected, "{before}");
    }
}

#[test]
fn a_number_that_no_call_has_is_listed() {
    let library = || {
        billing()
            .call("billing::quote", passes_on(0).and(passes_on(1)))
            .call("billing::run", does(RUN_SQL, 1))
            .method("billing::Client::fetch", sends_to(7))
            .method("billing::Client::put", adds(2).to(0))
            .method("billing::Client::drop", empties(3))
            .call("billing::log!", passes_on(2))
    };
    let code = "fn a(c: billing::Client) {
        billing::quote(1); billing::run(1, 2); c.fetch(1); c.put(1, 2); c.drop(1);
        billing::log!(1, 2);
    }";
    assert_eq!(
        found(code, library()),
        [
            ("billing::quote", NoArgument(1)),
            ("billing::Client::fetch", NoArgument(7)),
            ("billing::Client::drop", NoArgument(3)),
            ("billing::log!", NoArgument(2)),
        ]
    );
    // Nobody knows what `map` gives it.
    let code = "fn a(c: billing::Client) {
        billing::quote(1, 2); billing::run(1, 2); c.fetch(1, 2, 3, 4, 5, 6, 7); c.put(1, 2);
        c.drop(1, 2, 3); billing::log!(1, 2, 3); list.map(billing::quote);
    }";
    assert_eq!(found(code, library()), []);
}

#[test]
fn a_method_is_not_a_function() {
    let library = || {
        billing()
            .method("billing::quote", passes_on(0))
            .call("billing::Client::fetch", sends_to(1))
            .method("billing::Client::send", sends_to(1))
    };
    let code = "fn a(c: billing::Client) { billing::quote(1); c.fetch(1); c.send(1); }";
    assert_eq!(
        found(code, library()),
        [
            ("billing::quote", OnlyFunction),
            ("billing::Client::fetch", OnlyMethod)
        ]
    );
    let code = "fn a(c: billing::Client) {
        c.fetch(1); billing::Client::fetch(&c, 1);
        c.send(1); billing::Client::send(&c, 1);
    }";
    assert_eq!(found(code, library()), [("billing::quote", NoCall)]);
}

#[test]
fn two_entries_for_one_call_are_listed() {
    let library = |effect| {
        billing()
            .call("crate::a::quote", passes_on(0))
            .call("crate::short", effect)
    };
    let code = "mod a { pub fn quote(a: &str) {} } pub use a::quote as short; fn b() { short(1); }";
    assert_eq!(
        found(code, library(passes_nothing_on())),
        [("crate::a::quote", SaidTwice("crate::short"))]
    );
    assert_eq!(found(code, library(passes_on(0))), []);
}

#[test]
fn a_name_that_two_packages_have_is_listed() {
    let package = |name: &str| Package {
        name: name.to_owned(),
        folder: name.to_owned(),
        ..Package::default()
    };
    let code = "pub fn count(a: &str) -> usize { 1 } fn b() { count(1); }";
    let files = [("a/src/lib.rs", code), ("b/src/lib.rs", code)];
    let library = |name| billing().call(name, passes_nothing_on());
    let wrong = |name| {
        let packages = [package("a"), package("b")];
        let project = described(&files, &packages, vec![library(name)]);
        let all = mistakes(&project).into_iter();
        all.map(|mistake| mistake.what).collect::<Vec<_>>()
    };
    assert_eq!(wrong("crate::count"), [SeveralPackages]);
    assert_eq!(wrong("a::count"), []);
}
