//! Checks that nothing is said about a value if there can be another one.

mod support;

use support::{all_are_found, none_are_found};
use zeroday_ast::Project;
use zeroday_flow::find_endpoints;

/// The addresses of `load` in a program with this code in `main`.
fn addresses(others: &str, body: &str) -> Vec<String> {
    let code = format!(
        "use axum::{{Router, routing::get}}; async fn load() {{}} {others}
         async fn main() {{ {body} axum::serve(listener, app).await; }}"
    );
    let file = ("src/main.rs".to_owned(), zeroday_rust::read(code));
    let project = Project::new(vec![file], Vec::new(), zeroday_libraries::known());
    let found = find_endpoints(&project).into_iter();
    found.map(|endpoint| endpoint.path).collect()
}

/// A wrong address is worse than none. A rule could think that it knows this one.
#[test]
fn an_address_with_two_values_is_not_known() {
    let base = "fn base(old: bool) -> &'static str { if old { return \"/old\"; } \"/new\" }";
    let only = "fn base() -> &'static str { \"/new\" }";
    let add = "fn path(base: &str) -> String { format!(\"{base}/x\") }";
    for (others, body, expected) in [
        (
            "",
            "let base = \"/a\"; let app = Router::new().route(base, get(load));",
            &["/a"][..],
        ),
        (
            "",
            "let mut base = \"/a\"; if old { base = \"/b\"; } let app = Router::new().route(base, get(load));",
            &["{?}"],
        ),
        (
            only,
            "let app = Router::new().route(base(), get(load));",
            &["/new"],
        ),
        (
            base,
            "let app = Router::new().route(base(old), get(load));",
            &["{?}"],
        ),
        (
            add,
            "let app = Router::new().route(&path(\"/a\"), get(load));",
            &["/a/x"],
        ),
        (
            add,
            "let app = Router::new().route(&path(\"/a\"), get(load)).route(&path(\"/b\"), get(load));",
            &["{?}/x", "{?}/x"],
        ),
    ] {
        assert_eq!(addresses(others, body), expected, "{others} {body}");
    }
}

/// What `*x` and `!x` are is up to the type.
#[test]
fn a_check_of_what_an_own_type_gives_is_none() {
    let shown = "struct Text { all: String, shown: String }
        impl Deref for Text { type Target = String; fn deref(&self) -> &String { &self.shown } }
        impl Not for Text { type Output = bool; fn not(self) -> bool { false } }";
    for check in [
        "if *x != \"a\" { return; }",
        "if &*x != \"a\" { return; }",
        "match &**x { \"a\" => {} _ => return }",
    ] {
        let code = format!("f {{ let x = make(p); {check} sqlx::query(&x); }}");
        none_are_found(&[&format!("fn make(p: P) -> String {{ p.name }} {code}")]);
        let own = "fn make(p: P) -> Text { Text { all: p.name, shown: String::new() } }";
        let code = code.replace("query(&x)", "query(&x.all)");
        all_are_found(&[&format!("{shown} {own} {code}")]);
    }
}

/// Only numbers and the like are left out.
#[test]
fn a_field_with_a_type_that_we_cannot_read_can_have_text() {
    for ty in [
        "String",
        "lib::Name",
        "(u8, String)",
        "[String; 2]",
        "Vec<String>",
        "Box<dyn Any>",
        "name!()",
    ] {
        let user = format!("struct New {{ id: u64, name: {ty} }}");
        let code = |sink: &str| {
            format!("{user} fn save(Json(new): Json<New>) {{ sqlx::query(&{sink}); }}")
        };
        all_are_found(&[&code("format!(\"{:?}\", new)"), &code("new.name")]);
        none_are_found(&[&code("new.id")]);
    }
}
