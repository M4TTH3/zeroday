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
    let fields = "macro_rules! settings { ($($name:ident: $ty:ident, $default:pat);*) => {
        pub struct Settings { $($name: $ty),* } } }";
    for (code, name) in [
        (
            format!("{config} {outer} outer!(Mail Web);"),
            "config!, outer!",
        ),
        (
            format!("{fields} settings! {{ folder: String, A | B }}"),
            "settings!",
        ),
    ] {
        // A macro that only calls others makes nothing by itself.
        let name = name.trim_end_matches(", outer!");
        let expected = format!(
            "rules can miss functions and types from these macros, because it is not clear which \
             names they get: {name}"
        );
        assert_eq!(problems(&code, asks), [expected], "{code}");
        assert_eq!(problems(&code, asks_nothing), [""; 0]);
    }
}

/// The names and the types of each version, as `Mail::host: String`.
fn versions(code: &str) -> Vec<String> {
    answers(code, |cx| {
        let types = cx.types().into_iter();
        let parts = types.flat_map(|ty| [vec![ty], ty.parts()].concat());
        let parts = parts.flat_map(|part| [vec![part], part.parts()].concat());
        let versions = parts.flat_map(Code::macro_versions);
        let mut all: Vec<String> = versions
            .map(|one| {
                let ty = one.outer_type_of().map(|ty| shown(&ty));
                let ty = ty.map_or(String::new(), |ty| format!(": {ty}"));
                let has = if one.has_type_inside("String") {
                    " (text)"
                } else {
                    ""
                };
                let names = one.full_names().join(" or ").replace("my_app::", "");
                assert!(
                    names.ends_with(one.name()) || one.name().is_empty(),
                    "{names}"
                );
                format!("{names}{ty}{has}")
            })
            .collect();
        all.sort();
        all.dedup();
        all
    })
}

fn shown(ty: &zeroday::sdk::Type) -> String {
    let args: Vec<String> = ty.args.iter().map(shown).collect();
    let name = ty.name.replace("my_app::", "");
    match &args[..] {
        [] => name,
        _ => format!("{name}<{}>", args.join(", ")),
    }
}

/// Each field of a type from a macro has its own type.
#[test]
fn a_name_from_a_macro_belongs_to_one_type() {
    let config = "macro_rules! config { ($name:ident { $($field:ident: $ty:ty),* $(,)? }) => {
            pub struct $name { $($field: $ty),* } } }
        pub struct Secret(String); mod other { pub struct Key; }";
    let secret = ["Secret", "Secret::0: String (text)", "other::Key"];
    for (calls, expected) in [
        (
            "config!(Mail { host: String, password: Secret });",
            &[
                "Mail",
                "Mail::host: String (text)",
                "Mail::password: Secret",
            ][..],
        ),
        (
            "config!(Mail { host: String }); mod web { config!(Web { host: u16 }); }",
            &[
                "Mail",
                "Mail::host: String (text)",
                "web::Web",
                "web::Web::host: u16",
            ],
        ),
        // These are no values, so a parser cannot read them as the arguments of a call.
        (
            "config!(Mail { a: Option<String>, b: Vec<(Secret, u8)>, c: &'static str, d: Box<dyn Fn(String)> });",
            &[
                "Mail",
                "Mail::a: Option<String> (text)",
                "Mail::b: Vec<(tuple)<Secret, u8>>",
                "Mail::c: str",
                "Mail::d: Box<unknown> (text)",
            ],
        ),
        (
            "config!(Mail { a: [String; 2], b: (u8, String), c: &String, d: other::Key });",
            &[
                "Mail",
                "Mail::a: (list)<String> (text)",
                "Mail::b: (tuple)<u8, String> (text)",
                "Mail::c: String (text)",
                "Mail::d: other::Key",
            ],
        ),
    ] {
        let mut expected = [expected, &secret].concat();
        expected.sort_unstable();
        assert_eq!(versions(&format!("{config} {calls}")), expected, "{calls}");
    }
    let nested = "macro_rules! settings { ($( $group:ident { $( $(#[$at:meta])* $name:ident: $ty:ident, $default:expr; )* } )*) => {
            pub struct Settings { $($( $name: Option<$ty>, )*)* one: u8 }
            pub enum Group { $( $group { $( $name: $ty ),* } ),* } } }";
    let code = format!(
        "{nested} settings! {{ Mail {{ host: String, |c| c.a | 1; port: u16, 1; }} Web {{ /// Text\n url: Url, |a, b| a; }} }}"
    );
    assert_eq!(
        versions(&code),
        [
            "Group",
            "Group::Mail",
            "Group::Mail::host: String (text)",
            "Group::Mail::port: u16",
            "Group::Web",
            "Group::Web::url: Url",
            "Settings",
            "Settings::host: Option<String> (text)",
            "Settings::one: u8",
            "Settings::port: Option<u16>",
            "Settings::url: Option<Url>",
        ]
    );
}

/// `make! { struct User { .. } }` has all of the type in it. What the macro adds belongs to it too.
#[test]
fn a_type_in_a_call_counts_once() {
    let table = "macro_rules! table { ($( $(#[$at:meta])* pub struct $name:ident { $( $field:ident: $ty:ty ),* } )*) => {
            $( #[derive(Debug)] #[repr(C)] $(#[$at])* pub struct $name { $( $field: $ty ),* }
               impl $name { pub fn load() -> Self { todo!() } } )* } }";
    let find = |cx: &ProjectCx| {
        let mut found = Vec::new();
        for ty in cx.types() {
            let names = ty.full_names().join(" ");
            let derives = ["Clone", "Debug", "Default"].into_iter();
            let derives: Vec<&str> = derives.filter(|one| ty.derives(one)).collect();
            let has_layout = ty.has_attribute("repr");
            found.push(format!("{names} {} {has_layout}", derives.join("+")));
        }
        let fields = cx.find(|code| matches!(code.kind(), Kind::Field { .. }));
        found.extend(fields.iter().map(|field| {
            let ty = field.type_of().map_or("?".to_owned(), |ty| ty.name);
            format!("{} {ty}", field.name())
        }));
        found
    };
    let code = format!(
        "{table} table! {{ #[derive(Clone)] pub struct User {{ name: String }} pub struct Key {{ id: u8 }} }}
        fn f(user: User) {{ user.name; User::load().name; }}"
    );
    assert_eq!(
        answers(&code, find),
        [
            "my_app::User Clone+Debug true",
            "my_app::Key Debug true",
            "name String",
            "name String",
        ]
    );
}

/// The methods belong to the type around the call.
#[test]
fn a_method_from_a_macro_has_a_type() {
    let setters = "macro_rules! setters {
            ($name:ident, $ty:ty, $($rest:tt)+) => { setters!($name, $ty); setters!($($rest)+); };
            ($name:ident, $ty:ty) => { pub fn $name(mut self, $name: $ty) -> Self { self.$name = $name; self } }; }
        pub struct Server { host: String, port: u16 } pub struct Client { url: String }";
    let find = |cx: &ProjectCx| {
        let own = |code: Code| code.self_type().map_or("none", Code::name).to_owned();
        let method = cx.functions().into_iter().find(|one| one.name() == "$name");
        let mut found = vec![own(method.unwrap())];
        for version in method.unwrap().macro_versions() {
            let ty = version.call().map_or(String::new(), own);
            found.push(format!("{} {ty}", version.name()));
        }
        for call in cx.find(|code| matches!(code.kind(), Kind::MethodCall { .. })) {
            let ty = call.type_of().map_or("?".to_owned(), |ty| ty.name);
            let count = call.sure_targets().len();
            found.push(format!("{} {count} {ty}", call.name()));
        }
        found
    };
    let make = "fn make(server: Server) { server.port(80).host(String::new()); }";
    let code = format!("{setters} impl Server {{ setters!(host, String, port, u16); }} {make}");
    assert_eq!(
        answers(&code, find),
        [
            "Server",
            "host Server",
            "port Server",
            "host 1 my_app::Server",
            "port 1 my_app::Server",
        ]
    );
    let two = "impl Server { setters!(port, u16); } impl Client { setters!(url, String); }";
    let answer = answers(
        &format!("{setters} {two} fn f(a: Client) {{ a.url(b); }}"),
        find,
    );
    assert_eq!(
        answer,
        ["none", "port Server", "url Client", "url 1 my_app::Client"]
    );
}
