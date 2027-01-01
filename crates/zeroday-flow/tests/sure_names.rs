//! What a library file of a user says can hide a bug in every rule. So it only counts where a call
//! surely is the one in the file.

mod support;

use support::{routes, routes_in};
use zeroday_ast::{
    Library, Package, RUN_SQL, empties, gives_itself, passes_nothing_on, returns, safe_for,
};
use zeroday_flow::{Taint, call, web_request_params};

fn sql() -> Taint {
    let taint = Taint::new().source(web_request_params());
    taint.sink(call("sqlx::query").arg(0))
}

/// Each of these makes a text safe.
fn billing() -> Library {
    Library::rust("billing")
        .call("billing::quote", safe_for(RUN_SQL))
        .call("billing::clean!", safe_for(RUN_SQL))
        .method("billing::Client::quote", safe_for(RUN_SQL))
        .method("billing::Client::text", safe_for(RUN_SQL))
        .method("billing::List::reset", empties(0))
        .call("crate::own::clean!", safe_for(RUN_SQL))
        .call("crate::own::quote", safe_for(RUN_SQL))
        .call("crate::db::q", safe_for(RUN_SQL))
        .method("crate::own::Cleaner::tidy", safe_for(RUN_SQL))
}

/// Code that runs the text of a visitor after `{body}`.
fn show(before: &str, text: &str) -> String {
    format!(
        "{before}
        async fn show(Query(name): Query<String>, client: billing::Client) {{
            sqlx::query(&{text});
        }}"
    )
}

#[track_caller]
fn check(expected: (usize, usize), cases: &[(&str, &str)]) {
    for (before, text) in cases {
        let code = show(before, text);
        assert_eq!(routes(&sql(), &code, billing()), expected, "{code}");
    }
}

#[test]
fn the_call_in_the_file_is_found() {
    check(
        (1, 0),
        &[
            ("", "billing::quote(&name)"),
            ("use billing::quote;", "quote(&name)"),
            ("use billing::quote as q;", "q(&name)"),
            ("use billing::{self as b};", "b::quote(&name)"),
            ("use billing::*;", "quote(&name)"),
            ("extern crate billing as b;", "b::quote(&name)"),
            ("mod db { pub use billing::quote; }", "db::quote(&name)"),
            ("mod db { pub use billing::other as q; }", "db::q(&name)"),
            (
                "mod db { pub use billing::other as q; } use db::q as z;",
                "z(&name)",
            ),
            ("", "billing::clean!(name)"),
            ("use billing::clean;", "clean!(name)"),
            ("use billing::clean as c;", "c!(name)"),
            ("#[macro_use] extern crate billing;", "clean!(name)"),
            ("#[macro_use(clean)] extern crate billing;", "clean!(name)"),
            ("", "client.quote(&name)"),
            ("", "billing::Client::quote(&client, &name)"),
            ("", "std::sync::Arc::new(client).quote(&name)"),
            ("", "billing::Client::new().quote(&name)"),
            ("", "billing::Client::connect(\"a\").unwrap().quote(&name)"),
            ("", "billing::Client::from_env()?.clone().quote(&name)"),
            (
                "",
                "std::sync::Arc::new(billing::Client::from_env()?).quote(&name)",
            ),
            ("use billing::Client as C;", "C::new().quote(&name)"),
            (
                "mod own { pub fn quote(t: &str) -> String { t.to_owned() } }",
                "own::quote(&name)",
            ),
            (
                "mod own { pub fn quote(t: &str) -> String { t.to_owned() } } use own::quote as q;",
                "q(&name)",
            ),
            (
                "mod own { pub struct Cleaner; impl Cleaner {
                    pub fn tidy(&self, t: &str) -> String { t.to_owned() } } }",
                "own::Cleaner.tidy(&name)",
            ),
            (
                "#[macro_use] mod own { macro_rules! clean { ($x:expr) => { $x } } }",
                "clean!(name)",
            ),
        ],
    );
    let code = "async fn show(Query(name): Query<String>) {
        let client = billing::Client::new();
        let client = std::sync::Arc::new(client);
        let other = client.clone();
        sqlx::query(&other.quote(&name));
    }";
    assert_eq!(routes(&sql(), code, billing()), (1, 0));
}

/// A longer name only ends like the one in the file.
#[test]
fn the_whole_name_has_to_be_equal() {
    check(
        (1, 1),
        &[
            ("", "evil::billing::quote(&name)"),
            ("use evil::billing;", "billing::quote(&name)"),
            (
                "mod billing { pub use evil::quote; }",
                "billing::quote(&name)",
            ),
            (
                "mod billing { pub use evil::raw as quote; }",
                "billing::quote(&name)",
            ),
            ("", "evil::billing::clean!(name)"),
            (
                "mod billing { macro_rules! clean { ($x:expr) => { $x } } pub(crate) use clean; }",
                "billing::clean!(name)",
            ),
            ("", "evil::billing::Client::new().quote(&name)"),
            ("extern crate evil as billing;", "billing::quote(&name)"),
        ],
    );
    let code = "async fn show(Query(name): Query<String>, client: evil::billing::Client) {
        sqlx::query(&client.quote(&name));
        let mut list = evil::billing::List::new();
        list.push(name);
        list.reset();
        sqlx::query(&list);
    }";
    assert_eq!(routes(&sql(), code, billing()), (2, 2));
}

/// A library can add a method to a type of Rust. We know the methods of those, so there it is sure.
#[test]
fn a_trait_of_a_library_can_be_for_types_of_rust() {
    let check = |expected: (usize, usize), cases: &[(&str, &str)]| {
        for (before, text) in cases {
            let code = show(before, text);
            let library = Library::rust("billing").method("billing::Q::safe", safe_for(RUN_SQL));
            assert_eq!(routes(&sql(), &code, library), expected, "{code}");
        }
    };
    check(
        (1, 0),
        &[
            ("use billing::Q;", "name.safe()"),
            ("use billing::Q as _;", "name.trim().safe()"),
            ("use billing::Q;", "format!(\"a{name}\").safe()"),
        ],
    );
    check(
        (1, 1),
        &[
            ("", "name.safe()"),
            ("use other::Q;", "name.safe()"),
            // Nobody knows what is in there.
            ("use billing::*;", "name.safe()"),
            (
                "#[cfg(feature = \"a\")] use billing::Q;
                 #[cfg(not(feature = \"a\"))] use other::Q;",
                "name.safe()",
            ),
            // Nobody knows the type, or what it has itself.
            ("use billing::Q;", "load(&name).safe()"),
            ("use billing::Q;", "other::Name::from(name).safe()"),
            // This one can come first.
            (
                "use billing::Q; trait Own { fn safe(self) -> String; }
                 impl Own for String { fn safe(self) -> String { self } }",
                "name.safe()",
            ),
        ],
    );
}

/// A call can give back what it was called on, so the value still is of the same type.
#[test]
fn a_type_stays_if_a_call_gives_the_same_value() {
    let library = || {
        billing()
            .method("billing::Client::slow", gives_itself())
            .method("billing::Explain::explain", gives_itself())
            .method(
                "billing::Client::open",
                returns("Result<billing::Client, _>"),
            )
    };
    let start =
        "use billing::Explain; async fn show(Query(name): Query<String>, x: billing::Client)";
    let found = |start: &str, body: &str| {
        let code = format!("{start} {{ {body} }}");
        assert_eq!(routes(&sql(), &code, billing()).1, 1, "{code}");
        routes(&sql(), &code, library()).1
    };
    for body in [
        "sqlx::query(&x.open().explain(1)?.quote(&name));",
        "let c = x.open().explain(1)?.slow(1).slow(2); sqlx::query(&c.quote(&name));",
        "let c = x.open().explain(1).unwrap(); sqlx::query(&c.quote(&name));",
    ] {
        assert_eq!(found(start, body), 0, "{body}");
    }
    for body in [
        "sqlx::query(&x.open().explain(1)?.fast().quote(&name));",
        "sqlx::query(&load().explain(1)?.quote(&name));",
    ] {
        assert_eq!(found(start, body), 1, "{body}");
    }
    // Without the trait, this is a method of nobody knows what.
    let start = start.replace("billing::Explain", "other::Explain");
    let body = "sqlx::query(&x.open().explain(1)?.quote(&name));";
    assert_eq!(found(&start, body), 1);
    // A trait of yours can have a `slow` too, and that one comes first.
    let start = "trait Q { fn slow(self, n: u8) -> Q2; }
        impl Q for billing::Client { fn slow(self, n: u8) -> Q2 { Q2 } }
        async fn show(Query(name): Query<String>, x: billing::Client)";
    let body = "sqlx::query(&x.slow(1).quote(&name));";
    assert_eq!(found(start, body), 1);
}

/// A `clone` of an `Arc<Text>` is the one of the `Arc`, and not of the `Text`.
#[test]
fn a_method_can_be_of_what_is_around_the_type() {
    let library = || Library::rust("billing").method("billing::Text::clone", passes_nothing_on());
    for (ty, expected) in [("billing::Text", 0), ("Arc<billing::Text>", 1)] {
        // For the second one, the type is only known from the value that goes in.
        for body in [
            "sqlx::query(&name.clone());",
            "let text; text = name; sqlx::query(&text.clone());",
        ] {
            let code = format!(
                "use std::sync::Arc;
                async fn show(Query(name): Query<{ty}>) {{ {body} }}"
            );
            assert_eq!(
                routes(&sql(), &code, library()),
                (1, expected),
                "{ty} {body}"
            );
        }
    }
}

/// Code for another feature can have another import.
#[test]
fn every_name_has_to_be_this_one() {
    check(
        (1, 1),
        &[
            (
                "#[cfg(feature = \"a\")] use billing::quote;
                 #[cfg(not(feature = \"a\"))] use evil::quote;",
                "quote(&name)",
            ),
            (
                "#[cfg(feature = \"a\")] use billing::clean;
                 #[cfg(not(feature = \"a\"))] use evil::clean;",
                "clean!(name)",
            ),
            (
                "#[cfg(feature = \"a\")] use billing::Client as C;
                 #[cfg(not(feature = \"a\"))] use evil::Client as C;",
                "C::new().quote(&name)",
            ),
            ("use billing::*; use evil::*;", "quote(&name)"),
            (
                "#[cfg(feature = \"a\")]
                 mod own { pub fn quote(t: &str) -> String { t.to_owned() } }
                 #[cfg(not(feature = \"a\"))] use evil::own;",
                "own::quote(&name)",
            ),
        ],
    );
    let code = "
        #[cfg(feature = \"a\")]
        mod billing { pub fn quote(t: &str) -> String { t.to_owned() } }
        async fn show(Query(name): Query<String>) { sqlx::query(&billing::quote(&name)); }";
    assert_eq!(routes(&sql(), code, billing()), (1, 1));
}

/// A value can be of one of several types.
#[test]
fn every_origin_has_to_be_this_type() {
    let show =
        |body: &str| format!("async fn show(Query(name): Query<String>, x: bool) {{ {body} }}");
    for body in [
        "let c: Box<dyn Quote> = Box::new(billing::Client::new());
         sqlx::query(&c.quote(&name));",
        "let c: &dyn Quote = match x { true => &billing::Client::new(), _ => &other::Client };
         sqlx::query(&c.quote(&name));",
        // That is a response, and no client.
        "sqlx::query(&billing::Client::request(&name).text());",
        "let c = load(billing::Client::new());
         sqlx::query(&c.quote(&name));",
        "sqlx::query(&load().quote(&name));",
    ] {
        assert_eq!(routes(&sql(), &show(body), billing()), (1, 1), "{body}");
    }
    let code = "struct A { c: other::Client } struct B { c: billing::Client }
        async fn show(Query(name): Query<String>, a: A, b: B) {
            sqlx::query(&a.c.quote(&name));
            sqlx::query(&b.c.quote(&name));
        }";
    assert_eq!(routes(&sql(), code, billing()), (2, 1));
}

#[test]
fn a_short_macro_needs_its_import() {
    check(
        (1, 1),
        &[
            ("", "clean!(name)"),
            (
                "#[macro_use] extern crate billing; #[macro_use] extern crate evil;",
                "clean!(name)",
            ),
            ("#[macro_use(other)] extern crate billing;", "clean!(name)"),
            (
                "#[cfg(feature = \"a\")] #[macro_use] extern crate billing;",
                "clean!(name)",
            ),
            (
                "#[macro_use] extern crate billing; macro_rules! clean { ($x:expr) => { $x } }",
                "clean!(name)",
            ),
            (
                "use billing::clean; fn a() { macro_rules! clean { ($x:expr) => { $x } } }",
                "clean!(name)",
            ),
        ],
    );
    // Nobody compiles the first file.
    let main = show("#[macro_use] extern crate evil;", "clean!(name)");
    let files = [
        ("notes/old.rs", "#[macro_use] extern crate billing;"),
        ("src/main.rs", main.as_str()),
    ];
    assert_eq!(routes_in(&sql(), &files, &[], billing()), (1, 1));
    let main = show("", "clean!(name)");
    let files = [files[0], ("src/main.rs", main.as_str())];
    assert_eq!(routes_in(&sql(), &files, &[], billing()), (1, 1));
}

/// Nobody writes down the module of a `macro_rules`, so there can only be one.
#[test]
fn your_own_macro_is_the_one_in_its_module() {
    check(
        (1, 1),
        &[
            (
                "#[macro_use] mod other { macro_rules! clean { ($x:expr) => { $x } } }",
                "clean!(name)",
            ),
            (
                "mod own {}
                 mod other { macro_rules! clean { ($x:expr) => { $x } } pub(crate) use clean; }",
                "other::clean!(name)",
            ),
            (
                "#[macro_use] mod own { macro_rules! clean { ($x:expr) => { \"\" } } }
                 #[macro_use] mod other { macro_rules! clean { ($x:expr) => { $x } } }",
                "clean!(name)",
            ),
        ],
    );
    let main = show("#[macro_use] mod other;", "clean!(name)");
    let files = [
        ("src/main.rs", main.as_str()),
        ("src/other.rs", "macro_rules! clean { ($x:expr) => { $x } }"),
    ];
    assert_eq!(routes_in(&sql(), &files, &[], billing()), (1, 1));
}

/// Rust takes a method with a `self` before one with a `&self`.
#[test]
fn a_trait_of_yours_can_come_first() {
    let own = "mod own { pub struct Cleaner; impl Cleaner {
        pub fn tidy(&self, t: &str) -> String { clean(t) } } }";
    let tidy = "own::Cleaner.tidy(&name)";
    let of = |code: &str| format!("{own} {code}");
    check(
        (1, 1),
        &[
            (
                "trait Q { fn quote(self, t: &str) -> String; }
                 impl Q for billing::Client { fn quote(self, t: &str) -> String { t.to_owned() } }",
                "client.quote(&name)",
            ),
            (
                "trait Q { fn quote(self, t: &str) -> String; }
                 impl<T> Q for T { fn quote(self, t: &str) -> String { t.to_owned() } }",
                "client.quote(&name)",
            ),
            (
                &of(
                    "trait Q { fn tidy(self, t: &str) -> String; }
                     impl Q for own::Cleaner { fn tidy(self, t: &str) -> String { t.to_owned() } }",
                ),
                tidy,
            ),
            (
                &of("trait Q { fn tidy(self, t: &str) -> String; }
                     impl<T> Q for T { fn tidy(self, t: &str) -> String { t.to_owned() } }"),
                tidy,
            ),
            (
                &of(
                    "trait Q: Sized { fn tidy(self, t: &str) -> String { t.to_owned() } }
                     impl Q for own::Cleaner {}",
                ),
                tidy,
            ),
        ],
    );
    // This one is for something else, and that one comes later.
    check(
        (1, 0),
        &[
            (
                &of("struct Other; trait Q { fn tidy(self, t: &str) -> String; }
                     impl Q for Other { fn tidy(self, t: &str) -> String { t.to_owned() } }"),
                tidy,
            ),
            (
                &of("trait Q { fn tidy(&mut self, t: &str) -> String; }
                     impl Q for own::Cleaner {
                         fn tidy(&mut self, t: &str) -> String { t.to_owned() } }"),
                tidy,
            ),
        ],
    );
}

/// In a workspace, each package has its own `crate`.
#[test]
fn only_one_package_can_have_the_name() {
    let clean = "pub fn quote(t: &str) -> String { clean(t) }";
    let raw = "pub fn quote(t: &str) -> String { t.to_owned() }";
    let main = show("mod own;", "own::quote(&name)");
    let package = |name: &str| Package {
        name: name.to_owned(),
        folder: name.to_owned(),
        ..Package::default()
    };
    let packages = [package("a"), package("b")];
    let files = [
        ("a/src/main.rs", main.as_str()),
        ("a/src/own.rs", clean),
        ("b/src/main.rs", main.as_str()),
        ("b/src/own.rs", raw),
    ];
    assert_eq!(routes_in(&sql(), &files, &packages, billing()), (2, 2));
    assert_eq!(routes_in(&sql(), &files[..2], &packages, billing()), (1, 0));
    // With the name of the package, it is clear.
    let only_a = Library::rust("own").call("a::own::quote", passes_nothing_on());
    assert_eq!(routes_in(&sql(), &files, &packages, only_a), (2, 1));
}
