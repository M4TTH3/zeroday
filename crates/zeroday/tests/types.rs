//! Checks which types a rule sees.

use zeroday::check;
use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx, Type};

/// Reports the type of what `see` is called on, as in `user.see()`. If it can stand for another
/// one, that is `- or Arc<unknown>`.
struct See;

impl Plugin for See {
    fn id(&self) -> &'static str {
        "see"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for call in cx.method_calls("see") {
            let on = call.receiver().unwrap();
            let shown = |ty: Option<Type>| ty.map_or("-".to_owned(), |ty| shown(&ty));
            let (ty, outer) = (shown(on.type_of()), shown(on.outer_type_of()));
            out.report(
                call,
                if ty == outer {
                    ty
                } else {
                    format!("{ty} or {outer}")
                },
            );
        }
    }
}

/// A type as somebody would write it, such as `Vec<u8>`.
fn shown(ty: &Type) -> String {
    let args: Vec<String> = ty.args.iter().map(shown).collect();
    match args.is_empty() {
        true => ty.name.clone(),
        false => format!("{}<{}>", ty.name, args.join(", ")),
    }
}

/// The type of everything that `see` is called on, in the order of the code.
fn seen(files: &[(&str, &str)]) -> Vec<String> {
    let add = |check: zeroday::Check, (path, text): &(&str, &str)| check.file(path, text);
    let findings = files.iter().fold(check(See), add).run();
    findings.iter().map(|f| f.message().to_owned()).collect()
}

/// A rule has to know whether nobody knows what a value can do.
#[test]
fn some_types_stand_for_an_unknown_one() {
    let types = seen(&[(
        "src/lib.rs",
        "struct Own; fn f(own: Own, text: String) {
            std::sync::Arc::new(make()).see();
            Box::new(own).see();
            lib::Shared::new(make()).see();
            lib::Client::new(\"a\").see();
            Some(make()).see();
            None.see();
            std::path::PathBuf::from(make()).see();
            make().see();
        }",
    )]);
    assert_eq!(
        types,
        [
            "- or std::sync::Arc<unknown>",
            "Box<my_app::Own>",
            "- or lib::Shared",
            "lib::Client",
            "Option<unknown>",
            "- or Option<unknown>",
            "std::path::PathBuf",
            "-",
        ]
    );
}

/// It does not matter whether somebody writes out what they need of `std`.
#[test]
fn a_star_import_of_the_standard_library_gives_its_types() {
    let types = seen(&[(
        "src/lib.rs",
        "use std::{collections::*, time::*}; struct Duration;
        fn f(at: Instant, ttl: Duration, all: HashMap<u8, String>, page: Page) {
            at.see(); Instant::now().see(); ttl.see(); all.see(); page.see();
        }",
    )]);
    assert_eq!(
        types,
        [
            "std::time::Instant",
            "std::time::Instant",
            "my_app::Duration",
            "std::collections::HashMap<u8, String>",
            "-",
        ]
    );
}

/// These libraries read numbers from a file, a connection or bytes.
#[test]
fn numbers_that_a_library_reads_have_types() {
    let types = seen(&[
        (
            "src/lib.rs",
            "use byteorder::{BigEndian, ReadBytesExt};
            fn f(r: &mut impl std::io::Read) -> std::io::Result<()> {
                let n = r.read_u32::<BigEndian>()?; n.see(); Ok(())
            }",
        ),
        (
            "src/net.rs",
            "use tokio::io::AsyncReadExt; struct Peer { from: tokio::net::TcpStream }
            impl Peer {
                async fn f(&mut self) -> std::io::Result<()> { self.from.read_u64_le().await?.see(); Ok(()) }
            }",
        ),
        (
            "src/frame.rs",
            "use bytes::Buf; fn f(mut data: bytes::Bytes) { data.get_u16().see(); data.remaining().see(); }",
        ),
    ]);
    assert_eq!(types, ["u16", "usize", "u32", "u64"]);
}

/// A macro such as `db_object!` of a project often has all structs of a table in it.
#[test]
fn a_type_in_a_macro_is_known_behind_a_star() {
    let model = "db_object! { #[derive(Clone)] pub struct Item { pub id: String } }
        impl Item { pub fn new() -> Self { todo!() } pub fn copy(&self) -> Item { todo!() } }";
    for import in [
        "use crate::item::Item;",
        "use crate::item::*;",
        "use super::item::*;",
    ] {
        let user = format!(
            "{import} fn f(a: &Item, b: Vec<Item>) {{
                a.see(); b[0].see(); a.copy().see(); let c = Item::new(); c.see();
            }}"
        );
        let files = [
            ("src/lib.rs", "mod item; mod web;"),
            ("src/item.rs", model),
            ("src/web.rs", &user),
        ];
        assert_eq!(seen(&files), ["my_app::item::Item"; 4], "{import}");
    }
}

/// The question that made somebody ask for this: which code goes through a list of users?
#[test]
fn lists_have_the_type_of_what_is_in_them() {
    let model = "pub struct User { pub id: i64 } pub const ALL: [User; 1] = [User { id: 1 }];";
    let user = "use crate::model::{ALL, User};
        async fn f(users: &[User], ids: [u64; 2]) {
            for user in users { user.see(); }
            for (index, user) in users.iter().enumerate() { user.see(); index.see(); }
            for user in &ALL { user.see(); }
            users.chunks(10).for_each(|some| some.see());
            ids.see();
            b\"GET\".see();
        }";
    let types = seen(&[("src/lib.rs", user), ("src/model.rs", model)]);
    assert_eq!(
        types,
        [
            "my_app::model::User",
            "my_app::model::User",
            "usize",
            "my_app::model::User",
            "(list)<my_app::model::User>",
            "(list)<u64>",
            "(list)<u8>",
        ]
    );
}

/// A rule can ask for the type of a call without thinking of `async`, and can also tell a future
/// that nobody waits for.
#[test]
fn a_rule_can_find_futures() {
    struct NobodyWaits;

    impl Plugin for NobodyWaits {
        fn id(&self) -> &'static str {
            "nobody-waits"
        }

        fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
            for call in cx.calls("crate::save") {
                assert!(call.has_type("Result") && !call.has_type("Option"));
                let is_dropped = call.parent().is_some_and(|it| it.type_of().is_none());
                if is_dropped && call.type_of().is_some_and(|ty| ty.awaited().is_some()) {
                    out.report(call, "nobody waits for this");
                }
            }
        }
    }

    check(NobodyWaits)
        .file(
            "src/lib.rs",
            "async fn save() -> Result<u8, Error> { Ok(1) }
            async fn good() { save().await; }
            async fn bad() { save(); }",
        )
        .finds(1);
}

/// Rust fills in each `_`, and an `impl` says what `Self::Row` is.
#[test]
fn types_that_nobody_writes_out() {
    let types = seen(&[(
        "src/lib.rs",
        "struct User; struct Users;
        impl Iterator for Users { type Item = User; fn next(&mut self) -> Option<Self::Item> { None } }
        fn f(users: Users, names: Vec<String>) {
            let all: Vec<_> = names.iter().map(|_| User).collect();
            all[0].see();
            for user in users { user.see(); }
            let unclear: Vec<_> = make();
            unclear.see();
            unclear[0].see();
        }",
    )]);
    assert_eq!(types, ["my_app::User", "my_app::User", "Vec<unknown>", "-"]);
}

/// Only a guard of the standard library must not be held while a task waits.
#[test]
fn a_rule_can_tell_the_guards_apart() {
    let types = seen(&[(
        "src/lib.rs",
        "use std::sync::Mutex; use tokio::sync::RwLock;
        struct State { count: Mutex<u8>, names: RwLock<Vec<String>> }
        async fn f(state: std::sync::Arc<State>) {
            state.count.lock().unwrap().see();
            state.names.read().await.see();
            for name in state.names.write().await.iter() { name.see(); }
        }",
    )]);
    let expected = [
        "std::sync::MutexGuard<u8>",
        "tokio::sync::RwLockReadGuard<Vec<String>>",
        "String",
    ];
    assert_eq!(types, expected);
}

/// Two things that a rule asks about a type and that its name does not say.
#[test]
fn a_rule_can_ask_for_references_and_other_names() {
    struct Ends;

    impl Plugin for Ends {
        fn id(&self) -> &'static str {
            "ends"
        }

        fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
            let inputs = cx.find(|code| matches!(code.kind(), Kind::Param { .. }));
            for input in inputs {
                let is_it = input.has_type("Transaction") || input.has_type("crate::Tx");
                if is_it && input.is_borrowed() == Some(false) {
                    out.report(input, "this ends the transaction");
                }
            }
        }
    }

    for (inputs, found) in [
        ("tx: Transaction", 1),
        ("tx: Tx", 1),
        ("tx: &mut Transaction", 0),
        ("tx: &mut Tx", 0),
        ("tx: &'a Transaction", 0),
        ("tx: Other", 0),
    ] {
        let code = format!("use sqlx::Transaction; type Tx = Transaction; fn f<'a>({inputs}) {{}}");
        check(Ends).file("src/lib.rs", &code).finds(found);
    }
    // We do not know which `Transaction` this is, but we see the `&`.
    let code = "use a::*; use b::*; fn f(tx: &Transaction) {}";
    check(Borrowed).file("src/lib.rs", code).finds(1);
    // The `&&` is no reference, but `&make()` is one.
    let code = "fn f() { see(on() && make()); see(&make()); }";
    check(Borrowed).file("src/lib.rs", code).finds(1);
}

struct Borrowed;

impl Plugin for Borrowed {
    fn id(&self) -> &'static str {
        "borrowed"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        // Both the input and its type are behind the `&`, so only count one of them.
        let is_value = |code: Code| !matches!(code.kind(), Kind::NamedType { .. });
        for code in cx.find(is_value) {
            if code.is_borrowed() == Some(true) {
                out.report(code, "a reference");
            }
        }
    }
}
