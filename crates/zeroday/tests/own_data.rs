//! Data that a rule finds without the name of a function.

use zeroday::check;
use zeroday::rules::{Adjust, SqlInjection};
use zeroday::sdk::{
    Code, Findings, Kind, Plugin, ProjectCx, Taint, any_of, call, field, input_of_type, inputs_of,
    method, numbers_read, parse_to_number, public_inputs, value_of, web_request_params,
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
        // A `Deref` leads to the field.
        (
            1,
            "struct Open { user: User } fn f(o: Open) { log(&o.email) }",
        ),
        (
            1,
            "#[derive(Default)] struct Open(User); fn f() { let o = Open::default(); log(&o.email) }",
        ),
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
        // A `Deref` can lead to the input, but without one, `Open` has no `id`.
        (
            1,
            "struct Input { id: Id } struct Open { input: Input } impl std::ops::Deref for Open {} fn f(o: Open, i: Input) { let o = Open { input: i }; log(o.id) }",
        ),
        (
            0,
            "struct Input { id: Id } struct Open { input: Input } fn f(o: Open, i: Input) { let o = Open { input: i }; log(o.id) }",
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

/// A text only has the field if your own `impl Debug` or `impl Display` shows it.
#[test]
fn a_text_can_hide_a_field() {
    let hides = |interface: &str, shown: &str| {
        format!(
            "{USER} struct Session {{ user: User, id: u64 }}
             impl fmt::{interface} for User {{
                 fn fmt(&self, f: &mut Formatter) -> Result {{ write!(f, \"{{}}\", self.{shown}) }} }}"
        )
    };
    let session = |shown: &str| {
        format!(
            "{USER} struct Session {{ user: User, id: u64 }} impl fmt::Debug for Session {{
                 fn fmt(&self, f: &mut Formatter) -> Result {{ write!(f, \"{{:?}}\", self.{shown}) }} }}"
        )
    };
    // The type of `items` does not say that there are users in it.
    let page = |shown: &str| {
        format!(
            "{USER} struct Page<T> {{ items: Vec<T>, size: u8 }} impl<T: Debug> fmt::Debug for Page<T> {{
                 fn fmt(&self, f: &mut Formatter) -> Result {{ write!(f, \"{{:?}}\", self.{shown}) }} }}"
        )
    };
    let debug = "fn f(u: &User) { log::info!(\"{u:?}\") }";
    let display = "fn f(u: &User) { log::info!(\"{u}\") }";
    let to_string = "fn f(u: &User) { log::info!(\"{}\", u.to_string()) }";
    let many = "fn f(u: &[Option<User>]) { log::info!(\"{u:?}\") }";
    let both = "fn f(u: &User) { log::info!(\"{u:?} {u}\") }";
    let of_session = "fn f(s: &Session) { log::info!(\"{s:?}\") }";
    let all = [
        (0, hides("Debug", "name"), debug),
        (0, hides("Debug", "name"), many),
        (0, hides("Display", "name"), display),
        (0, hides("Display", "name"), to_string),
        (0, session("id"), of_session),
        (1, hides("Debug", "email"), debug),
        (1, hides("Debug", "email"), many),
        (1, hides("Display", "email"), display),
        (1, hides("Display", "email"), to_string),
        (1, session("user"), of_session),
        // It is the other trait, or can be.
        (1, hides("Display", "name"), debug),
        (1, hides("Debug", "name"), display),
        (1, hides("Debug", "name"), to_string),
        (1, hides("Debug", "name"), both),
        // `Session` has no `impl Debug` here, so it is a derive, which asks each field.
        (0, hides("Debug", "name"), of_session),
        (1, hides("Debug", "email"), of_session),
        (1, hides("Display", "name"), of_session),
        (
            1,
            hides("Debug", "name") + "enum Event { Login(User), Other }",
            "fn f(e: &Event) { log::info!(\"{e:?}\") }",
        ),
        (
            1,
            page("items"),
            "fn f(p: &Page<User>) { log::info!(\"{p:?}\") }",
        ),
        (
            1,
            hides("Debug", "name"),
            "fn f(u: &User) { log::info!(\"{u:?} {}\", u.email) }",
        ),
        (
            1,
            hides("Debug", "name"),
            "fn f(u: &User) { log::info!(\"{}\", other(u)) }",
        ),
        (1, USER.to_owned(), debug),
        // An attribute says what the text is.
        (
            0,
            format!(
                "{USER} #[derive(Debug, thiserror::Error)] enum Fault {{ #[error(\"no\")] Of(User), #[error(\"{{0}}\")] Other(u8) }}"
            ),
            "fn f(e: &Fault) { log::info!(\"{e}\") }",
        ),
        (
            1,
            format!(
                "{USER} #[derive(Debug, thiserror::Error)] enum Fault {{ #[error(\"no {{0}}\")] Of(User), #[error(\"{{0}}\")] Other(u8) }}"
            ),
            "fn f(e: &Fault) { log::info!(\"{e}\") }",
        ),
        (
            1,
            format!(
                "{USER} #[derive(Debug, thiserror::Error)] enum Fault {{ #[error(\"no\")] Of(User), #[error(\"{{0}}\")] Other(u8) }}"
            ),
            "fn f(e: &Fault) { log::info!(\"{e:?}\") }",
        ),
    ];
    let taint = |_: &ProjectCx| {
        let taint = Taint::new().source(field("crate::User::email"));
        taint.sink(call("log::info!"))
    };
    let codes = all.map(|(count, start, code)| (count, format!("{start} {code}")));
    let codes = codes
        .each_ref()
        .map(|(count, code)| (*count, code.as_str()));
    finds(taint, &codes);
}

/// A tuple in a list can come out in several ways.
#[test]
fn a_part_of_a_tuple_in_a_list_is_not_all_of_it() {
    let codes = [
        (
            0,
            "fn f(all: Vec<(User, String)>) { log(&all.first().unwrap().1) }",
        ),
        (
            0,
            "fn f(all: Vec<(User, String)>) { log(&all.get(0).unwrap().1) }",
        ),
        (
            0,
            "fn f(all: Vec<(User, String)>, n: usize) { log(&all.get(n).unwrap().1) }",
        ),
        (
            0,
            "fn f(all: &[(User, String)]) { log(&all.get(0).unwrap().1) }",
        ),
        (0, "fn f(all: &[(User, String)]) { log(&all[0].1) }"),
        (
            0,
            "fn f(all: &[(User, String)]) { if let Some((_, role)) = all.get(0) { log(role) } }",
        ),
        (
            0,
            "fn f(all: HashMap<u8, (User, String)>) { log(&all.get(&1).unwrap().1) }",
        ),
        (
            0,
            "fn f(all: Vec<(User, String)>) { log(&all.iter().nth(2).unwrap().1) }",
        ),
        (
            0,
            "fn f(all: Vec<(User, String)>) { log(&all.last().unwrap().1) }",
        ),
        (
            1,
            "fn f(all: Vec<(User, String)>) { log(&all.first().unwrap().0) }",
        ),
        (
            1,
            "fn f(all: Vec<(User, String)>) { log(&all.get(0).unwrap().0) }",
        ),
        (1, "fn f(all: Vec<(User, String)>) { log(all.get(0)) }"),
        (
            1,
            "fn f(all: HashMap<u8, (User, String)>) { log(&all.get(&1).unwrap().0) }",
        ),
        (
            1,
            "fn f(all: &[(User, String)]) { if let Some((user, _)) = all.get(0) { log(user) } }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {code}")));
    let codes = codes
        .each_ref()
        .map(|(count, code)| (*count, code.as_str()));
    finds(|_| to_log().source(field("crate::User::email")), &codes);
    // Another `get` can do anything with what it is given.
    fn to_get(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(field("crate::User::email"));
        taint.sink(method("get").arg(0))
    }
    let codes = [
        (1, "fn f(c: Client, u: User) { c.get(&u); }"),
        (
            1,
            "fn f(c: Client, all: Vec<(User, String)>) { c.get(all.first()); }",
        ),
        (0, "fn f(all: Vec<(User, String)>) { all.get(0); }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {code}")));
    let codes = codes
        .each_ref()
        .map(|(count, code)| (*count, code.as_str()));
    finds(to_get, &codes);
}

/// What makes data safe goes before a sink, also if both are about the same place.
#[test]
fn a_safe_place_is_no_sink() {
    fn taint(cx: &ProjectCx) -> Taint {
        let indexes = cx.find(|code| matches!(code.kind(), Kind::Index { .. }));
        let indexes = indexes.into_iter().map(|code| match code.kind() {
            Kind::Index { index, .. } => code.at(*index),
            _ => code,
        });
        Taint::new()
            .source(method("read_u32"))
            .sink(value_of(indexes))
            .cleaned_by(value_of(cx.limited_numbers()))
    }
    let codes = [
        (
            0,
            "fn f(r: R, d: &[u8]) -> Result<u8, E> { let n = r.read_u32()? as usize; if n > 100 { return Err(E); } Ok(d[n]) }",
        ),
        (
            0,
            "fn f(r: R, d: &[u8]) -> Result<u8, E> { let n = r.read_u32()?; if n > 100 { return Err(E); } Ok(d[n as usize]) }",
        ),
        (
            1,
            "fn f(r: R, d: &[u8]) -> Result<u8, E> { let n = r.read_u32()? as usize; Ok(d[n]) }",
        ),
        (
            1,
            "fn f(r: R, d: &[u8]) -> Result<u8, E> { let n = r.read_u32()? as usize; let x = d[n]; if n > 100 { return Err(E); } Ok(x) }",
        ),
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

/// A rule for a number that says where to look in a list.
#[test]
fn a_number_out_of_a_file_can_be_a_source() {
    fn taint(cx: &ProjectCx) -> Taint {
        let taint = to_log().source(numbers_read().larger_than(u16::MAX.into()));
        taint.cleaned_by(value_of(cx.limited_numbers()))
    }
    let read = "let n = r.read_u32::<LE>()?;";
    let codes = [
        (1, format!("fn f(r: &mut File) {{ {read} log(n); }}")),
        (
            1,
            format!("fn f(r: &mut File) {{ {read} g(n as usize); }} fn g(n: usize) {{ log(n); }}"),
        ),
        (
            1,
            "fn f(b: [u8; 4]) { log(u32::from_be_bytes(b)); }".to_owned(),
        ),
        (
            0,
            format!("fn f(r: &mut File) {{ {read} if n > 9 {{ return; }} log(n); }}"),
        ),
        (
            0,
            "fn f(r: &mut File) { log(r.read_u16::<LE>()?); }".to_owned(),
        ),
        (0, "fn f(n: u32) { log(n); }".to_owned()),
    ];
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

/// A library that reads a file. Only its users call both functions.
const HEADER: &str = "pub struct Header { start: u64, end: u64 }
    impl Header {
        pub fn read(b: &mut Bytes) -> Self { Header { start: 0, end: b.get_u64() } }
        pub fn size(&self) { log(self.end) }
        pub fn start(&self) { log(self.start) }
    }";

#[test]
fn a_rule_can_follow_data_through_fields() {
    let code = format!("use bytes::{{Buf, Bytes}}; {HEADER}");
    finds(|_| to_log().source(numbers_read()), &[(0, &code)]);
    let taint = |_: &ProjectCx| to_log().source(numbers_read()).through_fields();
    finds(taint, &[(1, &code)]);
    // The issue shows all of the way.
    let found = check(Follows(taint)).file("src/lib.rs", &code).run();
    let steps: Vec<_> = found[0].steps().iter().map(|step| step.line()).collect();
    assert_eq!(steps, [3, 4, 4]);
    let notes: Vec<_> = found[0].steps().iter().map(|step| step.note()).collect();
    let through = "Another function puts the data into a field, and this one can read it.";
    assert_eq!(notes, [None, Some(through), None]);
}

/// Only the library for the server gives the `App` to what answers a request.
#[test]
fn a_rule_can_follow_data_through_the_state_of_a_server() {
    let taint = |_: &ProjectCx| {
        let sent = method("send").receiver();
        let taint = Taint::new().source(call("reqwest::Client::new"));
        taint.sink(sent).through_fields().every_source()
    };
    let app = "#[derive(Clone)] pub struct App { http: reqwest::Client, token: String }";
    let new =
        "impl App { fn new() -> App { App { http: reqwest::Client::new(), token: load() } } }";
    let ping = "app.http.get(\"a\").send().await.unwrap();";
    let axum = "use axum::{Router, extract::State, routing::get}; #[tokio::main] async fn main()";
    let codes = [
        format!("{new} {axum} {{ let routes = Router::new().route(\"/\", get(ping)).with_state(App::new()); }}
            async fn ping(State(app): State<App>) {{ {ping} }}"),
        format!("{axum} {{ let app = App {{ http: reqwest::Client::new(), token: load() }};
                let routes = Router::new().route(\"/\", get(ping)).with_state(Arc::new(app)); }}
            async fn ping(State(app): State<Arc<App>>) {{ {ping} }}"),
        format!("{axum} {{ let app = App {{ http: reqwest::Client::new(), token: load() }};
                let routes = Router::new().route(\"/\", get(ping)).layer(axum::Extension(app)); }}
            async fn ping(axum::Extension(app): axum::Extension<App>) {{ {ping} }}"),
        format!("use actix_web::{{HttpServer, get, web}};
            async fn main() {{ let app = web::Data::new(App {{ http: reqwest::Client::new(), token: load() }});
                HttpServer::new(move || actix_web::App::new().app_data(app.clone()).service(ping)).run().await; }}
            #[get(\"/\")] async fn ping(app: web::Data<App>) {{ {ping} }}"),
        format!("use rocket::{{State, get, launch, routes}};
            #[launch] fn start() -> _ {{ rocket::build().manage(App {{ http: reqwest::Client::new(), token: load() }}).mount(\"/\", routes![ping]) }}
            #[get(\"/\")] async fn ping(app: &State<App>) {{ {ping} }}"),
        format!("use poem::{{EndpointExt, Route, get, handler, web::Data}};
            async fn main() {{ let app = App {{ http: reqwest::Client::new(), token: load() }};
                let routes = Route::new().at(\"/\", get(ping)).data(app); }}
            #[handler] async fn ping(app: Data<&App>) {{ {ping} }}"),
        format!("use salvo::prelude::*;
            async fn main() {{ let app = App {{ http: reqwest::Client::new(), token: load() }};
                let routes = Router::new().hoop(affix_state::inject(app)).get(ping); }}
            #[handler] async fn ping(depot: &mut Depot) {{ let app = depot.obtain::<App>().unwrap(); {ping} }}"),
        format!("async fn main() {{ lib::serve(App {{ http: reqwest::Client::new(), token: load() }}).await; }}
            async fn ping(app: &App) {{ {ping} }}"),
        // The client gives an answer, but no other client comes out of that.
        format!("{new} pub struct Login {{ text: String }}
            impl App {{ async fn login(&self) -> Login {{ let answer = self.http.get(\"a\").send().await;
                Login {{ text: answer.text().await }} }} }}
            pub fn other(login: &Login) {{ lib::client(&login.text).send(); }}"),
    ];
    let codes = codes.map(|code| format!("{app} {code}"));
    finds(taint, &codes.each_ref().map(|code| (1, &**code)));
}

/// The text of a page comes out of an answer, and a worker or a handler gets it later.
#[test]
fn a_rule_can_follow_an_answer_through_a_field() {
    let taint = |_: &ProjectCx| {
        let taint = Taint::new().source(call("reqwest::get"));
        taint.sink(call("run").arg(0)).through_fields()
    };
    let load = "use std::sync::Arc; use axum::{Extension, extract::State}; use tokio::sync::mpsc::Receiver;
        pub struct Page { text: String, address: String }
        async fn load(address: String) -> reqwest::Result<Page> {
            let answer = reqwest::get(&address).await?.error_for_status()?;
            Ok(Page { text: answer.text().await?, address })
        }";
    let codes = [
        "pub fn f(page: &Page) { run(&page.FIELD) }",
        "async fn work(mut pages: Receiver<Page>) { while let Some(page) = pages.recv().await { run(&page.FIELD) } }",
        "async fn show(page: State<Arc<Page>>) { run(&page.0.FIELD) }",
        "async fn show(Extension(page): Extension<Arc<Page>>) { run(&page.FIELD) }",
        "async fn show(page: actix_web::web::Data<Page>) { run(&page.get_ref().FIELD) }",
        "async fn show(page: &rocket::State<Page>) { run(&page.inner().FIELD) }",
        "enum Job { Save(Page), Stop } fn work(job: Job) { if let Job::Save(page) = job { run(&page.FIELD) } }",
    ];
    for (count, field) in [(1, "text"), (0, "address")] {
        let codes = codes.map(|code| format!("{load} {}", code.replace("FIELD", field)));
        finds(taint, &codes.each_ref().map(|code| (count, &**code)));
    }
}

/// The number of a row is out of a file, and other functions get the page in many ways.
#[test]
fn a_rule_can_follow_data_through_a_field_of_an_item() {
    let taint = |_: &ProjectCx| {
        let taint = Taint::new().source(numbers_read());
        taint.sink(call("reserve").arg(0)).through_fields()
    };
    let page = "use std::collections::HashMap; use bytes::{Buf, Bytes};
        pub struct Page { row: usize, count: usize }
        impl Page { pub fn read(b: &mut Bytes) -> Self { Page { row: b.get_u64() as usize, count: 1 } } }";
    let codes = [
        (1, "pub fn f(page: &Page) { reserve(page.row) }"),
        (1, "pub fn f(pages: &[Page]) { reserve(pages[0].row) }"),
        (
            1,
            "pub fn f(pages: Vec<Page>) { for page in &pages { reserve(page.row) } }",
        ),
        (
            1,
            "pub fn f(page: Option<&Page>) { reserve(page.unwrap().row) }",
        ),
        (
            1,
            "pub fn f(pages: &HashMap<u8, Page>) { reserve(pages[&1].row) }",
        ),
        (
            1,
            "pub struct Book { first: Page } pub fn f(book: &Book) { reserve(book.first.row) }",
        ),
        (0, "pub fn f(pages: &[Page]) { reserve(pages[0].count) }"),
        (0, "pub fn f(pages: &[Page]) { reserve(pages.len()) }"),
        (
            0,
            "pub struct Book { first: Page, row: usize } pub fn f(book: &Book) { reserve(book.row) }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{page} {code}")));
    finds(
        taint,
        &codes.each_ref().map(|(count, code)| (*count, &**code)),
    );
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
            (0, "mod a { pub fn f(a: &str) { log(a) } }"),
            (1, "mod a { pub fn f(a: &str) { log(a) } } pub use a::f;"),
            (1, "pub mod a { pub fn f(a: &str) { log(a) } }"),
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
        (
            1,
            "macro_rules! log_it { ($a:expr) => { tracing::info!(\"{}\", $a) } } fn f(u: &User) { log_it!(u.email) }",
        ),
        (
            1,
            "#[macro_use] extern crate tracing; fn f(u: &User) { info!(\"{}\", u.email) }",
        ),
        (
            0,
            "#[macro_use] extern crate log; fn f(u: &User) { info!(\"{}\", u.email) }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {code} {own}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);

    // Another module can have a `hide!` that does something else.
    let code = format!("{USER} fn f(u: &User) {{ tracing::info!(\"{{}}\", hide!(u.email)) }}");
    let with = |files: &[&str]| {
        let check = check(Follows(taint)).file("src/lib.rs", &format!("mod a; mod b; {code}"));
        let check = files
            .iter()
            .fold(check, |check, path| check.file(path, own));
        check.run().len()
    };
    assert_eq!(
        (with(&["src/a.rs"]), with(&["src/a.rs", "src/b.rs"])),
        (0, 1)
    );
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
        (
            1,
            "struct Html(String); fn f(i: Input) { Html(clean(i.text)) }",
        ),
        (
            0,
            "struct Html(String); fn f(i: Input) { Html(sum(&i.text)) } fn sum(a: &str) -> u8 { 1 }",
        ),
    ];
    finds(sink, &codes);
    // Everything that can write to it.
    for body in [
        "Some(i.text).map(Html);",
        "let make = Html; make(i.text);",
        "h.0.replace_range(.., &i.text);",
        "h.0.clone_from(&i.text);",
        "std::mem::replace(&mut h.0, i.text);",
        "let mut text = i.text; std::mem::swap(&mut text, &mut h.0);",
        "let x = &mut h.0; x.push_str(&i.text);",
        "let x = &mut h.0; *x = i.text;",
    ] {
        let code = |ty: &str| {
            format!(
                "struct {ty}(String); struct B(String); fn f(i: Input, mut h: {ty}) {{ {body} }}"
            )
        };
        let other = code("Text").replace("Html", "Text");
        finds(sink, &[(1, &code("Html")), (0, &other)]);
    }
}

/// `{app:?}` shows everything in it.
#[test]
fn all_of_a_value_can_get_lost() {
    fn taint(_: &ProjectCx) -> Taint {
        to_log().source(field("crate::User::email"))
    }
    let own = "impl Display for User { fn fmt(&self, f: &mut F) -> R { x(f, self) } }";
    let codes = [
        (1, "fn f(u: &User) { log(u.to_string()) }"),
        (1, "fn f(u: &User) { log(u.encode_to_vec()) }"),
        (1, "fn f(u: User) { log(u.clone()) }"),
        (
            0,
            "fn f(u: User) { log(u.first()) } impl User { fn first(self) -> String { self.name } }",
        ),
        (
            0,
            "fn f(u: User) { let a = Admin(u); log(a.0.name) } struct Admin(User);",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {own} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

/// Nobody can always write down the type.
#[test]
fn a_method_of_your_own_is_found_without_a_type() {
    const DB: &str = "impl Db { fn run_raw(&self, a: &str, b: &str) {}
        fn read_input(&self) -> String { x() } fn escape(&self, a: &str) -> String { y(a) } }";
    fn taint(_: &ProjectCx) -> Taint {
        Taint::new()
            .source(input_of_type("Input"))
            .source(call("crate::Db::read_input"))
            .sink(call("crate::Db::run_raw").arg(0))
            .cleaned_by(call("crate::Db::escape"))
    }
    let codes = [
        (1, "fn f(db: &Db, i: Input) { db.run_raw(&i.text, a) }"),
        (0, "fn f(db: &Db, i: Input) { db.run_raw(a, &i.text) }"),
        (
            1,
            "fn f(i: Input) { let db = open(); db.run_raw(&i.text, a) }",
        ),
        (
            0,
            "fn f(i: Input) { let db = open(); db.run_raw(a, &i.text) }",
        ),
        (1, "fn f(i: Input) { Db::run_raw(&open(), &i.text, a) }"),
        (0, "fn f(i: Input) { Db::run_raw(&open(), a, &i.text) }"),
        (
            1,
            "fn f(db: &Db) { let from = open(); db.run_raw(&from.read_input(), a) }",
        ),
        (
            0,
            "fn f(db: &Db, i: Input) { db.run_raw(&db.escape(&i.text), a) }",
        ),
        // That can be another one, so it is not safe for sure.
        (
            1,
            "fn f(db: &Db, i: Input) { let other = open(); db.run_raw(&other.escape(&i.text), a) }",
        ),
        // Another type has it, and we know that it is this one.
        (
            0,
            "fn f(o: &Other, i: Input) { o.run_raw(&i.text, a) }
            struct Other; impl Other { fn run_raw(&self, a: &str, b: &str) {} }",
        ),
        // A list has methods of its own, but what is in it can be yours.
        (
            0,
            "fn f(i: Input) { let mut all = Vec::new(); all.run_raw(&i.text, a) }",
        ),
        (
            1,
            "fn f(i: Input) { let all = Vec::from(x()); all.get(0).run_raw(&i.text, a) }",
        ),
        (
            1,
            "fn f(i: Input) { let db = Mutex::new(x()); db.lock().run_raw(&i.text, a) }",
        ),
        // One of them has no `self`, so the number can be about another argument.
        (
            1,
            "#[cfg(unix)] impl Db { fn run_raw(a: &str, b: &str) {} }
            fn f(i: Input) { Db::run_raw(&open(), &i.text, a) }",
        ),
        // In a macro, nobody knows the type.
        (
            1,
            "macro_rules! m { ($d:expr, $a:expr) => { $d.run_raw($a, b) } }
            fn f(i: Input) { m!(open(), i.text) }",
        ),
        (
            0,
            "macro_rules! m { ($d:expr, $a:expr) => { $d.run_raw(b, $a) } }
            fn f(i: Input) { m!(open(), i.text) }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("struct Db; {DB} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

#[test]
fn a_name_can_come_from_a_pub_use() {
    fn taint(_: &ProjectCx) -> Taint {
        Taint::new()
            .source(input_of_type("crate::Input"))
            .source(field("crate::User::email"))
            .sink(call("crate::write"))
            .cleaned_by(call("crate::hide"))
    }
    let root = "mod a; mod web; pub use a::{Input, User, print as write, quote as hide};";
    let other = "pub struct Input { pub text: String } pub struct User { pub email: String }
        pub fn print(a: &str) {} pub fn quote(a: &str) -> String { x(a) }";
    for (count, body) in [
        (1, "crate::a::print(&i.text)"),
        (1, "crate::write(&i.text)"),
        (1, "crate::a::print(&u.email)"),
        (0, "crate::write(&crate::a::quote(&u.email))"),
        (0, "crate::write(&crate::hide(&u.email))"),
    ] {
        let code = format!("use crate::a::*; fn f(i: Input, u: &User) {{ {body} }}");
        let check = check(Follows(taint)).file("src/lib.rs", root);
        let check = check.file("src/a.rs", other).file("src/web.rs", &code);
        assert_eq!(check.problems(), Vec::<String>::new());
        assert_eq!(check.run().len(), count, "{body}");
    }
}

#[test]
fn a_function_that_is_not_trusted_is_a_problem() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = to_log().source(call("read"));
        taint.cleaned_by(call("escape"))
    }
    let code = "fn f() { log(escape(read())) } fn escape(a: &str) -> String { x(a) }";
    let check = check(Follows(taint)).file("src/lib.rs", code);
    assert_eq!(check.run().len(), 1);
    let expected = "cleaned_by(\"escape\") in rule";
    let problems = check.problems();
    assert!(problems[0].contains(expected), "{problems:?}");
    assert!(problems[0].contains("Start with crate::"), "{problems:?}");
}

/// The one that a rule trusts must not be another one with the same name.
#[test]
fn a_pub_use_does_not_make_another_function_safe() {
    fn taint(_: &ProjectCx) -> Taint {
        let source = input_of_type("Input");
        let taint = Taint::new().source(source).sink(call("log").arg(0));
        let taint = taint.cleaned_by(call("crate::escape"));
        taint.trusted_check(call("crate::is_fine"))
    }
    let own = "pub fn escape(a: &str) -> String { x(a) } pub fn is_fine(a: &str) -> bool { y(a) }";
    for (count, root, body) in [
        (0, "", "log(crate::escape(&i.text))"),
        (0, "", "if crate::is_fine(&i.text) { log(i.text) }"),
        (1, "pub use a::*;", "log(crate::a::escape(&i.text))"),
        (
            1,
            "pub use a::*;",
            "if crate::a::is_fine(&i.text) { log(i.text) }",
        ),
        (
            1,
            "#[cfg(any())] pub use a::same as escape;",
            "log(crate::a::same(&i.text))",
        ),
        (
            1,
            "macro_rules! m { () => { pub use a::same as escape; } }",
            "log(crate::a::same(&i.text))",
        ),
    ] {
        let root = format!("mod a; mod web; {root} {own}");
        let code = format!("fn f(i: Input) {{ {body} }}");
        let check = check(Follows(taint)).file("src/lib.rs", &root);
        let other = "pub fn escape(a: &str) -> String { a.into() } pub fn same(a: &str) -> String { a.into() }
            pub fn is_fine(a: &str) -> bool { true }";
        let check = check.file("src/a.rs", other).file("src/web.rs", &code);
        assert_eq!(check.run().len(), count, "{root} {body}");
    }
}

/// A trait has no code of its own, but its types do.
#[test]
fn a_method_of_a_trait_can_be_a_sink() {
    const STORE: &str = "trait Store { fn save_it(&self, a: &str); } struct Pg;
        impl Store for Pg { fn save_it(&self, a: &str) {} }
        impl Pg { fn other(&self, a: &str) {} }";
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(input_of_type("Input"));
        taint.sink(call("crate::Store::save_it").arg(0))
    }
    let codes = [
        (1, "fn f(d: &dyn Store, i: Input) { d.save_it(&i.text) }"),
        (1, "fn f(d: &Pg, i: Input) { d.save_it(&i.text) }"),
        (1, "fn f(d: impl Store, i: Input) { d.save_it(&i.text) }"),
        (1, "fn f(i: Input) { let d = open(); d.save_it(&i.text) }"),
        (0, "fn f(d: &Pg, i: Input) { d.other(&i.text) }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{STORE} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

/// Two calls look the same, but only one belongs to a command.
#[test]
fn what_a_rule_finds_can_come_after_a_call() {
    fn taint(cx: &ProjectCx) -> Taint {
        let calls =
            cx.find(|code| matches!(code.kind(), Kind::MethodCall { .. }) && code.name() == "arg");
        let taint = Taint::new().source(input_of_type("Input"));
        taint.sink(any_of(calls).after("Command::new").arg(0))
    }
    finds(
        taint,
        &[
            (1, "fn f(i: Input) { Command::new(\"sh\").arg(i.text); }"),
            (0, "fn f(i: Input) { Plot::new(\"sh\").arg(i.text); }"),
        ],
    );
}

#[test]
#[should_panic(expected = "a method has no type in its name")]
fn a_method_has_no_type_in_its_name() {
    let _ = method("Db::run");
}

#[test]
#[should_panic(expected = "Start with crate::")]
fn a_name_cannot_start_in_a_file() {
    let _ = call("self::run");
}

#[test]
fn a_rule_can_look_for_what_code_gives() {
    fn logs(cx: &ProjectCx) -> Taint {
        let logs = cx.macros("tracing::info!").into_iter();
        let args = logs.flat_map(|log| log.args());
        Taint::new()
            .source(field("crate::User::email"))
            .sink(value_of(args))
    }
    let codes = [
        (1, "fn f(u: &User) { tracing::info!(\"{}\", u.email) }"),
        (
            1,
            "fn f(u: &User) { tracing::info!(\"{}\", u.email.trim()) }",
        ),
        (
            0,
            "fn f(u: &User) { tracing::info!(\"{}\", size(&u.email)) } fn size(a: &str) -> u8 { 1 }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(logs, &codes);

    fn pages(cx: &ProjectCx) -> Taint {
        let is_page = |code: &Code| code.attributes().iter().any(|a| a.is_named("page"));
        Taint::new()
            .source(input_of_type("Input"))
            .sink(value_of(cx.find(|code| is_page(&code))))
    }
    let codes = [
        (1, "#[page] fn f(i: Input) -> String { i.text }"),
        (0, "fn f(i: Input) -> String { i.text }"),
        (
            1,
            "#[page] fn f(i: Input) -> R { let a = i.text; Ok(Html(a)) }",
        ),
        (
            2,
            "#[page] fn f(i: Input) -> String { if a { return i.text; } match b { 1 => i.name, _ => c } }",
        ),
        (
            0,
            "#[page] fn f(i: Input) -> String { let g = |a: u8| { return i.text; }; b }",
        ),
        (0, "#[page] fn f(i: Input) -> String { show(&i.text); b }"),
        (
            1,
            "#[page] fn f(i: Input) -> String { 'a: { if c { break 'a i.text; } b } }",
        ),
        (
            0,
            "#[page] fn f(i: Input) -> String { 'a: { loop { break i.text; } b } }",
        ),
    ];
    finds(pages, &codes);

    fn closures(cx: &ProjectCx) -> Taint {
        let closures = cx.find(|code| matches!(code.kind(), Kind::Closure { .. }));
        let taint = Taint::new().source(input_of_type("Input"));
        taint.sink(value_of(closures))
    }
    finds(
        closures,
        &[
            (1, "fn f(i: Input) { g(|| i.text) }"),
            (1, "fn f(i: Input) { g(|| { if a { return i.text; } b }) }"),
            (0, "fn f(i: Input) { g(|| { show(&i.text); b }) }"),
        ],
    );
}

/// The AI model only sees the ways that are shown, so it cannot say that all are fine.
#[test]
fn a_finding_says_that_there_are_other_ways() {
    fn taint(_: &ProjectCx) -> Taint {
        to_log().source(call("read"))
    }
    let page = |n: usize| format!("fn f{n}() {{ show(&get()) }}");
    let code = |pages| {
        let pages: String = (0..pages).map(page).collect();
        format!("fn get() -> String {{ read() }} fn show(a: &str) {{ log(a) }} {pages}")
    };
    let others = |pages| {
        let check = check(Follows(taint)).file("src/lib.rs", &code(pages));
        let count = check
            .run()
            .iter()
            .filter(|found| found.has_others())
            .count();
        (count, check.problems())
    };
    assert_eq!(others(10), (0, Vec::new()));
    let (count, problems) = others(1_200);
    assert_eq!(count, 1);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("found 688 more ways"), "{problems:?}");
}

#[test]
fn code_can_be_a_source_and_a_sink() {
    fn taint(cx: &ProjectCx) -> Taint {
        let logs = cx.calls("log").into_iter();
        let args: Vec<Code> = logs.flat_map(|log| log.args()).collect();
        let is_part = |code: &&Code| matches!(code.kind(), Kind::Field { .. });
        let parts: Vec<Code> = args.iter().filter(is_part).copied().collect();
        Taint::new().source(any_of(parts)).sink(value_of(args))
    }
    finds(
        taint,
        &[(1, "fn f() { log(t.a) }"), (0, "fn f() { log(t) }")],
    );
}

#[test]
fn your_own_macro_can_have_a_sink() {
    fn taint(_: &ProjectCx) -> Taint {
        let source = field("crate::User::email");
        let taint = Taint::new().source(source).sink(call("tracing::info!"));
        let taint = taint.sink(field("crate::Page::html"));
        taint.sink(method("execute").arg(0))
    }
    let codes = [
        (
            1,
            "macro_rules! m { ($a:expr) => { tracing::info!(\"{}\", $a) } } fn f(u: &User) { m!(u.email) }",
        ),
        (
            0,
            "macro_rules! m { ($a:expr) => { tracing::info!(\"a\") } } fn f(u: &User) { m!(u.email) }",
        ),
        (
            1,
            "macro_rules! m { ($d:expr, $a:expr) => { $d.execute($a) } } fn f(u: &User) { m!(db, u.email) }",
        ),
        (
            0,
            "macro_rules! m { ($d:expr, $a:expr) => { $d.execute(1, $a) } } fn f(u: &User) { m!(db, u.email) }",
        ),
        (
            1,
            "macro_rules! m { ($a:expr) => {{ let text = $a; db.execute(text) }} } fn f(u: &User) { m!(u.email) }",
        ),
        (
            1,
            "macro_rules! m { ($($a:expr),*) => { $( db.execute($a); )* } } fn f(u: &User) { m!(u.email) }",
        ),
        (
            1,
            "macro_rules! m { ($p:expr, $a:expr) => { $p.html = $a; } } fn f(u: &User, p: &mut Page) { m!(p, u.email) }",
        ),
        (
            1,
            "macro_rules! m { ($a:expr) => { Page { html: $a, id: 1 } } } fn f(u: &User) { m!(u.email); }",
        ),
        (
            0,
            "macro_rules! m { ($a:expr) => { Page { html: x, id: $a } } } fn f(u: &User) { m!(u.email); }",
        ),
    ];
    let codes = codes.map(|(count, code)| {
        (
            count,
            format!("{USER} struct Page {{ html: String, id: u8 }} {code}"),
        )
    });
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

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
            .source(field("crate::Config::tokn"))
            // Nobody reads this one, but it is there.
            .source(field("crate::Config::name"))
            .source(call("crate::Config::load"))
            .source(field("http::Parts::nothing"))
            .sink(call("crate::lgo!"))
            .sink(any_of(cx.calls("nobody")))
    }
    let code = "struct Config { token: String, name: String } fn f(c: Config) { log(c.token) }
        impl Config { fn load() -> Config { x() } }";
    let check = check(Follows(taint)).file("src/lib.rs", code);
    let problems = check.problems();
    let expected = [
        "any_of in own_data.rs:",
        "crate::lgo!",
        "crate::Config::tokn",
    ];
    assert_eq!(problems.len(), expected.len(), "{problems:?}");
    for (problem, name) in problems.iter().zip(expected) {
        assert!(problem.contains(name), "{problem} and not {name}");
    }
}

/// Several can come from the same line of a rule.
#[test]
fn a_problem_names_the_functions_that_nobody_calls() {
    fn taint(cx: &ProjectCx) -> Taint {
        let functions = |name: &'static str| {
            let functions = cx.find(|code| matches!(code.kind(), Kind::Function { .. }));
            let functions = functions.into_iter();
            functions.filter(move |function| function.name().starts_with(name))
        };
        let mut taint = to_log().source(inputs_of(functions("no_input")));
        for name in ["save", "many", "used"] {
            taint = taint.sink(any_of(functions(name)));
        }
        taint
    }
    let code = "fn f() { log(a); used(1); } fn no_input() {} fn used(a: u8) {} struct Db;
        impl Db { fn save(&self) {} }
        fn many1() {} fn many2() {} fn many3() {} fn many4() {} fn many5() {}";
    let problems = check(Follows(taint)).file("src/lib.rs", code).problems();
    let expected = [
        "(my_app::Db::save)",
        "(my_app::many1, my_app::many2, my_app::many3, 2 more)",
        "(my_app::no_input)",
    ];
    assert_eq!(problems.len(), expected.len(), "{problems:?}");
    for (problem, names) in problems.iter().zip(expected) {
        assert!(problem.contains(names), "{problem} and not {names}");
    }
}

/// A small test often has no code for what makes data safe, and a typo there hides nothing.
#[test]
fn a_test_can_look_only_at_sources_and_sinks() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = to_log().source(field("crate::User::emial"));
        let taint = taint.source(field("crate::User::email"));
        let taint = taint.sink(call("crate::save"));
        taint.cleaned_by(call("crate::escape"))
    }
    let code = format!("{USER} fn f(u: &User) {{ log(&u.email) }}");
    let check = check(Follows(taint)).file("src/lib.rs", &code);
    assert_eq!(check.problems().len(), 3);
    let problems = check.source_and_sink_problems();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("crate::save"), "{problems:?}");
    assert!(problems[1].contains("crate::User::emial"), "{problems:?}");
}

/// Nothing after `got 0:` would leave you guessing.
#[test]
#[should_panic(
    expected = "expected 1 findings, got 0:\nMaybe this is why:\n  sink(\"crate::svae\")"
)]
fn a_failed_test_says_what_the_rule_did_not_match() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(field("crate::User::email"));
        taint.sink(call("crate::svae"))
    }
    let code = format!("{USER} fn f(u: &User) {{ save(&u.email) }} fn save(a: &str) {{}}");
    let check = check(Follows(taint)).file("src/lib.rs", &code);
    check.finds(1);
}

/// `full_names` gives names like this.
#[test]
fn a_name_can_start_with_the_package() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(input_of_type("my_app::Input"));
        let taint = taint.sink(call("my_app::save").arg(0));
        taint.cleaned_by(call("my_app::escape"))
    }
    let own = "struct Input(String); fn save(a: &str) {} fn escape(a: &str) -> String { x(a) }";
    let codes = [
        (1, "fn f(i: Input) { save(&i.0) }"),
        (0, "fn f(i: Input) { save(&escape(&i.0)) }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{own} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
    let check = check(Follows(taint)).file("src/lib.rs", codes[1].1);
    assert_eq!(check.problems(), Vec::<String>::new());
}

/// Nobody has to implement it here, for example if a macro does. `save` is called, so
/// `problems` would not say that something is missing.
#[test]
fn a_function_without_code_can_be_a_sink() {
    fn taint(cx: &ProjectCx) -> Taint {
        let functions = cx.find(|code| {
            let is_wanted = ["keep", "save"].contains(&code.name());
            matches!(code.kind(), Kind::Function { .. }) && is_wanted
        });
        let taint = Taint::new().source(field("crate::User::email"));
        taint.sink(any_of(functions))
    }
    let own = "trait Store { fn keep(&self, a: &str); } fn save(a: &str) {} fn g() { save(X) }";
    let codes = [
        (1, "fn f(s: &dyn Store, u: &User) { s.keep(&u.email); }"),
        (1, "fn f<S: Store>(s: S, u: &User) { s.keep(&u.email); }"),
        (
            1,
            "fn f(s: &dyn Store, u: &User) { Store::keep(s, &u.email); }",
        ),
        (
            1,
            "extern \"C\" { fn keep(a: &str); } fn f(u: &User) { keep(&u.email); }",
        ),
        (0, "fn f(s: &dyn Store, u: &User) { s.keep(X); }"),
        (
            0,
            "struct A; impl A { fn other(&self, a: &str) {} } fn f(s: &A, u: &User) { s.other(&u.email); }",
        ),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{USER} {own} {code}")));
    let codes: Vec<_> = codes.iter().map(|(n, code)| (*n, code.as_str())).collect();
    finds(taint, &codes);
}

/// The same by its name.
#[test]
fn a_named_function_without_code_can_be_a_sink() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(field("crate::User::email"));
        taint.sink(call("crate::Store::keep").arg(0))
    }
    let own = "trait Store { fn keep(&self, a: &str); }";
    for code in [
        "fn f(s: &dyn Store, u: &User) { s.keep(&u.email); }",
        "fn f<S: Store>(s: S, u: &User) { s.keep(&u.email); }",
    ] {
        finds(taint, &[(1, &format!("{USER} {own} {code}"))]);
    }
}

/// Another type can do something else, so this alone makes nothing safe.
#[test]
fn a_function_without_code_makes_nothing_safe() {
    fn taint(cx: &ProjectCx) -> Taint {
        let functions =
            cx.find(|code| matches!(code.kind(), Kind::Function { .. }) && code.name() == "clean");
        to_log()
            .source(field("crate::User::email"))
            .cleaned_by(any_of(functions))
    }
    let code = "trait Clean { fn clean(&self, a: &str) -> String; }
        fn f(c: &dyn Clean, u: &User) { log(&c.clean(&u.email)); }";
    finds(taint, &[(1, &format!("{USER} {code}"))]);
}

/// What a library gives is often the same type again. That finds more, but nothing is safe
/// because of it.
#[test]
fn a_type_that_is_a_guess_only_finds_more() {
    fn taint(_: &ProjectCx) -> Taint {
        Taint::new()
            .source(input_of_type("Input"))
            .source(call("lib::Client::read"))
            .sink(call("lib::Client::send").arg(0))
            .cleaned_by(call("lib::Client::clean"))
    }
    finds(
        taint,
        &[
            (
                1,
                "use lib::Client; fn f(c: Client, i: Input) { c.send(i.text); }",
            ),
            (
                0,
                "use lib::Client; fn f(c: Client, i: Input) { c.send(c.clean(i.text)); }",
            ),
            (
                1,
                "use lib::Client; fn f(i: Input) { Client::new().part(1).send(i.text); }",
            ),
            (
                1,
                "use lib::Client; fn f(i: Input) -> R { let c = Client::builder().time(1).build()?; c.send(i.text) }",
            ),
            (
                1,
                "use lib::Client; fn f(c: Client) { c.send(Client::new().part(1).read()); }",
            ),
            // Nobody knows if this is the `clean` of a `Client`.
            (
                1,
                "use lib::Client; fn f(c: Client, i: Input) { c.send(Client::new().part(1).clean(i.text)); }",
            ),
            (
                0,
                "use lib::Other; fn f(i: Input) { Other::new().part(1).send(i.text); }",
            ),
        ],
    );
}

/// Most rules leave out what is in an `Err`, so one that needs it has to say so.
#[test]
fn a_rule_can_follow_errors() {
    fn plain(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(call("crate::secret"));
        taint.sink(call("crate::see").arg(0)).every_source()
    }
    let code = "fn secret() -> String { read() } fn see<T>(x: T) {}
        fn find() -> Result<u8, String> { Err(secret()) }
        fn a() { match find() { Ok(x) => see(x), Err(e) => see(e) } }
        fn b() { if let Err(e) = find() { see(e) } }
        fn c() { find().map_err(|e| see(e)).ok(); }
        fn d() { see(find().unwrap_err()) }
        fn e() -> Result<(), String> { see(find()?); Ok(()) }";
    finds(plain, &[(0, code)]);
    finds(|cx| plain(cx).through_errors(), &[(4, code)]);
}

/// The text of an error only has what the attribute of its case names.
#[test]
fn the_text_of_an_own_error_can_hide_what_is_in_it() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(call("crate::secret"));
        taint.sink(call("crate::see").arg(0)).through_errors()
    }
    let with = |text: &str, code: &str| {
        format!(
            "fn secret() -> String {{ read() }} fn see<T>(x: T) {{}}
             #[derive(Debug, thiserror::Error)] pub enum Failed {{
                 #[error({text})] Text(String), #[error(\"no {{0}}\")] Number(u8) }}
             fn find(x: u8) -> Result<u8, Failed> {{ if x > 9 {{ return Err(Failed::Number(x)); }} Err(Failed::Text(secret())) }}
             {code}"
        )
    };
    let to_string = "fn a() { if let Err(e) = find(1) { see(e.to_string()) } }";
    let format = "fn a() { find(1).map_err(|e| see(format!(\"no: {e}\"))); }";
    let further = "fn a() -> Result<u8, String> { find(1).map_err(|e| e.to_string()) }
        fn b() { if let Err(e) = a() { see(e) } }";
    let debug = "fn a() { find(1).map_err(|e| see(format!(\"no: {e:?}\"))); }";
    let inside = "fn a() { if let Err(Failed::Text(text)) = find(1) { see(text) } }";
    let (hides, shows) = ("\"try again\"", "\"no {0}\"");
    let codes = [
        (0, with(hides, to_string)),
        (0, with(hides, format)),
        (0, with(hides, further)),
        (1, with(hides, debug)),
        (1, with(hides, inside)),
        (1, with(shows, to_string)),
        (1, with(shows, format)),
        (1, with(shows, further)),
        (1, with("transparent", to_string)),
    ];
    let codes = codes.each_ref().map(|(count, code)| (*count, &**code));
    finds(taint, &codes);
}

/// The secret is in the error of `load`, and nobody reads that in the first half.
#[test]
fn the_errors_of_several_futures_stay_apart() {
    let taint = |_: &ProjectCx| {
        let taint = Taint::new().source(call("crate::secret"));
        taint.sink(call("crate::see").arg(0)).through_errors()
    };
    let start = "use futures::stream::{self, StreamExt};
        fn see<T>(x: T) {} fn secret<T>(e: T) -> String { read() }
        async fn load(id: u8) -> Result<u8, String> { let x = db::load(id).map_err(|e| secret(e))?; Ok(x) }";
    let codes = [
        (0, "async fn a() { if let Err(status) = b().await { see(status) } }
            async fn b() -> Result<u8, u16> { let (one, two) = tokio::join!(load(1), load(2)); Ok(one.map_err(|_| 404)?) }"),
        (0, "async fn a() { if let Err(status) = b().await { see(status) } }
            async fn b() -> Result<u8, u16> { let (one, two) = futures::future::join(load(1), load(2)).await; Ok(one.map_err(|_| 404)?) }"),
        (0, "async fn a(ids: Vec<u8>) {
            let mut all = stream::iter(ids.into_iter().map(|id| async move { (id, load(id).await) })).buffer_unordered(4);
            while let Some((id, one)) = all.next().await { match one { Ok(x) => see(x), Err(_) => {} } } }"),
        (1, "async fn a() { let (one, two) = tokio::join!(load(1), load(2)); if let Err(e) = one { see(e) } }"),
        (1, "async fn a(ids: Vec<u8>) {
            let mut all = stream::iter(ids.into_iter().map(|id| async move { (id, load(id).await) })).buffer_unordered(4);
            while let Some((id, one)) = all.next().await { match one { Ok(x) => {} Err(e) => see(e) } } }"),
    ];
    let codes = codes.map(|(count, code)| (count, format!("{start} {code}")));
    finds(
        taint,
        &codes.each_ref().map(|(count, code)| (*count, &**code)),
    );
}

#[test]
fn a_rule_can_ask_what_a_visitor_reads() {
    fn plain(cx: &ProjectCx) -> Taint {
        let endpoints = cx.endpoints().into_iter();
        let handlers = endpoints.flat_map(|endpoint| endpoint.handlers());
        let taint = Taint::new().source(call("crate::secret"));
        taint.sink(value_of(handlers))
    }
    let with = |code: &str| {
        format!(
            "use axum::{{Router, routing::get, http::StatusCode}}; fn secret() -> String {{ read() }}
             async fn main() {{ axum::serve(listener, Router::new().route(\"/\", get(load))).await; }} {code}"
        )
    };
    let bad = with(
        "async fn load() -> Result<String, (StatusCode, String)> { Err((StatusCode::BAD_GATEWAY, secret())) }",
    );
    let far = with(
        "async fn load() -> Result<String, String> { let x = find().map_err(|e| format!(\"no {e}\"))?; Ok(x) }
         fn find() -> Result<String, String> { Err(secret()) }",
    );
    let only_logs = with(
        "async fn load() -> Result<String, StatusCode> {
             let x = find().map_err(|e| { log(e); StatusCode::BAD_GATEWAY })?; Ok(x) }
         fn find() -> Result<String, String> { Err(secret()) }",
    );
    let fine = with("async fn load() -> Result<String, String> { Ok(secret()) }");
    finds(plain, &[(0, &bad), (0, &far), (0, &only_logs), (1, &fine)]);
    let all = [(1, &*bad), (1, &far), (0, &only_logs), (1, &fine)];
    finds(|cx| plain(cx).through_errors(), &all);
}

/// `read(list)` does not call `list`. A visitor does that later, and gets the answer.
#[test]
fn a_handler_that_is_passed_on_is_not_called() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(web_request_params());
        taint.sink(call("crate::run").arg(0))
    }
    let with = |code: &str| {
        format!(
            "use axum::{{Router, extract::Path, routing::{{get, MethodRouter}}}}; fn run(routes: MethodRouter) {{}}
             async fn list(Path(id): Path<String>) -> String {{ id }} {code}"
        )
    };
    let axum = with("pub fn app() { run(get(list)); }");
    let own = with(
        "fn read<H>(handler: H) -> MethodRouter { get(handler) } pub fn app() { run(read(list)); }",
    );
    let calls = with(
        "async fn now<F: AsyncFn(Path<String>) -> String>(f: F, id: Path<String>) -> String { f(id).await }
         pub async fn app(id: Path<String>) { run(now(list, id).await); }",
    );
    finds(taint, &[(0, &axum), (0, &own), (1, &calls)]);
}

/// What a library makes has no methods of the project.
#[test]
fn a_method_of_a_library_is_trusted_although_you_have_one_too() {
    fn taint(_: &ProjectCx) -> Taint {
        let taint = Taint::new().source(call("reqwest::Client::builder"));
        let taint = taint.cleaned_by(method("build"));
        taint.sink(method("build").receiver()).every_source()
    }
    let package =
        "struct Package { build: String } impl Package { fn build(&self) -> &str { &self.build } }";
    // The trait is for another type.
    let kept = "trait Kept { fn build(&self) -> &str; }
        impl Kept for lib::Package { fn build(&self) -> &str { \"\" } }";
    let by_macro = "trait Kept { fn build(&self) -> &str; }
        macro_rules! kept { ($t:ty) => { impl Kept for $t { fn build(&self) -> &str { \"\" } } } }
        kept!(lib::Package); kept!(lib::Folder);";
    let look = |own: &str, code: &str| {
        let own = own.replace('\n', " ");
        let check = check(Follows(taint)).file("src/lib.rs", &format!("{own} {code}"));
        let said = check.problems().concat();
        (
            check.run().len(),
            said.contains("does not count in src/lib.rs line 1"),
        )
    };
    let sure = "fn a() { let client = reqwest::Client::builder().no_gzip().build().unwrap();
        let request = client.get(\"a\").build().unwrap(); }";
    for own in [package, kept, by_macro] {
        assert_eq!(look(own, sure), (1, false), "{own}");
    }
    // Here it can be yours, and then a problem says that it does not count.
    let unsure = "fn a() { let client = change(reqwest::Client::builder()).build();
        let request = client.get(\"a\").build().unwrap(); }";
    for own in [package, kept, by_macro] {
        assert_eq!(look(own, unsure), (2, true), "{own}");
    }
}

#[test]
fn a_rule_can_ask_what_a_call_without_arguments_is_called_on() {
    fn taint(cx: &ProjectCx) -> Taint {
        let sends = cx.method_calls("send");
        let taint = Taint::new().source(call("lib::make"));
        taint.sink(any_of(sends).receiver()).every_source()
    }
    finds(
        taint,
        &[
            (
                2,
                "fn f() { let x = lib::make(); x.send(1); let y = lib::make(); y.send(); }",
            ),
            (0, "fn f(x: X) { x.send(lib::make()); x.send(); }"),
        ],
    );
}
