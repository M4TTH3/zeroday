//! Checks that a rule can ask whether a number has a maximum.

mod support;

use support::{run, run_once};
use zeroday::check;
use zeroday::sdk::{
    Code, FileCx, Findings, Kind, Maximum, Plugin, ProjectCx, Taint, call, method, value_of,
    web_request_params,
};

/// A visitor can ask for all rows at once.
struct EndlessList;

impl Plugin for EndlessList {
    fn id(&self) -> &'static str {
        "endless-list"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut taint = Taint::new()
            .source(method("read"))
            .source(web_request_params())
            .sink(call("crate::load").arg(0));
        let limited = cx.limited_numbers();
        if !limited.is_empty() {
            taint = taint.cleaned_by(value_of(limited));
        }
        for way in cx.taint(taint) {
            out.report_route(&way, "somebody can ask for everything");
        }
    }
}

/// What all tests have next to their own code.
const LIMITS: &str = "
    pub const MAX: u64 = 100;
    pub const HUGE: u64 = u32::MAX as u64;
    pub const ALSO_HUGE: u64 = HUGE * 2;
    pub const HUGE_PARTS: usize = usize::MAX / size_of::<Row>();";
const LIB: &str = "
    mod limits;
    use limits::*;
    pub fn load(count: u64) {}";

#[track_caller]
fn finds(count: usize, code: &str) {
    let found = check(EndlessList)
        .file("src/limits.rs", LIMITS)
        .file("src/lib.rs", &format!("{LIB} {code}"))
        .run();
    assert_eq!(found.len(), count, "{code}");
}

/// Runs each piece of code after a number `n` was read.
#[track_caller]
fn each(count: usize, helpers: &str, bodies: &[&str]) {
    for body in bodies {
        let read = "let mut n: u64 = r.read()?; let mut other: u64 = r.read()?;";
        let code = format!(
            "{helpers} fn f(r: R, a: bool, data: &[u8]) -> Result<(), E> {{ {read} {body} Ok(()) }}"
        );
        finds(count, &code);
    }
}

#[test]
fn a_number_with_a_maximum_is_safe() {
    each(
        0,
        "",
        &[
            "if n > MAX { return Err(E); } load(n);",
            "if n > 100 { return Err(E); } load(n);",
            "if n > limits::MAX { return Err(E); } load(n);",
            "if n > 2 * MAX { return Err(E); } load(n);",
            "if n > u64::from(MAX) { return Err(E); } load(n);",
            "let max = 10 * MAX; if n > max { return Err(E); } load(n);",
            "if n == 0 || n > MAX { bail!(\"too many\"); } load(n);",
            "if n <= MAX { load(n); }",
            "if n > MAX { n = MAX; } load(n);",
            "assert!(n <= MAX); load(n);",
            "if !(1..=MAX).contains(&n) { return Err(E); } load(n);",
            "let n = if n > MAX { MAX } else { n }; load(n);",
            "let n = match n { n if n <= MAX => n, _ => MAX }; load(n);",
            "load(n.min(MAX));",
            "let n = MAX.min(n); load(n);",
            "load(std::cmp::min(n, MAX));",
            "load(n.clamp(1, MAX));",
            "load(n % MAX);",
            "let all = n * 4; if all > MAX { return Err(E); } load(all);",
            "let all = n * 4; if all > MAX { return Err(E); } load(n);",
            "let h = Page { size: n }; if h.size > MAX { return Err(E); } load(h.size);",
        ],
    );
}

#[test]
fn these_are_no_maximum() {
    each(
        1,
        "",
        &[
            "load(n);",
            "if n < 100 { return Err(E); } load(n);",
            "if n > MAX { load(n); }",
            "if n > MAX { log(n); } load(n);",
            "load(n.max(MAX));",
            // It is too large.
            "if n > HUGE { return Err(E); } load(n);",
            "if n > ALSO_HUGE { return Err(E); } load(n);",
            "if n > HUGE_PARTS as u64 { return Err(E); } load(n);",
            "if n > u64::MAX / 2 { return Err(E); } load(n);",
            "let max = HUGE; if n > max { return Err(E); } load(n);",
            "load(n.min(HUGE));",
            // Somebody sent the maximum too.
            "if n > other { return Err(E); } load(n);",
            "let n = n.min(other); load(n);",
            "if n - other > MAX { return Err(E); } load(n);",
            // Zero times a large number is small.
            "if n * other > MAX { return Err(E); } load(n);",
            "if n.saturating_mul(other) > MAX { return Err(E); } load(n);",
            // On another way.
            "if a { if n > MAX { return Err(E); } } load(n);",
            "if a && n > MAX { return Err(E); } load(n);",
            "if a { n = n.min(MAX); } load(n);",
            "let check = || { if n > MAX { return Err(E); } Ok(()) }; load(n);",
            // For another number.
            "if other > MAX { return Err(E); } load(n);",
            "if n > MAX { return Err(E); } n = other; load(n);",
            "if n > MAX { return Err(E); } let n = other; load(n);",
            "if n > MAX { return Err(E); } loop { load(n); n += other; }",
            "load(n); if n > MAX { return Err(E); }",
        ],
    );
}

/// How much data there is does not say much about how many rows somebody can ask for.
#[test]
fn the_length_of_data_is_not_written_in_the_code() {
    each(
        1,
        "",
        &[
            "let part = &data[..n]; load(n);",
            "if n > data.len() { return Err(E); } load(n);",
        ],
    );
}

/// `count` is the number of ways that are left.
#[track_caller]
fn with_check(count: usize, helper: &str, bodies: &[&str]) {
    each(count, helper, bodies);
}

#[test]
fn a_function_can_check_it() {
    let check = "fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    let calls = [
        "check(n)?; load(n);",
        "check(n).map_err(|_| E)?; load(n);",
        "check(n).unwrap(); load(n);",
        "if check(n).is_err() { return Err(E); } load(n);",
        "if let Err(e) = check(n) { return Err(e); } load(n);",
        "if check(n).is_ok() { load(n); }",
        "if let Ok(()) = check(n) { load(n); }",
        "let Ok(()) = check(n) else { return Err(E); }; load(n);",
        "let size = n as usize; check(size as u64)?; load(n);",
    ];
    with_check(0, check, &calls);
    for helper in [
        "fn check(n: u64) -> Result<(), E> { if n <= MAX { Ok(()) } else { Err(E) } }",
        "fn check(n: u64) -> Result<(), E> { ensure!(n <= MAX); Ok(()) }",
        "fn check(n: u64) -> Option<()> { if n > MAX { return None; } Some(()) }",
        "fn check(n: u64) -> Result<(), E> { let n = n as usize; if n > 100 { bail!(E) } log(n)?; Ok(()) }",
        "fn check(n: u64) { if n > MAX { panic!(); } }",
        "fn check(n: u64) { assert!(n <= MAX); }",
        // One that asks another one.
        "fn check(n: u64) -> Result<(), E> { inner(n, MAX) }
         fn inner(n: u64, max: u64) -> Result<(), E> { if n > max { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { inner(n)?; Ok(()) }
         fn inner(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }",
    ] {
        with_check(0, helper, &["check(n)?; load(n);"]);
    }
    let any = "fn check(n: u64) { assert!(n <= MAX); }";
    with_check(0, any, &["check(n); load(n);"]);
    let later = "async fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    with_check(0, later, &["check(n).await?; load(n);"]);
}

#[test]
fn a_function_can_answer_whether_it_is_small() {
    for helper in [
        "fn is_small(n: u64) -> bool { n <= MAX }",
        "fn is_small(n: u64) -> bool { n > 0 && n <= MAX }",
        "fn is_small(n: u64) -> bool { if n > MAX { return false; } true }",
        "fn is_small(n: u64) -> bool { !is_large(n) } fn is_large(n: u64) -> bool { n > MAX }",
    ] {
        with_check(
            0,
            helper,
            &[
                "if !is_small(n) { return Err(E); } load(n);",
                "if is_small(n) { load(n); }",
                "ensure!(is_small(n)); load(n);",
            ],
        );
        with_check(
            1,
            helper,
            &[
                "if is_small(n) { return Err(E); } load(n);",
                "is_small(n); load(n);",
                "if is_small(other) { load(n); }",
            ],
        );
    }
}

#[test]
fn a_function_that_checks_something_else() {
    let check = "fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    with_check(
        1,
        check,
        &[
            "check(n); load(n);",
            "let _ = check(n); load(n);",
            "check(other)?; load(n);",
            "if a { check(n)?; } load(n);",
            "if check(n).is_err() { log(n); } load(n);",
            "if check(n).is_err() { load(n); }",
            "check(n)?; n = other; load(n);",
            "load(n); check(n)?;",
        ],
    );
    for helper in [
        "fn check(n: u64) -> Result<(), E> { if n > MAX { log(n); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { if n < MAX { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { if n > HUGE { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { if n > max() { return Err(E); } Ok(()) }",
        // Not on every way.
        "fn check(n: u64) -> Result<(), E> { if b() { return Ok(()); } if n > MAX { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { if b() { if n > MAX { return Err(E); } } Ok(()) }",
        "fn check(n: u64) { if b() { assert!(n <= MAX); } }",
        // It checks another number than the one that the caller has.
        "fn check(mut n: u64) -> Result<(), E> { n -= 1; n = b(); if n > MAX { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { let n = b(); if n > MAX { return Err(E); } Ok(()) }",
        // We cannot know which one it is.
        "trait Check { fn check(n: u64) -> Result<(), E>; }",
    ] {
        with_check(1, helper, &["check(n)?; load(n);"]);
    }
    let two =
        "fn check(n: u64, max: u64) -> Result<(), E> { if n > max { return Err(E); } Ok(()) }";
    with_check(0, two, &["check(n, MAX)?; load(n);"]);
    with_check(
        1,
        two,
        &["check(n, other)?; load(n);", "check(n, HUGE)?; load(n);"],
    );
}

#[test]
fn a_method_can_check_a_part_of_it() {
    let page = "struct Page { size: u64, from: u64 }
         impl Page { fn check(&self) -> Result<(), E> { if self.size > MAX { return Err(E); } Ok(()) } }
         fn page(r: R) -> Page { Page { size: r.read(), from: r.read() } }";
    for (body, count) in [
        ("p.check()?; load(p.size);", 0),
        ("Page::check(&p)?; load(p.size);", 0),
        ("p.check()?; load(p.from);", 1),
        ("load(p.size);", 1),
        ("p.check()?; p = page(r); load(p.size);", 1),
    ] {
        let code = format!(
            "{page} fn f(r: R) -> Result<(), E> {{ let mut p: Page = page(r); {body} Ok(()) }}"
        );
        finds(count, &code);
    }
}

/// Somebody can send `-1`, which has a maximum. It is only huge as another type.
#[test]
fn a_number_below_zero() {
    for (body, count) in [
        ("if n > 100 { return Err(E); } load(n);", 0),
        ("load(n.min(100));", 0),
        ("if n > 100 { return Err(E); } load(n as i128);", 0),
        ("if n > 100 { return Err(E); } load(n as u64);", 1),
        (
            "if n > 100 { return Err(E); } let m = n; load(m as u64);",
            1,
        ),
        ("if n > 100 { return Err(E); } pass(n);", 1),
        (
            "if n > 100 { return Err(E); } let n = Some(n).unwrap_or(1) + 1; load(n as u64);",
            1,
        ),
        (
            "if n > 100 { return Err(E); } let p = Page { size: n }; load(p.size as u64);",
            1,
        ),
        ("load(size(r)? as u64);", 1),
        ("load(size(r)?);", 0),
        (
            "if n > 100 { return Err(E); } let n = n.max(0); load(n as u64);",
            0,
        ),
        ("load(n.min(100) as u64);", 1),
        ("if n < 0 || n > 100 { return Err(E); } load(n as u64);", 0),
        (
            "if !(0..100).contains(&n) { return Err(E); } load(n as u64);",
            0,
        ),
        ("load(n.clamp(0, 100) as u64);", 0),
        ("load(n.max(0).min(100) as u64);", 0),
        ("if n > 100 { return Err(E); } load(u64::try_from(n)?);", 0),
    ] {
        let code = format!(
            "fn pass(n: i64) {{ load(n as u64); }}
             fn size(r: R) -> Result<i64, E> {{ let n: i64 = r.read(); if n > 100 {{ return Err(E); }} Ok(n) }}
             fn f(r: R) -> Result<(), E> {{ let n: i64 = r.read(); {body} Ok(()) }}"
        );
        finds(count, &code);
    }
}

#[test]
fn a_page_of_a_website() {
    let code = "
        pub async fn a(page: Query<i64>) -> Result<(), E> { let n = page.0; if n > 100 { return Err(E); } load(n); Ok(()) }
        pub async fn b(page: Query<i64>) { load(page.0.min(100)); }
        pub async fn c(page: Query<i64>) { let n = if page.0 > 100 { 100 } else { page.0 }; load(n); }";
    finds(0, code);
    finds(1, "pub async fn a(page: Query<i64>) { load(page.0); }");
}

/// Whoever looks closer sees what makes sure of it.
#[test]
fn a_maximum_says_where_it_comes_from() {
    let tell = |maximum: &Maximum| {
        let texts = |codes: &[Code]| {
            codes
                .iter()
                .map(|code| code.text())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let kind = match (maximum.is_constant(), maximum.can_be_negative()) {
            (true, false) => "constant",
            (true, true) => "constant, maybe negative",
            (false, _) => "unknown",
        };
        let check = maximum.check().text();
        format!(
            "{check}: {} by {}, {kind}",
            texts(maximum.uses()),
            texts(maximum.by())
        )
    };
    for (body, expected) in [
        (
            "if n > MAX { return; } g(n);",
            "n > MAX: n by MAX, constant",
        ),
        (
            "if n > m { return; } g(n); h(n);",
            "n > m: n n by m, unknown",
        ),
        (
            "g(n.min(MAX));",
            "n.min(MAX): n.min(MAX) by n MAX, constant",
        ),
        (
            "g(n.min(u32::MAX));",
            "n.min(u32::MAX): n.min(u32::MAX) by n, unknown",
        ),
        ("g(&data[..n]); g(n);", "data[..n]: n by , unknown"),
        ("check(n); g(n);", "check(n): n by MAX, constant"),
        (
            "if i > MAX { return; } g(i);",
            "i > MAX: i by MAX, constant, maybe negative",
        ),
        ("if n > u32::MAX { return; } g(n);", ""),
    ] {
        let code = format!(
            "const MAX: u32 = 9; fn f(n: u32, m: u32, i: i32, data: &[u8]) {{ {body} }}
             fn check(n: u32) {{ if n > MAX {{ panic!() }} }}"
        );
        let found = run_once(&[("src/lib.rs", &code)], move |cx, out| {
            for maximum in cx.maximums() {
                out.report(maximum.check(), tell(&maximum));
            }
        });
        let found: Vec<&str> = found.iter().map(|one| one.message()).collect();
        assert_eq!(found.join("; "), expected, "{body}");
    }
}

/// The number of what is in `it(..)`.
fn number(code: &str, others: &str) -> Option<u128> {
    let code = format!("{LIB} {others} fn f(x: u32) {{ {code}; }}");
    let files = [("src/limits.rs", LIMITS), ("src/lib.rs", &code)];
    let rule = |cx: FileCx, out: &mut Findings| {
        let calls = cx.find(|code| matches!(code.kind(), Kind::Call { .. }) && code.name() == "it");
        let number = calls[0].args()[0].number();
        out.report(calls[0], format!("{number:?}"));
    };
    let message = run(&files, rule)[0].message().to_owned();
    let number = message.strip_prefix("Some(")?;
    number.strip_suffix(')')?.parse().ok()
}

#[test]
fn the_number_in_some_code() {
    for (code, expected) in [
        ("it(4_096)", 4096),
        ("it(10u8)", 10),
        ("it(0xff_usize)", 255),
        ("it(0b101)", 5),
        ("it(0o17u32)", 15),
        ("it(4 * 1024)", 4096),
        ("it((1 << 16) - 1)", 65535),
        ("it(100 / 3 + 7 % 4)", 36),
        ("it(1 << 200)", u128::MAX),
        ("it(&(5 as u64))", 5),
        ("it(u16::MAX)", 65535),
        ("it(std::u8::MAX as usize)", 255),
        ("it(MAX)", 100),
        ("it(2 * limits::MAX as usize)", 200),
        ("it(HUGE)", u32::MAX.into()),
        ("it(ALSO_HUGE)", 2 * u128::from(u32::MAX)),
        ("let y = 3 * MAX; it(y + 1)", 301),
    ] {
        assert_eq!(number(code, ""), Some(expected), "{code}");
    }
    for code in [
        "it(x)",
        "it(x + 1)",
        "it(-1)",
        "it(1 - 2)",
        "it(1 / 0)",
        "it(300 as u8)",
        "it(0.5)",
        "it(1e9)",
        "it(2f32)",
        "it(\"5\")",
        "it(other::MAX)",
        "it(HUGE_PARTS)",
        "let mut y = 3; y = x; it(y)",
        "it(read(5))",
    ] {
        assert_eq!(number(code, ""), None, "{code}");
    }
}

#[test]
fn a_constant_with_several_values() {
    for (others, expected) in [
        (
            "#[cfg(unix)] pub const SIZE: u8 = 1; #[cfg(windows)] pub const SIZE: u8 = 2;",
            Some(2),
        ),
        ("pub static SIZE: u8 = 3;", Some(3)),
        ("pub static mut SIZE: u8 = 3;", None),
        // Broken code does not run forever.
        ("pub const SIZE: u8 = SIZE;", None),
        (
            "pub const SIZE: u8 = B + B; pub const B: u8 = SIZE + SIZE;",
            None,
        ),
    ] {
        assert_eq!(number("it(SIZE)", others), expected, "{others}");
    }
    let of_trait = "trait Sized { const SIZE: u8 = 4; }
         impl Sized for A { const SIZE: u8 = 5; } impl Sized for B {}";
    assert_eq!(number("it(A::SIZE)", of_trait), Some(5));
}
