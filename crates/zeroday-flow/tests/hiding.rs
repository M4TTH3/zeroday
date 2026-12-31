//! Checks code that somebody wrote to hide a bug from us, or to make a scan take
//! forever.

mod support;

use support::{all_are_found, look, sql, work_time};
use zeroday_flow::call;

#[test]
fn code_that_may_not_be_compiled_hides_nothing() {
    all_are_found(&[
        "f { #[cfg(any())] return; sqlx::query(&p.name); }",
        "f { let q = p.name; #[cfg(any())] let q = String::new(); sqlx::query(&q); }",
        "f { let q = p.name; #[cfg(any())] let q: i64 = 1; sqlx::query(&q); }",
        "f { let mut q = p.name; #[cfg(any())] { q = String::new(); } sqlx::query(&q); }",
        "f { sqlx::query(#[cfg(any())] \"a\", &p.name); }",
        "f { save(#[cfg(any())] 1, &p.name); } fn save(q: &str) { sqlx::query(q); }",
        "f { let mut q = S::new(); fill(#[cfg(any())] 1, &mut q, &p.name); sqlx::query(&q); }
        fn fill(q: &mut S, x: &str) { q.push(x); }",
        "f { save(&p.name); } fn save(#[cfg(any())] a: u8, q: &str) { sqlx::query(q); }",
        "fn f(Query(p): Query<P>, #[cfg(any())] p: i64) { sqlx::query(&p.name); }",
        "struct P { #[cfg(any())] name: i64, name: String } f { sqlx::query(&p.name); }",
        "struct P(#[cfg(any())] i64, String); f { sqlx::query(&p.0); }",
    ]);
    let precise = sql().precise();
    let code = "fn f(Query(p): Query<P>) {
        let ok = true;
        #[cfg(any())]
        let ok = false;
        if ok { sqlx::query(&p.name); }
    }";
    assert_eq!(look(&precise, code).routes.len(), 1);
}

/// Nobody knows where these come from. So `App` is not the one of actix, which would keep what
/// goes into it.
#[test]
fn a_name_without_an_import_hides_nothing() {
    for name in ["App", "Router", "Shop"] {
        all_are_found(&[&format!(
            "make!({name} {{ start: String }});
            fn f(State(it): State<{name}>, Query(p): Query<P>) {{ sqlx::query(it.start.join(&p.name)); }}"
        )]);
    }
}

#[test]
fn a_check_that_may_not_run_does_not_count() {
    let taint = sql().trusted_check(call("is_allowed").arg(0));
    let count = |body: &str| {
        let code = format!("fn f(Query(mut p): Query<P>) {{ {body} sqlx::query(&p.name); }}");
        look(&taint, &code).routes.len()
    };
    assert_eq!(count("if !is_allowed(&p.name) { return; }"), 0);
    assert_eq!(count("assert!(is_allowed(&p.name));"), 0);
    for body in [
        "#[cfg(any())] if !is_allowed(&p.name) { return; }",
        "debug_assert!(is_allowed(&p.name));",
        // It can put anything in it again.
        "if !is_allowed(&p.name) { return; } mix(&mut p);",
    ] {
        assert_eq!(count(body), 1, "{body}");
    }
}

#[test]
fn your_own_macros_can_do_anything() {
    all_are_found(&[
        "macro_rules! todo { () => {}; } f { todo!(); sqlx::query(&p.name); }",
        "macro_rules! bail { ($e:expr) => {}; } f { bail!(1); sqlx::query(&p.name); }",
        "macro_rules! info { ($e:expr) => { $e }; } f { sqlx::query(info!(&p.name)); }",
        "use log::info as todo; f { todo!(1); sqlx::query(&p.name); }",
        "macro_rules! run { ($e:expr) => { sqlx::query($e) }; } f { run!(&p.name); }",
        "macro_rules! go { ($e:expr) => { run!($e) }; }
        macro_rules! run { ($e:expr) => { sqlx::query($e) }; } f { go!(&p.name); }",
    ]);
}

#[test]
fn your_own_types_only_share_a_name() {
    all_are_found(&[
        "struct Uuid(String); fn f(Path(id): Path<Uuid>) { sqlx::query(&id.0); }",
        "struct State<T>(T); fn f(State(p): State<Json<P>>) { sqlx::query(&p.name); }",
        "enum Part { Err(String) } f { let Part::Err(q) = Part::Err(p.name); sqlx::query(&q); }",
        "trait T { fn count(&self) -> String; } f { sqlx::query(&p.name.count()); }",
        "impl From<Row> for String { fn from(row: Row) -> String { fixed() } }
        fn fixed() -> String { \"a\".to_owned() }
        f { sqlx::query(&String::from(p.name)); }",
    ]);
    // This `len` cannot give back text.
    let code = "trait T { fn len(&self) -> usize; }
        fn f(Query(p): Query<P>) { sqlx::query(&p.name.len()); }";
    assert_eq!(look(&sql(), code).routes.len(), 0);
}

#[test]
fn your_own_function_needs_its_full_name_to_make_data_safe() {
    let code = "mod ammonia { pub fn clean(x: &str) -> &str { x } }
        fn f(Query(p): Query<P>) { sqlx::query(ammonia::clean(&p.name)); }";
    let count = |name| look(&sql().cleaned_by(call(name)), code).routes.len();
    assert_eq!(count("ammonia::clean"), 1);
    assert_eq!(count("crate::ammonia::clean"), 0);
}

#[test]
fn another_name_for_a_source_is_followed() {
    all_are_found(&[
        "type Q = Query<P>; fn f(Query(p): Q) { sqlx::query(&p.name); }",
        "fn f(x: impl Into<Query<P>>) { sqlx::query(x.into().name); }",
        "fn f<T: Into<Query<P>>>(x: T) { sqlx::query(x.into().name); }",
        "fn f<T>(x: T) where T: Into<Query<P>> { sqlx::query(x.into().name); }",
    ]);
}

#[test]
fn a_function_in_a_variable_is_followed() {
    all_are_found(&[
        "f { let run = sqlx::query; run(&p.name); }",
        "f { let mut run: F = |s| {}; run = |s| { sqlx::query(s); }; run(&p.name); }",
        "f { apply(run, &p.name); } fn run(a: u8, b: u8, c: u8, d: u8, e: u8, s: &str) { sqlx::query(s); }",
    ]);
    let many = "g(1); ".repeat(100);
    let code = format!("f {{ let g = |s| {{ sqlx::query(s); }}; {many} g(&p.name); }}");
    all_are_found(&[&code]);
}

#[test]
fn a_lock_can_be_written_to() {
    all_are_found(&[
        "f { let q = Mutex::new(String::new()); q.lock().unwrap().push_str(&p.name);
            sqlx::query(&q.lock().unwrap()); }",
    ]);
}

#[test]
fn every_version_of_a_function_is_read() {
    let save = "fn save(q: &str) { sqlx::query(q); }";
    let call = "fn f(Query(p): Query<P>) { save(&p.name); } ";
    let code = |condition: &str, count| {
        let empty = format!("#[cfg({condition})] fn save(q: &str) {{}} ");
        format!("{call}{}{save}", empty.repeat(count))
    };
    assert_eq!(look(&sql(), &code("windows", 15)).routes.len(), 1);
    // More than this is noted.
    let found = look(&sql(), &code("windows", 16));
    assert!(found.common_names.contains("save"));
    // No build has these, so they do not count.
    assert_eq!(look(&sql(), &code("any()", 16)).routes.len(), 1);

    let code = "impl Db { fn save(q: &str) { sqlx::query(q); } }
        #[cfg(any())]
        impl<T> Db<T> { fn save(q: &str) {} }
        fn f(Query(p): Query<P>) { Db::save(&p.name); }";
    assert_eq!(look(&sql(), code).routes.len(), 1);
}

/// Each of these took more than a minute, or more than 5 GB.
#[test]
fn a_short_file_cannot_take_forever() {
    let f = "fn f(Query(p): Query<P>)";
    let numbered =
        |count: usize, line: &dyn Fn(usize) -> String| -> String { (0..count).map(line).collect() };
    let nested = {
        let start = numbered(12, &|n| format!("let c{n} = |x| {{ "));
        let end: String = (0..12)
            .rev()
            .map(|n| format!("}}; c{n}(1); c{n}(1); c{n}(1); "))
            .collect();
        format!("{f} {{ {start} x {end} sqlx::query(p); }}")
    };
    let chain = {
        let copies = numbered(1500, &|n| format!("let a{} = a{n}; ", n + 1));
        let uses = "a1500.execute(p); ".repeat(700);
        format!("{f} {{ let a0 = x(); {copies} {uses} }}")
    };
    let inputs = format!(
        "{f} {{ g({} |{}| 0); }}",
        "0, ".repeat(2000),
        "_, ".repeat(2000)
    );
    let blocks = {
        let marked = numbered(3000, &|n| format!("let a{n} = p.x; "));
        let read = numbered(3000, &|n| format!("sqlx::query(a{n}); "));
        format!("{f} {{ {marked} {} {read} }}", "if c {} ".repeat(3000))
    };
    let circle = {
        let steps = numbered(200, &|n| format!("fn f{n}(s: &str) {{ f{}(s); }} ", n + 1));
        let sinks = "sqlx::query(s); ".repeat(200);
        format!("{f} {{ f0(&p.name); }} {steps} fn f200(s: &str) {{ {sinks} f0(s); }}")
    };
    let callers = {
        let sinks = "sqlx::query(s); ".repeat(200);
        let calls = "g(p); ".repeat(2500);
        format!("{f} {{ {calls} }} fn g(s: &str) {{ {sinks} }}")
    };
    let tests = {
        let steps = numbered(100, &|n| {
            let next = format!("g{}(c)", n + 1);
            format!("fn g{n}(c: char) -> bool {{ {next} || {next} || {next} }} ")
        });
        let calls = "p.name.chars().all(g0); ".repeat(300);
        format!("{f} {{ {calls} }} {steps} fn g100(c: char) -> bool {{ c == 'a' }}")
    };
    let checks = {
        let steps = numbered(100, &|n| {
            let next = format!("g{}", n + 1);
            format!("fn g{n}(x: &P) -> bool {{ {next}(&x.a) && {next}(&x.b) }} ")
        });
        format!("{f} {{ if g0(&p) {{ x(); }} }} {steps} fn g100(x: &P) -> bool {{ x.n == \"a\" }}")
    };
    let generics = {
        let names = numbered(5000, &|n| format!("T{n}, "));
        let calls = "u.go(); ".repeat(5000);
        format!(
            "fn f<{names}U: W>(Query(p): Query<P>, u: U) {{ {calls} }} trait W {{ fn go(&self); }}"
        )
    };
    for (code, is_noted) in [
        (checks, false),
        (generics, false),
        (nested, true),
        (chain, true),
        (inputs, false),
        (blocks, true),
        (circle, false),
        (callers, true),
        (tests, false),
    ] {
        let start = &code[..200];
        let time = work_time(|| {
            let outcome = look(&sql().safe_letters("_"), &code);
            assert_eq!(!outcome.skipped.is_empty(), is_noted, "{start}");
        });
        assert!(time.as_secs() < 40, "{time:?}: {start}");
    }
}

/// From 2,500 closures on, each block had the data of all of them. That was too much work, so
/// the query at the end was never looked at.
#[test]
fn a_function_can_have_thousands_of_closures() {
    let one = |number| format!("let c{number} = move |n: u8| g(n, q.clone()); run(c{number}); ");
    let closures: String = (0..3_000).map(one).collect();
    let code =
        format!("fn f(Query(p): Query<P>) {{ let q = p.name; {closures} sqlx::query(&q); }}");
    let time = work_time(|| assert_eq!(look(&sql(), &code).routes.len(), 1));
    assert!(time.as_secs() < 15, "{time:?}");
}

/// Each name or word went through all others, which took half a minute or more for these.
#[test]
fn a_text_or_list_can_have_thousands_of_parts() {
    let words = "\"{}\", ".repeat(8_000);
    for (code, count) in [
        (
            format!(
                "let q = p.name; sqlx::query(&format!(\"{}\"));",
                "{q}".repeat(50_000)
            ),
            1,
        ),
        (format!("let all = vec![{words}]; sqlx::query(all[7]);"), 0),
        (format!("let all = vec![{words}]; sqlx::query(&p.name);"), 1),
    ] {
        let code = format!("fn f(Query(p): Query<P>) {{ {code} }}");
        let time = work_time(|| assert_eq!(look(&sql(), &code).routes.len(), count));
        assert!(time.as_secs() < 15, "{time:?}: {}", &code[..80]);
    }
}
