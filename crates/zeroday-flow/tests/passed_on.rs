//! Functions that get other functions and closures, and call them with data of
//! their own.

mod support;

use support::{all_are_found, look, none_are_found, sql};
use zeroday_flow::{Outcome, call};

/// Follows what `read()` gives, and nothing else.
fn routes(code: &str) -> Outcome {
    let reads = zeroday_flow::Taint::new()
        .source(call("crate::read"))
        .sink(call("sqlx::query").arg(0))
        .sink(call("std::fs::remove_file").arg(0));
    look(&reads, &format!("{code} fn read() -> String {{ x() }}"))
}

const EACH: &str = "fn each(f: impl Fn(u8, String)) { f(1, read()); }";

#[test]
fn a_closure_gets_what_the_function_reads() {
    for (code, count) in [
        ("fn a() { each(|n, name| sqlx::query(&name)); }", 1),
        (
            "fn a() { let run = |n, name| sqlx::query(&name); each(run); }",
            1,
        ),
        (
            "fn a() { each(|n, (name, _)| { let q = name + \"a\"; sqlx::query(&q) }); }",
            1,
        ),
        (
            "fn a() { each(|n, name| other(|| sqlx::query(&name))); }",
            1,
        ),
        (
            "fn a() { let mut l = vec![]; each(|n, name| l.push(name)); sqlx::query(&l[0]); }",
            1,
        ),
        (
            "fn a() { S.each(|name| sqlx::query(name)); } impl S { fn each(&self, f: F) { f(read()); } }",
            1,
        ),
        // Only the second input is the data.
        ("fn a() { each(|n, name| sqlx::query(n)); }", 0),
        ("fn a() { each(|n, _| sqlx::query(\"a\")); }", 0),
        (
            "fn a() { each(|n, name| { let name = \"a\"; sqlx::query(name) }); }",
            0,
        ),
        // This one is called with something else.
        (
            "fn a() { two(|a| sqlx::query(a), |b| go(b)); } fn two(f: F, g: G) { f(1); g(read()); }",
            0,
        ),
        (
            "fn a() { two(|a| go(a), |b| sqlx::query(b)); } fn two(f: F, g: G) { f(1); g(read()); }",
            1,
        ),
    ] {
        assert_eq!(
            routes(&format!("{EACH} {code}")).routes.len(),
            count,
            "{code}"
        );
    }
}

#[test]
fn a_named_function_gets_it_too() {
    for (code, count) in [
        (
            "fn a() { each(run); } fn run(n: u8, name: String) { sqlx::query(&name); }",
            1,
        ),
        (
            "fn a() { let f = run; each(f); } fn run(n: u8, name: String) { sqlx::query(&name); }",
            1,
        ),
        (
            "fn a() { S.each(run); } impl S { fn each(&self, f: F) { f(read()); } } fn run(n: String) { sqlx::query(&n); }",
            1,
        ),
        (
            "fn a() { one(std::fs::remove_file); } fn one(f: F) { f(read()); }",
            1,
        ),
        (
            "fn a() { each(run); } fn run(n: String, name: String) { sqlx::query(&n); }",
            0,
        ),
        (
            "fn a() { two(run, go); } fn two(f: F, g: G) { f(1); g(read()); } fn run(n: N) { sqlx::query(&n); } fn go(n: N) {}",
            0,
        ),
    ] {
        assert_eq!(
            routes(&format!("{EACH} {code}")).routes.len(),
            count,
            "{code}"
        );
    }
}

#[test]
fn wrappers_pass_it_on() {
    let run = "fn a() { outer(|n, name| sqlx::query(&name)); }";
    for code in [
        "fn outer(f: impl Fn(u8, String)) { each(f); }",
        "fn outer(mut f: impl Fn(u8, String)) { each(&mut f); }",
        "fn outer(f: impl Fn(u8, String)) { each(|n, name| f(n, name)); }",
        "fn outer(f: impl Fn(u8, String)) { inner(f); } fn inner(g: impl Fn(u8, String)) { each(g); }",
        "fn outer(f: Box<dyn Fn(u8, String)>) { let g = f; g(1, read()); }",
        "fn outer(f: F) { if x() { outer(f); } else { each(f); } }",
    ] {
        let found = routes(&format!("{EACH} {run} {code}"));
        assert_eq!(found.routes.len(), 1, "{code}");
        assert_eq!(found.skipped, [], "{code}");
    }
}

/// Another function, or one of a library, can do the last step.
#[test]
fn the_function_can_go_somewhere_else_with_the_data() {
    let run = "fn a() { outer(|name| { sqlx::query(&name); }); }
        fn with(x: String, g: impl Fn(String)) { g(x); }";
    for (code, count) in [
        ("fn outer(f: impl Fn(String)) { with(read(), f); }", 1),
        ("fn outer<F: Fn(String)>(f: F) { with(read(), &f); }", 1),
        (
            "fn outer<F>(f: F) where F: Fn(String) { read().into_iter().for_each(f); }",
            1,
        ),
        (
            "fn outer(f: Box<dyn Fn(String)>) { Some(read()).map(f); }",
            1,
        ),
        (
            "fn outer(f: fn(String)) { inner(f); } fn inner(f: fn(String)) { with(read(), f); }",
            1,
        ),
        (
            "fn outer(f: impl Fn(String)) { with(\"a\", f); go(read()); }",
            0,
        ),
        ("fn outer(f: impl Fn(String)) { go(f); go(read()); }", 0),
    ] {
        assert_eq!(
            routes(&format!("{run} {code}")).routes.len(),
            count,
            "{code}"
        );
    }
    let named = "fn a() { outer(run); } fn run(n: u8, name: String) { sqlx::query(&name); }
        fn outer(f: impl Fn(u8, String)) { read().into_iter().enumerate().for_each(f); }";
    assert_eq!(routes(named).routes.len(), 1);
}

/// It takes several rounds until each of them knows what the last one does.
#[test]
fn functions_can_call_each_other_in_a_circle() {
    let circle = "fn a(f: impl Fn(String)) { b(f); } fn b(f: impl Fn(String)) { c(f); }
        fn c(f: impl Fn(String)) { f(read()); if done() { a(f); } }";
    for start in ["a", "b", "c"] {
        let code = format!("{circle} fn go() {{ {start}(|name| {{ sqlx::query(&name); }}); }}");
        assert_eq!(routes(&code).routes.len(), 1, "{start}");
    }
}

#[test]
fn functions_can_be_in_something_else() {
    let run = "fn run(n: u8, name: String) { sqlx::query(&name); } fn go(n: u8, name: String) {}";
    for (code, count) in [
        ("each(Box::new(|n, name| sqlx::query(&name)));", 1),
        ("each(Some(|n, name| sqlx::query(&name)));", 1),
        ("each({ let k = 1; move |n, name| sqlx::query(&name) });", 1),
        ("each(Box::new(run));", 1),
        ("each(&run);", 1),
        ("each(run as fn(u8, String));", 1),
        ("let f = Box::new(run); each(f);", 1),
        ("let f = if c { run } else { go }; each(f);", 1),
        ("let f = match c { 1 => go, _ => run }; each(&f);", 1),
        (
            "let f = if c { |n, name| go(n, name) } else { |n, name| run(n, name) }; each(f);",
            1,
        ),
        ("let f = if c { go } else { go }; each(f);", 0),
        ("each(Box::new(|n, name| sqlx::query(n)));", 0),
    ] {
        let code = format!("{EACH} {run} fn a(c: u8) {{ {code} }}");
        assert_eq!(routes(&code).routes.len(), count, "{code}");
    }
}

#[test]
fn a_closure_gets_what_another_one_gives() {
    let pipe = "fn pipe(r: impl Fn() -> String, w: impl Fn(String)) { w(r()) }";
    for (code, count) in [
        ("pipe(|| read(), |name| { sqlx::query(&name); });", 1),
        ("other(|name| { sqlx::query(&name); }, || read());", 1),
        ("pipe(|| go(), |name| { sqlx::query(&name); });", 0),
        // We know that this one only gives one or the other.
        (
            "x.map_or_else(|| read(), |name| { sqlx::query(&name); });",
            0,
        ),
    ] {
        let code = format!("{pipe} fn a() {{ {code} }}");
        assert_eq!(routes(&code).routes.len(), count, "{code}");
    }
}

/// The caller gives the data, so this is not new.
#[test]
fn data_of_the_caller_is_found_once() {
    all_are_found(&[
        "fn each(l: L, g: impl Fn(S)) { g(l.next()); } f { each(p.list, |x| sqlx::query(x)); }",
        "fn each(l: L, g: impl Fn(S)) { g(l.next()); } f { each(p.list, run); } fn run(x: S) { sqlx::query(x); }",
    ]);
    none_are_found(&[
        "fn each(l: L, g: impl Fn(S)) { g(l.next()); } f { each(LIST, |x| sqlx::query(x)); }",
    ]);
    assert_eq!(look(&sql(), EACH).routes.len(), 0);
}

#[test]
fn the_route_starts_where_the_data_does() {
    let code = "fn a() {
        each(|name| {
            sqlx::query(name)
        });
    }
    fn each(f: impl Fn(&str)) {
        let name = read();
        f(&name);
    }";
    let tree = zeroday_rust::read(code.to_owned());
    let found = routes(code);
    let stops = found.routes[0].stops.iter();
    let lines = stops.map(|stop| tree.line(tree.node(stop.place.node).span.start));
    // What happens in `each`, its call, and then the closure.
    assert_eq!(lines.collect::<Vec<_>>(), [7, 8, 2, 3]);
}

/// Also if the middle is left out.
#[test]
fn a_long_route_shows_where_it_starts() {
    for count in [0, 100] {
        let more = |number| format!("let x = go(x, {number});\n");
        let more: String = (0..count).map(more).collect();
        let code = format!(
            "fn a() {{ let x = outer();\n {more} sqlx::query(x); }}
            fn outer() -> String {{ inner() }}
            fn inner() -> String {{
                read()
            }}"
        );
        let tree = zeroday_rust::read(code.clone());
        let found = routes(&code);
        let stops = &found.routes[0].stops;
        let first = tree.node(stops[0].place.node).span;
        assert_eq!(tree.text(first), "read()", "{count}");
        assert_eq!(stops.iter().any(|stop| stop.is_after_gap), count > 0);
    }
}
