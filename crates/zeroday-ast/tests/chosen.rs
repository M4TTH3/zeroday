//! Checks which function a call goes to if a type has several with one name, such as `from`.

mod support;

use support::{check, project, targets};
use zeroday_ast::{Certainty, Kind, Place};

const ID: &str = "use std::path::{Path, PathBuf}; pub struct Id(u64); pub struct Key(u8);
    impl From<Id> for String { fn from(x: Id) -> Self { x.0.to_string() } }
    impl From<&Id> for String { fn from(x: &Id) -> Self { x.0.to_string() } }
    impl From<Id> for u64 { fn from(x: Id) -> u64 { x.0 } }
    impl From<Id> for PathBuf { fn from(x: Id) -> PathBuf { todo!() } }
    impl TryFrom<Id> for u8 { type Error = Key; fn try_from(x: Id) -> Result<u8, Key> { todo!() } }
    impl From<Vec<Id>> for bstr::BString { fn from(x: Vec<Id>) -> Self { todo!() } }
    impl AsRef<Id> for String { fn as_ref(&self) -> &Id { todo!() } }
    impl PartialEq<Id> for String { fn eq(&self, other: &Id) -> bool { todo!() } }
    impl Extend<Id> for String { fn extend<I: IntoIterator<Item = Id>>(&mut self, all: I) {} }
    fn take(x: &Id) {}";

/// A `String` has many `from` that nobody of the project wrote.
#[test]
fn the_from_of_a_type_of_others_needs_the_right_input() {
    let taken = &["sure String::from"][..];

    for (code, name, expected) in [
        ("fn f() { String::from(\"a\"); }", "from", &[][..]),
        ("fn f(x: &str) { String::from(x); }", "from", &[]),
        ("fn f(x: char) { String::from(x); }", "from", &[]),
        ("fn f(x: Key) { String::from(x); }", "from", &[]),
        ("fn f() { u64::from(7); }", "from", &[]),
        ("fn f(x: u32) { u64::from(x); }", "from", &[]),
        ("fn f() { PathBuf::from(\"a\"); }", "from", &[]),
        ("fn f(x: Id) { String::from(x); }", "from", taken),
        ("fn f(x: Id) { std::string::String::from(x); }", "from", &[]),
        ("fn f(x: Id) { u64::from(x); }", "from", &["sure u64::from"]),
        (
            "fn f(x: Id) { PathBuf::from(x); }",
            "from",
            &["sure std::path::PathBuf::from"],
        ),
        ("fn f() { let x = Id(1); String::from(x); }", "from", taken),
        ("fn f(x: &Id) { String::from(x); }", "from", taken),
        (
            "fn f(all: Vec<Id>) { for x in all { String::from(x); } }",
            "from",
            taken,
        ),
        // Nobody says what it gets.
        (
            "fn f() { u64::from(library::load()); }",
            "from",
            &["maybe u64::from"],
        ),
        (
            "fn f() { String::from(library::load()); }",
            "from",
            &["maybe String::from", "maybe String::from"],
        ),
        (
            "fn f<T>(x: T) where u64: From<T> { u64::from(x); }",
            "from",
            &["maybe u64::from"],
        ),
        (
            "fn f(all: Vec<Id>) { bstr::BString::from(all); }",
            "from",
            &["sure bstr::BString::from"],
        ),
        (
            "fn f(all: Vec<u8>) { bstr::BString::from(all); }",
            "from",
            &[],
        ),
        (
            "fn f(all: Vec<library::Item>) { bstr::BString::from(all); }",
            "from",
            &["maybe bstr::BString::from"],
        ),
        ("fn f(x: u16) { u8::try_from(x); }", "try_from", &[]),
        (
            "fn f() { u8::try_from(library::load()); }",
            "try_from",
            &["maybe u8::try_from"],
        ),
        (
            "fn f(x: Id) { u8::try_from(x); }",
            "try_from",
            &["sure u8::try_from"],
        ),
        // Only what it gives says which one it is.
        (
            "fn f(x: String) { let y: &str = x.as_ref(); }",
            "as_ref",
            &[],
        ),
        (
            "fn f(x: String) { let y: &Id = x.as_ref(); }",
            "as_ref",
            &["sure String::as_ref"],
        ),
        (
            "fn f(x: String) { take(x.as_ref()); }",
            "as_ref",
            &["sure String::as_ref"],
        ),
        (
            "fn f(x: String) { library::take(x.as_ref()); }",
            "as_ref",
            &["maybe String::as_ref"],
        ),
        (
            "fn f(x: String, y: Id) { x.eq(&y); }",
            "eq",
            &["sure String::eq"],
        ),
        ("fn f(x: String, y: String) { x.eq(&y); }", "eq", &[]),
        (
            "fn f(mut x: String, y: Vec<Id>) { x.extend(y); }",
            "extend",
            &["maybe String::extend"],
        ),
    ] {
        check(&format!("{ID}\n{code}"), name, expected);
    }
}

const MONEY: &str = "use std::{fmt, io, num::ParseIntError};
    pub struct Money(u64); pub struct Id(u64); pub enum Error { Io, Number, Text }
    impl From<u64> for Money { fn from(x: u64) -> Self { Money(x) } }
    impl From<&str> for Money { fn from(x: &str) -> Self { todo!() } }
    impl From<Id> for Money { fn from(x: Id) -> Self { Money(x.0) } }
    impl From<io::Error> for Error { fn from(x: io::Error) -> Self { Error::Io } }
    impl From<fmt::Error> for Error { fn from(x: fmt::Error) -> Self { Error::Text } }
    impl From<ParseIntError> for Error { fn from(x: ParseIntError) -> Self { Error::Number } }
    pub struct Only(u8); impl From<String> for Only { fn from(x: String) -> Self { Only(1) } }
    pub struct Page(String);
    impl<T: fmt::Display> From<T> for Page { fn from(x: T) -> Self { todo!() } }
    impl From<Id> for Page { fn from(x: Id) -> Self { todo!() } }";

/// The number says which line the function is in.
#[test]
fn the_from_of_an_own_type_is_the_one_for_the_input() {
    let all = &[
        "one of Money::from 3",
        "one of Money::from 4",
        "one of Money::from 5",
    ][..];
    for (code, expected) in [
        ("fn f() { Money::from(1); }", &["sure Money::from 3"][..]),
        ("fn f() { Money::from(-1); }", &["sure Money::from 3"]),
        ("fn f() { Money::from(1_u64); }", &["sure Money::from 3"]),
        ("fn f() { Money::from(\"1\"); }", &["sure Money::from 4"]),
        ("fn f(x: Id) { Money::from(x); }", &["sure Money::from 5"]),
        (
            "fn f(x: Id) { <Money as From<Id>>::from(x); }",
            &["sure Money::from 5"],
        ),
        (
            "fn f() { <Money as From<Id>>::from(library::load()); }",
            &["sure Money::from 5"],
        ),
        ("fn f(x: Id) { <Money>::from(x); }", &["sure Money::from 5"]),
        (
            "fn f(x: io::Error) { Error::from(x); }",
            &["sure Error::from 6"],
        ),
        (
            "fn f(x: fmt::Error) { Error::from(x); }",
            &["sure Error::from 7"],
        ),
        ("fn f(x: Id) { Page::from(x); }", &["sure Page::from 12"]),
        ("fn f(x: u8) { Page::from(x); }", &["sure Page::from 11"]),
        // Nobody wrote this one.
        ("fn f(x: Money) { Money::from(x); }", &[]),
        ("fn f(x: Only) { Only::from(x); }", &[]),
        (
            "fn f() { Only::from(library::load()); }",
            &["sure Only::from 9"],
        ),
        ("fn f() { Money::from(library::load()); }", all),
        // Two of these take a number like this, and only one of them runs.
        (
            "impl From<i8> for Only { fn from(x: i8) -> Self { Only } }
            impl From<i16> for Only { fn from(x: i16) -> Self { Only } } fn f() { Only::from(1); }",
            &["one of Only::from 13", "one of Only::from 14"],
        ),
        // One more can come from the `#[from]`.
        (
            "enum Fault { Io(#[from] io::Error), Id } impl From<Id> for Fault { fn from(x: Id) -> Self { Fault::Id } }
            fn f() { Fault::from(library::load()); }",
            &["one of Fault::from 13"],
        ),
    ] {
        let code = format!("{MONEY}\n{code}");
        assert_eq!(
            targets(&[("src/lib.rs", &code)], "from"),
            expected,
            "{code}"
        );
    }
}

/// The lines of the functions that the last line goes to, with how sure that is.
fn callees(code: &str) -> Vec<(Certainty, usize)> {
    let project = project(&[("src/lib.rs", code)]);
    let line_of = |place: Place| {
        let tree = &project.file(place.file).tree;
        tree.line(tree.node(place.node).span.start)
    };
    let last = code.lines().count();
    let mut found = Vec::new();
    let (id, file) = project.files().next().unwrap();
    let tree = &file.tree;
    let functions = tree
        .nodes()
        .filter(|&node| matches!(tree.kind(node), Kind::Function { .. }));
    for node in functions {
        let function = Place { file: id, node };
        let callers = project.calls().callers(function).iter();
        let callers = callers.filter(|caller| line_of(caller.call) == last);
        found.extend(callers.map(|caller| (caller.certainty, line_of(function))));
    }
    found.sort();
    found
}

#[test]
fn the_name_of_a_from_that_is_passed_on_is_the_one_for_what_it_gets() {
    use Certainty::{OneOfFew, SameName, Sure};
    let own =
        format!("{MONEY}\n impl From<Id> for String {{ fn from(x: Id) -> Self {{ todo!() }} }}");
    for (code, expected) in [
        (
            "fn f(all: Vec<Id>) { all.into_iter().map(Money::from).sum() }",
            &[(Sure, 5)][..],
        ),
        (
            "fn f(all: Vec<u64>) { all.into_iter().map(Money::from).sum() }",
            &[(Sure, 3)],
        ),
        (
            "fn f(x: Result<u8, io::Error>) { x.map_err(Error::from); }",
            &[(Sure, 6)],
        ),
        (
            "fn f(x: Option<Id>) { x.map(String::from); }",
            &[(Sure, 13)],
        ),
        ("fn f(x: Option<&str>) { x.map(String::from); }", &[]),
        (
            "fn f() { \"a b\".split(' ').map(String::from).collect() }",
            &[],
        ),
        (
            "fn f() { library::load().map(String::from); }",
            &[(SameName, 13)],
        ),
        (
            "fn f() { library::load().map(Money::from); }",
            &[(OneOfFew, 3), (OneOfFew, 4), (OneOfFew, 5)],
        ),
    ] {
        assert_eq!(callees(&format!("{own}\n{code}")), expected, "{code}");
    }
}

/// Two names can be one type. Then the call still goes to one of the own functions.
#[test]
fn a_type_with_another_name_does_not_hide_a_call() {
    let own = "use std::{collections::HashMap, ffi::{c_int, OsStr}, os::fd::RawFd};
        pub struct Run; pub trait Go<T> { fn go(&self, x: T); }
        impl Go<&str> for Run { fn go(&self, x: &str) {} }";
    let page = "pub struct Page<T>(T); impl Page<c_int> { fn show(&self) {} }";
    let buf = "pub struct Buf<const N: usize>; impl From<Buf<4>> for Buf<8> {
        fn from(x: Buf<4>) -> Self { todo!() } }";
    let either = "trait Show { fn show(&self); }
        impl Show for either::Either<u8, u8> { fn show(&self) {} }";
    let both = &["one of Run::go", "one of Run::go"][..];
    for (code, name, expected) in [
        (
            "impl Go<c_int> for Run { fn go(&self, x: c_int) {} } fn f(x: i32) { Run.go(x); }",
            "go",
            &["one of Run::go"][..],
        ),
        (
            "impl Go<c_int> for Run { fn go(&self, x: c_int) {} } fn f() { Run.go(1); }",
            "go",
            &["one of Run::go"],
        ),
        (
            "impl Go<RawFd> for Run { fn go(&self, x: RawFd) {} } fn f(x: i32) { Run.go(x); }",
            "go",
            &["one of Run::go"],
        ),
        // A `&String` can be a `&str`, and here none of the two fits by itself.
        (
            "impl Go<&OsStr> for Run { fn go(&self, x: &OsStr) {} } fn f(x: &String) { Run.go(x); }",
            "go",
            both,
        ),
        (
            &format!("{page} fn f(x: Page<i32>) {{ x.show(); }}"),
            "show",
            &["sure Page::show"],
        ),
        (
            &format!("{buf} fn f(x: Buf<4>) {{ Buf::<8>::from(x); }}"),
            "from",
            &["sure Buf::from"],
        ),
        (
            &format!("{either} fn f() {{ either::Left(1).show(); }}"),
            "show",
            &["maybe either::Either::show"],
        ),
    ] {
        check(&format!("{own}\n{code}"), name, expected);
    }
}

/// A `text.len()` never goes to the `len` of a trait, but a `text.short()` does.
#[test]
fn what_a_type_of_std_has_itself_comes_before_an_own_trait() {
    let own = "use std::{collections::HashMap, path::Path}; pub struct Id(u8);
        trait Text { fn len(&self) -> u8; fn short(&self) -> u8; fn trim(self) -> u8; }
        impl Text for String { fn len(&self) -> u8 { 1 } fn short(&self) -> u8 { 1 }
            fn trim(self) -> u8 { 1 } }
        trait Store { fn get(&self, key: &str) -> Option<Id>; fn new() -> Self; fn open() -> Self; }
        impl Store for HashMap<String, Id> { fn get(&self, key: &str) -> Option<Id> { None }
            fn new() -> Self { todo!() } fn open() -> Self { todo!() } }";
    for (code, name, expected) in [
        ("fn f(x: String) { x.len(); }", "len", &[][..]),
        (
            "fn f(x: String) { x.short(); }",
            "short",
            &["sure String::short"],
        ),
        (
            "fn f(x: String) { x.trim(); }",
            "trim",
            &["sure String::trim"],
        ),
        (
            "trait Own { fn push(&self, x: u8); } impl Own for Vec<u8> { fn push(&self, x: u8) {} }
            fn f(x: Vec<u8>) { x.push(1); }",
            "push",
            &["sure Vec::push"],
        ),
        // The one of the `Vec` only takes a `&self`.
        (
            "trait Own { fn len(self) -> u8; } impl Own for Vec<u8> { fn len(self) -> u8 { 1 } }
            fn f(x: Vec<u8>) { x.len(); }",
            "len",
            &["sure Vec::len"],
        ),
        ("fn f(x: HashMap<String, Id>) { x.get(\"a\"); }", "get", &[]),
        ("fn f() { HashMap::<String, Id>::new(); }", "new", &[]),
        (
            "fn f() { HashMap::<String, Id>::open(); }",
            "open",
            &["sure std::collections::HashMap::open"],
        ),
        (
            "fn f(x: HashMap<String, Id>) { Store::get(&x, \"a\"); }",
            "get",
            &["one of std::collections::HashMap::get"],
        ),
        (
            "fn f(x: HashMap<String, Id>) { <HashMap<String, Id> as Store>::get(&x, \"a\"); }",
            "get",
            &["sure std::collections::HashMap::get"],
        ),
        (
            "fn f(x: String) { Text::len(&x); }",
            "len",
            &["one of String::len"],
        ),
    ] {
        check(&format!("{own}\n{code}"), name, expected);
    }
}

/// With the `Into` of the standard library, `x.into()` can also go to a `from` of others.
#[test]
fn an_own_trait_can_have_a_well_known_name() {
    let into = "pub struct Id; impl Into<u8> for Id { fn into(self) -> u8 { 1 } }
        fn f(x: Id) { let y: u64 = x.into(); }";
    let own = "pub trait Into<T> { fn into(self) -> T; }";
    check(into, "into", &[]);
    check(&format!("{own} {into}"), "into", &["sure Id::into"]);
}

/// To know which `from` it is, we need the type of `x`, which can come from a `from` too.
#[test]
fn a_long_chain_of_choices_works() {
    /// Each statement is for one of these types.
    const TYPES: usize = 90;
    const STATEMENTS: usize = 2_000;

    let one = |wanted: &str, code: &dyn Fn(usize) -> String| {
        let types = (0..TYPES).map(|number| format!("struct T{number}(u8); {}", code(number)));
        let chain = (0..STATEMENTS).map(|number| match number % 2 {
            0 => format!("let x = Money::{wanted};"),
            _ => format!("let x = T{}::{wanted};", number % TYPES),
        });
        let types: String = types.collect();
        let chain: String = chain.collect();
        format!("struct Money(u8); {types} fn f(x: T0) {{ {chain} }}")
    };
    let from = one("from(x)", &|number| {
        format!(
            "impl From<T{number}> for Money {{ fn from(x: T{number}) -> Self {{ todo!() }} }}
            impl From<Money> for T{number} {{ fn from(x: Money) -> Self {{ todo!() }} }}"
        )
    });
    let try_from = one("try_from(x).unwrap()", &|number| {
        format!(
            "struct E{number}; impl TryFrom<T{number}> for Money {{ type Error = E{number};
                fn try_from(x: T{number}) -> Result<Self, E{number}> {{ todo!() }} }}
            impl TryFrom<Money> for T{number} {{ type Error = E{number};
                fn try_from(x: Money) -> Result<Self, E{number}> {{ todo!() }} }}"
        )
    });
    for (code, name) in [(from, "from"), (try_from, "try_from")] {
        let project = project(&[("src/lib.rs", &code)]);
        let (id, file) = project.files().next().unwrap();
        let tree = &file.tree;
        let last = tree.nodes().filter(|&node| {
            let callee = match tree.kind(node) {
                Kind::Call { callee, .. } => tree.text(tree.node(*callee).span),
                _ => "",
            };
            callee.starts_with("Money::") && callee.ends_with(name)
        });
        let place = Place {
            file: id,
            node: last.last().unwrap(),
        };
        let found = project.calls().targets_of_call(&project, place);
        assert_eq!(found.functions.len(), 1, "{name}");
        assert_eq!(found.certainty, Certainty::Sure, "{name}");
    }
}

/// So many are only in code that a program wrote, and they work too.
#[test]
fn a_type_can_have_a_hundred_and_fifty_from() {
    let types = (0..150).map(|number| {
        format!(
            "struct T{number}; impl From<T{number}> for Money {{ fn from(x: T{number}) -> Self {{ Money }} }}"
        )
    });
    let types: String = types.collect();
    let code = format!("struct Money; {types} fn f(x: T7) {{ Money::from(x); }}");
    check(&code, "from", &["sure Money::from"]);
}

/// Each call looks for the function that it means among those with its name.
#[test]
fn thousands_of_functions_can_have_one_name() {
    let functions = "fn a() -> u8 { a() } ".repeat(10_000);
    let methods = "impl Db { fn b(&self) -> u8 { self.b(); Db::b(self) } } ".repeat(5_000);
    let conditions = "#[cfg(unix)] use x::c; #[cfg(windows)] use x::*; ".repeat(5_000);
    let calls = "c(); ".repeat(5_000);
    let code = format!(
        "struct Db; {functions} {methods} {conditions} mod x {{ pub fn c() {{}} }}
        #[cfg(unix)] fn f() {{ {calls} }}"
    );
    assert_eq!(targets(&[("src/lib.rs", &code)], "c").len(), 1);
}
