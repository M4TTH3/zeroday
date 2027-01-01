//! Checks the walks over calls, which rules use to find out what a function ends up doing and
//! how somebody gets to some code.

use zeroday::check;
use zeroday::sdk::{Certainty, Code, Findings, Kind, Plugin, ProjectCx, Route, Taint, call};

/// A rule made from a function.
struct Rule<F>(F, bool);

impl<F: Fn(&ProjectCx) -> Vec<String> + Send + Sync> Plugin for Rule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn include_tests(&self) -> bool {
        self.1
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let file = cx.files().next().unwrap();
        out.report(file.code(), (self.0)(cx).join("\n"));
    }
}

/// What a function finds in some code, one line for each.
fn lines(
    code: &str,
    find: impl Fn(&ProjectCx) -> Vec<String> + Send + Sync + 'static,
) -> Vec<String> {
    let findings = check(Rule(find, false)).file("src/lib.rs", code).run();
    findings[0].message().lines().map(str::to_owned).collect()
}

fn shown(way: &Route) -> String {
    let steps = way.steps().iter().map(|step| step.text());
    steps.collect::<Vec<_>>().join(" > ")
}

fn function<'a>(cx: &ProjectCx<'a>, name: &str) -> Code<'a> {
    let mut functions = cx.functions().into_iter();
    functions
        .find(|one| one.name() == name && one.body().is_some())
        .unwrap()
}

/// Whether this is a call or macro called `end`.
fn is_end(code: Code) -> bool {
    let is_call = matches!(
        code.kind(),
        Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Macro { .. } | Kind::Path { .. }
    );
    is_call && code.name() == "end"
}

/// The ways from `f` to every `end`, without looking into `away(..)`.
fn ways_with(code: &str, least: Certainty) -> Vec<String> {
    lines(code, move |cx| {
        let walk = cx
            .walk()
            .stop_at(|code| code.name() == "away")
            .at_least(least);
        let ways = walk.down_to(is_end);
        let from = ways.from(function(cx, "f"));
        let first = ways.shortest_from(function(cx, "f"));
        let shortest = from.iter().map(|way| way.steps().len()).min();
        assert_eq!(first.map(|way| way.steps().len()), shortest);
        from.iter().map(shown).collect()
    })
}

fn ways(code: &str) -> Vec<String> {
    ways_with(code, Certainty::OneOfFew)
}

#[test]
fn a_walk_goes_through_all_kinds_of_calls() {
    for (code, expected) in [
        ("fn f() { end(1); }", &["end(1)"][..]),
        (
            "fn f() { a(1); } fn a() { b(); } fn b() { end(2); }",
            &["a(1) > b() > end(2)"],
        ),
        (
            "fn f() { a(); b(); } fn a() { end(1); } fn b() { a(); }",
            &["a() > end(1)", "b() > a() > end(1)"],
        ),
        // One that is passed on, and closures.
        ("fn f() { x.map(a); } fn a() { end(1); }", &["a > end(1)"]),
        ("fn f() { x.map(end); }", &["end"]),
        (
            "fn f() { x.map(|y| a(y)); } fn a() { end(1); }",
            &["a(y) > end(1)"],
        ),
        ("fn f() { let go = || end(1); go(); }", &["end(1)"]),
        (
            "async fn f() { a().await; } async fn a() { async { end(1) }.await }",
            &["a() > end(1)"],
        ),
        (
            "fn f(x: A) { x.go(); } struct A; impl A { fn go(&self) { self.end(1); } }",
            &["x.go() > self.end(1)"],
        ),
        (
            "fn f() { A::go(); } struct A; impl A { fn go() { end(1); } }",
            &["A::go() > end(1)"],
        ),
        // Both can run, but one place has one way.
        (
            "fn f() { a(); } #[cfg(unix)] fn a() { b(); } #[cfg(windows)] fn a() { end(1); } fn b() { end(2); }",
            &["a() > end(1)"],
        ),
        (
            "mod a { pub fn go() { end(1); } } use a::go as run; fn f() { run(); }",
            &["run() > end(1)"],
        ),
        // Functions that call each other.
        (
            "fn f() { a(); } fn a() { f(); b(); } fn b() { a(); end(1); }",
            &["a() > b() > end(1)"],
        ),
        ("fn f() { f(); }", &[]),
        // A function in it only runs if somebody calls it.
        ("fn f() { fn a() { end(1); } }", &[]),
        ("fn f() { fn a() { end(1); } a(); }", &["a() > end(1)"]),
        // The name alone runs nothing.
        ("fn f() { use x::end; let end = 1; }", &[]),
        ("fn f() { a(); } fn a() {} fn b() { end(1); }", &[]),
    ] {
        assert_eq!(ways(code), expected, "{code}");
    }
}

/// Each `impl` has the only way to `end`, and nothing in `f` has its name.
#[test]
fn a_walk_goes_through_calls_without_a_name() {
    let start = "use std::fmt::{self, Display, Formatter}; use std::str::FromStr; struct Id(u8); struct Bad;";
    let from = "impl From<u8> for Id { fn from(x: u8) -> Id { end(); Id(x) } }";
    let show = "impl Display for Id { fn fmt(&self, f: &mut Formatter) -> fmt::Result { end() } }";
    let bad = "impl From<Id> for Bad { fn from(x: Id) -> Bad { end(); Bad } }";
    for (own, code, expected) in [
        (from, "fn f(x: u8) -> Id { x.into() }", "x.into() > end()"),
        (
            "impl FromStr for Id { type Err = Bad; fn from_str(x: &str) -> Result<Id, Bad> { end() } }",
            "fn f(x: &str) { g(x) } fn g(x: &str) { x.parse::<Id>(); }",
            "g(x) > x.parse::<Id>() > end()",
        ),
        (
            show,
            "fn f(x: Id) { x.to_string(); }",
            "x.to_string() > end()",
        ),
        (
            show,
            "fn f(x: Id) { info!(\"{x}\"); }",
            "info!(\"{x}\") > end()",
        ),
        (
            bad,
            "fn f(x: Result<u8, Id>) -> Result<u8, Bad> { x? }",
            "x? > end()",
        ),
        (
            "impl PartialEq for Id { fn eq(&self, other: &Id) -> bool { end() } }",
            "fn f(x: Id, y: Id) { if x == y {} }",
            "x == y > end()",
        ),
        (
            "impl Default for Id { fn default() -> Id { end() } } #[derive(Default)] struct Page { id: Id }",
            "fn f() { Page::default(); }",
            "Page::default() > end()",
        ),
        (
            "impl Future for Id { type Output = (); fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<()> { end() } }",
            "async fn f(x: Id) { x.await; }",
            "x.await > end()",
        ),
        (
            "impl Future for Id { type Output = (); fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<()> { end() } }",
            "fn f(x: Id) { spawn(x) } fn spawn(x: Id) { tokio::spawn(x.instrument(span())); }",
            "spawn(x) > tokio::spawn(x.instrument(span())) > end()",
        ),
        (
            "impl Future for Id { type Output = (); fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<()> { end() } }",
            "async fn f(mut x: Id) { tokio::select! { _ = &mut x => {} _ = other() => {} } }",
            "_ = &mut x > end()",
        ),
        // The types do not say it, or nobody can see it.
        (from, "fn f(x: u8) { let y = x.into(); }", ""),
        (show, "fn f(x: Id) { g(x); }", ""),
        (bad, "fn f() -> Result<u8, Bad> { make()? }", ""),
        (
            "impl Drop for Id { fn drop(&mut self) { end() } }",
            "fn f(x: Id) {}",
            "",
        ),
    ] {
        assert_eq!(
            ways(&format!("{start} {own} {code}")).join(", "),
            expected,
            "{code}"
        );
    }
}

/// A project can add a `from` to a type of others. Most calls still go to one of the others.
#[test]
fn a_walk_only_goes_to_the_from_that_takes_the_input() {
    let own = "use std::{fmt, io}; struct Id(u8); enum Error { Io, Text }
        impl From<Id> for String { fn from(x: Id) -> String { end(1) } }
        impl From<io::Error> for Error { fn from(x: io::Error) -> Error { end(2) } }
        impl From<fmt::Error> for Error { fn from(x: fmt::Error) -> Error { end(3) } }";
    for (code, expected) in [
        (
            "fn f(x: Id) { String::from(x); }",
            "String::from(x) > end(1)",
        ),
        ("fn f(x: Id) -> String { x.into() }", "x.into() > end(1)"),
        (
            "fn f(x: Option<Id>) { x.map(String::from); }",
            "String::from > end(1)",
        ),
        ("fn f() { String::from(\"a\"); }", ""),
        ("fn f() -> String { \"a\".into() }", ""),
        ("fn f(x: Option<&str>) { x.map(String::from); }", ""),
        // Nobody knows what this gives. It is most likely some text.
        ("fn f() { String::from(library::load()); }", ""),
        ("fn f() -> String { library::load().into() }", ""),
        (
            "fn f(x: io::Error) { Error::from(x); }",
            "Error::from(x) > end(2)",
        ),
        (
            "fn f(x: fmt::Error) { Error::from(x); }",
            "Error::from(x) > end(3)",
        ),
        // There is one way for each call.
        (
            "fn f() { Error::from(library::load()); }",
            "Error::from(library::load()) > end(2)",
        ),
    ] {
        assert_eq!(
            ways(&format!("{own} {code}")).join(", "),
            expected,
            "{code}"
        );
    }
    let guessed = "fn f() { String::from(library::load()); }";
    let guessed = ways_with(&format!("{own} {guessed}"), Certainty::SameName);
    assert_eq!(guessed, ["String::from(library::load()) > end(1)"]);
}

/// The `make` here can get anything from other packages. That says nothing about those who call it
/// in this one.
#[test]
fn a_walk_through_an_into_fits_the_call_that_it_comes_from() {
    let own = "struct Id; struct Key;
        impl From<Key> for Id { fn from(x: Key) -> Id { end(1) } }
        impl From<&str> for Id { fn from(x: &str) -> Id { end(2) } }
        pub fn make(id: impl Into<Id>) -> Id { id.into() }
        fn pass<T: Into<Id>>(id: T) -> Id { make(id) }
        pub fn open(id: impl Into<Id>) -> Id { make(id) }
        pub fn both(id: impl Into<Id>) { let id: Id = id.into(); one(); }
        fn one() { two(); } fn two() { end(3); }";
    for (code, expected) in [
        ("fn f(x: Id) { make(x); }", ""),
        ("fn f(x: Key) { make(x); }", "make(x) > id.into() > end(1)"),
        (
            "fn f() { make(\"a\"); }",
            "make(\"a\") > id.into() > end(2)",
        ),
        (
            "fn f(x: Id, y: Key) { make(x); make(y); }",
            "make(y) > id.into() > end(1)",
        ),
        (
            "fn f(x: Key) { pass(x); }",
            "pass(x) > make(id) > id.into() > end(1)",
        ),
        ("fn f(x: Id) { pass(x); }", ""),
        ("fn f(x: Id) { open(x); }", ""),
        // It goes on to other code too, and that needs no `Key`.
        (
            "fn f(x: Id) { both(x); }",
            "both(x) > one() > two() > end(3)",
        ),
        ("fn f(x: Key) { both(x); }", "both(x) > id.into() > end(1)"),
        // It passes on what it gets, from here or from others.
        (
            "pub fn f(id: impl Into<Id>) { make(id); }",
            "make(id) > id.into() > end(1)",
        ),
        (
            "fn f(id: impl Into<Id>) { make(id); } fn g(x: Id) { f(x); }",
            "",
        ),
        (
            "fn f(id: impl Into<Id>) { make(id); } fn g(x: Key) { f(x); }",
            "make(id) > id.into() > end(1)",
        ),
        // A `Key` and a `&Key` do not go to the same one.
        (
            "impl From<&Key> for Id { fn from(x: &Key) -> Id { end(4) } } fn f(x: &Key) { make(x); }",
            "make(x) > id.into() > end(4)",
        ),
        // There is no `from` for this one, so we got its type wrong. It can go to each of them.
        (
            "fn f(x: Id, y: Box<u8>) { make(x); make(y); }",
            "make(y) > id.into() > end(1)",
        ),
        // Nobody knows what these give.
        (
            "fn f(x: Id) { make(x); make(library::load()); }",
            "make(library::load()) > id.into() > end(1)",
        ),
        (
            "fn f(x: Id, all: Vec<Id>) { make(x); all.into_iter().map(make); }",
            "make > id.into() > end(1)",
        ),
    ] {
        let found = ways(&format!(
            "{own} fn other(x: Key, y: Id) {{ make(y); open(x); }} {code}"
        ));
        assert_eq!(found.join(", "), expected, "{code}");
    }
}

/// There is no `from` in `x.into()`, so only questions about the function itself find it.
#[test]
fn a_question_by_name_misses_calls_without_one() {
    let own =
        "struct Id(u8); struct Bad; impl From<u8> for Id { fn from(x: u8) -> Id { end(); Id(x) } }
        impl From<Id> for Bad { fn from(x: Id) -> Bad { end(); Bad } }
        impl std::fmt::Display for Id { fn fmt(&self, f: &mut F) -> R { end() } }";
    for (code, name, line, given) in [
        (
            "fn f(x: u8) -> Id { x.into() }",
            "crate::Id::from",
            1,
            "x: u8 = x",
        ),
        (
            "fn f(x: Result<u8, Id>) -> Result<u8, Bad> { x? }",
            "crate::Bad::from",
            2,
            "",
        ),
        ("fn f(x: Id) { x.to_string(); }", "crate::Id::fmt", 3, ""),
        ("fn f(x: Id) { format!(\"{x}\"); }", "crate::Id::fmt", 3, ""),
    ] {
        let found = lines(&format!("{own} {code}"), move |cx| {
            let f = function(cx, "f");
            assert!(!f.reaches(name) && !f.always_calls(name), "{code}");
            assert!(cx.calls(name).is_empty(), "{code}");
            assert!(f.reaches("end"), "{code}");
            let functions = cx.functions().into_iter();
            let mut functions = functions.filter(|one| one.line() == line);
            let to = functions.next().unwrap();
            assert_eq!(cx.definitions_of(name), [to], "{code}");
            let walk = cx.walk().down_to(|code| code.goes_to(to).is_some());
            let [call] = to.possible_callers()[..] else {
                panic!("{code}");
            };
            assert_eq!(walk.shortest_from(f).unwrap().steps(), [call], "{code}");
            let given = call.args_for(to).into_iter();
            let given = given.map(|(input, given)| format!("{} = {}", input.text(), given.text()));
            given.collect()
        });
        assert_eq!(found.join(", "), given, "{code}");
    }
}

#[test]
fn a_walk_goes_through_traits() {
    let types = "trait Read { fn read(&self); } trait Store: Read { fn save(&self); fn all(&self) { end(3); } }
        struct A; impl Store for A { fn save(&self) {} } impl Read for A { fn read(&self) { end(1); } }
        struct B; impl Store for B { fn save(&self) { end(2); } } impl Read for B { fn read(&self) {} }";
    for (code, expected) in [
        (
            "fn f(x: &dyn Store) { x.save(); }",
            &["x.save() > end(2)"][..],
        ),
        ("fn f(x: impl Store) { x.save(); }", &["x.save() > end(2)"]),
        (
            "fn f<S: Store>(x: Arc<S>) { x.read(); }",
            &["x.read() > end(1)"],
        ),
        (
            "fn f(x: Box<dyn Store>) { x.all(); }",
            &["x.all() > end(3)"],
        ),
        ("fn f(x: A) { x.save(); }", &[]),
        ("fn f(x: A) { x.read(); }", &["x.read() > end(1)"]),
        ("fn f() { let x = make(); x.save(); }", &[]),
    ] {
        assert_eq!(ways(&format!("{types} {code}")), expected, "{code}");
    }
    let unknown = format!("{types} fn f() {{ let x = make(); x.save(); }}");
    assert_eq!(
        ways_with(&unknown, Certainty::SameName),
        ["x.save() > end(2)"]
    );
    let unsure = format!("{types} fn f(x: &dyn Store) {{ x.save(); }}");
    assert_eq!(ways_with(&unsure, Certainty::Sure), [""; 0]);
}

/// A type without the trait that a function asks for never comes in there.
#[test]
fn a_walk_only_goes_to_types_with_the_right_trait() {
    let own = "trait Load { fn go(&self); } trait Safe: Load {} struct A; struct B;
        impl Load for A { fn go(&self) {} } impl Safe for A {}
        impl Load for B { fn go(&self) { end(1); } }";
    for (code, expected) in [
        ("fn f<T: Safe>(x: T) { x.go(); }", &[][..]),
        ("fn f(x: &dyn Safe) { x.go(); }", &[]),
        ("fn f<T: Load>(x: T) { x.go(); }", &["x.go() > end(1)"]),
        (
            "fn f<T: Safe>(x: T) { x.go(); } impl<T: Load> Safe for T {}",
            &["x.go() > end(1)"],
        ),
        // Nobody knows what this macro adds to `B`.
        (
            "fn f<T: Safe>(x: T) { x.go(); } #[crate::audited] impl B {}",
            &["x.go() > end(1)"],
        ),
        // Only the `C` has to be `Safe`.
        (
            "trait Keep<C> { fn put(&self); } impl<C> Keep<C> for A { fn put(&self) {} }
             impl<C> Keep<C> for B { fn put(&self) { end(2); } }
             fn f<C: Safe, T: Keep<C>>(x: T) { <T as Keep<C>>::put(&x); }",
            &["<T as Keep<C>>::put(&x) > end(2)"],
        ),
    ] {
        assert_eq!(ways(&format!("{code} {own}")), expected, "{code}");
    }
}

#[test]
fn a_walk_goes_through_own_macros() {
    let macros =
        "macro_rules! fail { ($x:expr) => { log($x) }; ($x:expr, $y:expr) => { crate::a($x, $y) } }
        macro_rules! both { ($x:expr) => { fail!($x, 1); } } fn a() { other::end!(); }";
    let way = "crate::a($x, $y) > other::end!()";
    for (code, expected) in [
        ("fn f() { other::end!(1); }", "other::end!(1)".to_owned()),
        ("fn f() { fail!(1); }", format!("fail!(1) > {way}")),
        (
            "fn f() { both!(1); }",
            format!("both!(1) > fail!($x, 1) > {way}"),
        ),
        (
            "fn f() { crate::both!(1); }",
            format!("crate::both!(1) > fail!($x, 1) > {way}"),
        ),
        // What goes into a macro runs where it is written.
        (
            "fn f() { println!(\"{}\", a()); }",
            "a() > other::end!()".to_owned(),
        ),
        ("fn f() { log::fail!(1); }", String::new()),
    ] {
        let found = ways(&format!("{macros} {code}")).join("\n");
        assert_eq!(found, expected, "{code}");
    }
}

/// What every question about a call says for the `save` in `a`: how sure it is that it goes to
/// the function in the macro, and then for each other question whether it knows that function.
fn made_by_a_macro(code: &str) -> String {
    let knows = |cx: &ProjectCx| {
        let a = function(cx, "a");
        let is_save = |code: &Code| {
            let is_call = matches!(code.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
            is_call && code.name() == "save"
        };
        let save = a.inside().find(is_save).unwrap();
        let targets = save.possible_targets();
        let how = targets.first().and_then(|&target| save.goes_to(target));
        let is_sure = how == Some(Certainty::Sure);
        assert_eq!(save.sure_targets().is_empty(), !is_sure);
        assert_eq!(save.definitions().is_empty(), !is_sure);
        assert_eq!(a.reaches("end"), !targets.is_empty());
        for &target in &targets {
            assert!(target.possible_callers().contains(&save));
        }
        let taint = Taint::new().source(call("secret")).sink(call("end"));
        assert_eq!(cx.taint(taint).is_empty(), targets.is_empty());
        vec![format!("{} {how:?}", targets.len())]
    };
    lines(code, knows).remove(0)
}

#[test]
fn a_function_can_be_from_a_macro() {
    let macros = "macro_rules! make { () => { pub fn save(x: u8) { end(x); } } }
        macro_rules! named { ($name:ident) => { fn $name(x: u8) { end(x); } } }
        macro_rules! two { ($a:ident, $b:ident) => { fn $a(x: u8) { end(x); } fn $b(x: u8) { end(x); } } }
        macro_rules! maybe { () => { fn save(x: u8) { end(x); } }; (no) => {} }
        macro_rules! method { ($t:ident, $name:ident) => { impl $t { fn $name(&self, x: u8) { end(x); } } } }
        macro_rules! fixed { () => { fn save(&self, x: u8) { end(x); } } }
        macro_rules! own { ($name:ident) => { fn $name(&self, x: u8) { end(x); } } }
        macro_rules! of_t { () => { impl T { fn save(x: u8) { end(x); } } } } struct S; struct T; struct O;
        macro_rules! hidden { () => { fn b() { fn save(x: u8) { end(x); } } } }
        #[cfg(unix)] macro_rules! on_unix { ($name:ident) => { fn $name(x: u8) { end(x); } } }
        #[cfg(windows)] macro_rules! on_unix { ($name:ident) => {} }";
    let (sure, unsure, none) = ("1 Some(Sure)", "1 Some(OneOfFew)", "0 None");
    for (code, expected) in [
        ("mod c { make!(); fn a() { save(secret()); } }", sure),
        ("mod c { named!(save); fn a() { save(secret()); } }", sure),
        ("mod c { fn a() { named!(save); save(secret()); } }", sure),
        ("mod c { make!(); } fn a() { c::save(secret()); }", sure),
        (
            "mod c { make!(); } use c::save; fn a() { save(secret()); }",
            sure,
        ),
        (
            "mod c { make!(); } mod d { use super::c::*; fn a() { save(secret()); } }",
            sure,
        ),
        // The first input is the name of the first one, and only one rule makes a function.
        (
            "mod c { two!(save, load); fn a() { save(secret()); } }",
            sure,
        ),
        ("mod c { maybe!(); fn a() { save(secret()); } }", sure),
        ("mod c { maybe!(no); fn a() { save(secret()); } }", none),
        // Another macro says what the name is.
        (
            "macro_rules! outer { ($n:ident) => { two!($n, save); } }
            mod c { outer!(load); fn a() { save(secret()); } }",
            sure,
        ),
        // Another macro with this name makes none.
        (
            "mod c { on_unix!(save); fn a() { save(secret()); } }",
            unsure,
        ),
        // This code cannot use it.
        (
            "mod c { make!(); } mod d { fn a() { save(secret()); } }",
            none,
        ),
        (
            "mod c { fn b() { make!(); } fn a() { save(secret()); } }",
            none,
        ),
        ("mod c { named!(load); fn a() { save(secret()); } }", none),
        ("mod c { hidden!(); fn a() { save(secret()); } }", none),
        // Methods belong to the type, wherever the macro is used.
        (
            "mod c { use super::S; method!(S, save); } fn a(s: S) { s.save(secret()); }",
            sure,
        ),
        (
            "mod c { fn b() { of_t!(); } } fn a() { T::save(secret()); }",
            sure,
        ),
        (
            "mod c { use super::S; method!(S, save); } fn a() { O::save(secret()); }",
            none,
        ),
        ("of_t!(); fn a() { save(secret()); }", none),
        // In an `impl`, it is one of the type and not of the module.
        (
            "impl S { fixed!(); } fn a(s: S) { s.save(secret()); }",
            sure,
        ),
        (
            "impl S { fixed!(); } fn a(s: S) { S::save(&s, secret()); }",
            sure,
        ),
        (
            "impl S { own!(save); } fn a(s: &S) { s.save(secret()); }",
            sure,
        ),
        (
            "impl S { named!(save); } fn a() { S::save(secret()); }",
            sure,
        ),
        (
            "trait Save { fn save(&self, x: u8); } impl Save for S { fixed!(); } fn a(s: S) { s.save(secret()); }",
            sure,
        ),
        ("impl S { named!(save); } fn a() { save(secret()); }", none),
        (
            "impl S { named!(save); } fn a() { O::save(secret()); }",
            none,
        ),
        (
            "trait Save { named!(save); } fn a() { save(secret()); }",
            none,
        ),
        (
            "impl S { fn b() { named!(save); } } fn a() { S::save(secret()); }",
            none,
        ),
        ("impl S { fn a() { named!(save); save(secret()); } }", sure),
        // Its own function comes first.
        (
            "mod c { fn save(x: u8) { end(x); } fn b() { make!(); } fn a() { save(secret()); } }",
            "1 Some(Sure)",
        ),
    ] {
        let code = format!("{code} {macros}");
        assert_eq!(made_by_a_macro(&code), expected, "{code}");
    }
}

/// Written by somebody who wants us to be slow.
#[test]
fn a_lot_of_functions_from_macros_are_no_problem() {
    let functions: String = (0..3_000)
        .map(|n| format!("fn f{n}() {{ end(1); }} "))
        .collect();
    let code = format!(
        "macro_rules! make {{ ($name:ident) => {{ {functions} fn $name() {{}} }} }}
        {} fn f() {{ {} }}",
        "make!(a); ".repeat(3_000),
        "f1(); a(); ".repeat(3_000)
    );
    assert_eq!(ways(&code)[0], "f1() > end(1)");
}

#[test]
fn a_walk_stops_where_the_rule_says() {
    let own = "fn save() { end(1); } fn log(x: u8) {}
        fn away(work: Work) { work(); }
        fn run(name: &str, work: Work) { log(1); away(work); }
        fn twice(work: Work) { run(\"a\", move || work()); }
        fn here(work: Work) { log(2); work(); }
        fn some(work: Work) { if x { away(work) } else { work() } }
        fn circle(work: Work) { circle(work) }
        struct Pool; impl Pool { fn go(&self, work: Work) { away(work); } }";
    let save = &["save() > end(1)"][..];
    for (code, expected) in [
        ("fn f() { away(|| save()); }", &[][..]),
        ("fn f() { away(save); }", &[]),
        ("fn f() { away(end); }", &[]),
        ("fn f() { x::away(move || { let y = 1; save() }); }", &[]),
        ("fn f() { away(|| end(2)); save(); }", save),
        ("fn f() { a(); } fn a() { away(|| save()); }", &[]),
        // These only give it to `away`.
        ("fn f() { run(\"a\", || save()); }", &[]),
        ("fn f() { run(\"a\", save); }", &[]),
        ("fn f() { twice(|| save()); }", &[]),
        ("fn f(pool: Pool) { pool.go(|| save()); }", &[]),
        ("fn f() { let work = move || save(); away(work); }", &[]),
        (
            "fn f() { let work = async { save() }; x::away(work); }",
            &[],
        ),
        (
            "fn f() { let work = Box::new(|| save()); run(\"a\", work); }",
            &[],
        ),
        ("fn f() { let work = save; away(Box::new(work)); }", &[]),
        // The value is made here, and only given to it.
        ("fn f() { run(save(), 1); }", save),
        // These run it here, at least sometimes.
        ("fn f() { here(|| save()); }", save),
        ("fn f() { some(|| save()); }", save),
        ("fn f() { let work = || save(); work(); }", save),
        ("fn f() { let work = || save(); away(work); work(); }", save),
        ("fn f() { x.unknown(|| save()); }", save),
    ] {
        assert_eq!(ways(&format!("{own} {code}")), expected, "{code}");
    }
    // It is asked for the code itself, so what is around it does not matter.
    let code = "fn f() { away(|| { a(); away(|| a()); }); } fn a() { end(1); }";
    let found = lines(code, |cx| {
        let ways = cx
            .walk()
            .stop_at(|code| code.name() == "away")
            .down_to(is_end);
        let closures = cx.find(|code| matches!(code.kind(), Kind::Closure { .. }));
        ways.from(closures[0]).iter().map(shown).collect()
    });
    assert_eq!(found, ["a() > end(1)"]);
}

/// The ways from the first loop.
#[test]
fn a_walk_can_start_in_a_part_of_a_function() {
    for (code, expected) in [
        (
            "fn f() { a(); loop { a(); } end(2); }",
            &["a() > end(1)"][..],
        ),
        ("fn f() { a(); loop { b(); } }", &[]),
        (
            "fn f() { let go = || a(); loop { go(); } }",
            &["go > a() > end(1)"],
        ),
        (
            "fn f() { let go = async { a() }; loop { run(go); } }",
            &["go > a() > end(1)"],
        ),
        ("fn f() { let go = || a(); let x = 1; loop { x; } }", &[]),
        ("fn f() { let go = || go(); loop { go(); } }", &[]),
    ] {
        let code = format!("{code} fn a() {{ end(1); }} fn b() {{}}");
        let found = lines(&code, |cx| {
            let ways = cx.walk().down_to(is_end);
            let one = cx.find(|code| matches!(code.kind(), Kind::Loop { .. }))[0];
            assert_eq!(
                ways.shortest_from(one).is_some(),
                !ways.from(one).is_empty()
            );
            ways.from(one).iter().map(shown).collect()
        });
        assert_eq!(found, expected, "{code}");
    }
}

/// The ways up from the first `end`, to every `pub` function and every `async` block.
fn up(code: &str) -> Vec<String> {
    let mut found = lines(code, |cx| {
        let end = cx.find(is_end)[0];
        let is_start = |code: Code| code.is_public() || matches!(code.kind(), Kind::Async { .. });
        let walk = cx.walk().stop_at(|code| code.name() == "away");
        walk.up_from(end, is_start).iter().map(shown).collect()
    });
    found.sort();
    found
}

#[test]
fn a_walk_can_go_up() {
    for (code, expected) in [
        ("pub fn f() { end(1); }", &["end(1)"][..]),
        (
            "pub fn f() { a(); } fn a() { b(); } fn b() { end(1); }",
            &["a() > b() > end(1)"],
        ),
        // Each start has one way, and nothing above it has another one.
        (
            "pub fn f() { a(1); a(2); } pub fn g() { a(3); } pub fn h() { f(); } fn a() { end(1); }",
            &["a(1) > end(1)", "a(3) > end(1)"],
        ),
        (
            "fn f() { x(async { a() }); } fn a() { end(1); }",
            &["a() > end(1)"],
        ),
        (
            "pub fn f() { x(async { a() }); } fn a() { end(1); }",
            &["a() > end(1)"],
        ),
        // What keeps the start from running does not matter for the way from there.
        (
            "fn f() { away(|| x(async { a() })); } fn a() { end(1); }",
            &["a() > end(1)"],
        ),
        ("pub fn f() { away(|| a()); } fn a() { end(1); }", &[]),
        ("pub fn f() { a(); } fn a() { away(|| end(1)); }", &[]),
        ("fn f() { a(); } fn a() { f(); end(1); }", &[]),
        (
            "macro_rules! stop { () => { end(1) } } pub fn f() { stop!(); }",
            &["stop!() > end(1)"],
        ),
        (
            "trait T { fn go(&self); } struct A; impl T for A { fn go(&self) { end(1); } }
            pub fn f(x: &dyn T) { x.go(); } pub fn g(x: A) { x.go(); }",
            &["x.go() > end(1)", "x.go() > end(1)"],
        ),
        ("#[test] pub fn f() { a(); } fn a() { end(1); }", &[]),
    ] {
        assert_eq!(up(code), expected, "{code}");
    }
    // A function is its own last step.
    let found = lines("pub fn f() { a(); } fn a() {}", |cx| {
        let ways = cx.walk().up_from(function(cx, "a"), Code::is_public);
        ways.iter().map(shown).collect()
    });
    assert_eq!(found, ["a() > fn a() {}"]);
}

#[test]
fn a_walk_up_through_an_into_fits_the_call_that_it_comes_from() {
    let code = "struct Id; struct Key; impl From<Key> for Id { fn from(x: Key) -> Id { end(1) } }
        fn make(id: impl Into<Id>) { let id: Id = id.into(); } fn pass(x: impl Into<Id>) { make(x) }
        pub fn a(key: Key) { make(key); } pub fn b(id: Id) { make(id); } pub fn c(own: Key) { pass(own); }
        pub fn d(id: Id) { pass(id); }";
    assert_eq!(
        up(code),
        [
            "make(key) > id.into() > end(1)",
            "pass(own) > make(x) > id.into() > end(1)"
        ]
    );
    // Each input has callers of its own, also if a function has two of them.
    let code = "struct Id; struct Key; impl From<Key> for Id { fn from(x: Key) -> Id { end(1) } }
        fn make(id: impl Into<Id>, other: impl Into<Id>) { let id: Id = id.into(); let other: Id = other.into(); }
        pub fn a(key: Key, id: Id) { make(key, id); } pub fn b(key: Key, id: Id) { make(id, key); }
        pub fn c(id: Id) { make(id, id); }";
    assert_eq!(
        up(code),
        [
            "make(id, key) > other.into() > end(1)",
            "make(key, id) > id.into() > end(1)"
        ]
    );
}

#[test]
fn tests_are_left_out_unless_the_rule_wants_them() {
    let code = "fn a() { end(1); } #[test] fn f() { a(); }";
    let find = |cx: &ProjectCx| {
        let ways = cx.walk().down_to(is_end);
        let down = ways.from(function(cx, "f")).len();
        let up = cx
            .walk()
            .up_from(cx.find(is_end)[0], |code| code.name() == "f");
        vec![format!("{down} {}", up.len())]
    };
    for (with_tests, expected) in [(false, "0 0"), (true, "1 1")] {
        let found = check(Rule(find, with_tests)).file("src/lib.rs", code).run();
        assert_eq!(found[0].message(), expected);
    }
}

#[test]
fn a_macro_is_reached_too() {
    let code = "fn page() { load(); } fn load() { sqlx::query!(\"a\"); }
        macro_rules! fail { ($x:expr) => { tracing::error!($x) }; () => {} }
        macro_rules! ask { () => { check() } } fn stop() { fail!(1); ask!(); } fn check() {}";
    for (from, name, reaches, surely) in [
        ("page", "sqlx::query", true, true),
        ("page", "sqlx::query!", true, true),
        ("page", "query", true, true),
        ("page", "sqlx::other", false, false),
        ("page", "load!", false, false),
        ("page", "crate::load", true, true),
        // The other arm of `fail` does nothing.
        ("stop", "tracing::error!", true, false),
        // Only `reaches` looks into the project's own macros.
        ("stop", "crate::check", true, false),
    ] {
        let found = lines(code, move |cx| {
            let from = function(cx, from);
            let found = (from.reaches(name), from.always_calls(name));
            vec![format!("{found:?}")]
        });
        assert_eq!(found, [format!("{:?}", (reaches, surely))], "{from} {name}");
    }
}

/// Written by somebody who wants us to be slow. A rule asks for each function.
#[test]
fn a_long_chain_of_calls_is_no_problem() {
    let count = 3_000;
    let chain = (0..count).map(|n| format!("fn f{n}() {{ f{}(|| go()); }}\n", n + 1));
    let nested = format!(
        "fn deep() {{ {} end(1) {} }}",
        "a(|| ".repeat(50),
        ")".repeat(50)
    );
    let wide = format!("fn wide() {{ {} }}", "f0(1); ".repeat(count));
    let code = format!(
        "{}fn f{count}() {{ end(1); }}\n{nested}\n{wide}",
        chain.collect::<String>()
    );
    let found = lines(&code, |cx| {
        let walk = cx.walk().stop_at(|code| code.name() == "away");
        let ways = walk.down_to(is_end);
        let lengths = cx
            .functions()
            .into_iter()
            .map(|one| ways.shortest_from(one).map_or(0, |way| way.steps().len()));
        vec![lengths.max().unwrap().to_string()]
    });
    assert_eq!(found, [(count + 2).to_string()]);
}

#[test]
fn the_whole_project_is_not_read_for_each_file() {
    struct EachFile;
    impl Plugin for EachFile {
        fn id(&self) -> &'static str {
            "each-file"
        }
        fn check_file(&self, cx: &zeroday::sdk::FileCx, _: &mut Findings) {
            cx.project().walk().down_to(is_end);
        }
    }
    let run = || check(EachFile).file("src/lib.rs", "fn f() {}").run();
    let error = std::panic::catch_unwind(run).unwrap_err();
    let text = error.downcast_ref::<String>().unwrap();
    assert!(
        text.contains("call Walk::down_to in check_project"),
        "{text}"
    );
}

#[test]
fn a_call_gives_something_for_each_input() {
    let own =
        "struct A; impl A { fn go(&self, x: u8, (y, z): (u8, u8)) {} fn new(x: u8) -> A { A } }
        fn a(x: u8, y: u8) {} fn some(#[cfg(unix)] x: u8, y: u8) {}";
    for (code, expected) in [
        ("a(1, 2)", "x: u8 = 1, y: u8 = 2"),
        ("a(b(3), 2)", "x: u8 = b(3), y: u8 = 2"),
        ("A::new(1)", "x: u8 = 1"),
        (
            "A::new(1).go(2, (3, 4))",
            "&self = A::new(1), x: u8 = 2, (y, z): (u8, u8) = (3, 4)",
        ),
        (
            "A::go(&A, 2, t)",
            "&self = &A, x: u8 = 2, (y, z): (u8, u8) = t",
        ),
        ("some(1, 2)", "x: u8 = 1, y: u8 = 2"),
        ("some(1)", "y: u8 = 1"),
        // These do not fit.
        ("a(1)", ""),
        ("list.map(a)", ""),
    ] {
        let code = format!("{own} fn f() {{ {code}; }}");
        let found = lines(&code, |cx| {
            let calls = function(cx, "f").inside();
            // The others are inside of it.
            let is_own = |code: &Code| !code.sure_targets().is_empty() && code.parent().is_some();
            let call = calls.filter(is_own).max_by_key(|call| call.text().len());
            let call = call.unwrap();
            let pairs = call.args_for(call.sure_targets()[0]).into_iter();
            let pairs = pairs.map(|(input, given)| format!("{} = {}", input.text(), given.text()));
            vec![pairs.collect::<Vec<_>>().join(", ")]
        });
        assert_eq!(found.join(""), expected, "{code}");
    }
}

/// Reports the way from each caller of `end`.
struct EachWay(bool);

impl Plugin for EachWay {
    fn id(&self) -> &'static str {
        "each-way"
    }

    fn include_tests(&self) -> bool {
        self.0
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for call in cx.find(|code| matches!(code.kind(), Kind::Call { .. })) {
            let ends = call
                .sure_targets()
                .into_iter()
                .filter(|target| target.name() == "end");
            for end in ends {
                out.report_route(&Route::new([call, end]), "a way");
            }
        }
    }
}

#[test]
fn a_route_through_a_test_is_left_out() {
    let code = "fn end() {} fn f() { end(); }
        #[test] fn g() { end(); }
        #[cfg(test)] mod tests { fn h() { crate::end(); } }";
    for (with_tests, expected) in [(false, 1), (true, 3)] {
        let found = check(EachWay(with_tests)).file("src/lib.rs", code).run();
        assert_eq!(found.len(), expected, "{with_tests}");
    }
}

#[test]
fn a_trait_can_reach_what_its_types_do() {
    let own = "trait Store: Read { fn save(&self); } trait Read { fn load(&self); }
        struct A; impl Store for A { fn save(&self) { sqlx::query(1); } }
        impl Read for A { fn load(&self) { std::fs::read(1); } }
        struct B; impl Store for B { fn save(&self) {} } impl Read for B { fn load(&self) {} }";
    for (code, reaches, surely) in [
        ("fn f(x: A) { x.save(); }", true, true),
        ("fn f(x: B) { x.save(); }", false, false),
        ("fn f(x: &dyn Store) { x.save(); }", true, false),
        ("fn f(x: Arc<dyn Store>) { x.save(); }", true, false),
        ("fn f(x: impl Store) { x.save(); }", true, false),
        (
            "struct C<S> { x: S } impl<S: Store> C<S> { fn f(&self) { self.x.save(); } }",
            true,
            false,
        ),
        ("fn f(x: &dyn Store) { x.load(); }", false, false),
        // It could be anything.
        ("fn f() { make().save(); }", false, false),
    ] {
        let found = lines(&format!("{own} {code}"), |cx| {
            let from = function(cx, "f");
            let found = (
                from.reaches("sqlx::query"),
                from.always_calls("sqlx::query"),
            );
            vec![format!("{found:?}")]
        });
        assert_eq!(found, [format!("{:?}", (reaches, surely))], "{code}");
    }
}

/// A walk leaves out calls that can go to very many functions, and has to say so. But only if it
/// would have followed them.
#[test]
fn a_scan_says_if_a_walk_misses_calls() {
    let problems = |code: &str, least: Certainty| {
        let own =
            |n| format!("struct S{n}; impl Load for S{n} {{ fn load(&self) {{ end(1); }} }}\n");
        let own: String = (0..17).map(own).collect();
        let code = format!("trait Load {{ fn load(&self); }} {own} {code}");
        let walk = move |cx: &ProjectCx| {
            cx.walk().at_least(least).down_to(is_end);
            Vec::new()
        };
        let problems = check(Rule(walk, false))
            .file("src/lib.rs", &code)
            .problems();
        assert!(
            problems
                .iter()
                .all(|problem| problem.ends_with("share them: load"))
        );
        problems.len()
    };
    let unknown = "fn f() { make().load(); }";
    let by_trait = "fn f(x: &dyn Load) { x.load(); }";
    for (code, least, expected) in [
        (unknown, Certainty::SameName, 1),
        (unknown, Certainty::OneOfFew, 0),
        (unknown, Certainty::Sure, 0),
        (by_trait, Certainty::SameName, 1),
        (by_trait, Certainty::OneOfFew, 1),
        (by_trait, Certainty::Sure, 0),
    ] {
        assert_eq!(problems(code, least), expected, "{code} {least:?}");
    }
}

/// A rule can stop where nothing is forgotten, and is then also asked about blocks.
#[test]
fn a_walk_can_stop_at_code_that_is_always_followed_by_something() {
    let own = "fn change() {} fn done() {} fn audit() {} fn away() { change(); }";
    for (code, count) in [
        ("fn f() { change(); done() }", 1),
        ("fn f() { change(); done(); }", 1),
        ("fn f() { away(); done() }", 1),
        (
            "fn f(x: bool) { if x { change(); done() } else { done() } }",
            1,
        ),
        (
            "fn f(x: u8) { match x { 1 => { away(); audit() } _ => change() } }",
            1,
        ),
        ("fn f() { change(); audit(); }", 0),
        ("fn f() { away(); audit(); done() }", 0),
        (
            "fn f(x: bool) { if x { change(); audit() } else { done() } }",
            0,
        ),
    ] {
        let found = lines(&format!("{own} {code}"), |cx| {
            let is_audited = |code: Code| {
                let exits = code.exits_without(|other| other.is_call_to("audit"));
                exits.is_empty()
            };
            let walk = cx.walk().stop_at(is_audited);
            let changes = walk.down_to(|code| code.is_call_to("change") && !is_audited(code));
            let ways = changes.from(function(cx, "f"));
            ways.iter().map(shown).collect()
        });
        assert_eq!(found.len(), count, "{code} {found:?}");
    }
}

/// Every `impl`, trait, module and file has functions in it, and these can be the start of a way.
#[test]
fn a_way_can_start_in_an_impl() {
    for (code, expected) in [
        ("impl Drop for A { fn drop(&mut self) { end(); } }", "end()"),
        (
            "impl A { fn b() {} fn c() { d(); } } fn d() { end(); }",
            "d() > end()",
        ),
        (
            "impl A { fn c() { d(); } fn e() { end(); } } fn d() { end(); }",
            "end()",
        ),
        ("impl A { fn b() {} } fn d() { end(); }", ""),
        ("trait B { fn b() { end(); } }", "end()"),
        ("mod m { impl A { fn b() { let f = || end(); } } }", "end()"),
        ("fn f() { end(); impl A { fn b() {} } }", ""),
        ("fn f() { impl A { fn b() { end(); } } }", "end()"),
    ] {
        let found = lines(code, |cx| {
            let ways = cx.walk().down_to(is_end);
            let is_start = |code: Code| {
                matches!(
                    code.kind(),
                    Kind::Impl { .. } | Kind::Interface { .. } | Kind::Module { .. }
                )
            };
            let mut files = cx.files();
            let start = files.find_map(|file| file.find(is_start).first().copied());
            let way = start.and_then(|start| ways.shortest_from(start));
            vec![way.map_or(String::new(), |way| shown(&way))]
        });
        assert_eq!(found.join(""), expected, "{code}");
    }
}
