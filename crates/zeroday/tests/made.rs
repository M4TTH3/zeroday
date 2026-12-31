//! Checks what a rule sees of the code that the project's own macros make.

mod support;

use support::{answers, problems};
use zeroday::sdk::{Code, Kind, ProjectCx};

/// Every call of a macro can give its `$name` another name. The code is there only once.
#[test]
fn what_an_own_macro_makes_can_be_found_by_name() {
    let macros = "macro_rules! config { ($name:ident { $($field:ident: $ty:ty),* $(,)? }) => {
            #[derive(Debug)] pub struct $name { $($field: $ty),* }
            impl $name { pub fn load() -> Self { todo!() } } } }
        macro_rules! wipe { ($($name:ident),*) => {
            $( impl Drop for $name { fn drop(&mut self) {} } )* } }
        macro_rules! setter { ($name:ident, $ty:ty) => {
            pub fn $name(mut self, $name: $ty) -> Self { self.$name = $name; self } } }";
    let code = "config!(Mail { host: String, password: String }); config!(Web { port: u16 });
        pub struct Key(String); pub struct Open(String); wipe!(Key, Mail);
        pub struct Server { host: String } impl Server { setter!(host, String); }
        pub fn make(server: Server) -> Server { server.host(String::new()).host(String::new()) }";
    let find = |cx: &ProjectCx| {
        let text = |all: Vec<Code>| -> String {
            let names = all.iter().flat_map(|code| code.full_names());
            names.collect::<Vec<_>>().join(" ")
        };
        let fields = cx.types().into_iter().flat_map(Code::parts);
        let secret = fields.filter(|field| field.is_named("crate::Mail::password"));
        let secret: Vec<&str> = secret.map(|field| field.text()).collect();
        let wiped = cx.impls_of("Drop").into_iter().filter_map(Code::self_type);
        let wiped: Vec<Code> = wiped.flat_map(Code::definitions).collect();
        let mut wiped: Vec<&str> = wiped.iter().map(|ty| ty.name()).collect();
        wiped.sort_unstable();
        let host = cx.definitions_of("crate::Server::host");
        let calls = cx.method_calls("host").into_iter();
        let calls = calls.filter(|call| call.sure_targets() == host);
        vec![
            text(cx.definitions_of("crate::Mail")),
            text(cx.definitions_of("Web::load")),
            secret.join(" "),
            wiped.join(" "),
            text(host.clone()),
            calls.count().to_string(),
        ]
    };
    assert_eq!(
        answers(&format!("{macros}\n{code}"), find),
        [
            "my_app::Mail my_app::Web",
            "my_app::Mail::load my_app::Web::load",
            "$field: $ty",
            "$name Key",
            "my_app::Server::host",
            "2",
        ]
    );
}

/// The code of a macro counts once, with the types that its calls give it.
#[test]
fn an_input_of_a_macro_has_the_type_of_each_call() {
    let macros = "macro_rules! same { ($a:expr, $b:expr) => { $a == $b }; }";
    for (code, expected) in [
        ("fn f(a: f64, b: f64) -> bool { same!(a, b) }", "f64"),
        (
            "fn f(a: f64, b: f64) -> bool { same!(a, b) && same!(b, a) }",
            "f64",
        ),
        ("fn f(a: f64, b: u8) { same!(a, a); same!(b, b); }", ""),
        ("fn f(a: f64) { same!(a, a); same!(load(), 1); }", ""),
        ("fn f(a: f64) {}", ""),
    ] {
        let compared = |cx: &ProjectCx| {
            let is_it = |code: Code| matches!(code.kind(), Kind::Binary { .. });
            let left = |code: Code| {
                let left = code.inside().find(|&part| part != code)?;
                Some(left.type_of()?.name)
            };
            cx.find(is_it).into_iter().filter_map(left).collect()
        };
        assert_eq!(
            answers(&format!("{macros} {code}"), compared),
            [expected],
            "{code}"
        );
    }
}

/// A rule that asks for all types would miss one without a word.
#[test]
fn a_scan_says_which_macros_are_unclear() {
    let config = "macro_rules! config { ($name:ident) => { pub struct $name; } }";
    let outer = "macro_rules! outer { ($name:ident) => { config!($name); } }";
    let plain = "macro_rules! log { ($x:expr) => { print($x) } } fn f() { log!(1); }";
    let asks = |cx: &ProjectCx| vec![cx.types().len().to_string()];
    let asks_nothing = |cx: &ProjectCx| vec![cx.paths().len().to_string()];
    for code in [
        format!("{config} config!(Mail);"),
        config.to_owned(),
        plain.to_owned(),
    ] {
        assert_eq!(problems(&code, asks), [""; 0], "{code}");
    }
    let code = format!("{config} {outer} outer!(Mail);");
    let expected = "rules can miss functions and types from these macros, because it is not clear \
                    which names they get: config!";
    assert_eq!(problems(&code, asks), [expected]);
    assert_eq!(problems(&code, asks_nothing), [""; 0]);
}
