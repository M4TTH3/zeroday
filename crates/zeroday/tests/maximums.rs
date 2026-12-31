//! Checks that a rule can ask whether a number has a maximum.

mod support;

use support::{in_time, run, run_once};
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
        let limited = in_time(|| cx.limited_numbers());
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

/// What `reader()` gives can change, but not a number that somebody reads from it.
#[test]
fn a_number_from_an_own_reader_does_not_change() {
    let with = |last: &str| {
        format!(
            "impl Client {{
                fn reader(&mut self) -> &mut Stream {{ &mut self.stream }}
                fn page(&mut self) {{
                    let n = self.reader().read()?;
                    if n > MAX {{ return Err(E); }}
                    show(n); self.stats.record(n); {last}
                }}
            }}
            fn show(n: u64) {{}}"
        )
    };
    finds(0, &with("load(n);"));
    finds(1, &with("load(self.reader().read()?);"));
}

/// Runs each piece of code after a number `n` was read. `count` is how often it can still be too
/// large in `load(n)`.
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
            "if n > MAX { n = MAX; warn!(\"{} is too much\", n); } load(n);",
            "if n > MAX { n = MAX; other = 5; } load(n);",
            "if n >= MAX { n = MAX - 1; } load(n);",
            "if n > 100 { n = 50; } load(n);",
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
            "let all = n.checked_mul(4)?; if all > MAX { return Err(E); } load(n);",
            "if n.saturating_add(4) > MAX { return Err(E); } load(n);",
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
            "if n > MAX { return Err(E); } n *= other; load(n);",
            "if n > MAX { return Err(E); } change(&mut n); load(n);",
            "if n > MAX { n = other; } load(n);",
            "if n > MAX { n = MAX; n = other; } load(n);",
            "if n > MAX { n = MAX; n += other; } load(n);",
            "if n > MAX { if a { n = MAX; } } load(n);",
            "if n > MAX { n = 2 * MAX + other; } load(n);",
            "if n > !0 { return Err(E); } load(n);",
            "if r.read() > 100 { return Err(E); } load(r.read());",
            // The check is not always asked.
            "if a { log(); } else if n > MAX { return Err(E); } load(n);",
            // It has to be larger here.
            "if (0..MAX).contains(&n) { return Err(E); } load(n);",
            // Only a part of the number is small.
            "if n as u32 > 100 { return Err(E); } load(n);",
        ],
    );
    let other_min = "fn min(a: u64, b: u64) -> u64 { a }";
    each(1, other_min, &["let n = min(n, MAX); load(n);"]);
    // What this gives can change, although it looks like a constant.
    let limit = "struct Limit; const LIMIT: Limit = Limit;
         impl Limit { fn get(&self) -> u64 { read_file() } }";
    each(
        1,
        limit,
        &["if n > LIMIT.get() { return Err(E); } load(n);"],
    );
}

#[test]
fn a_match_can_check_it() {
    each(
        0,
        "",
        &[
            "match n { n if n > MAX => return Err(E), _ => {} } load(n);",
            "match n { _ if n > MAX => return Err(E), _ => {} } load(n);",
            "match n { 0 => return Err(E), x if x > MAX => return Err(E), x => load(x) }",
            "let n = match n { n if n > MAX => return Err(E), n => n }; load(n);",
            "match n { 0..=100 => load(n), _ => {} }",
            "match n { x @ 1..=100 => load(x), _ => {} }",
            "match n { ..=100 => {} _ => return Err(E) } load(n);",
            "match n { 0..=100 => {} _ => panic!() } load(n);",
            "match n { 0..=MAX => {} _ => return Err(E) } load(n);",
            "match n { 0 | 5 | 7..=100 => load(n), _ => {} }",
            "match n { 0..=50 | 51..=100 => {} _ => return Err(E) } load(n);",
            "match n { x if x > MAX => return Err(E), 0 => log(), _ => {} } load(n);",
        ],
    );
    each(
        1,
        "",
        &[
            "match n { n if n < MAX => return Err(E), _ => {} } load(n);",
            "match n { n if n > MAX => log(n), _ => {} } load(n);",
            "match n { x if x > MAX => load(x), _ => {} }",
            "match n { 0..=100 => {} _ => load(n) }",
            "match n { 0..=100 => {} _ => log(n) } load(n);",
            "match n { 0..=HUGE => {} _ => return Err(E) } load(n);",
            "match n { 0..=50 | 51..=HUGE => {} _ => return Err(E) } load(n);",
            "match n { 0..=50 | 1000.. => {} _ => return Err(E) } load(n);",
            "match n { 100.. => {} _ => return Err(E) } load(n);",
            "match other { x if x > MAX => return Err(E), _ => {} } load(n);",
            "match other { 0..=100 => load(n), _ => {} }",
            // The first arm is not always asked.
            "match n { 0 => {} x if a && x > MAX => return Err(E), _ => {} } load(n);",
            "match data { [] if n > MAX => return Err(E), _ => {} } load(n);",
            "match n { 0..=100 => {} _ => return Err(E) } n = other; load(n);",
            "#[cfg(unix)] match n { 0..=100 => {} _ => return Err(E) } load(n);",
            "match n { #[cfg(unix)] x if x > MAX => return Err(E), x => load(x) }",
            "match n { #[cfg(unix)] x if x > MAX => return Err(E), _ => {} } load(n);",
        ],
    );
}

/// Each of these asks the same as an `if`.
#[test]
fn a_question_in_another_form() {
    each(
        0,
        "",
        &[
            "match n > MAX { true => return Err(E), false => {} } load(n);",
            "match n <= MAX { true => load(n), _ => {} }",
            "match n > MAX || a { false => load(n), _ => {} }",
            "if let true = n > MAX { return Err(E); } load(n);",
            "if let false = n > MAX { load(n); }",
            "while n > MAX { return Err(E); } load(n);",
            "while n > MAX { n /= 2; } load(n);",
            "while n <= MAX { load(n); n = other; }",
            "if !matches!(n, 0..=100) { return Err(E); } load(n);",
            "if matches!(n, 0..=100) { load(n); }",
            "if matches!(n, x if x <= MAX) { load(n); }",
            "if let 0..=100 = n { load(n); }",
            "let ok = matches!(n, 0..=100) && a; if ok { load(n); }",
        ],
    );
    each(
        1,
        "",
        &[
            "match n > MAX { true => log(n), false => {} } load(n);",
            "match n > MAX { true => load(n), false => {} }",
            "match a || n <= MAX { true => load(n), _ => {} }",
            "if let false = n > MAX { return Err(E); } load(n);",
            "while n > MAX { if a { break; } } load(n);",
            "while n > MAX && a { return Err(E); } load(n);",
            "while n <= MAX { n = other; load(n); }",
            "if matches!(n, 0..=100) { return Err(E); } load(n);",
            "if matches!(n, 0..=100 if a) { log(n); } else { load(n); }",
            "if let 0..=100 = n { return Err(E); } load(n);",
        ],
    );
    let check = "fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    each(
        0,
        check,
        &[
            "match check(n) { Ok(()) => load(n), Err(e) => return Err(e) }",
            "match check(n) { Err(e) => return Err(e), Ok(()) => load(n) }",
            "match check(n) { Ok(()) => {} Err(e) => return Err(e) } load(n);",
            "if matches!(check(n), Ok(_)) { load(n); }",
            "let checked = check(n); if checked.is_err() { return Err(E); } load(n);",
            "let checked = check(n).map_err(E::from); checked?; load(n);",
            "let checked = check(n); match checked { Ok(()) => load(n), Err(e) => return Err(e) }",
        ],
    );
    each(
        1,
        check,
        &[
            "match check(n) { Ok(()) => {} Err(e) => log(e) } load(n);",
            "match check(n) { Err(E::Soft) => return Err(E), _ => {} } load(n);",
            "match check(n) { Err(e) if e.is_hard() => return Err(e), _ => {} } load(n);",
            "match check(n) { Ok(()) => {} Err(e) => load(n) }",
            "let checked = check(n); load(n); checked?;",
            "let checked = check(n); n = other; checked?; load(n);",
            "let mut checked = check(n); checked = Ok(()); checked?; load(n);",
        ],
    );
}

#[test]
fn the_answer_can_be_in_a_variable() {
    each(
        0,
        "",
        &[
            "let ok = n <= MAX; if ok { load(n); }",
            "let ok = n <= MAX; if !ok { return Err(E); } load(n);",
            "let large = n > MAX; if a || large { return Err(E); } load(n);",
            "let large = n > MAX; let bad = large || n == 0; if bad { return Err(E); } load(n);",
            "let ok = n <= MAX; ensure!(ok); load(n);",
            "let ok = (1..=MAX).contains(&n); if !ok { return Err(E); } load(n);",
            "let large = n > MAX; if large { n = MAX; } load(n);",
            "let ok = { n = other; true } && n <= MAX; if ok { load(n); }",
        ],
    );
    each(
        1,
        "",
        &[
            "let ok = n <= MAX; load(n);",
            "let ok = n > MAX; if ok { load(n); }",
            "let ok = n <= MAX; n = other; if ok { load(n); }",
            "let ok = n <= MAX; loop { if ok { load(n); } n = other; }",
            "let mut ok = n <= MAX; ok = a; if ok { load(n); }",
            "let ok = n <= MAX; let ok = a; if ok { load(n); }",
            "let ok = other <= MAX; if ok { load(n); }",
            "let ok = n <= MAX && { n = other; true }; if ok { load(n); }",
        ],
    );
    let helper = "fn is_small(n: u64) -> bool { let ok = n <= MAX; ok }";
    each(0, helper, &["if is_small(n) { load(n); }"]);
}

/// The number is another one before the check decides anything, or on one of the ways after it.
#[test]
fn a_change_right_after_the_question() {
    each(
        0,
        "",
        &[
            "if { n = other; true } && n <= MAX { load(n); }",
            "if n <= MAX && { m = 5; true } { load(n); }",
            "while n <= MAX { load(n); n += 1; }",
            "match n { x if n <= MAX && { m = 5; true } => load(n), _ => n = 0 }",
            "if n > MAX { n = 0; return Err(E); } load(n);",
            "if n > MAX { return Err(E); } else { load(n); } load(n);",
        ],
    );
    each(
        1,
        "",
        &[
            "if n <= MAX && { n = other; true } { load(n); }",
            "if n > MAX || { n = other; a } { return Err(E); } load(n);",
            "while n <= MAX && { n = other; true } { load(n); }",
            "assert!(n <= MAX && { n = other; true }); load(n);",
            "match n { x if n <= MAX => { n = other; } _ => return Err(E) } load(n);",
            "match n { x if n <= MAX && { n = other; true } => load(n), _ => {} }",
            "let ok = n <= MAX; match m { _ if { n = other; ok } => load(n), _ => {} }",
            "if n <= MAX { n = other; } else { return Err(E); } load(n);",
            "if n > MAX { return Err(E); } else { n = other; } load(n);",
            "if n > MAX { n = MAX; } else { n = other; } load(n);",
        ],
    );
    let page = "if p.size <= MAX && p.decode(data).is_ok() { load(p.size); }";
    let code =
        format!("fn f(p: &mut lib::Page, r: R, data: &[u8]) {{ p.size = r.read(); {page} }}");
    finds(1, &code);
}

#[test]
fn strange_code_does_not_take_forever() {
    let answers: String = (1..200)
        .map(|n| format!("let a{n} = a{} && a{};", n - 1, n - 1))
        .collect();
    let arms: String = (0..2000)
        .map(|n| format!("x if x > {n} + MAX => return Err(E),"))
        .collect();
    let fields: String = (0..2000).map(|n| format!("self.a{n} = 1;")).collect();
    let all = "p.all();".repeat(2000);
    let code = format!(
        "impl P {{ fn all(&mut self) {{ {fields} }} }}
         fn f(r: R, p: &mut P) -> Result<(), E> {{
             let n: u64 = r.read(); let a0 = n <= MAX; {answers}
             if a199 {{ load(n); }} match n {{ {arms} _ => {{}} }}
             if p.size > MAX {{ return Err(E); }} {all} Ok(()) }}"
    );
    finds(0, &code);
    // Each of these is a question about all that is above it, or about each `page.size`.
    let checks = "if n > 5 && m > 3 { return; } ".repeat(2000);
    let pages = "if m > 9 { return; } let page = Page { size: m }; show(page.size); ".repeat(1000);
    finds(
        0,
        &format!(
            "struct Page {{ size: i64 }}
             fn f(r: R) {{ let n: u64 = r.read(); let m: i64 = r.read(); if n > MAX {{ return; }}
                 load(n); {checks} {pages} }}"
        ),
    );
}

/// In a release build, `184467440737095517 * 100` is 84.
#[test]
fn a_number_that_can_be_too_large_for_its_type() {
    for (check, count) in [
        ("let n: u64 = r.read(); if n * 100 > MAX { return; }", 1),
        ("let n: u64 = r.read(); if n + 4 > MAX { return; }", 1),
        ("let n: u64 = r.read(); if n << 2 > MAX { return; }", 1),
        (
            "let n: u64 = r.read(); let all = 4 * n; if all > MAX { return; }",
            1,
        ),
        ("let n: u32 = r.read(); if n * 4 > 100 { return; }", 1),
        (
            "let n: u32 = r.read(); if (n * 4) as u64 > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); if n as u64 * 4 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); if u64::from(n) * 4 > MAX { return; }",
            0,
        ),
        ("let n: u16 = r.read(); if n * 4 > 100 { return; }", 1),
        (
            "let n: u16 = r.read(); if u32::from(n) * 4 > 100 { return; }",
            0,
        ),
        ("let n: u64 = r.read(); if n / 4 > MAX { return; }", 0),
        ("let n: u64 = r.read(); if n - 4 > MAX { return; }", 0),
        (
            "let n: u64 = r.read(); if n.checked_mul(4)? > MAX { return; }",
            0,
        ),
        (
            "let n: u64 = r.read(); if n > MAX || n * 100 > MAX { return; }",
            0,
        ),
        // The small type is not the one of the variable.
        (
            "let n: u32 = r.read(); let n = n as u64; if n + 4 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let n = u64::from(n); if n * 4 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let mut n = n as u64; n += r.read(); if n + 4 > MAX { return; }",
            1,
        ),
        (
            "let n: u64 = r.read(); let n = n as usize; if n + 4 > 100 { return; }",
            1,
        ),
        // `-1` turns into the largest number of all.
        (
            "let n: i32 = r.read(); let n = n as u64; if n + 4 > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let n = n as i32 as u64; if n + 4 > MAX { return; }",
            1,
        ),
        // It has as many bits as before.
        (
            "let n: u32 = r.read(); let n = n as u32; if n * 4 > 100 { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let all = n as usize; let n = all as u64; if n * 4 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let n = usize::try_from(n)?; if n * 4 > 100 { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let n = usize::try_from(n).unwrap(); if n * 4 > 100 { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let n: u64 = n.into(); if n * 4 > MAX { return; }",
            0,
        ),
        // Not all `from` give the same number.
        (
            "let n: u32 = r.read(); let n = scale::from(n); if n + 4 > MAX { return; }",
            1,
        ),
        // 64 bits are not enough for these.
        (
            "let n: u32 = r.read(); let n = n as u64; if n << 32 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let n = n as u64; if n << 40 > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let other: u32 = r.read(); if (n as u64) << other > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); if n as u64 * 4294967296 > MAX { return; }",
            0,
        ),
        // The largest `n` gives `u64::MAX` here.
        (
            "let n: u32 = r.read(); if n as u64 * 4294967297 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); if n as u64 * 4294967298 > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); if n as u64 * 65536 * 65537 > MAX { return; }",
            1,
        ),
        // `other` can be so large that the sum starts again at zero.
        (
            "let n: u32 = r.read(); let other: u64 = r.read(); if n as u64 + other > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let n = n as u64; let other: u64 = r.read(); if n + other > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let other: u64 = r.read(); if n as u64 + 4 + other > MAX { return; }",
            1,
        ),
        (
            "let n: u32 = r.read(); let other: u32 = r.read(); if n as u64 + other as u64 * 4 > MAX { return; }",
            0,
        ),
        (
            "let n: u32 = r.read(); let other: u64 = r.read(); if (n as u64).max(other + 4) > MAX { return; }",
            0,
        ),
        // Nobody wrote the type down.
        ("let n = r.read(); if n * 4 > MAX { return; }", 0),
    ] {
        let own = "mod scale { pub fn from(n: u32) -> u64 { n as u64 * 4294967296 } }";
        finds(
            count,
            &format!("fn f(r: R) {{ {check} load(n as u64); }} {own}"),
        );
    }
    let names = "fn f(r: R) { let names: Vec<u8> = r.read(); if names.len() + 4 > 100 { return; } load(names.len()); }";
    finds(0, names);
    let both = "fn f(r: R) { let n: u32 = r.read(); let names: Vec<u8> = r.read(); if n as usize + names.len() > 100 { return; } load(n as u64); }";
    finds(0, both);
}

/// `n >> 32 == 0` is true for everything below 4 GB. More than 1 GB is no maximum.
#[test]
fn a_check_of_only_the_high_part() {
    each(
        0,
        "",
        &[
            "if n / 1024 > MAX { return Err(E); } load(n);",
            "if n / 1024 / 1024 > MAX { return Err(E); } load(n);",
            "if n / 1024 / 1024 >= 1024 { return Err(E); } load(n);",
            "let mb = n / (1024 * 1024); if mb > 100 { return Err(E); } load(n); load(mb);",
            "if n >> 20 != 0 { return Err(E); } load(n);",
            "if n >> 10 > MAX { return Err(E); } load(n);",
            "if n - 5_000 > MAX { return Err(E); } load(n);",
            // The high part itself is small.
            "let gb = n >> 30; if gb > MAX { return Err(E); } load(gb);",
            // Nobody knows how much this is, but it is not much more.
            "if n / 1024 > lib::MAX { return Err(E); } load(n);",
            "if n - 16 > lib::MAX { return Err(E); } load(n);",
        ],
    );
    each(
        1,
        "const GB: u64 = 1 << 30;",
        &[
            "if n >> 32 != 0 { return Err(E); } load(n);",
            "if n >> 40 > 0 { return Err(E); } load(n);",
            "if n >> 200 > 0 { return Err(E); } load(n);",
            "if n >> 30 > MAX { return Err(E); } load(n);",
            "if (n >> 16) >> 16 != 0 { return Err(E); } load(n);",
            "if n / GB > MAX { return Err(E); } load(n);",
            "if n / 1024 / 1024 / 1024 > MAX { return Err(E); } load(n);",
            "let gb = n / (1024 * 1024 * 1024); if gb > MAX { return Err(E); } load(n);",
            "if n - 5_000_000_000 > MAX { return Err(E); } load(n);",
            "match n >> 32 { 0 => load(n), _ => return Err(E) }",
            // Nobody knows how much this is.
            "if n / GB > lib::MAX { return Err(E); } load(n);",
            "if n / lib::GB > MAX { return Err(E); } load(n);",
            "if n >> lib::BITS > MAX { return Err(E); } load(n);",
        ],
    );
    let helper = "fn is_small(n: u64) -> bool { n >> 32 == 0 }";
    each(1, helper, &["if is_small(n) { load(n); }"]);
    let helper = "fn is_small(n: u64) -> bool { n >> 10 == 0 }";
    each(0, helper, &["if is_small(n) { load(n); }"]);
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
        "if let Err(_) = check(n) { return Err(E); } load(n);",
        "if let Err(..) = check(n) { return Err(E); } load(n);",
        "if let Ok(()) = check(n) { load(n); }",
        "let Ok(()) = check(n) else { return Err(E); }; load(n);",
        "let size = n as usize; check(size as u64)?; load(n);",
    ];
    each(0, check, &calls);
    for helper in [
        "fn check(n: u64) -> Result<(), E> { if n <= MAX { Ok(()) } else { Err(E) } }",
        "fn check(n: u64) -> Result<(), E> { ensure!(n <= MAX); Ok(()) }",
        "fn check(n: u64) -> Option<()> { if n > MAX { return None; } Some(()) }",
        "fn check(n: u64) -> Result<(), E> { let n = n as usize; if n > 100 { bail!(E) } log(n)?; Ok(()) }",
        // One that asks another one.
        "fn check(n: u64) -> Result<(), E> { inner(n, MAX) }
         fn inner(n: u64, max: u64) -> Result<(), E> { if n > max { return Err(E); } Ok(()) }",
        "fn check(n: u64) -> Result<(), E> { inner(n)?; Ok(()) }
         fn inner(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }",
    ] {
        each(0, helper, &["check(n)?; load(n);"]);
    }
    for helper in [
        "fn check(n: u64) { if n > MAX { panic!(); } }",
        "fn check(n: u64) { assert!(n <= MAX); }",
    ] {
        each(0, helper, &["check(n); load(n);"]);
    }
    let later = "async fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    each(0, later, &["check(n).await?; load(n);"]);
    each(1, later, &["tokio::spawn(check(n)); load(n);"]);
    let later = "async fn check(n: u64) { assert!(n <= MAX); }";
    each(0, later, &["check(n).await; load(n);"]);
    let nobody_waits = [
        "check(n); load(n);",
        "tokio::spawn(check(n)); load(n);",
        "let later = check(n); load(n); later.await;",
    ];
    each(1, later, &nobody_waits);
}

#[test]
fn a_function_can_answer_whether_it_is_small() {
    for helper in [
        "fn is_small(n: u64) -> bool { n <= MAX }",
        "fn is_small(n: u64) -> bool { n > 0 && n <= MAX }",
        "fn is_small(n: u64) -> bool { n <= MAX && n > 0 }",
        "fn is_small(n: u64) -> bool { !(n > MAX || n == 0) }",
        "fn is_small(n: u64) -> bool { if n > MAX { return false; } true }",
        "fn is_small(n: u64) -> bool { !is_large(n) } fn is_large(n: u64) -> bool { n > MAX }",
    ] {
        each(
            0,
            helper,
            &[
                "if !is_small(n) { return Err(E); } load(n);",
                "if is_small(n) { load(n); }",
                "ensure!(is_small(n)); load(n);",
            ],
        );
        each(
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
fn a_function_that_can_fail_while_it_answers() {
    for helper in [
        "fn is_small(n: u64) -> Result<bool, E> { if n > MAX { return Ok(false); } Ok(true) }",
        "fn is_small(n: u64) -> Result<bool, E> { log(n)?; Ok(n <= MAX) }",
        "async fn is_small(n: u64) -> Option<bool> { Some(n <= MAX) }",
    ] {
        let wait = if helper.starts_with("async") {
            ".await"
        } else {
            ""
        };
        let with = |body: &str| body.replace("is_small(n)", &format!("is_small(n){wait}"));
        for (count, body) in [
            (0, "if !is_small(n)? { return Err(E); } load(n);"),
            (0, "if is_small(n).unwrap() { load(n); }"),
            (0, "let ok = is_small(n)?; if ok { load(n); }"),
            (1, "is_small(n)?; load(n);"),
            (1, "if is_small(n)? { return Err(E); } load(n);"),
            (1, "if is_small(n).is_ok() { load(n); }"),
        ] {
            each(count, helper, &[&with(body)]);
        }
    }
}

#[test]
fn a_function_that_checks_something_else() {
    let check = "fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    each(
        1,
        check,
        &[
            "check(n); load(n);",
            "let _ = check(n); load(n);",
            "check(other)?; load(n);",
            "if a { check(n)?; } load(n);",
            "if check(n).is_err() { log(n); } load(n);",
            "if check(n).is_err() { load(n); }",
            // Another error goes on.
            "if let Err(E::Soft) = check(n) { return Err(E); } load(n);",
            "if let Err(E::Soft(_)) = check(n) { return Err(E); } load(n);",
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
        // Only on one system.
        "#[cfg(unix)] fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }
         #[cfg(windows)] fn check(n: u64) -> Result<(), E> { Ok(()) }",
        // We cannot know which one it is.
        "trait Check { fn check(n: u64) -> Result<(), E>; }",
    ] {
        each(1, helper, &["check(n)?; load(n);"]);
    }
    let two =
        "fn check(n: u64, max: u64) -> Result<(), E> { if n > max { return Err(E); } Ok(()) }";
    each(0, two, &["check(n, MAX)?; load(n);"]);
    each(
        1,
        two,
        &["check(n, other)?; load(n);", "check(n, HUGE)?; load(n);"],
    );
}

#[test]
fn an_answer_that_nobody_waits_for() {
    // The own `ok` is always fine.
    let answer = "enum Answer { Good, None } impl Answer { fn ok(self) -> Option<()> { Some(()) } }
         fn check(n: u64) -> Answer { if n > MAX { return Answer::None; } Answer::Good }";
    each(1, answer, &["check(n).ok()?; load(n);"]);
    // It can end before the check.
    let answer = "fn check(n: u64) -> Result<bool, E> { if n > MAX { return Err(E); } Ok(true) }";
    each(1, answer, &["if a && check(n)? { log(); } load(n);"]);
    each(0, answer, &["if check(n)? && a { log(); } load(n);"]);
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
    // Another build has one more input.
    let check = "fn check(#[cfg(debug)] name: &str, n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }";
    each(0, check, &["check(n)?; load(n);"]);
    each(1, check, &["check(other)?; load(n);"]);
    // It is larger again before the method ends.
    finds(
        1,
        "struct Page { size: u64 }
         impl Page {
             fn check(&mut self) -> Result<(), E> { if self.size > MAX { return Err(E); } self.grow(); Ok(()) }
             fn grow(&mut self) { self.size *= 1000; }
         }
         fn f(r: R) -> Result<(), E> { let mut p = Page { size: r.read() }; p.check()?; load(p.size); Ok(()) }",
    );
    // Each call can give another number.
    finds(
        1,
        "struct D { r: R }
         impl D {
             fn size(&mut self) -> u64 { self.r.read() }
             fn f(&mut self) -> Result<(), E> { if self.size() > MAX { return Err(E); } load(self.size()); Ok(()) }
         }",
    );
}

/// Something changes all of `p` between the check and `load(p.size)`, or only a part of it.
#[test]
fn a_change_of_the_whole_value() {
    let page = "struct Page { size: u64, from: u64, names: Vec<String> }
         impl Page {
             fn grow(&mut self) { self.size *= 1000; }
             fn grow_later(&mut self) { self.names.clear(); self.grow(); }
             fn move_on(&mut self) { self.from += 1; }
             fn move_on_later(&mut self) { log(self.size); self.move_on(); }
             fn look(&self) -> u64 { self.size }
         }
         fn fill(p: &mut Page) { p.size = u64::MAX; }
         fn fill_later(p: &mut Page) { fill(p); }
         fn fill_names(p: &mut Page) { p.names.push(name()); }
         fn show(p: &Page) {}";
    let changes = [
        "p.grow();",
        "p.grow_later();",
        "*p = other;",
        "fill(p);",
        "fill(&mut *p);",
        "fill_later(p);",
        "unknown::fill(p);",
        "p.frobnicate();",
        "p.read_from(file)?;",
        "std::mem::swap(p, &mut other);",
        "log(p.frobnicate());",
        "let q = &mut *p; q.grow();",
    ];
    let others = [
        "",
        "p.move_on();",
        "p.move_on_later();",
        "fill_names(p);",
        "p.names.push(name());",
        "p.names.sort();",
        "p.look();",
        "show(p);",
        "log(p.look());",
        "log(p.to_string());",
        "p.size -= 1;",
        "p.from = 5;",
        "other.grow();",
    ];
    let all = [(&changes[..], 1), (&others[..], 0)];
    for (count, change) in all
        .iter()
        .flat_map(|(all, count)| all.iter().map(move |one| (*count, one)))
    {
        let code = format!(
            "{page} fn f(r: R, p: &mut Page, mut other: Page) -> Result<(), E> {{
                 p.size = r.read(); if p.size > MAX {{ return Err(E); }} {change} load(p.size); Ok(()) }}"
        );
        finds(count, &code);
    }
    // A variable can be a `&mut` too, and nobody has to write that down.
    let code = format!(
        "{page} fn f(r: R, p: &mut Page) -> Result<(), E> {{
             let q = &mut *p; q.size = r.read(); if q.size > MAX {{ return Err(E); }}
             fill(q); load(q.size); Ok(()) }}"
    );
    finds(1, &code);
}

/// An assignment to several values, or a macro of the project that has one.
#[test]
fn a_change_that_is_hard_to_see() {
    let macros = "
         macro_rules! bump { ($e:expr) => { $e = 1 << 60; } }
         macro_rules! bump_it { ($e:expr) => { log(); bump!($e); } }
         macro_rules! grow { ($e:expr, $by:expr) => { $e *= $by } }
         macro_rules! read_to { ($($e:expr),*) => { $(r.read_to(&mut $e)?;)* } }
         macro_rules! show { ($e:expr) => { if $e == 3 || $e >= 5 { println!(\"{}\", $e); } } }
         struct Page { size: u64 }";
    let with = |change: &str| format!("if n > MAX {{ return Err(E); }} {change} load(n);");
    let with = |changes: &[&str]| changes.iter().map(|one| with(one)).collect::<Vec<_>>();
    let bad = with(&[
        "(n, other) = parse(r.read()?);",
        "(other, n) = (n, other);",
        "(n, _) = r.read()?;",
        "[n, other] = r.read()?;",
        "((other, n), _) = r.read()?;",
        "Page { size: n } = r.read()?;",
        "bump!(n);",
        "bump_it!(n);",
        "grow!(n, other);",
        "read_to!(other, n);",
    ]);
    let fine = with(&[
        "(other, _) = parse(data);",
        "bump!(other);",
        "bump_it!(other);",
        "show!(n);",
        "println!(\"{}\", n);",
        "names[n] = other;",
        "(names[n], other) = parse(data);",
    ]);
    for (count, bodies) in [(1, bad), (0, fine)] {
        let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
        each(count, macros, &bodies);
    }
}

/// What is in `$( .. )?` does not have to be there, so the code can go on.
#[test]
fn an_own_macro_that_can_return() {
    let macros = "
         macro_rules! deny { ($x:literal $(, $r:expr)?) => { error!($x); $( return $r; )? } }
         macro_rules! stop { ($($r:expr),+) => { $( error!($r); return $r; )+ } }";
    each(1, macros, &["if n > MAX { deny!(\"large\"); } load(n);"]);
    each(0, macros, &["if n > MAX { stop!(Err(E)); } load(n);"]);
}

/// A method of a library, so nobody knows what it does.
#[test]
fn a_method_that_can_change_it() {
    let calls = [
        (1, "p.decode(data);"),
        (1, "p.decode(data)?;"),
        (1, "p.decode(data).await?;"),
        (1, "p.decode(data).unwrap();"),
        (1, "p.decode(data).map_err(E::from)?;"),
        (1, "let _ = p.decode(data);"),
        (1, "let _done = p.decode(data).await;"),
        (1, "if p.decode(data).is_err() { return Err(E); }"),
        (1, "if let Err(e) = p.decode(data) { return Err(e); }"),
        (1, "if !p.decode(data).is_ok() { return Err(E); }"),
        (1, "assert!(p.decode(data).is_ok());"),
        (1, "assert!(matches!(p.decode(data), Ok(())));"),
        (
            1,
            "match p.decode(data) { Ok(()) => {} Err(e) => return Err(e) }",
        ),
        (
            1,
            "match p.decode(data) { Err(E::Old) | Ok(_) => {} Err(e) => return Err(e) }",
        ),
        (1, "let Ok(()) = p.decode(data) else { return Err(E); };"),
        (1, "let r = p.decode(data); r?;"),
        (
            1,
            "let r = p.decode(data); debug!(\"{r:?}\"); if r.is_err() { return Err(E); }",
        ),
        (1, "drop(p.decode(data));"),
        (1, "_ = p.decode(data);"),
        (1, "p.decode(data).map(|_| ())?;"),
        (1, "timeout(SECOND, p.decode(data)).await??;"),
        (
            1,
            "if data.is_empty() { p.skip()? } else { p.decode(data)? }",
        ),
        (1, "match data { [] => {} _ => p.decode(data)? }"),
        // It looks as if they only look at it, but nobody knows.
        (1, "let name = p.title();"),
        (1, "let name = p.title()?;"),
        (1, "log(p.title().unwrap());"),
        (1, "if let Some(name) = p.title() { log(name); }"),
        (1, "match p.title() { Some(name) => log(name), None => {} }"),
        (1, "match p.kind() { Kind::Old => return Err(E), _ => {} }"),
        (1, "if p.title().is_some() { return Err(E); }"),
        (1, "if let Some(_) = p.title() { return Err(E); }"),
        (
            1,
            "let name = p.title()?; if name.is_empty() { return Err(E); }",
        ),
        (1, "let name = p.title()?; debug!(\"{name}\");"),
        (
            1,
            "let name = if data.is_empty() { p.title() } else { p.name() }; log(name);",
        ),
        (1, "log(p.title().map(|name| name.len()));"),
        // The name says it.
        (0, "if p.is_old() { return Err(E); }"),
        (0, "let name = p.to_string();"),
        (0, "log(p.names.len());"),
    ];
    let rows = [
        ("let mut p: lib::Page = r.read()?;", ""),
        ("let mut all = r.read()?; for p in all.iter_mut() {", "}"),
        (
            "let mut all = r.read()?; for (i, p) in all.iter_mut().enumerate() {",
            "}",
        ),
        ("let mut all = r.read()?; for p in &mut all {", "}"),
        (
            "let mut all = r.read()?; if let Some(p) = all.first_mut() {",
            "}",
        ),
        ("let mut all = r.read()?; let p = all.first_mut()?;", ""),
        (
            "let mut all = r.read()?; let all = &mut all; for p in all {",
            "}",
        ),
        (
            "let mut all = r.read()?; match all.get_mut(0) { Some(p) => {",
            "} None => {} }",
        ),
    ];
    for (start, end) in rows {
        for (count, call) in calls {
            finds(
                count,
                &format!(
                    "async fn f(r: R, data: &[u8]) -> Result<(), E> {{
                         {start} if p.size > MAX {{ return Err(E); }} {call} load(p.size); {end} Ok(()) }}"
                ),
            );
        }
    }
    // Without a `mut`, it cannot change.
    let same = "fn f(r: R) -> Result<(), E> { let p: lib::Page = r.read()?; if p.size > MAX { return Err(E); }
         let name = p.title()?; load(p.size); Ok(()) }";
    finds(0, same);
    // The call is the last thing in a function.
    for (count, result) in [(1, "Result<(), E>"), (1, "Result<String, E>")] {
        let code = format!(
            "fn next(p: &mut lib::Page) -> {result} {{ p.part() }}
             fn f(p: &mut lib::Page, r: R) -> Result<(), E> {{ p.size = r.read()?;
                 if p.size > MAX {{ return Err(E); }} next(p)?; load(p.size); Ok(()) }}"
        );
        finds(count, &code);
    }
    // A number stays the same if somebody gets a copy of it.
    let copy = "fn f(p: &mut lib::Page, r: R) -> Result<(), E> {
         p.size = r.read()?; let n = p.size; if n > MAX { return Err(E); } show(n); load(n); Ok(()) }";
    finds(0, copy);
}

/// `rows[i].size` is only the same number as before if nothing changed `rows` or `i`.
#[test]
fn a_number_in_a_list() {
    let finds_in_each = |count, bodies: &[&str]| {
        for body in bodies {
            let code = format!(
                "pub struct Row {{ size: u64, from: u64, at: usize }}
                 fn fill(rows: &mut Vec<Row>) {{ rows[0].size = 1 << 60; }}
                 fn f(r: R, mut p: Row, mut i: usize) -> Result<(), E> {{
                     let mut rows: Vec<Row> = r.read()?; {body} Ok(()) }}"
            );
            finds(count, &code);
        }
    };
    finds_in_each(
        0,
        &[
            "if rows[0].size > MAX { return Err(E); } load(rows[0].size);",
            "for i in 0..9 { if rows[i].size > MAX { return Err(E); } load(rows[i].size); }",
            "if rows[i].size > MAX { return Err(E); } rows[i].from = 5; load(rows[i].size);",
            "if rows[p.at].size > MAX { return Err(E); } p.from = 5; load(rows[p.at].size);",
            "if rows.first().size > MAX { return Err(E); } load(rows.first().size);",
        ],
    );
    finds_in_each(
        1,
        &[
            "if rows[0].size > MAX { return Err(E); } load(rows[1].size);",
            "if rows[i].size > MAX { return Err(E); } i += 1; load(rows[i].size);",
            "if rows[i].size > MAX { return Err(E); } let i = 1; load(rows[i].size);",
            "if rows[p.at].size > MAX { return Err(E); } p.at += 1; load(rows[p.at].size);",
            "if rows[at(i)].size > MAX { return Err(E); } load(rows[at(i)].size);",
            "for i in 0..3 { if rows[i].size > MAX { return Err(E); } } for i in 0..9 { load(rows[i].size); }",
            "if rows[0].size > MAX { return Err(E); } rows = r.read()?; load(rows[0].size);",
            "if rows[0].size > MAX { return Err(E); } let rows = r.read()?; load(rows[0].size);",
            "if rows[0].size > MAX { return Err(E); } rows.clear(); rows.push(r.read()?); load(rows[0].size);",
            "if rows[0].size > MAX { return Err(E); } rows[i].size = r.read()?; load(rows[0].size);",
            "if rows[0].size > MAX { return Err(E); } rows.iter_mut().max().size = 5; load(rows[0].size);",
            "if rows[0].size > MAX { return Err(E); } fill(&mut rows); load(rows[0].size);",
            "if (*rows)[0].size > MAX { return Err(E); } rows.push(r.read()?); load((*rows)[0].size);",
            "if rows.first().size > MAX { return Err(E); } rows.remove(0); load(rows.first().size);",
            // Each call gives another one.
            "if r.read()?.size > MAX { return Err(E); } load(r.read()?.size);",
            "if r.recv() > MAX { return Err(E); } load(r.read()?.size);",
        ],
    );
}

/// Another build does not have the check.
#[test]
fn a_check_with_a_condition_of_its_own() {
    each(
        1,
        "",
        &[
            "#[cfg(debug_assertions)] if n > MAX { return Err(E); } load(n);",
            "#[cfg(debug_assertions)] assert!(n <= MAX); load(n);",
            "#[cfg(test)] { if n > MAX { return Err(E); } } load(n);",
            "#[cfg(feature = \"strict\")] check(n)?; load(n);",
            "debug_assert!(n <= MAX); load(n);",
            "if cfg!(debug_assertions) { if n > MAX { return Err(E); } } load(n);",
        ],
    );
    each(
        0,
        "",
        &[
            "#[cfg(unix)] { if n > MAX { return Err(E); } load(n); }",
            "#[cfg(unix)] if n <= MAX { load(n); }",
            "#[allow(unused)] if n > MAX { return Err(E); } load(n);",
        ],
    );
    let all = "#[cfg(unix)] fn f(r: R) -> Result<(), E> {
         let n: u64 = r.read()?; if n > MAX { return Err(E); } load(n); Ok(()) }";
    finds(0, all);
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
        (
            "if n > 100 { return Err(E); } let mut p = Page { size: 0 }; p.size = n; load(p.size as u64);",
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
        (
            "if n > 100 { return Err(E); } load(other.unwrap_or(n) as u64);",
            1,
        ),
        ("if n > 100 { return Err(E); } load(u64::try_from(n)?);", 0),
    ] {
        let code = format!(
            "fn pass(n: i64) {{ load(n as u64); }}
             fn size(r: R) -> Result<i64, E> {{ let n: i64 = r.read(); if n > 100 {{ return Err(E); }} Ok(n) }}
             fn f(r: R, other: Option<i64>) -> Result<(), E> {{ let n: i64 = r.read(); {body} Ok(()) }}"
        );
        finds(count, &code);
    }
}

#[test]
fn a_filter_can_leave_out_what_is_too_large() {
    let finds_in_each = |count, bodies: &[&str]| {
        for body in bodies {
            let code = format!(
                "fn f(r: R, m: i64, a: bool) -> Result<(), E> {{
                     let n: i64 = r.read()?; let all: Vec<u64> = r.read()?; {body} Ok(()) }}"
            );
            finds(count, &code);
        }
    };
    finds_in_each(
        0,
        &[
            "load(Some(n).filter(|&n| n <= 100).unwrap_or(20));",
            "let Some(n) = Some(n).filter(|n| *n <= 100) else { return Err(E); }; load(n);",
            "for one in all.into_iter().filter(|one| *one < 100) { load(one); }",
            "load(Some(n).filter(|n| (0..=100).contains(n)).unwrap_or(20) as usize);",
            "load(Some(n).filter(|&n| n > 0 && n <= 100).unwrap_or(20) as usize);",
        ],
    );
    finds_in_each(
        1,
        &[
            "load(Some(n).filter(|&n| n >= 100).unwrap_or(20));",
            "load(Some(n).filter(|&n| a || n <= 100).unwrap_or(20));",
            "load(Some(n).filter(|&x| m <= 100).unwrap_or(20));",
            "load(Some(n).filter(|&n| n <= 100).unwrap_or(n));",
            "load(Some(n).filter(|&n| n <= 100).unwrap_or(20) as usize);",
            "for one in all.into_iter().filter(|one| one.size < 100) { load(one.from); }",
        ],
    );
}

/// It was not less than zero once, but that is over.
#[test]
fn a_number_that_gets_below_zero() {
    let page = "struct Page { size: i64 } impl Page { fn shrink(&mut self) { self.size -= 50; } }";
    let finds_in_each = |count, bodies: &[&str]| {
        for body in bodies {
            let code = format!(
                "{page} fn f(r: R) -> Result<(), E> {{ let mut n: i64 = r.read()?; {body} Ok(()) }}"
            );
            finds(count, &code);
        }
    };
    finds_in_each(
        0,
        &[
            "if n < 0 || n > 100 { return Err(E); } n = 5; load(n as u64);",
            "if n < 0 || n > 100 { return Err(E); } let m = 5 + n; load(m as u64);",
            "if n < 0 || n > 100 { return Err(E); } load(n as u64); n -= 50;",
            "if n > 100 { return Err(E); } n -= 50; if n < 0 { return Err(E); } load(n as u64);",
            "if n < 0 || n > 100 { return Err(E); } n -= 50; load(n);",
            "if n < 0 || n > 100 { return Err(E); } load(n - 50);",
        ],
    );
    finds_in_each(
        1,
        &[
            "if n < 0 || n > 100 { return Err(E); } n -= 50; load(n as u64);",
            "if n < 0 || n > 100 { return Err(E); } load((n - 50) as u64);",
            "if n < 0 || n > 100 { return Err(E); } load((50 - n) as u64);",
            "if n < 0 || n > 100 { return Err(E); } load(-n as u64);",
            "if n < 0 || n > 100 { return Err(E); } load(n.wrapping_sub(50) as u64);",
            "if n < 0 || n > 100 { return Err(E); } let n = n - 50; load(n as u64);",
            "if n < 0 || n > 100 { return Err(E); } let mut m = 5; m -= n; load(m as u64);",
            "if n < 0 { return Err(E); } n = r.read()?; if n > 100 { return Err(E); } load(n as u64);",
            "if n < 0 { return Err(E); } n -= 1; if n > 100 { return Err(E); } load(n as u64);",
            "let all = n * 4; if all < 0 || all > 100 { return Err(E); } n -= 9; load(n as u64);",
            "let mut p = Page { size: n }; if p.size < 0 || p.size > 100 { return Err(E); } p.shrink(); load(p.size as u64);",
        ],
    );
    // In a list, a smaller index is another number.
    let list = "fn f(r: R, mut i: usize) -> Result<(), E> { let rows: Vec<u64> = r.read()?;
         if rows[i].size > MAX { return Err(E); } i -= 1; load(rows[i].size); Ok(()) }";
    finds(1, list);
}

/// Each of these gets a number that is at most 100, but that can be `-1`.
#[test]
fn a_method_on_a_number_below_zero() {
    for (body, count) in [
        // What we know keeps the sign.
        ("let n = Some(n).context(\"x\")?; load(n as usize);", 1),
        (
            "let n = Some(n).with_context(|| \"x\")?; load(n as usize);",
            1,
        ),
        ("let n = Some(n).wrap_err(\"x\")?; load(n as usize);", 1),
        (
            "let n = Some(n).filter(|n| *n != 3).unwrap(); load(n as usize);",
            1,
        ),
        ("load(n.pow(3) as usize);", 1),
        ("load(n.max(m) as usize);", 1),
        ("load(n.clamp(-5, 5) as usize);", 1),
        ("load(std::cmp::min(n, 5) as usize);", 1),
        ("load(i128::from(n) as usize);", 1),
        ("load(Some(n).map(|n| n as usize).unwrap());", 1),
        ("load(Some(n).map(|n| n + 1).unwrap() as usize);", 1),
        ("load(n.abs_diff(1));", 1),
        // Nobody knows these, but they can give the same number.
        ("let n = Some(n).frobnicate()?; load(n as usize);", 1),
        ("load(n.frobnicate(1).unwrap() as usize);", 1),
        ("load(Some(n).map(frobnicate).unwrap() as usize);", 1),
        ("let n = n.frobnicate(); load(n);", 0),
        ("load(n.frobnicate(1).unwrap());", 0),
        ("load(Some(n).map(frobnicate).unwrap());", 0),
        // These do no harm, also with a name that nobody knows after them.
        ("load(n); show(n.to_string().frobnicate());", 0),
        ("load(n); if n.is_frobnicated() { return Err(E); }", 0),
        ("load(n); if n.cmp(&3).is_lt() { return Err(E); }", 0),
        ("load(n.try_into().unwrap());", 0),
        ("load(Some(n).map(|n| n + 1).unwrap());", 0),
        ("load(Some(n).context(\"x\")?);", 0),
        ("load(n.max(0).frobnicate());", 0),
        // A library gets it, and there is no wall of findings for each query.
        ("load(n); items().limit(n).frobnicate();", 0),
        ("load(n); frobnicate(n);", 0),
    ] {
        let code = format!(
            "fn f(r: R, m: i64) -> Result<(), E> {{
                 let n: i64 = r.read(); if n > 100 {{ return Err(E); }} {body} Ok(()) }}"
        );
        finds(count, &code);
    }
}

/// It only does harm in a struct or a list if somebody makes it a `usize` later.
#[test]
fn a_number_below_zero_in_something_else() {
    let lib = "
         pub struct Page { items: Vec<u8>, limit: i64, from: i64 }
         pub struct Other { limit: i64 }
         pub struct Size(i64);
         fn skip(page: &Page) { rows().skip(page.from as usize); }";
    for (count, body) in [
        (
            0,
            "let page = Page { items: load(n), limit: n, from: 0 }; send(page);",
        ),
        (
            0,
            "let limit = n; send(Page { items: load(limit), limit, from: 0 });",
        ),
        (0, "page.limit = n; load(n);"),
        (
            0,
            "load(n); page.limit = n; rows().skip(other.limit as usize);",
        ),
        (0, "load(n); send(vec![n, 1]);"),
        (0, "load(n); send(Size(n)); send((n, 1));"),
        (1, "load(n); page.from = n; load(page.from as usize);"),
        (
            1,
            "let page = Page { items: vec![], limit: n, from: 0 }; load(page.limit as usize);",
        ),
        (
            1,
            "let Page { limit, .. } = Page { items: vec![], limit: n, from: 0 }; load(limit as usize);",
        ),
        (1, "let all = vec![n, 1]; load(all[0] as usize);"),
        (1, "for one in [n, 1] { load(one as usize); }"),
        (1, "let size = Size(n); load(size.0 as usize);"),
    ] {
        let code = format!(
            "{lib} fn f(r: R, mut page: Page, other: Other) -> Result<(), E> {{
                 let n: i64 = r.read(); if n > 100 {{ return Err(E); }} {body} Ok(()) }}"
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
    let with_answer = "
        pub struct List { rows: Vec<Row>, limit: i64 }
        pub async fn a(page: Query<i64>) -> List {
            let limit = page.0.min(100); List { rows: load(limit), limit } }";
    finds(0, with_answer);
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
        let size = if maximum.is_huge() { ", huge" } else { "" };
        let check = maximum.check().text();
        format!(
            "{check}: {} by {}, {kind}{size}",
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
            "n.min(u32::MAX): n.min(u32::MAX) by n u32::MAX, constant, huge",
        ),
        // One of them that is not huge is enough.
        (
            "g(u32::MAX.min(MAX));",
            "u32::MAX.min(MAX): u32::MAX.min(MAX) by u32::MAX MAX, constant",
        ),
        // This one is about how long the data is, and `n` is not larger than all of it.
        (
            "g(&data[..n]); g(n);",
            "data[..n]:  by n, unknown; data[..n]: n by , unknown",
        ),
        ("check(n); g(n);", "check(n): n by MAX, constant"),
        (
            "if i > MAX { return; } g(i);",
            "i > MAX: i by MAX, constant, maybe negative",
        ),
        (
            "if n > u32::MAX { return; } g(n);",
            "n > u32::MAX: n by u32::MAX, constant, huge",
        ),
        (
            "if n > usize::MAX / size_of::<Row>() { return; } g(n);",
            "n > usize::MAX / size_of::<Row>(): n by usize::MAX / size_of::<Row>(), unknown, huge",
        ),
        // The number can be larger than `m` here.
        (
            "if n / 9 > m { return; } g(n);",
            "n / 9 > m: n by , unknown",
        ),
        // A variable that gets the number is a maximum of its own.
        (
            "let k = n.min(m); g(k);",
            "n.min(m): n.min(m) by n m, unknown; n.min(m): k by n m, unknown",
        ),
        // Nobody uses it any more.
        ("g(n); if n > MAX { return; }", ""),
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

/// What the input of `it(..)` can be, and whether `number()` fits to that.
#[track_caller]
fn numbers(code: &str, others: &str) -> Vec<Option<u128>> {
    let code = format!("{LIB} {others} fn f(x: u32) {{ {code}; }}");
    let files = [("src/limits.rs", LIMITS), ("src/lib.rs", &code)];
    let (send, receive) = std::sync::mpsc::channel();
    run(&files, move |cx: FileCx, _: &mut Findings| {
        let calls = cx.find(|code| matches!(code.kind(), Kind::Call { .. }) && code.name() == "it");
        let input = calls[0].args()[0];
        send.send((input.number(), input.possible_numbers()))
            .expect("the test waits for it");
    });
    let (number, all) = receive.recv().expect("the rule ran");
    let only = (all.len() == 1).then_some(all[0]).flatten();
    assert_eq!(number, only, "{code}");
    all
}

/// The only number of what is in `it(..)`.
#[track_caller]
fn number(code: &str, others: &str) -> Option<u128> {
    let all = numbers(code, others);
    assert_eq!(all.len(), 1, "{code}");
    all[0]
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
        // In another type.
        ("it(u64::from(SMALL))", 500),
        ("it(u64::from(SMALL) * 2)", 1000),
        ("it(usize::try_from(SMALL).unwrap())", 500),
        ("it(u8::try_from(5_u64)?)", 5),
        ("it(std::primitive::u64::from(SMALL))", 500),
        ("it(SMALL.into())", 500),
        ("it(SMALL.try_into().expect(\"small\"))", 500),
        ("let y: u64 = u64::from(SMALL); it(y)", 500),
        // Methods that people use in constants.
        ("it(10_u64.pow(6))", 1_000_000),
        ("it(2_u64.pow(4000))", u128::MAX),
        ("it(MAX.min(7))", 7),
        ("it(std::cmp::max(MAX, 7))", 100),
        // Each branch says the same, or it never gets here.
        ("it(if x > 1 { 5 } else { 2 + 3 })", 5),
        ("it(match x { 0 => return, 1 => panic!(), _ => 5 })", 5),
        ("it({ log(); 5 })", 5),
        (
            "it(tokio::select! { _ = load() => 5, _ = stop() => return })",
            5,
        ),
    ] {
        let small = "const SMALL: u32 = 500;";
        assert_eq!(number(code, small), Some(expected), "{code}");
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
        "it(u8::try_from(300)?)",
        "it(u64::from(x))",
        "it(Money::from(5))",
        "it(x.pow(2))",
        "it(own::min(3, 5))",
        "it(MAX.checked_sub(5))",
        "it(if x > 1 { 5 })",
        "it(loop { break 5 })",
        "it('a: { if x > 1 { break 'a 6; } 5 })",
    ] {
        let own = "mod own { pub fn min(a: u64, b: u64) -> u64 { read() } }";
        assert_eq!(number(code, own), None, "{code}");
    }
}

/// The bits that have no room are lost, or make it a number below zero.
#[test]
fn a_shift_needs_room() {
    let others = "const SIGN: i32 = 1 << 31; pub(crate) const TOP: u32 = 1 << 31;
        type Flags = i32; const MIXED: Flags = 1 << 31 | 1; const LOW: i32 = (1 << 31) >> 31;";
    for (code, expected) in [
        ("it(TOP)", Some(1 << 31)),
        ("it(TOP as u64 + 1)", Some((1 << 31) + 1)),
        ("it(1_u8 << 7)", Some(128)),
        ("it(1_i32 << 30)", Some(1 << 30)),
        ("let y: u64 = 1 << 40; it(y)", Some(1 << 40)),
        ("let y: i8 = 5 >> ((1 << 8) >> 8); it(y)", Some(2)),
        // The type of the comparison says nothing about the number.
        ("let y: bool = it(1 << 31) > 5; y", Some(1 << 31)),
        ("it(SIGN)", None),
        ("it(SIGN as i64)", None),
        ("it(MIXED)", None),
        ("it(LOW)", None),
        ("it(1_i8 << 7)", None),
        ("it(255_u8 << 1)", None),
        ("it((1_i32 << 31) as u64)", None),
        ("let y: i32 = 1 << 31; it(y)", None),
        ("let y: i32 = 3 & (1 << 31); it(y)", None),
    ] {
        assert_eq!(number(code, others), expected, "{code}");
    }
}

/// A variable that is made with an `if` or a `match` can be the number of each branch.
#[test]
fn a_number_from_each_branch() {
    let all = |numbers: &[u128]| numbers.iter().copied().map(Some).collect::<Vec<_>>();
    for (code, expected) in [
        ("let y = match x { 0 => 60, _ => 1 }; it(y)", all(&[1, 60])),
        ("it(if x > 1 { 60 } else { 1 })", all(&[1, 60])),
        (
            "it(if x > 1 { 60 } else if x > 0 { MAX } else { 1 } * 2)",
            all(&[2, 120, 200]),
        ),
        (
            "it(match x { 0 | 1 => { log(); 60 } 2 => if y { 5 } else { 6 }, _ => 1 } as u64)",
            all(&[1, 5, 6, 60]),
        ),
        (
            "for x in all { it(match x { 0 => continue, 1 => break, 2 => return, _ => 5 }) }",
            all(&[5]),
        ),
        ("it(match x { #[cfg(unix)] 0 => 7, _ => 5 })", all(&[5, 7])),
        // Nobody knows one of them.
        ("it(match x { 0 => 60, y => y })", vec![None, Some(60)]),
        ("it(if x > 1 { 60 } else { x })", vec![None, Some(60)]),
        ("it(match x { 0 => 60, _ => 0.5 })", vec![None, Some(60)]),
        (
            "it(match x { 0 => 60, _ => loop { break 5 } })",
            vec![None, Some(60)],
        ),
        (
            "let mut y = match x { 0 => 60, _ => 1 }; y += x; it(y)",
            vec![None],
        ),
        ("it(match x { 0 => return, _ => panic!() })", vec![None]),
    ] {
        assert_eq!(numbers(code, ""), expected, "{code}");
    }
    let arms = |count| (0..count).map(|n| format!("{n} => {},", n % 7));
    let many = |count| {
        format!(
            "it(match x {{ {} _ => 0 }})",
            arms(count).collect::<String>()
        )
    };
    assert_eq!(numbers(&many(50), "").len(), 7);
    assert_eq!(numbers(&many(5000), ""), [None]);
}

/// The branches of a maximum count too.
#[test]
fn a_maximum_from_a_branch() {
    each(
        0,
        "",
        &[
            "let most = if a { 10 } else { 20 }; if n > most { return Err(E); } load(n);",
            "load(n.min(match a { true => 10, false => MAX }));",
        ],
    );
    each(
        1,
        "",
        &[
            "let most = if a { 10 } else { other }; if n > most { return Err(E); } load(n);",
            "load(n.min(match a { true => 10, false => HUGE }));",
        ],
    );
}

#[test]
fn a_constant_with_several_values() {
    let bits = "#[cfg(feature = \"old\")] pub const BITS: usize = 1024;
         #[cfg(not(feature = \"old\"))] pub const BITS: usize = 2048;";
    for (code, others, expected) in [
        ("it(BITS)", bits, vec![Some(1024), Some(2048)]),
        ("it(BITS / 8)", bits, vec![Some(128), Some(256)]),
        // The largest one gives the smallest answer here.
        ("it(4096 - BITS)", bits, vec![Some(2048), Some(3072)]),
        ("let y = BITS; it(&y)", bits, vec![Some(1024), Some(2048)]),
        ("it(BITS as u8)", bits, vec![None]),
        ("it(BITS * x)", bits, vec![None]),
        (
            "it(PATH_MAX)",
            "#[cfg(unix)] pub const PATH_MAX: usize = libc::PATH_MAX;
             #[cfg(windows)] pub const PATH_MAX: usize = 260;",
            vec![None, Some(260)],
        ),
        // It is the same everywhere.
        (
            "it(SIZE)",
            "#[cfg(unix)] pub const SIZE: u8 = 2; #[cfg(windows)] pub const SIZE: u8 = 1 + 1;",
            vec![Some(2)],
        ),
        ("it(SIZE)", "pub static SIZE: u8 = 3;", vec![Some(3)]),
        ("it(SIZE)", "pub static mut SIZE: u8 = 3;", vec![None]),
        // Broken code does not run forever.
        ("it(SIZE)", "pub const SIZE: u8 = SIZE;", vec![None]),
        (
            "it(SIZE)",
            "pub const SIZE: u8 = B + B; pub const B: u8 = SIZE + SIZE;",
            vec![None],
        ),
    ] {
        assert_eq!(numbers(code, others), expected, "{code} {others}");
    }
    // A variable can have several too.
    let variables = "#[cfg(unix)] let y = 1; #[cfg(windows)] let y = 2; it(y + 1)";
    assert_eq!(numbers(variables, ""), [Some(2), Some(3)]);
    let one_is_read = "let y = x; #[cfg(windows)] let y = 2; it(y)";
    assert_eq!(numbers(one_is_read, ""), [None, Some(2)]);
    let one_can_change = "#[cfg(unix)] let mut y = 1; #[cfg(windows)] let y = 2; it(y)";
    assert_eq!(numbers(one_can_change, ""), [None]);
    let of_trait = "trait Sized { const SIZE: u8 = 4; }
         impl Sized for A { const SIZE: u8 = 5; } impl Sized for B {}";
    assert_eq!(number("it(A::SIZE)", of_trait), Some(5));

    // Whoever calls these decides.
    for others in [
        "trait Sized { const SIZE: u8 = 4; } fn g<X: Sized>() { it(X::SIZE); }",
        "fn g<const MAX: usize>() { it(MAX); }",
        "struct S; impl<const MAX: usize> S { fn g() { it(2 * MAX); } }",
    ] {
        assert_eq!(number("", others), None, "{others}");
    }
    let other_function = "fn g<const MAX: usize>() {} fn h() { it(MAX); }";
    assert_eq!(number("", other_function), Some(100));

    // With more than a few, we do not know all of them.
    let many: String = (0..50)
        .map(|size| format!("#[cfg(size = \"{size}\")] pub const SIZE: u32 = {size};"))
        .collect();
    let all = numbers("it(SIZE + SIZE)", &many);
    assert_eq!((all[0], all.len()), (None, 20));
}

/// A function without inputs is like a constant, and an input of a private function is what its
/// calls give.
#[test]
fn a_number_from_a_function() {
    let part = "fn part(n: usize) { it(n) }";
    for (code, others, expected) in [
        ("it(size())", "fn size() -> usize { 512 }", vec![Some(512)]),
        (
            "it(size() * 2)",
            "fn size() -> usize { if is_old() { 1 } else { 2 } }",
            vec![Some(2), Some(4)],
        ),
        (
            "it(size())",
            "fn size() -> usize { if odd() { return 7; } 512 }",
            vec![None],
        ),
        // The macro can have a `return` in it.
        (
            "it(size())",
            "fn size() -> usize { check!(); 512 }",
            vec![None],
        ),
        // In a long chain, we only look at a few.
        (
            "it(a())",
            "fn a() -> u8 { b() } fn b() -> u8 { c() } fn c() -> u8 { 5 }",
            vec![Some(5)],
        ),
        (
            "it(a())",
            "fn a() -> u8 { b() } fn b() -> u8 { c() } fn c() -> u8 { d() } fn d() -> u8 { 5 }",
            vec![None],
        ),
        ("it(size())", "async fn size() -> usize { 512 }", vec![None]),
        ("it(size())", "fn size() -> usize { read(512) }", vec![None]),
        ("it(size())", "fn size() -> usize { size() }", vec![None]),
        (
            "it(size(3))",
            "fn size(n: usize) -> usize { 512 }",
            vec![None],
        ),
        ("part(8); part(16)", part, vec![Some(8), Some(16)]),
        ("part(8); part(x)", part, vec![None, Some(8)]),
        (
            "part(8)",
            "fn part(mut n: usize) { n += x; it(n) }",
            vec![None],
        ),
        ("part(8)", "pub fn part(n: usize) { it(n) }", vec![None]),
        ("part(8); run(part)", part, vec![None]),
    ] {
        assert_eq!(numbers(code, others), expected, "{code} {others}");
    }
}

/// Nobody can send that, so it is a maximum. Its size has nothing to do with a constant that has
/// the same name.
#[test]
fn a_generic_with_the_name_of_a_constant() {
    let body = "{ let n: u64 = r.read()?; if n > HUGE { return Err(E); } load(n); Ok(()) }";
    finds(
        0,
        &format!("fn f<const HUGE: u64>(r: R) -> Result<(), E> {body}"),
    );
    finds(
        1,
        &format!("fn f<const MAX: u64>(r: R) -> Result<(), E> {body}"),
    );
}

/// Each value of a constant has to be a maximum.
#[test]
fn a_maximum_with_several_values() {
    let small = "#[cfg(unix)] const MOST: u64 = 10; #[cfg(windows)] const MOST: u64 = 20;";
    let huge = "#[cfg(unix)] const MOST: u64 = 10; #[cfg(windows)] const MOST: u64 = u64::MAX;";
    let bodies = [
        "if n > MOST { return Err(E); } load(n);",
        "load(n.min(MOST));",
        "let most = MOST; if n > most * 2 { return Err(E); } load(n);",
    ];
    each(0, small, &bodies);
    each(1, huge, &bodies);
    finds(
        0,
        &format!(
            "{small} fn f(r: R) -> Result<(), E> {{
                 let n: i64 = r.read(); load(n.clamp(MOST, 100) as u64); Ok(()) }}"
        ),
    );
}
