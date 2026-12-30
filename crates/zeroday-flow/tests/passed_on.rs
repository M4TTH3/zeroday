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

/// The other arguments of the call do not get to it.
#[test]
fn a_closure_only_gets_what_the_function_gives_to_it() {
    let helpers = "fn with(db: Db, x: String, f: impl Fn(Db, String)) { f(db, x) }
        fn inside(db: Db, x: String, f: impl Fn(Db, String)) { with(db, x, f) }
        fn by_name(db: Db, x: P, f: impl Fn(String)) { f(x.name) }
        fn pair(db: Db, x: String, f: impl Fn((Db, String))) { f((db, x)) }
        fn one(x: String, y: String, f: impl Fn(String)) { f(y); go(x) }
        fn both(x: String, y: String, f: impl Fn(String)) { f(y); one(y, x, f) }
        fn clean(x: String, f: impl Fn(u64)) { f(x.len()) }
        fn list(x: String, y: Vec<String>, f: impl Fn(String)) { y.into_iter().for_each(f) }
        fn each_of(y: Vec<String>, f: impl Fn(String)) -> Iter { y.into_iter().other(f) }
        fn later(x: String, f: impl Fn(String)) { QUEUE.send(Job { f, x }); }
        fn keep(x: String, f: impl Fn(String)) -> Job { Job { f, x } }
        fn known(x: String, f: impl Fn(Db, String)) { let db = pool(); f(db, x) }
        struct P { name: String, sort: String }
        fn run(d: Db, n: String) { sqlx::query(n); } fn first(d: Db, n: String) { sqlx::query(d); }";
    for (code, count) in [
        ("with(db, x, |d, n| { sqlx::query(n); })", 1),
        ("with(db, x, |d, n| { sqlx::query(d); })", 0),
        ("with(db, x, run)", 1),
        ("with(db, x, first)", 0),
        ("inside(db, x, |d, n| { sqlx::query(n); })", 1),
        ("inside(db, x, |d, n| { sqlx::query(d); })", 0),
        ("inside(db, x, run)", 1),
        ("inside(db, x, first)", 0),
        (
            "by_name(db, P { name: x, sort: a }, |n| { sqlx::query(n); })",
            1,
        ),
        (
            "by_name(db, P { name: a, sort: x }, |n| { sqlx::query(n); })",
            0,
        ),
        ("pair(db, x, |(d, n)| { sqlx::query(n); })", 1),
        ("one(a, x, |n| { sqlx::query(n); })", 1),
        ("one(x, a, |n| { sqlx::query(n); })", 0),
        ("both(x, a, |n| { sqlx::query(n); })", 1),
        ("clean(x, |n| { sqlx::query(n); })", 0),
        ("list(a, x, |n| { sqlx::query(n); })", 1),
        ("list(x, a, |n| { sqlx::query(n); })", 0),
        ("each_of(x, |n| { sqlx::query(n); })", 1),
        ("known(x, |d, n| { sqlx::query(n); })", 1),
        ("known(x, |d, n| { sqlx::query(d); })", 0),
        // It is there with the data, and nobody sees who runs it.
        ("later(x, |n| { sqlx::query(n); })", 1),
        ("keep(x, |n| { sqlx::query(n); })", 1),
        // This one is not ours.
        ("other(db, x, |d, n| { sqlx::query(d); })", 1),
    ] {
        let code = format!("{helpers} fn start(db: Db, a: String) {{ let x = read(); {code}; }}");
        assert_eq!(routes(&code).routes.len(), count, "{code}");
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

/// The value itself only goes to the closure.
#[test]
fn map_or_gives_one_or_the_other() {
    let count = |code: &str| {
        let kind = "fn kind(x: S) -> &'static str { if x == 1 { \"a\" } else { \"b\" } }";
        let code = format!(
            "enum K {{ Both, One(S) }} struct Run(S); enum O {{ None(S) }} {kind}
             fn a(&self, g: G, x: Option<S>) {{ let x = read(); sqlx::query({code}); }}"
        );
        routes(&code).routes.len()
    };
    for code in [
        "x.map_or(\"b\", kind)",
        "x.map_or(\"b\", |x| kind(x))",
        "x.map_or(K::Both, |x| kind(x))",
        "x.map_or(None, |x| kind(x))",
        "x.map_or(1, |x| x.len())",
        "{ let k = K::Both; x.map_or(k, |x| kind(x)) }",
        "{ let f = |x| kind(x); x.map_or(\"b\", f) }",
        "x.map_or(\"b\", if c { |x| kind(x) } else { kind })",
        "x.map_or_else(|| \"a\", |x| kind(x))",
    ] {
        assert_eq!(count(code), 0, "{code}");
    }
    for code in [
        "x.map_or(\"b\", |x| x)",
        "x.map_or(\"b\", other)",
        "x.map_or(K::Both, K::One)",
        "y.map_or(x, kind)",
        "y.map_or(x, |y| kind(y))",
        // The function can also be something else.
        "x.map_or(\"b\", if c { |x| \"a\" } else { make() })",
        "x.map_or(\"b\", match c { 1 => |x| \"a\", _ => self.g })",
        "{ let f = if c { Box::new(|x| \"a\") } else { make() }; x.map_or(\"b\", f) }",
        "{ let f = if c { kind } else { self.g }; x.map_or(\"b\", f) }",
        "{ let mut f = |x| \"a\"; if c { f = g; } x.map_or(\"b\", f) }",
        "{ let mut f = g; if c { f = |x| \"a\"; } x.map_or(\"b\", f) }",
        "x.map(if c { |x| \"a\" } else { self.g })",
        "x.map_or_else(|| \"a\", self.g)",
        // These are functions too.
        "x.map_or_else(|| \"a\", other::Kind::None)",
        "x.map_or_else(|| \"a\", K::One)",
        "{ use O::*; x.map_or_else(|| \"a\", None) }",
        "{ #[cfg(a)] use K::Both as One; #[cfg(b)] use Run as One; x.map_or_else(|| \"a\", One) }",
        "{ enum K { #[cfg(a)] One, #[cfg(b)] One(S) } x.map_or_else(|| \"a\", K::One) }",
        "{ use std::convert::identity as None; x.map_or_else(|| \"a\", None) }",
        // No `Option` has a `map_or` like this.
        "cfg.map_or(1, x, |k| \"a\")",
    ] {
        assert_eq!(count(code), 1, "{code}");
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

/// What `f(..)` gives back is not `f`, so nobody can call it with something else.
#[test]
fn the_answer_of_a_function_is_not_the_function() {
    let run =
        "fn run() { go(|name| sqlx::query(name)); go(save); } fn save(x: &str) { sqlx::query(x) }";
    for (code, count) in [
        // Only the clean name gets to `f`.
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(|name| f(&clean(name))); }",
            0,
        ),
        (
            "fn go<F: Fn(&str) -> bool>(f: F) { read_all(|name| f(&clean(name))); }",
            0,
        ),
        (
            "fn go<F>(f: &mut F) where F: FnMut(&str) -> bool { read_all(|name| f(&clean(name))); }",
            0,
        ),
        (
            "fn go(f: Box<dyn Fn(&str) -> bool>) { read_all(|name| { let ok = f(&clean(name)); ok }); }",
            0,
        ),
        (
            "fn go(f: fn(&str) -> bool) { read_all(|name| { f(&clean(name)) }); }",
            0,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(|name| f(name)); }",
            2,
        ),
        // This hands `f` itself on.
        ("fn go(f: impl Fn(&str) -> bool) { read_all(f); }", 2),
        ("fn go(f: impl Fn(&str) -> bool) { read_all(&f); }", 2),
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(Box::new(f)); }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { let g = f.clone(); read_all(g); }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(other::wrap(f)); }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { let g = other::Layer::new(f).named(1); read_all(g); }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(own(f)); } fn own<F: Fn(&str)>(f: F) -> F { f }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { if a() { f(1); } read_all(f); }",
            2,
        ),
        (
            "fn go(f: impl Fn(&str) -> bool) { read_all(if a() { f(1) } else { f }); }",
            2,
        ),
        // This one gives another function.
        (
            "fn go(f: impl Fn(u8) -> Box<dyn Fn(&str)>) { read_all(f(1)); }",
            2,
        ),
        ("fn go(f: Handler) { read_all(f(1)); }", 2),
        (
            "type Run = Box<dyn Fn(&str)>; fn go(f: impl Fn(u8) -> Run) { read_all(f(1)); }",
            2,
        ),
        (
            "type Run = Result<u8>; fn go(f: impl Fn(u8) -> Run) { read_all(f(1)); }",
            0,
        ),
        (
            "fn go<R: Fn(&str)>(f: impl Fn(u8) -> R) { read_all(f(1)); }",
            2,
        ),
        (
            "fn go<R: Fn(&str), F: Fn(u8) -> R>(f: F) { read_all(f(1)); }",
            2,
        ),
        ("fn go<F: Handler>(f: F) { read_all(f(1)); }", 2),
    ] {
        let rest =
            "fn read_all(f: impl Fn(&str)) { f(&read()) } fn clean(x: &str) -> &str { \"a\" }";
        assert_eq!(
            routes(&format!("{code} {run} {rest}")).routes.len(),
            count,
            "{code}"
        );
    }
}

/// Only the inputs of `|a, b| ..` get something from the function that runs it.
#[test]
fn who_runs_a_closure_does_not_give_it_the_rest() {
    let with = |body: &str| {
        format!(
            "struct Api {{ url: String }}
            fn run(run: impl Fn(String), url: String) {{ run(url); }}
            fn each(done: impl Fn(), name: String) {{ done(); }}
            fn f(Query(p): Query<P>, api: Arc<Api>) {{ {body} }}"
        )
    };
    none_are_found(&[
        &with("run(|url| { sqlx::query(&url); }, api.url.clone());"),
        &with("each(|| { sqlx::query(&api.url); }, p.name);"),
    ]);
    all_are_found(&[
        &with("run(|url| { sqlx::query(&url); }, p.name);"),
        &with("let name = p.name; each(|| { sqlx::query(&name); }, api.url.clone());"),
    ]);
}

/// After `handlers.add(run)`, `run` gets what is in there, but not what the others give back.
#[test]
fn a_stored_function_does_not_get_the_others() {
    let types = "type Run = Box<dyn Fn(&str) -> String>;
        struct Handlers { all: HashMap<String, Run> }
        impl Handlers { fn add(&mut self, name: &str, run: Run) { self.all.insert(name.to_owned(), run); } }
        struct Hooks { runs: Vec<Run>, name: String }
        impl Hooks { fn hook(&mut self, run: Run) { self.runs.push(run); } }
        struct Other { all: Vec<String> }";
    for (code, count) in [
        (
            "fn a(h: &mut Handlers) { h.add(\"a\", Box::new(|_| read())); h.add(\"b\", Box::new(|s| { sqlx::query(s); x() })); }",
            0,
        ),
        // In two functions, and as a name.
        (
            "fn a(h: &mut Handlers) { b(h); c(h); }
            fn b(h: &mut Handlers) { h.add(\"a\", Box::new(|_| read())); }
            fn c(h: &mut Handlers) { h.add(\"b\", Box::new(|s| { sqlx::query(s); x() })); }",
            0,
        ),
        (
            "fn a(h: &mut Handlers) { h.add(\"a\", Box::new(|_| read())); h.add(\"b\", Box::new(run)); }
            fn run(s: &str) -> String { sqlx::query(s); x() }",
            0,
        ),
        // What the first one gives back is in `runs`, but the name is not.
        (
            "fn a(h: &mut Hooks) { h.hook(Box::new(|_| read())); h.hook(Box::new(|s| { sqlx::query(s); x() })); }",
            0,
        ),
        (
            "fn a(h: &mut Hooks) { h.name = read(); h.hook(Box::new(|s| { sqlx::query(s); x() })); }",
            1,
        ),
        (
            "fn a(h: &mut Hooks) { b(h); c(h); }
            fn b(h: &mut Hooks) { h.name = read(); }
            fn c(h: &mut Hooks) { h.hook(Box::new(|s| { sqlx::query(s); x() })); }",
            1,
        ),
        // A macro made this method, so nobody knows what it does.
        (
            "fn a(h: &mut Handlers) { h.add(\"a\", Box::new(|_| read())); h.on(\"b\", |s| { sqlx::query(s); x() }); }",
            1,
        ),
        // Here somebody calls them.
        (
            "impl Handlers { fn call(&self, name: &str) -> String { let run = &self.all[name]; run(name) } }
            fn a(h: &mut Handlers) { h.add(\"a\", Box::new(|_| read())); sqlx::query(&h.call(\"a\")); }",
            1,
        ),
        // The name of the handler itself.
        (
            "fn a(h: &mut Handlers) { h.add(&read(), Box::new(|s| { sqlx::query(s); x() })); }",
            1,
        ),
        // It is stored, and also gets what another one gives back.
        (
            "struct Cell { load: Run, seen: Vec<Run> }
            impl Cell { fn then(&mut self, run: Run) { run(&(self.load)(\"a\")); self.seen.push(run); } }
            fn a(c: &mut Cell) { c.load = Box::new(|_| read()); c.then(Box::new(|s| { sqlx::query(s); x() })); }",
            1,
        ),
        // This one is not a method of the project, and gives the names.
        (
            "struct Named(HashMap<String, Run>);
            fn a(h: &mut Named) { h.0.insert(read(), Box::new(|_| x())); h.retain(|s, _| sqlx::query(s).is_ok()); }",
            1,
        ),
    ] {
        assert_eq!(routes(&format!("{types} {code}")).routes.len(), count, "{code}");
    }
}
