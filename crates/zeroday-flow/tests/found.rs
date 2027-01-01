//! Code that a rule found by itself, with `any_of` and `value_of`.

mod support;

use zeroday_ast::{Kind, Place, Project, Tree};
use zeroday_flow::{Options, Outcome, Taint, any_of, call, find_routes};

/// Looks for some code, and gives it to a rule.
fn look(
    code: &str,
    is_wanted: impl Fn(&Tree, &Kind) -> bool,
    rule: impl Fn(Vec<Place>) -> Taint,
) -> Outcome {
    let tree = zeroday_rust::read(code.to_owned());
    let project = Project::new(
        vec![("src/lib.rs".to_owned(), tree)],
        Vec::new(),
        zeroday_libraries::known(),
    );
    let mut places = Vec::new();
    for (file, code) in project.files() {
        let nodes = code.tree.nodes();
        let wanted = nodes.filter(|&node| is_wanted(&code.tree, code.tree.kind(node)));
        places.extend(wanted.map(|node| Place { file, node }));
    }
    find_routes(&project, &rule(places), Options::default())
}

#[test]
fn a_closure_can_be_the_data() {
    let count = |code: &str| {
        let code = format!(
            "use tokio::task::spawn_blocking;
             async fn pool<T>(work: impl FnOnce() -> T) -> T {{ spawn_blocking(work).await.unwrap() }}
             async fn f() {{ {code} }}"
        );
        let is_closure = |_: &Tree, code: &Kind| matches!(code, Kind::Closure { .. });
        let rule = |closures| {
            Taint::new()
                .source(any_of(closures))
                .sink(call("tokio::task::spawn_blocking"))
        };
        let outcome = look(&code, is_closure, rule);
        assert!(outcome.unused.is_empty(), "{:?}", outcome.unused);
        outcome.routes.len()
    };
    for (code, expected) in [
        ("spawn_blocking(|| read(2)).await;", 1),
        ("spawn_blocking(move || read(2)).await;", 1),
        ("let work = move || read(1); spawn_blocking(work).await;", 1),
        ("pool(|| read(3)).await;", 1),
        ("let work = || read(3); pool(work).await;", 1),
        (
            "let work = || read(3); work(); spawn_blocking(other).await;",
            0,
        ),
        // What it gives back is not the closure.
        (
            "let text = items.iter().map(|x| x.id).sum(); spawn_blocking(text).await;",
            0,
        ),
    ] {
        assert_eq!(count(code), expected, "{code}");
    }
}

/// `any_of` with the fields that have an `email` in their name works like `field` for each.
#[test]
fn a_field_can_be_the_data() {
    let types = "mod own { pub struct User { pub id: u64, pub email: String, pub name: Name }
        pub struct Name(pub String); pub enum Event { Login { email: String }, Other } }
        use own::*;";
    let is_wanted = |tree: &Tree, code: &Kind| match code {
        Kind::FieldDef { name, .. } => name.is_none_or(|name| tree.text(name) == "email"),
        _ => false,
    };
    for (code, expected) in [
        ("fn f(u: &User) { send(&u.email); }", 1),
        (
            "fn f(u: &User) { let mail = u.email.clone(); send(&mail); }",
            1,
        ),
        ("fn f(u: &User) { send(&u.name.0); }", 1),
        ("fn f(u: &User) { send(u.id); }", 0),
        ("fn f(u: &Other) { send(&u.email); }", 0),
        (
            "fn f(e: Event) { if let Event::Login { email } = e { send(&email); } }",
            1,
        ),
    ] {
        let rule = |fields| Taint::new().source(any_of(fields)).sink(call("send"));
        let outcome = look(&format!("{types} {code}"), is_wanted, rule);
        assert_eq!(outcome.routes.len(), expected, "{code}");
    }
    // As a sink, it is what somebody writes there.
    for (code, expected) in [
        ("fn f(u: &mut User) { u.email = read(); }", 1),
        (
            "fn f() { let u = User { id: 1, email: read(), name: x() }; }",
            1,
        ),
        ("fn f(u: &mut User) { u.id = read(); }", 0),
    ] {
        let rule = |fields| Taint::new().source(call("read")).sink(any_of(fields));
        let outcome = look(&format!("{types} {code}"), is_wanted, rule);
        assert_eq!(outcome.routes.len(), expected, "{code}");
    }
}

#[test]
fn a_constant_can_be_the_data() {
    for (code, expected) in [
        ("static CACHE: Cache = new(); fn f() { send(&CACHE); }", 1),
        (
            "const KEY: &str = \"abc\"; fn f() { let k = KEY; send(k); }",
            1,
        ),
        (
            "mod a { pub const KEY: &str = \"abc\"; } use a::KEY as K; fn f() { send(K); }",
            1,
        ),
        (
            "const KEY: &str = \"abc\"; fn f(KEY2: &str) { send(KEY2); }",
            0,
        ),
        ("const KEY: &str = \"abc\"; fn f() { send(b::KEY); }", 0),
    ] {
        let is_wanted = |_: &Tree, code: &Kind| matches!(code, Kind::Global { .. });
        let rule = |constants| Taint::new().source(any_of(constants)).sink(call("send"));
        let outcome = look(code, is_wanted, rule);
        assert_eq!(outcome.routes.len(), expected, "{code}");
    }
}

/// Most calls are about what goes in. One that gets nothing can only be about what it gives.
#[test]
fn a_call_that_gets_nothing_is_a_value() {
    for (code, expected) in [
        ("let key = read(); key.unwrap() == b", true),
        ("let key = Some(1); read(); key.unwrap() == b", false),
        ("store.set(read()) == b", true),
        ("let store = read(); 1 == store.set(1)", false),
    ] {
        let code = format!("fn f(b: &str, store: Store) {{ {code}; }}");
        let is_wanted = |_: &Tree, code: &Kind| matches!(code, Kind::MethodCall { .. });
        let rule = |calls| Taint::new().source(call("read")).sink(any_of(calls));
        let outcome = look(&code, is_wanted, rule);
        assert_eq!(!outcome.routes.is_empty(), expected, "{code}");
    }
}

/// A rule that asks for the `x` in `x.send()` gets it, with or without arguments.
#[test]
fn the_receiver_of_a_call_that_gets_nothing() {
    for (code, expected) in [
        ("let x = read(); x.set(1)", 1),
        ("let x = read(); x.set()", 1),
        ("read().set()", 1),
        ("let x = read(); x.set().unwrap()", 1),
        ("let x = read(); x.set(); x.set(1)", 2),
        ("let x = read(); store.set()", 0),
        ("store.set(read())", 0),
        // What comes out is something else.
        ("let x = store.set(); read()", 0),
    ] {
        let code = format!("fn f(store: Store) {{ {code}; }}");
        let is_wanted = |tree: &Tree, code: &Kind| match code {
            Kind::MethodCall { method, .. } => tree.text(*method) == "set",
            _ => false,
        };
        let rule = |calls| {
            let taint = Taint::new().source(call("read"));
            taint.sink(any_of(calls).receiver()).every_source()
        };
        let outcome = look(&code, is_wanted, rule);
        assert_eq!(outcome.routes.len(), expected, "{code}");
    }
}
