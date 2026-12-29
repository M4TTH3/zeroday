//! Data that a rule finds without the name of a function.

use zeroday::check;
use zeroday::rules::{Adjust, SqlInjection};
use zeroday::sdk::{
    Code, Findings, Kind, Plugin, ProjectCx, Taint, any_of, call, field, input_of_type, inputs_of,
    method, parse_to_number, public_inputs,
};

struct Follows(fn(&ProjectCx) -> Taint);

impl Plugin for Follows {
    fn id(&self) -> &'static str {
        "follows"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for route in cx.taint((self.0)(cx)) {
            out.report_route(&route, "it gets there");
        }
    }
}

/// How many routes there are in each piece of code.
#[track_caller]
fn finds(taint: fn(&ProjectCx) -> Taint, codes: &[(usize, &str)]) {
    let mut wrong = Vec::new();
    for &(count, code) in codes {
        let found = check(Follows(taint)).file("src/lib.rs", code).run().len();
        if found != count {
            wrong.push(format!("{found} and not {count}: {code}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Something that ends in `log(..)`.
fn to_log() -> Taint {
    Taint::new().sink(call("log"))
}

/// Code with this text.
fn with_text<'a>(cx: &ProjectCx<'a>, text: &str) -> Vec<Code<'a>> {
    cx.find(|code| code.text() == text)
}

const USER: &str = "struct User { email: String, name: String }
    struct Shop { email: String }";

#[test]
fn a_field_can_be_a_source() {
    let code = |body: &str| format!("{USER} {body}");
    let all = |bodies: &[(usize, &str)]| {
        let codes: Vec<_> = bodies.iter().map(|&(n, body)| (n, code(body))).collect();
        let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
        finds(|_| to_log().source(field("crate::User::email")), &codes);
    };
    all(&[
        (1, "fn f(u: &User) { log(&u.email) }"),
        (0, "fn f(u: &User) { log(&u.name) }"),
        (0, "fn f(u: &Shop) { log(&u.email) }"),
        // Nobody wrote down the type.
        (1, "fn f() { let u = load(); log(&u.email) }"),
        (
            1,
            "fn f(u: User) { let User { email, .. } = u; log(email) }",
        ),
        (
            1,
            "fn f(u: User) { let User { email: e, name } = u; log(e); log(name) }",
        ),
        (
            0,
            "fn f(u: Shop) { let Shop { email, .. } = u; log(email) }",
        ),
        (
            1,
            "fn f(u: User) { let mail = u.email.trim().to_owned(); log(format!(\"{mail}\")) }",
        ),
        // Through a function.
        (
            1,
            "fn f(u: &User) { show(&u.email) } fn show(text: &str) { log(text) }",
        ),
        (
            1,
            "fn f(u: &User) { show(u) } fn show(u: &User) { log(&u.email) }",
        ),
        (
            1,
            "fn f(u: &User) { log(mail(u)) } fn mail(u: &User) -> &str { &u.email }",
        ),
        // All of it, also if something can be in between.
        (1, "fn f(u: &User) { log(u) }"),
        (1, "fn f(u: Option<User>) { log(u) }"),
        (1, "fn f(u: &User) { log(format!(\"{u:?}\")) }"),
        (1, "fn f(u: &User) { log(u.clone()) }"),
        (1, "fn f(u: &User) { show(u) } fn show(u: &User) { log(u) }"),
        (0, "fn f(u: &Shop) { log(u) }"),
        // To write it is no way to get it.
        (
            0,
            "fn f(u: &mut User, x: &str) { u.email = x.into(); log(x) }",
        ),
        (
            0,
            "fn f(x: &str) { let u = User { email: x.into(), name: x.into() }; log(x) }",
        ),
    ]);
}

#[test]
fn a_field_can_be_a_sink() {
    fn taint(_: &ProjectCx) -> Taint {
        let source = input_of_type("Input");
        Taint::new().source(source).sink(field("crate::Page::html"))
    }
    let page = "struct Page { html: String, id: u8, title: String }";
    let codes = [
        (1, "fn f(i: Input, p: &mut Page) { p.html = i.text; }"),
        (1, "fn f(i: Input, p: &mut Page) { p.html += &i.text; }"),
        (0, "fn f(i: Input, p: &mut Page) { p.title = i.text; }"),
        (0, "fn f(i: Input, p: &mut Other) { p.html = i.text; }"),
        (
            1,
            "fn f(i: Input) { Page { html: i.text, id: 1, title: x } }",
        ),
        (
            1,
            "fn f(i: Input) { let html = i.text; Page { html, id: 1, title: x } }",
        ),
        (
            0,
            "fn f(i: Input) { Page { html: x, id: 1, title: i.text } }",
        ),
        (
            1,
            "fn f(i: Input) { set(i.text) } fn set(t: String) { page().html = t; }",
        ),
        // What was in there before is not what is written.
        (0, "fn f(p: Input) { let q = load(p); q.html = x; }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{page} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

#[test]
fn a_field_can_be_safe() {
    fn taint(_: &ProjectCx) -> Taint {
        let source = input_of_type("Input");
        to_log()
            .source(source)
            .cleaned_by(field("crate::Input::id"))
    }
    let codes = [
        (
            0,
            "struct Input { id: Id, text: String } fn f(i: Input) { log(i.id) }",
        ),
        (
            1,
            "struct Input { id: Id, text: String } fn f(i: Input) { log(i.text) }",
        ),
        // It can be the `id` of something else.
        (
            1,
            "struct Input { id: Id } fn f(i: Input) { log(load(i).id) }",
        ),
    ];
    finds(taint, &codes);
}

#[test]
fn a_rule_can_look_for_functions() {
    fn handlers(cx: &ProjectCx) -> Taint {
        let has_it = |code: Code| code.attributes().iter().any(|a| a.is_named("handler"));
        let is_function = |code: Code| matches!(code.kind(), Kind::Function { .. });
        let handlers = cx.find(|code| is_function(code) && has_it(code));
        to_log()
            .source(inputs_of(handlers))
            .cleaned_by(parse_to_number())
    }
    let codes = [
        (1, "#[handler] fn f(a: String) { log(a) }"),
        (0, "fn f(a: String) { log(a) }"),
        (0, "#[handler] fn f(a: u32) { log(a) }"),
        (0, "impl A { #[handler] fn f(&self) { log(self) } }"),
        (1, "#[handler] fn f(A { b, .. }: A) { log(b) }"),
        (
            1,
            "#[handler] fn f(a: String) { g(&a) } fn g(b: &str) { log(b) }",
        ),
    ];
    finds(handlers, &codes);

    fn marked(cx: &ProjectCx) -> Taint {
        let marked = |name: &'static str| {
            cx.find(move |code| code.attributes().iter().any(|a| a.is_named(name)))
        };
        Taint::new()
            .source(any_of(marked("input")))
            .sink(any_of(marked("danger")).arg(1))
            .cleaned_by(any_of(marked("clean")))
    }
    let own = "#[input] fn read() -> String { x() }
        #[danger] fn run(name: &str, code: &str) { y() }
        #[clean] fn quote(text: &str) -> String { z(text) }
        struct Tool; impl Tool { #[danger] fn start(&self, a: u8, code: &str) { y() } }";
    let codes = [
        (1, "fn f() { run(\"\", &read()) }"),
        (0, "fn f() { run(&read(), \"\") }"),
        (0, "fn f() { run(\"\", &quote(&read())) }"),
        (
            1,
            "fn f() { let t = read(); t.trim(); run(\"\", t.trim()) }",
        ),
        (1, "fn f(t: &Tool) { t.start(1, &read()) }"),
        // Any `start` could be ours.
        (1, "fn f() { tool().start(1, &read()) }"),
        // Another function with the same name.
        (
            0,
            "mod a { pub fn run(a: &str, b: &str) {} } fn f() { a::run(\"\", &read()) }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{own} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(marked, &codes);
}

#[test]
fn a_rule_can_look_for_values() {
    fn taint(cx: &ProjectCx) -> Taint {
        let kinds = cx.find(|code| match code.kind() {
            // Something like `a.html = b`.
            Kind::Assign { target, .. } => code.at(*target).name() == "html",
            _ => false,
        });
        to_log()
            .source(any_of(with_text(cx, "SECRET")))
            .source(any_of(with_text(cx, "a.key")))
            .source(any_of(with_text(cx, "*b")))
            .source(any_of(cx.find(|code| {
                matches!(code.kind(), Kind::Macro { .. }) && code.name() == "env"
            })))
            .sink(any_of(kinds))
            .cleaned_by(any_of(with_text(cx, "&c[..4]")))
    }
    let codes = [
        (1, "const SECRET: &str = X; fn f() { log(SECRET) }"),
        (1, "fn f() { log(env!(\"KEY\")) }"),
        (1, "fn f(a: A) { log(a.key) }"),
        (1, "fn f(a: A) { let k = Some(a.key); log(k.unwrap()) }"),
        (0, "fn f(a: A) { a.key; log(a) }"),
        (1, "fn f(b: &B) { log(*b) }"),
        (1, "fn f(a: A, d: D) { d.html = a.key; }"),
        (0, "fn f(a: A, d: D) { d.text = a.key; }"),
        (0, "fn f(a: A) { let c = a.key; log(&c[..4]) }"),
        (1, "fn f(a: A) { let c = a.key; log(&c[..9]) }"),
    ];
    finds(taint, &codes);
}

#[test]
fn a_check_works_for_what_a_rule_finds() {
    fn taint(_: &ProjectCx) -> Taint {
        let is_ok = call("crate::is_ok");
        let source = field("crate::User::email");
        to_log().source(source).trusted_check(is_ok)
    }
    let own = format!("{USER} fn is_ok(text: &str) -> bool {{ x(text) }}");
    let codes = [
        (0, "fn f(u: &User) { if is_ok(&u.email) { log(&u.email) } }"),
        (1, "fn f(u: &User) { if is_ok(&u.name) { log(&u.email) } }"),
        (1, "fn f(u: &User) { if is_ok(&u.email) { } log(&u.email) }"),
        (
            0,
            "fn f(u: User) { let mail = u.email; if is_ok(&mail) { log(mail) } }",
        ),
        (
            1,
            "fn f(u: &mut User) { if is_ok(&u.email) { u.set(); log(&u.email) } }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{own} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

#[test]
fn others_can_call_a_library() {
    fn taint(_: &ProjectCx) -> Taint {
        to_log()
            .source(public_inputs())
            .cleaned_by(parse_to_number())
    }
    finds(
        taint,
        &[
            (1, "pub fn f(a: &str) { log(a) }"),
            (0, "fn f(a: &str) { log(a) }"),
            (0, "pub(crate) fn f(a: &str) { log(a) }"),
            (0, "pub fn f(a: u32) { log(a) }"),
            (1, "pub fn f(a: &str) { g(a) } fn g(a: &str) { log(a) }"),
            (
                1,
                "pub struct A; impl A { pub fn f(&self, a: &str) { log(a) } }",
            ),
            (
                0,
                "pub struct A; impl A { fn f(&self, a: &str) { log(a) } }",
            ),
            (0, "pub struct A; impl A { pub fn f(&self) { log(self) } }"),
            (
                1,
                "pub struct A; impl FromStr for A { fn from_str(a: &str) { log(a) } }",
            ),
            (
                0,
                "struct A; impl FromStr for A { fn from_str(a: &str) { log(a) } }",
            ),
            (
                0,
                "pub struct A; trait B {} impl B for A { fn f(a: &str) { log(a) } }",
            ),
            (1, "pub trait B { fn f(a: &str) { log(a) } }"),
            (0, "trait B { fn f(a: &str) { log(a) } }"),
        ],
    );
    let code = "pub fn f(a: &str) { log(a) }";
    let program = |path| check(Follows(taint)).file(path, code).run().len();
    assert_eq!(program("src/main.rs"), 0);
    assert_eq!(program("src/bin/tool.rs"), 0);
}

const JOIN: &str = "fn quote(text: &str) -> String { text.replace('a', \"b\") }";

#[test]
fn a_rule_can_be_adjusted() {
    let code = |body: &str| format!("fn f(Query(p): Query<P>) {{ {body} }} {JOIN}");
    let quoted = code("sqlx::query(&quote(&p.name))");
    let own = code("run_all(&p.name)");
    let count = |rule: &dyn Fn() -> Box<dyn Plugin>, code: &str| {
        check(rule()).file("src/lib.rs", code).run().len()
    };
    let plain = || Box::new(SqlInjection) as Box<dyn Plugin>;
    assert_eq!((count(&plain, &quoted), count(&plain, &own)), (1, 0));

    let more = || {
        let rule = SqlInjection
            .with_taint(|_, taint| taint.cleaned_by(call("crate::quote")))
            .with_taint(|cx, taint| taint.sink(any_of(cx.calls("run_all"))));
        Box::new(rule) as Box<dyn Plugin>
    };
    assert_eq!((count(&more, &quoted), count(&more, &own)), (0, 1));
    // It also works inside another change, and that keeps its files.
    let nested = || {
        let rule = SqlInjection.with_taint(|_, taint| taint.sink(method("nothing")));
        let rule: Box<dyn Plugin> = Box::new(rule.except_in("src/gen"));
        Box::new(Adjust::with_taint(rule, |_, taint| {
            taint.sink(call("run_all"))
        })) as Box<dyn Plugin>
    };
    assert_eq!(count(&nested, &own), 1);
    let other = check(nested()).file("src/gen/a.rs", &own).run().len();
    assert_eq!(other, 0);
    // Names that only this change has are checked too.
    let typo = SqlInjection.with_taint(|_, taint| taint.cleaned_by(call("crate::qoute")));
    let problems = check(typo).file("src/lib.rs", &own).problems();
    assert!(
        problems.len() == 1 && problems[0].contains("crate::qoute"),
        "{problems:?}"
    );
}

/// Real code has an attribute in many places.
#[test]
fn what_has_no_data_is_left_out() {
    fn tools(cx: &ProjectCx) -> Taint {
        let has_it = |code: Code| code.attributes().iter().any(|a| a.is_named("tool"));
        to_log()
            .source(inputs_of(cx.find(has_it)))
            .source(any_of(cx.find(has_it)))
    }
    let codes = [
        (1, "#[tool] fn f(a: String) { log(a) } #[tool] struct A;"),
        (0, "#[tool] impl A { fn f(a: String) { log(a) } }"),
        (0, "fn f(#[tool] a: u8) { #[tool] let b = 1; log(b) }"),
    ];
    finds(tools, &codes);
}

#[test]
fn a_macro_can_be_named() {
    fn taint(_: &ProjectCx) -> Taint {
        Taint::new()
            .source(field("crate::User::email"))
            .source(call("crate::secret!"))
            .sink(call("tracing::info!"))
            .cleaned_by(call("crate::hide!"))
    }
    let own = "macro_rules! hide { ($a:expr) => { x($a) } } macro_rules! secret { () => { y() } }";
    let codes = [
        (1, "fn f(u: &User) { tracing::info!(\"{}\", u.email) }"),
        (
            1,
            "use tracing::info; fn f(u: &User) { let mail = &u.email; info!(\"{mail}\") }",
        ),
        (
            1,
            "use tracing::info as say; fn f(u: &User) { say!(a = %u.email) }",
        ),
        (
            0,
            "use tracing::info; fn f(u: &User) { info!(\"{}\", u.name) }",
        ),
        (
            0,
            "use log::info; fn f(u: &User) { info!(\"{}\", u.email) }",
        ),
        (
            0,
            "use tracing::info; fn f(u: &User) { info!(\"{}\", hide!(u.email)) }",
        ),
        (1, "use tracing::info; fn f() { info!(\"{}\", secret!()) }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{own} {USER} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

#[test]
fn a_field_can_have_a_number() {
    fn taint(_: &ProjectCx) -> Taint {
        to_log().source(field("crate::Token::1"))
    }
    let codes = [
        (1, "fn f(t: Token) { log(t.1) }"),
        (0, "fn f(t: Token) { log(t.0) }"),
        (1, "fn f(t: Token) { let Token(a, b) = t; log(b) }"),
        (0, "fn f(t: Token) { let Token(a, b) = t; log(a) }"),
        (1, "fn f(Token(.., b): Token) { log(b) }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("struct Token(u8, String); {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);

    fn sink(_: &ProjectCx) -> Taint {
        let source = input_of_type("Input");
        Taint::new().source(source).sink(field("crate::Html::0"))
    }
    let codes = [
        (1, "struct Html(String); fn f(i: Input) { Html(i.text) }"),
        (0, "struct Html(String); fn f(i: Input) { Other(i.text) }"),
        (
            1,
            "struct Html(String); fn f(i: Input, mut h: Html) { h.0.push_str(&i.text) }",
        ),
        (
            0,
            "struct Html(String); fn f(i: Input, mut h: Html) { h.0.contains(&i.text) }",
        ),
    ];
    finds(sink, &codes);
}

/// `{app:?}` shows everything in it.
#[test]
fn a_type_can_have_the_field_deep_inside() {
    fn taint(_: &ProjectCx) -> Taint {
        to_log().source(field("crate::Config::key"))
    }
    let types = "struct Config { key: String } struct App { all: Vec<Config> }
        enum State { New, Running(App) } struct Shop { name: String }";
    let codes = [
        (1, "fn f(a: &App) { log(a) }"),
        (1, "fn f(s: &State) { log(format!(\"{s:?}\")) }"),
        (0, "fn f(s: &Shop) { log(s) }"),
        (0, "fn f(a: &App) { log(a.all.len()) }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{types} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

#[test]
fn a_test_can_look_for_typos() {
    fn taint(cx: &ProjectCx) -> Taint {
        Taint::new()
            .source(field("Config::tokn"))
            .source(field("http::Parts::nothing"))
            .sink(call("crate::lgo!"))
            .sink(any_of(cx.calls("nobody")))
    }
    let code = "struct Config { token: String } fn f(c: Config) { log(c.token) }";
    let check = check(Follows(taint)).file("src/lib.rs", code);
    let problems = check.problems();
    let expected = ["any_of in own_data.rs:", "crate::lgo!", "Config::tokn"];
    assert_eq!(problems.len(), expected.len(), "{problems:?}");
    for (problem, name) in problems.iter().zip(expected) {
        assert!(problem.contains(name), "{problem} and not {name}");
    }
}
