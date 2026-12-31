//! Checks every method a rule can use.

mod support;

use support::{run, run_once};
use zeroday::check;
use zeroday::sdk::{
    Certainty, Code, Example, FileCx, Finding, Findings, Kind, Plugin, ProjectCx, Route, Taint,
    TextHit,
};

/// Everything that `find` gives for `src/lib.rs`, as text.
fn found(
    code: &str,
    find: impl for<'a> Fn(FileCx<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        for code in find(cx) {
            out.report(code, "");
        }
    };
    let findings = run(&[("src/lib.rs", code)], rule);
    findings.iter().map(|f| f.code().to_owned()).collect()
}

/// Which calls in a function are before which other ones.
fn before(body: &str) -> Vec<String> {
    let code = format!("fn f(x: X) {{ {body} }} fn g() {{ last(); }}");
    let rule = |cx: FileCx, out: &mut Findings| {
        let calls = cx.find(|code| matches!(code.kind(), Kind::Call { .. }));
        for &a in &calls {
            for &b in calls.iter().filter(|&&b| a.is_written_before(b)) {
                assert!(a != b && !b.is_written_before(a));
                out.report(a, format!("{} {}", a.name(), b.name()));
            }
        }
    };
    let findings = run(&[("src/lib.rs", &code)], rule);
    findings.iter().map(|f| f.message().to_owned()).collect()
}

#[test]
fn code_in_one_function_has_an_order() {
    for body in [
        "check(); save();",
        "save(check());",
        "check(x).then(|| save(x));",
        "if check() { save(); }",
        "let a = check()?; return save(a);",
        "check(x) && save(x)",
        // What it cannot tell, as the docs say.
        "if a { check(); } save();",
        "let a = || check(); save();",
        "loop { check(); save(); }",
    ] {
        assert_eq!(before(body), ["check save"], "{body}");
    }
    assert_eq!(before("fn inner() { check(); } save();"), [""; 0]);
}

#[test]
fn what_is_inside_comes_first() {
    let code = "fn f() { -g(); return h(); }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        let function = cx.functions()[0];
        for call in cx.find(|code| matches!(code.kind(), Kind::Call { .. })) {
            let around = call.parent().unwrap();
            assert!(call.is_written_before(around) && !around.is_written_before(call));
            assert!(!function.is_written_before(call) && !call.is_written_before(function));
            out.report(call, "");
        }
    });
    assert_eq!(findings.len(), 2);
}

/// What `look` says about each function in `src/lib.rs`.
fn functions(
    code: &str,
    look: impl for<'a> Fn(Code<'a>) -> String + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        for function in cx.functions() {
            out.report(function, look(function));
        }
    };
    let findings = run(&[("src/lib.rs", code)], rule);
    findings.iter().map(|f| f.message().to_owned()).collect()
}

#[test]
fn functions_that_are_passed_on_count_as_called() {
    let code = "use std::process::exit; fn f() { a.map(exit); let g = exit; exit(1); }
        #[exit] fn exit_all() { std::process::exit!(); if let exit(x) = y {} }";
    assert_eq!(
        found(code, |cx| cx.calls("exit")),
        ["exit", "exit", "exit(1)"]
    );
}

#[test]
fn calls_match_the_end_of_the_name() {
    let code = "
        use sqlx::query as q;
        struct Store;
        impl Store { fn clean(&self) { self.clean(); } }
        fn f(s: &Store, x: X) { q(1); sqlx::my_query(2); s.clean(); x.clean(); }";
    assert_eq!(found(code, |cx| cx.calls("query")), ["q(1)"]);
    assert_eq!(found(code, |cx| cx.calls("sqlx::query")), ["q(1)"]);
    let clean = ["self.clean()", "s.clean()"];
    assert_eq!(found(code, |cx| cx.calls("Store::clean")), clean);
    assert_eq!(found(code, |cx| cx.calls("crate::Store::clean")), clean);
    let all = found(code, |cx| cx.method_calls("clean"));
    assert_eq!(all, ["self.clean()", "s.clean()", "x.clean()"]);
}

#[test]
fn macros_are_found_by_name() {
    let code = "use log::info as say; fn f() { say!(\"a\"); println!(\"b\"); info(1); }";
    assert_eq!(found(code, |cx| cx.macros("log::info")), ["say!(\"a\")"]);
    assert_eq!(found(code, |cx| cx.macros("println")), ["println!(\"b\")"]);
}

#[test]
fn a_use_is_reported_where_the_name_is_written() {
    let uses = |code: &str| found(code, |cx| cx.uses_of("stripe"));
    assert_eq!(
        uses("use stripe::Charge; fn f(c: Charge) { Charge::new(1); }"),
        ["stripe::Charge"]
    );
    assert_eq!(
        uses("fn f(c: stripe::Charge) { stripe::pay(1); }"),
        ["stripe::Charge", "stripe::pay"]
    );
    let star = "use stripe::*; fn f(a: String, b: Option<u8>) { Some(1); println!(\"a\"); pay(); }";
    assert_eq!(uses(star), ["stripe::*"]);
    assert_eq!(uses("fn f() { stripe_mock::pay(1); }"), [""; 0]);

    let own = "use crate::db::*; mod db { pub fn load() {} } fn f() { load(); db::load(); }";
    let found = found(own, |cx| cx.uses_of("crate::db"));
    assert_eq!(found, ["crate::db::*", "db::load"]);
}

/// An input has the name of its variable, if it is a single one.
#[test]
fn an_input_has_a_name() {
    let code =
        "struct A; impl A { fn f(&mut self, nonce: &[u8], mut key: Key, _: u8, (a, b): (u8, u8),
        Json(user): Json<User>, User { id }: User, [first, ..]: [u8; 2], _left: u8, &by: &u8) {} }
        fn g() { list.map(|x, (y, z)| x); }";
    let names = |cx: FileCx, out: &mut Findings| {
        for function in cx.find(|code| !code.params().is_empty()) {
            let params = function.params();
            let names = params.iter().map(|input| match input.name() {
                "" => "-",
                name => name,
            });
            out.report(function, names.collect::<Vec<_>>().join(" "));
        }
    };
    let findings = run(&[("src/lib.rs", code)], names);
    let found: Vec<&str> = findings.iter().map(|f| f.message()).collect();
    assert_eq!(found, ["self nonce key - - - - - _left by", "x -"]);

    // This is how a rule finds what a call gives for an input.
    let code = "fn seal(key: &Key, mut nonce: [u8; 12]) {} fn f(k: Key) { seal(&k, [0; 12]); }";
    let given = found_for(code, "nonce");
    assert_eq!(given, ["[0; 12]"]);
    assert_eq!(found_for(code, "other"), [""; 0]);
}

/// What the calls of `seal` give for one of its inputs.
fn found_for(code: &str, name: &'static str) -> Vec<String> {
    found(code, move |cx| {
        let calls = cx.calls("seal").into_iter();
        let pairs = calls.flat_map(|call| {
            let targets = call.sure_targets().into_iter();
            targets.flat_map(move |function| call.args_for(function))
        });
        let wanted = pairs.filter(|(input, _)| input.name() == name);
        wanted.map(|(_, given)| given).collect()
    })
}

#[test]
fn types_and_functions_are_listed() {
    let code = "struct A; enum B {} trait C { fn c(); } type D = u8; fn d() {}";
    let types = found(code, |cx| cx.types());
    assert_eq!(types, ["struct A;", "enum B {}", "trait C { fn c(); }"]);
    assert_eq!(functions(code, |f| f.name().to_owned()), ["c", "d"]);
}

#[test]
fn code_knows_what_is_around_it() {
    let code = "impl S {\n  fn f() {\n    list.map(|x| x.unwrap());\n  }\n}";
    let functions = found(code, |cx| {
        let calls = cx.method_calls("unwrap").into_iter();
        calls.filter_map(Code::function).collect()
    });
    assert_eq!(functions.len(), 1);
    let lines = functions_lines(code);
    assert_eq!(lines, ["2 3"]);
    let same = found(code, |cx| {
        let call = cx.method_calls("unwrap")[0];
        let again = cx.find(|code| code == call);
        assert_ne!(call.parent(), Some(call));
        assert_eq!(call.around().last(), Some(cx.code()));
        again
    });
    assert_eq!(same, ["x.unwrap()"]);
}

fn functions_lines(code: &str) -> Vec<String> {
    functions(code, |f| format!("{} {}", f.line(), f.line_count()))
}

#[test]
fn everything_with_a_name_gives_it() {
    let code = "use a::b as c; #[derive(Debug)] struct S { x: u8 } fn f(p: P) { c(1); d!(2); p.e(); S { x: 1 }; p; }";
    let names = |wanted: fn(&Kind) -> bool| {
        let rule = move |cx: FileCx, out: &mut Findings| {
            for code in cx.find(|code| wanted(code.kind())) {
                out.report(code, format!("{} {:?}", code.name(), code.full_names()));
            }
        };
        let findings = run(&[("src/lib.rs", code)], rule);
        findings
            .iter()
            .map(|f| f.message().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(|k| matches!(k, Kind::Call { .. })), ["c [\"a::b\"]"]);
    assert_eq!(names(|k| matches!(k, Kind::Macro { .. })), ["d [\"d\"]"]);
    assert_eq!(
        names(|k| matches!(k, Kind::New { .. })),
        ["S [\"my_app::S\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::TypeDef { .. })),
        ["S [\"my_app::S\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::Attribute { .. })),
        ["derive [\"derive\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::MethodCall { .. })),
        ["e [\"P::e\"]"]
    );
    assert_eq!(names(|k| matches!(k, Kind::Field { .. })), [""; 0]);
}

#[test]
fn words_and_attributes_before_a_function_are_known() {
    let code = "#[inline] #[doc(hidden)] pub async fn a() {} pub(crate) unsafe fn b() {}";
    let look = |f: Code| {
        let attributes: Vec<_> = f.attributes().iter().map(|a| a.name()).collect();
        let args = f.attributes().iter().map(|a| a.args().len()).sum::<usize>();
        let words = (f.is_public(), f.is_async(), f.is_unsafe());
        format!("{attributes:?} {args} {words:?}")
    };
    assert_eq!(
        functions(code, look),
        [
            "[\"inline\", \"doc\"] 1 (true, true, false)",
            "[] 0 (false, false, true)",
        ]
    );
}

#[test]
fn calls_lead_to_functions() {
    let files = [
        (
            "src/lib.rs",
            "mod auth; use auth::check as c; fn a(u: User) { b(u); } fn b(u: User) { c(u); } fn d() { sqlx::query(1); }",
        ),
        (
            "src/auth.rs",
            "pub struct User; pub fn check(u: User) { u.check_permission(); }",
        ),
    ];
    let findings = run(&files, |cx, out| {
        for function in cx.functions() {
            if let Some(route) = function.route_to("check_permission") {
                assert!(function.reaches("check_permission"));
                out.report(function, "").route(&route);
            }
        }
        for call in cx.find(|code| matches!(code.kind(), Kind::Call { .. })) {
            for target in call.sure_targets() {
                out.report(target, "a target");
            }
        }
    });
    let routes: Vec<Vec<&str>> = findings
        .iter()
        .map(|f| f.steps().iter().map(|step| step.code()).collect())
        .collect();
    assert_eq!(routes[0], ["b(u)", "c(u)", "u.check_permission()"]);
    assert_eq!(routes[1], ["c(u)", "u.check_permission()"]);
    let last = findings.last().unwrap();
    assert_eq!((last.path(), last.function()), ("src/auth.rs", "check"));
}

/// It is no call, so a search for the callers of `b` does not find `b`.
#[test]
fn only_calls_have_targets() {
    let code =
        "fn a(s: S) { b(); list.map(b); s.c(); } fn b() {} struct S; impl S { fn c(&self) {} }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        for code in cx.find(|code| !code.sure_targets().is_empty()) {
            out.report(code, "");
        }
    });
    let found: Vec<_> = findings.iter().map(Finding::code).collect();
    assert_eq!(found, ["b()", "b", "b", "s.c()"]);
}

/// The calls that go to the function `to` for sure, and all that can.
fn callers(code: &str, to: &'static str) -> [Vec<String>; 2] {
    let calls = |find: for<'a> fn(Code<'a>) -> Vec<Code<'a>>| {
        found(code, move |cx| {
            let functions = cx.functions().into_iter();
            let functions = functions.filter(|function| function.name() == to);
            functions.flat_map(find).collect()
        })
    };
    [
        calls(|function| function.sure_callers()),
        calls(|function| function.possible_callers()),
    ]
}

#[test]
fn a_function_knows_who_calls_it() {
    let code = "fn a() { save(1); } fn b() { list.map(save); other(2); } fn save(x: u8) {}
        mod c { use super::save as s; fn c() { s(3); } } fn d() { d::save(4); }";
    let expected = ["save(1)", "save", "s(3)"];
    assert_eq!(callers(code, "save"), [expected, expected]);

    // Not all calls are in a function.
    let code = r#"macro_rules! keep { () => { save(1) } } fn a() { keep!(); }
        #[error("{}", save(2))] struct A { #[error("{}", save(3))] a: u8 } fn save(x: u8) {}
        #[error("{}", save(4))] fn b() { #[error("{}", save(5))] let x = 1; }"#;
    let expected = ["save(4)", "save(5)", "save(1)", "save(2)", "save(3)"];
    assert_eq!(callers(code, "save"), [expected, expected]);

    // Nobody wrote down the type of `x`, and `T` can be both.
    let code = "trait T { fn go(&self); } struct A; struct B; fn f(a: A, t: &dyn T) { a.go(); t.go(); x.go(); }
        impl T for A { fn go(&self) {} }";
    let [sure, possible] = callers(code, "go");
    assert_eq!(sure, ["a.go()"]);
    assert_eq!(possible, ["a.go()", "t.go()", "x.go()"]);
    assert_eq!(callers("fn lonely() { x(); }", "lonely"), [[""; 0]; 2]);
}

/// A rule that takes the function around each caller has to know this.
#[test]
fn a_caller_can_be_outside_of_all_functions() {
    let code = r#"macro_rules! keep { () => { save(1) } } fn a() { keep!(); save(2); }
        #[derive(Error)] #[error("{}", save(3))] struct A { #[serde(default = "save")] a: u8 }
        static LAST: u8 = save(4); const SIZE: u8 = save(5); fn save(x: u8) -> u8 { x }"#;
    let outside = |callers: fn(Code) -> Vec<Code>| {
        let outside = move |call: &Code| call.function().is_none();
        found(code, move |cx| {
            let save = cx.functions().into_iter().find(|f| f.name() == "save");
            callers(save.unwrap()).into_iter().filter(outside).collect()
        })
    };
    let expected = ["save(4)", "save(5)", "save(1)", "save(3)"];
    assert_eq!(outside(|save| save.sure_callers()), expected);
    assert_eq!(outside(|save| save.possible_callers()), expected);
}

/// A rule that reports each possible caller would be wrong about every map and channel.
#[test]
fn a_method_of_a_library_is_no_caller() {
    let own = "use std::collections::HashMap; use std::ops::Deref; use std::path::Path;
        use tokio::sync::oneshot::Sender;
        trait Storage { fn get(&self, key: &str); }
        impl<T: AsRef<Path>> Storage for T { fn get(&self, key: &str) {} }
        struct Mail { tx: Option<Sender<u8>> } impl Mail { fn send(&self, x: u8) {} }
        struct Bits(Vec<bool>); struct Page; impl Page { fn len(&self) {} }
        impl Deref for Bits { type Target = [bool]; }";
    for (code, to, expected) in [
        (
            "fn f(map: HashMap<String, u8>) { map.get(x); }",
            "get",
            &[][..],
        ),
        ("fn f(dir: &Path) { dir.get(x); }", "get", &["dir.get(x)"]),
        (
            "fn f(mail: Mail) { mail.tx.take().unwrap().send(1); }",
            "send",
            &[],
        ),
        (
            "fn f(mail: Mail) { if let Some(tx) = mail.tx { tx.send(1); } }",
            "send",
            &[],
        ),
        (
            "fn f(mail: Mail) { mail.send(1); }",
            "send",
            &["mail.send(1)"],
        ),
        ("fn f(bits: Bits) { bits.len(); }", "len", &[]),
        (
            "fn f() { let bits = make(); bits.len(); }",
            "len",
            &["bits.len()"],
        ),
    ] {
        let [_, possible] = callers(&format!("{own} {code}"), to);
        assert_eq!(possible, expected, "{code}");
    }
}

/// Every function that the last call of `f` can go to, and how sure that is.
fn targets(code: &str) -> Vec<String> {
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        let calls =
            cx.find(|code| matches!(code.kind(), Kind::Call { .. } | Kind::MethodCall { .. }));
        let is_in_f = |call: &Code| call.function().is_some_and(|f| f.name() == "f");
        let call = calls.into_iter().rfind(is_in_f).unwrap();
        for function in call.possible_targets() {
            let how = call.goes_to(function).unwrap();
            assert_eq!(
                how == Certainty::Sure,
                call.sure_targets().contains(&function)
            );
            assert!(function.possible_callers().contains(&call));
            out.report(function, format!("{how:?}"));
        }
        // One without a body is in a trait, and `tests/traits.rs` is about those.
        let others = cx.functions().into_iter();
        let others = others.filter(|other| other.body().is_some());
        let mut others = others.filter(|other| !call.possible_targets().contains(other));
        assert!(others.all(|other| call.goes_to(other).is_none()));
    });
    let shown = |f: &Finding| format!("{} line {}", f.message(), f.line());
    findings.iter().map(shown).collect()
}

#[test]
fn a_call_knows_where_it_can_go() {
    let own = "trait Store: Read { fn save(&self); } trait Read { fn load(&self); }
        struct A; impl Store for A { fn save(&self) {} } impl Read for A { fn load(&self) {} }
        struct B; impl Store for B { fn save(&self) {} } impl Read for B { fn load(&self) {} }
        struct C; impl C { fn save(&self) {} fn load(&self) {} }";
    for (code, expected) in [
        ("fn f(x: A) { x.save(); }", &["Sure line 2"][..]),
        (
            "fn f(x: &dyn Store) { x.save(); }",
            &["OneOfFew line 2", "OneOfFew line 3"],
        ),
        (
            "fn f(x: impl Store) { x.save(); }",
            &["OneOfFew line 2", "OneOfFew line 3"],
        ),
        (
            "fn f<S: Store>(x: Arc<S>) { x.load(); }",
            &["OneOfFew line 2", "OneOfFew line 3"],
        ),
        (
            "fn f() { let x = make(); x.save(); }",
            &["SameName line 2", "SameName line 3", "SameName line 4"],
        ),
        ("fn f(x: Vec<u8>) { x.len(); }", &[]),
    ] {
        assert_eq!(targets(&format!("{own}\n{code}")), expected, "{code}");
    }
}

/// The functions that some code in `f` goes to for sure, with what each one gets for its inputs.
/// Checks that these functions know about it too.
fn goes_to(code: &str, wanted: &'static str) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let first = cx.find(|code| code.text() == wanted)[0];
        for function in first.sure_targets() {
            assert!(function.sure_callers().contains(&first), "{wanted}");
            let line = function.line();
            let given = first.args_for(function).into_iter();
            let given: Vec<&str> = given.map(|(_, given)| given.text()).collect();
            out.report(first, format!("line {line}: {}", given.join(", ")));
        }
    };
    support::messages(&[("src/lib.rs", code)], rule)
}

#[test]
fn an_operator_goes_to_its_method() {
    let own = "use std::{ops::*, sync::Arc}; struct Money(u8); struct Grid; struct Id(u8);
        impl Add for Money { type Output = Money; fn add(self, other: Money) -> Money { self } }
        impl Add<u8> for Money { type Output = Money; fn add(self, other: u8) -> Money { self } }
        impl Neg for Money { type Output = Money; fn neg(self) -> Money { self } }
        impl Index<u8> for Grid { type Output = u8; fn index(&self, at: u8) -> &u8 { &0 } }
        impl Deref for Id { type Target = u8; fn deref(&self) -> &u8 { &self.0 } }
        struct Row; impl Index<u8> for Row { type Output = u8; fn index(&self, at: u8) -> &u8 { &0 } }
        impl IndexMut<u8> for Row { fn index_mut(&mut self, at: u8) -> &mut u8 { todo!() } }";
    for (inputs, code, expected) in [
        ("a: Money, b: Money", "a + b", &["line 2: a, b"][..]),
        ("a: Money, b: u8", "a + b", &["line 3: a, b"]),
        ("a: Money", "a + 1", &["line 3: a, 1"]),
        // It can be one of two.
        ("a: Money", "a + make()", &[]),
        ("a: Money", "-a", &["line 4: a"]),
        ("a: Grid", "a[0]", &["line 5: a, 0"]),
        ("a: Arc<Grid>", "a[0]", &["line 5: a, 0"]),
        ("a: Id", "*a", &["line 6: a"]),
        // It can also be `index_mut`.
        ("a: Row", "a[0]", &[]),
        // These are not from the project.
        ("a: u8, b: u8", "a + b", &[]),
        ("a: Vec<u8>", "a[0]", &[]),
        ("a: Money, b: Money", "a - b", &[]),
        ("a: Money, b: Money", "a == b", &[]),
    ] {
        let all = format!("{own}\nfn f({inputs}) {{ let x = {code}; }}");
        assert_eq!(goes_to(&all, code), expected, "{code} with {inputs}");
    }
}

/// Says which types have a trait, and where these are.
struct ListImpls(&'static str);

impl Plugin for ListImpls {
    fn id(&self) -> &'static str {
        "list-impls"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for block in cx.impls_of(self.0) {
            let target = block.self_type().unwrap();
            let interface = block.interface().unwrap();
            let lines = target.definitions().into_iter().map(Code::line);
            let lines: Vec<usize> = lines.collect();
            let text = format!("{} for {} {lines:?}", interface.text(), target.text());
            out.report(block, text);
        }
        let blocks = cx.find(|code| matches!(code.kind(), Kind::Impl { .. }));
        for block in blocks.iter().filter(|block| block.interface().is_none()) {
            assert_eq!(block.self_type().unwrap().name(), "Bare");
        }
    }
}

#[test]
fn a_rule_can_find_every_impl_of_a_trait() {
    let jobs = "pub trait Job {} pub trait Of<T> {} pub struct Mail;
        pub struct Bare;
        impl Job for Mail {} impl Bare { fn run() { struct Inner; impl Job for Inner {} } }
        impl<T: Job> Job for Vec<T> {} impl Of<u8> for Mail {}
        impl std::fmt::Debug for Mail {}
        #[cfg(test)] mod tests { struct Fake; impl super::Job for Fake {} }";
    let other = "use crate::jobs::{Job as Work, Mail}; pub trait Job {}
        struct Page; impl Work for Page {} impl Job for Page {} impl Work for &Page {}";
    for (name, expected) in [
        (
            "crate::jobs::Job",
            &[
                "Job for Mail [1]",
                "Job for Inner [3]",
                "Job for Vec<T> []",
                "Work for Page [2]",
                "Work for Page [2]",
            ][..],
        ),
        ("crate::other::Job", &["Job for Page [2]"]),
        ("Of", &["Of<u8> for Mail [1]"]),
        ("std::fmt::Debug", &["std::fmt::Debug for Mail [1]"]),
        ("std::fmt::Display", &[]),
    ] {
        let findings = check(ListImpls(name))
            .file("src/lib.rs", "pub mod jobs; mod other;")
            .file("src/jobs.rs", jobs)
            .file("src/other.rs", other)
            .run();
        let found: Vec<&str> = findings.iter().map(|one| one.message()).collect();
        assert_eq!(found, expected, "{name}");
    }
}

/// Without a `*` or `&`, an operator does not go to the method of the other kind.
#[test]
fn an_operator_can_be_for_a_reference() {
    let of_value = "impl Add<V> for V { type Output = V; fn add(self, o: V) -> V { self } }";
    let of_reference = "impl Add<V> for &V { type Output = V; fn add(self, o: V) -> V { V(1) } }";
    for (inputs, code, expected) in [
        ("a: V, b: V", "a + b", &["line 2: a, b"][..]),
        ("a: &V, b: V", "a + b", &["line 3: a, b"]),
        ("a: V, b: V", "&a + b", &["line 3: &a, b"]),
        ("a: &V, b: V", "*a + b", &["line 2: *a, b"]),
        ("a: &V, b: V", "a.clone() + b", &["line 2: a.clone(), b"]),
    ] {
        let start = "use std::ops::Add; #[derive(Clone, Copy)] struct V(u8);";
        let all = format!("{start}\n{of_value}\n{of_reference}\nfn f({inputs}) {{ {code}; }}");
        assert_eq!(goes_to(&all, code), expected, "{code} with {inputs}");
        // Something else can have made the other one, so this is not for sure.
        let other = if expected[0].contains("line 2") {
            of_reference
        } else {
            of_value
        };
        let one = format!("{start}\n{other}\nfn f({inputs}) {{ {code}; }}");
        assert_eq!(
            goes_to(&one, code),
            [""; 0],
            "only {other}: {code} with {inputs}"
        );
    }
}

/// Reports how many callers each function has, in the order of the code.
struct CountCallers {
    with_tests: bool,
}

impl Plugin for CountCallers {
    fn id(&self) -> &'static str {
        "count-callers"
    }

    fn include_tests(&self) -> bool {
        self.with_tests
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let functions = cx.functions().into_iter();
        let counts = functions.map(|function| {
            let sure = function.sure_callers();
            assert_eq!(sure, function.possible_callers());
            format!("{} {}", function.name(), sure.len())
        });
        let counts: Vec<String> = counts.collect();
        out.report(cx.definitions_of("crate::save")[0], counts.join(", "));
    }
}

/// What a test does is no use of a function in the program.
#[test]
fn a_caller_in_a_test_only_counts_for_test_code() {
    let code =
        "fn save() {} fn page() { save(); } fn help() {} #[test] fn works() { save(); help(); }
        #[cfg(test)] mod tests { fn go() { super::save(); more(); } fn more() {} }";
    for (with_tests, expected) in [
        (false, "save 1, page 0, help 0, works 0, go 0, more 1"),
        (true, "save 3, page 0, help 1, works 0, go 0, more 1"),
    ] {
        let found = check(CountCallers { with_tests }).file("src/lib.rs", code);
        assert_eq!(found.run()[0].message(), expected);
    }
}

/// Without this, a rule that asks everybody who calls a function could miss one.
#[test]
fn a_scan_says_if_callers_are_missing() {
    struct Callers;
    impl Plugin for Callers {
        fn id(&self) -> &'static str {
            "callers"
        }
        fn check_project(&self, cx: &ProjectCx, _: &mut Findings) {
            for function in cx.find(|code| matches!(code.kind(), Kind::Function { .. })) {
                function.possible_callers();
            }
        }
    }
    let problems = |types: usize| {
        let own = |n| format!("struct S{n}; impl S{n} {{ fn load(&self) {{}} }}\n");
        let own: String = (0..types).map(own).collect();
        let code = format!("{own} fn f() {{ x.load(); }} fn load() {{}}");
        check(Callers).file("src/lib.rs", &code).problems()
    };
    assert_eq!(problems(16), [""; 0]);
    let expected = "rule callers could not find every call of functions with these names, because too many share them: load";
    assert_eq!(problems(17), [expected]);
}

#[test]
#[should_panic(expected = "this is not a function")]
fn only_functions_have_callers() {
    found("fn f() {}", |cx| cx.code().sure_callers());
}

/// The way in is often in another function than the problem.
#[test]
fn a_rule_can_make_a_route() {
    let code = "fn page() { save(1); } fn save(x: u8) { x.unwrap(); }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        for call in cx.method_calls("unwrap") {
            for caller in call.function().unwrap().sure_callers() {
                let route = Route::new([caller, call]);
                assert_eq!((route.first(), route.sink()), (caller, call));
                out.report_route(&route, "");
            }
        }
    });
    let steps: Vec<_> = findings[0].steps().iter().map(|s| s.code()).collect();
    assert_eq!(steps, ["save(1)", "x.unwrap()"]);
}

#[test]
#[should_panic(expected = "a route needs a step")]
fn a_route_is_not_empty() {
    Route::new([]);
}

/// Reports where each method call leads to.
struct Leads;

impl Plugin for Leads {
    fn id(&self) -> &'static str {
        "leads"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for call in cx.find(|code| matches!(code.kind(), Kind::MethodCall { .. })) {
            let lines = call.sure_targets().into_iter().map(|target| target.line());
            out.report(call, format!("{:?}", lines.collect::<Vec<_>>()));
        }
    }
}

/// Everything in such a file has two names.
#[test]
fn a_file_in_two_programs_leads_to_the_same_functions() {
    let backend = "pub trait Backend {\n fn verify(&self) {} }";
    let bun = "use crate::backend::Backend;
        #[derive(Default)] pub struct Bun;
        impl Backend for Bun {}
        impl Bun { fn own(&self) { self.verify(); } }
        fn f() { Bun::default().own(); Bun::default().verify(); }";
    let modules = "mod backend; mod bun;";
    let mise = "[package]\nname = 'mise'\n";
    let named = format!("{mise}[[bin]]\nname = 'mise'\npath = 'src/main.rs'");
    let twice = format!("{named}\n[[bin]]\nname = 'other'\npath = 'src/main.rs'");
    let library = format!("{mise}[lib]\npath = 'src/lib.rs'");
    let mut wrong = Vec::new();
    for (manifest, starts) in [
        (mise, &["src/main.rs"][..]),
        (&named, &["src/main.rs"]),
        (&twice, &["src/main.rs"]),
        (&library, &["src/lib.rs"]),
        (mise, &["src/lib.rs", "src/main.rs"]),
    ] {
        let check = check(Leads).file("Cargo.toml", manifest);
        let check = check
            .file("src/backend.rs", backend)
            .file("src/bun.rs", bun);
        let all = starts
            .iter()
            .fold(check, |all, start| all.file(start, modules));
        let found = all.run();
        let found: Vec<&str> = found.iter().map(Finding::message).collect();
        // `self.verify()`, `own()` and the other `verify()`.
        if found != ["[2]", "[4]", "[2]"] {
            wrong.push(format!("{starts:?} {manifest}\n{found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn the_shortest_way_is_shown() {
    let code = "fn a() { b(); d(); } fn b() { c(); } fn c() { d(); } fn d() { x.save(); }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        let function = cx.functions()[0];
        let route = function.route_to("save").unwrap();
        out.report(function, "").route(&route);
    });
    let steps = findings[0].steps().iter();
    assert_eq!(
        steps.map(|step| step.code()).collect::<Vec<_>>(),
        ["d()", "x.save()"]
    );
}

#[test]
fn long_code_is_cut() {
    let code = format!("fn f() {{ go({}); }}", "é, ".repeat(300));
    let shown = found(&code, |cx| cx.calls("go")).remove(0);
    assert!(shown.starts_with("go(é, é, "), "{shown}");
    assert!((200..210).contains(&shown.chars().count()), "{shown}");
}

#[test]
#[should_panic(expected = "two questions are called safe")]
fn two_questions_need_two_names() {
    run(&[("src/lib.rs", "fn f() {}")], |cx, out| {
        let finding = out.report(cx.functions()[0], "");
        finding.dismiss_if_yes("safe", "Is it safe?");
        finding.dismiss_if_yes("safe", "Is it really safe?");
    });
}

#[test]
#[should_panic(expected = "does not start with reads_")]
fn a_question_cannot_have_a_name_of_our_own() {
    run(&[("src/lib.rs", "fn f() {}")], |cx, out| {
        let finding = out.report(cx.functions()[0], "");
        finding.dismiss_if_no("reads_1", "Is it safe?");
    });
}

#[test]
fn a_range_knows_its_ends() {
    let ends = |code: &str| {
        let rule = |cx: FileCx, out: &mut Findings| {
            for code in cx.find(|code| code.range_ends().is_some()) {
                let (start, end) = code.range_ends().unwrap();
                let text = |end: Option<Code>| end.map_or("-", Code::text).to_owned();
                let includes = if code.range_includes_end() { "=" } else { "" };
                out.report(code, format!("{} {includes}{}", text(start), text(end)));
            }
        };
        let findings = run(&[("src/lib.rs", code)], rule);
        let messages = findings.iter().map(|f| f.message().to_owned());
        messages.collect::<Vec<_>>()
    };
    let code = "fn f() { t[..200]; t[200..]; t[..=n]; t[1..*n]; t[..]; t[1]; }";
    assert_eq!(ends(code), ["- 200", "200 -", "- =n", "1 *n", "- -"]);
    let patterns = "fn f() { match n { ..=3 => 1, 5..=6 => 2, 7.. => 3, 4 => 5 } }";
    assert_eq!(ends(patterns), ["- =3", "5 =6", "7 -"]);
    assert_eq!(ends("fn f() { m!(a, t[..=3]) }"), ["- =3"]);
    let others = "fn f() { t[(1 ..= n)]; t[1 .. (n)]; t[(0..=1).end..5]; for i in 0..=n {} }";
    assert_eq!(
        ends(others),
        ["1 =n", "1 n", "(0..=1).end 5", "0 =1", "0 =n"]
    );
}

#[test]
fn a_variable_knows_where_it_was_created() {
    let code = "fn f(Path(id): Path<u8>, n: u64) { let (a, b) = g(); for x in l { x; }
        if let Some(y) = m { y; } a; b; id; n; f; }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        for name in cx.find(|code| matches!(code.kind(), Kind::Path { .. })) {
            if let Some(made) = name.created_by() {
                out.report(name, made.text());
            }
        }
    });
    let made: Vec<_> = findings.iter().map(|f| (f.code(), f.message())).collect();
    let pair = "let (a, b) = g();";
    let expected = [
        ("x", "for x in l { x; }"),
        ("y", "let Some(y) = m"),
        ("a", pair),
        ("b", pair),
        ("id", "Path(id): Path<u8>"),
        ("n", "n: u64"),
    ];
    assert_eq!(made, expected);
}

#[test]
fn parameters_and_fields_have_a_type() {
    let code = "const N: u8 = 1; struct S { id: i64 } fn f(p: &Store, Path(s): Path<String>) {}";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        for code in cx.find(|_| true) {
            if let (Kind::Param { .. } | Kind::FieldDef { .. } | Kind::Global { .. }, Some(ty)) =
                (code.kind(), code.type_of())
            {
                out.report(code, ty.name);
            }
        }
    });
    let types: Vec<&str> = findings.iter().map(Finding::message).collect();
    assert_eq!(types, ["u8", "i64", "Store", "Path"]);
}

/// A name can start with `crate` or with the package, as in what `full_names` gives.
#[test]
fn a_full_name_finds_its_own_code() {
    let code = "mod file { pub fn copy() {} } fn f() { file::copy(); }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        let call = cx.calls("copy")[0];
        assert_eq!(call.full_names(), ["my_app::file::copy"]);
        for name in ["crate::file::copy", "my_app::file::copy"] {
            assert!(call.is_named(name) && call.is_surely_named(name), "{name}");
            assert_eq!(cx.project().calls(name), [call]);
        }
        out.report(call, "");
    });
    assert_eq!(findings.len(), 1);
}

#[test]
fn a_type_can_be_inside_another() {
    let code = "type Many = Vec<Db>; struct Db; struct Dbs(Db);
        fn f(a: &Db, b: Arc<Db>, c: Option<&Db>, d: Vec<Db>, e: HashMap<u8, (u8, Db)>, f: &[Db],
            g: Many, h: impl Into<Db>, i: Dbs, j: Option<u8>) { c; }";
    let findings = run(&[("src/lib.rs", code)], |cx, out| {
        for input in cx.find(|code| matches!(code.kind(), Kind::Param { .. })) {
            let answers = [
                input.has_type("crate::Db"),
                input.has_type_inside("crate::Db"),
            ];
            out.report(input, format!("{answers:?}"));
        }
    });
    let inputs = |wanted: &str| {
        let fits = findings.iter().filter(|f| f.message() == wanted);
        fits.map(|f| &f.code()[..1]).collect::<String>()
    };
    assert_eq!(inputs("[true, true]"), "ab");
    assert_eq!(inputs("[false, true]"), "cdefgh");
    assert_eq!(inputs("[false, false]"), "ij");

    let uses = found(code, |cx| {
        let names = cx.find(|code| matches!(code.kind(), Kind::Path { .. }));
        let names = names.into_iter();
        names.filter(|name| name.has_type_inside("Db")).collect()
    });
    assert_eq!(uses, ["c"]);
}

#[test]
#[should_panic(expected = "this is not a function")]
fn only_functions_lead_somewhere() {
    found("fn f() {}", |cx| {
        cx.code().reaches("a");
        Vec::new()
    });
}

#[test]
#[should_panic(expected = "call taint in check_project")]
fn data_is_not_followed_for_each_file() {
    found("fn f() {}", |cx| {
        cx.project().taint(Taint::new());
        Vec::new()
    });
}

#[test]
fn text_is_found_in_any_file() {
    let files = [
        (
            "src/lib.rs",
            "// TODO\n#[cfg(test)] mod tests { /* TODO */ }\nfn f() { /* TODO: é */ }",
        ),
        ("a/one.sql", "DROP TABLE a;\n  DROP   TABLE a;"),
        ("a/b/two.sql", "DROP TABLE b;"),
        ("three.toml", ""),
    ];
    let find = |files_wanted: &'static str, pattern: &'static str| {
        let findings = run_once(&files, move |cx, out| {
            for hit in cx.find_text(files_wanted, pattern) {
                out.report(hit, "");
            }
        });
        let show = |f: &Finding| format!("{}:{} {}", f.path(), f.line(), f.function());
        findings.iter().map(show).collect::<Vec<_>>()
    };
    let drops = ["a/one.sql:1 ", "a/one.sql:2 "];
    assert_eq!(find("a/*.sql", r"DROP\s+TABLE"), drops);
    assert_eq!(find("**/*.sql", "DROP TABLE").len(), 2);
    assert_eq!(find("*.{sql,toml}", "").len(), 1);
    assert_eq!(find("**/*.rs", "TODO"), ["src/lib.rs:1 ", "src/lib.rs:3 f"]);
    assert_eq!(find("a/*.sql", "(?m)^DROP").len(), 1);
}

#[test]
fn comments_are_listed() {
    let findings = run(
        &[(
            "src/lib.rs",
            "//! a\nfn f() {\n  // b\n  // c\n  \"// d\"; }",
        )],
        |cx, out| {
            for comment in cx.comments() {
                let text = comment.text().to_owned();
                out.report(comment, text);
            }
        },
    );
    let texts: Vec<_> = findings
        .iter()
        .map(|f| (f.message(), f.line(), f.function()))
        .collect();
    assert_eq!(
        texts,
        [("//! a", 1, ""), ("// b", 3, "f"), ("// c", 4, "f")]
    );
}

#[test]
fn the_same_text_on_another_line_has_another_signature() {
    let signatures = |text: &str| -> Vec<String> {
        let findings = run_once(&[("src/lib.rs", ""), ("a.sql", text)], |cx, out| {
            let hits: Vec<TextHit> = cx.find_text("*.sql", "DROP");
            hits.into_iter().for_each(|hit| {
                out.report(hit, "");
            });
        });
        findings.iter().map(|f| f.signature().to_owned()).collect()
    };
    assert_eq!(signatures("DROP  a;\nDROP b;"), ["DROP a;", "DROP b;"]);
}

#[test]
fn questions_keep_what_the_answer_means() {
    let findings = run(&[("src/lib.rs", "fn f() {}")], |cx, out| {
        out.report(cx.code(), "")
            .dismiss_if_yes("a", "Is it fine?")
            .dismiss_if_no("b", "Is it bad?");
    });
    let questions = findings[0].questions().iter();
    let questions: Vec<_> = questions.map(|q| (q.name(), q.safe_answer())).collect();
    assert_eq!(questions, [("a", true), ("b", false)]);
}

mod the_check_itself {
    use super::*;

    fn unwraps() -> zeroday::Check {
        check(zeroday::rules::Unwrap).file("src/lib.rs", "fn f() { a.unwrap(); b.unwrap(); }")
    }

    #[test]
    #[should_panic(expected = "expected 3 findings, got 2:\n  src/lib.rs:1")]
    fn fails_if_there_are_fewer() {
        unwraps().finds(3);
    }

    #[test]
    #[should_panic(expected = "expected 1 findings, got 2")]
    fn fails_if_there_are_more() {
        unwraps().finds(1);
    }

    #[test]
    #[should_panic(expected = "src/b.rs: could not read line 1")]
    fn fails_if_the_code_is_broken() {
        unwraps().file("src/b.rs", "fn (").finds(2);
    }

    #[test]
    #[should_panic(expected = "Cargo.toml: is not valid")]
    fn fails_if_the_manifest_is_broken() {
        unwraps().file("Cargo.toml", "[").finds(2);
    }

    #[test]
    #[should_panic(expected = "src/more.rs: code is nested too deeply on line 1")]
    fn fails_if_code_was_not_read() {
        let deep = format!("fn f() {{ {}x{}; }}", "(".repeat(300), ")".repeat(300));
        unwraps().file("src/more.rs", &deep).finds(0);
    }

    /// Asks one question, and has the examples it is given.
    struct Asks(Vec<Example>);

    impl Plugin for Asks {
        fn id(&self) -> &'static str {
            "asks"
        }

        fn check_file(&self, cx: &FileCx, out: &mut Findings) {
            for call in cx.method_calls("unwrap") {
                out.report(call, "").dismiss_if_yes("safe", "Is it safe?");
            }
        }

        fn examples(&self) -> Vec<Example> {
            self.0.clone()
        }
    }

    #[test]
    fn examples_can_be_checked_without_a_key() {
        let bug = Example::bug("safe", "fn f() { x.unwrap(); }");
        check(Asks(vec![bug])).examples_fit();
    }

    #[test]
    #[should_panic(expected = "the rule does not ask save about it: example 1, fn f()")]
    fn a_wrong_example_fails() {
        let bug = Example::bug("save", "fn f() { x.unwrap(); }");
        check(Asks(vec![bug])).examples_fit();
    }

    #[test]
    fn reads_the_name_of_the_package() {
        let name = |manifest: &str| {
            let files = [("src/lib.rs", "fn f() {}"), ("Cargo.toml", manifest)];
            let findings = run(&files, |cx, out| {
                out.report(cx.code(), cx.functions()[0].full_names().concat());
            });
            findings[0].message().to_owned()
        };
        assert_eq!(name("[package]\nname = \"a-b\""), "a_b::f");
        assert_eq!(name("[workspace]"), "my_app::f");
    }
}

/// Asks for all functions and types again for each function, as a rule easily does.
struct AsksAgain;

impl Plugin for AsksAgain {
    fn id(&self) -> &'static str {
        "asks-again"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let count = cx.functions().into_iter().map(|function| {
            let is_same = |other: &Code| *other == function;
            let functions = cx.functions().iter().filter(|one| is_same(one)).count();
            functions + cx.types().len()
        });
        let total: usize = count.sum();
        out.report(cx.functions()[0], total.to_string());
    }
}

#[test]
fn functions_and_types_can_be_asked_for_again() {
    let count = 2_000;
    let one = |n| format!("fn f{n}(x: u8) {{ let y = x + {n}; save(y, y, y); }}\n");
    let code = format!("struct A; {}", (0..count).map(one).collect::<String>());
    let findings = check(AsksAgain).file("src/lib.rs", &code).run();
    assert_eq!(findings[0].message(), (2 * count).to_string());
}

/// A rule can ask a log for its name and its values in the same way.
#[test]
fn a_log_has_named_arguments() {
    let code = "fn f(id: i64) { tracing::info!(target: \"audit\", parent: &span, event = \"a\", %id, \"gone\"); }";
    let shown = found(code, |cx| {
        let args = cx.macros("tracing::info")[0].args().into_iter();
        args.filter_map(Code::value).collect()
    });
    assert_eq!(shown, ["\"audit\"", "&span", "\"a\""]);
    let named = |cx: FileCx, out: &mut Findings| {
        for arg in cx.macros("tracing::info")[0].args() {
            out.report(arg, arg.name());
        }
    };
    let names = run(&[("src/lib.rs", code)], named);
    let names: Vec<&str> = names.iter().map(|one| one.message()).collect();
    assert_eq!(names, ["target", "parent", "event", "id", ""]);
}
