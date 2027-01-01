//! A rule can ask about each name that zeroday gives it.

use crate::support;
use std::collections::BTreeSet;

use zeroday::sdk::{Code, Findings, Kind, ProjectCx, Type, call, field};

const MANIFEST: &str = "[package]\nname = \"a\"";

/// Code with all kinds of names, also for what has none in Rust.
const CODE: &str = r##"
use std::fmt::*;
mod r#type { pub fn r#match() {} }
pub struct Token(pub String, u8);
enum State { Open(u8), Failed { reason: String } }
trait Shape<T> { type Out; const LEN: usize = 1; fn area(&self) -> T; }
impl<T: Shape<u8>, const N: usize> Shape<T> for [T; N] {
    type Out = T;
    const LEN: usize = T::LEN + T::MORE + N;
    fn area(&self) -> T { self[0].area() }
}
impl<T: Shape<u8>> Shape<T> for (T, u8) {
    type Out = <T as Shape<u8>>::Out;
    fn area(&self) -> T { T::area(&inner()) }
}
impl<T> Shape<T> for *const T { fn area(&self) -> T { todo!() } }
impl Shape<u8> for &dyn Fn(lib::Row) -> u8 { fn area(&self) -> u8 { self(lib::row()) } }
impl Shape<u8> for () { fn area(&self) -> u8 { 1 } }
fn all(by: impl Fn(u8) -> u8, (one, token): (u8, Token), some: &[u8]) -> impl Iterator<Item = u8> {
    let r#in = |x: u8| x + 1;
    r#in(token.1);
    [1, 2].len();
    (one, "a").area();
    <[u8]>::len(some);
    <u8 as Shape<u8>>::LEN;
    crate::r#type::r#match();
    some.iter().map(by)
}
macro_rules! make {
    ($name:ident { $($field:ident: $ty:ty),* }, $call:path, $send:ident) => {
        pub struct $name { $($field: $ty),* }
        impl $name {
            pub fn new($($field: $ty),*) -> Self { $name { $($field),* } }
            pub fn $send(&self) { $call(self.$send()); <$name>::new(2); $(self.$field.len();)* }
        }
    }
}
make!(Mail { host: String, r#as: u16 }, r#type::r#match, r#send);
macro_rules! never {
    ($x:ident, $t:ty) => { fn $x() { $x::load(); <$t>::load(); $crate::all(); let z: $t = $x; } }
}
fn main() { Mail::new(1).send(); a::db::load(); }
"##;

const FILES: &[(&str, &str)] = &[
    ("Cargo.toml", MANIFEST),
    ("src/lib.rs", CODE),
    ("y/my-app/Cargo.toml", MANIFEST),
    (
        "y/my-app/src/lib.rs",
        "pub mod db { pub fn load() {} pub struct Row { pub id: u8 } }",
    ),
    ("y/my-app/src/bin/it.rs", "fn main() { a::db::load() }"),
];

fn names_of(code: Code) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = code.full_names().into_iter().collect();
    let mut types: Vec<Type> = code.type_of().into_iter().collect();
    while let Some(ty) = types.pop() {
        names.insert(ty.name);
        types.extend(ty.args);
    }
    names
}

#[test]
fn a_rule_can_ask_about_every_name() {
    let rule = |cx: ProjectCx, out: &mut Findings| {
        let all = cx.find(|_| true);
        let names: BTreeSet<String> = all.iter().copied().flat_map(names_of).collect();
        for name in [
            "a::Token::0",
            "a::type::match",
            "a::Mail::as",
            "a::Mail::send",
            "y/my-app/a::db::load",
            "y/my-app/a::db::Row::id",
            "y/my-app/a::bin::it::main",
            "<T>::MORE",
            "<[ T ; N ]>::area",
            "<( T , u8 )>::area",
            "<dyn Fn ( lib :: Row ) -> u8>::area",
            "(tuple)",
            "(list)",
            "(pointer)",
            "$x",
        ] {
            assert!(names.contains(name), "{name} is not in {names:#?}");
        }
        for name in &names {
            let last = name.rsplit("::").next().unwrap();
            cx.calls(name);
            cx.macros(name);
            cx.macros(&format!("{name}!"));
            cx.uses_of(name);
            cx.definitions_of(name);
            cx.impls_of(name);
            cx.method_calls(last);
            cx.has_name(name);
            for code in &all {
                code.is_call_to(name);
                code.is_in(name);
                code.is_from(name);
                code.derives(name);
                code.has_type(name);
                code.has_type_inside(name);
                code.arms_for(name);
                code.is_surely_named(name);
                if let Kind::Function { .. } = code.kind() {
                    code.reaches(name);
                    code.route_to(name);
                    code.always_calls(name);
                }
            }
            all[0].is_allowed_by(name);
            all[0].is_after_success_of(name);
            let name: &'static str = name.clone().leak();
            call(name);
            field(name);
        }
        for code in &all {
            let names = code.full_names();
            for name in &names {
                assert!(code.is_named(name), "{name} for {}", code.text());
            }
            let found: Vec<Code> = names
                .iter()
                .flat_map(|name| cx.definitions_of(name))
                .collect();
            let mut own = code.definitions().into_iter();
            assert!(
                own.all(|one| found.contains(&one)),
                "{names:?} for {}",
                code.text()
            );
        }
        for (name, count) in [
            ("y/my-app/a::db::load", 1),
            ("a::db::load", 1),
            ("y/my-app/a::db::Row", 1),
            ("y/other/a::db::load", 0),
            ("a::Mail", 1),
        ] {
            assert_eq!(cx.definitions_of(name).len(), count, "{name}");
        }
        assert_eq!(cx.calls("y/my-app/a::db::load").len(), 1);
        let calls = cx.calls("crate::Shape::area").into_iter().map(Code::text);
        assert_eq!(
            calls.collect::<Vec<_>>(),
            ["self[0].area()", "T::area(&inner())"]
        );
        assert_eq!(cx.uses_of("y/my-app/a").len(), 1);
        out.report(cx.files().next().unwrap().code(), "asked");
    };
    assert_eq!(support::run_once(FILES, rule).len(), 1);
}

/// A typo in a rule has to be seen.
#[test]
fn no_other_name_is_fine() {
    for name in [
        "",
        "my-lib::load",
        "self::load",
        "Self::load",
        "super::load",
        "a::",
        "::a",
        "a::::b",
        "a b",
        "Vec<u8>::new",
        "Vec::<u8>::new",
        "<User as Shape>::area",
        "<>::area",
        "<T>load",
        "(tuple)load",
        "()",
        "load()",
        "a/b-c::load",
        "/a::load",
        "a::b/c",
        "$",
        "a::$",
        "&User",
        "[u8]",
    ] {
        let ask = std::panic::catch_unwind(|| zeroday::sdk::check_name(name));
        assert!(ask.is_err(), "{name:?}");
    }
    let unknown = support::problems("fn load() {}", |cx| {
        cx.definitions_of("crate::lod");
        cx.definitions_of("y/a/a::load");
        Vec::new()
    });
    let text = unknown.join("\n");
    assert!(
        text.contains("crate::lod") && text.contains("y/a/a::load"),
        "{text}"
    );
}
