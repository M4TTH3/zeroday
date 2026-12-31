//! Checks what a rule can ask about how small or large a number is, and how long a text is.

mod support;

use support::{in_time, run_once};
use zeroday::check;
use zeroday::sdk::{
    Code, Findings, Maximum, Minimum, Plugin, ProjectCx, Taint, call, value_of, web_request_params,
};

/// What all tests have next to their own code.
const LIB: &str = "
    pub const MIN: u64 = 5; pub const MAX: u64 = 100;
    struct Row { size: u64, change: i64, name: String, other: String, rows: Vec<u8> }
    pub fn it(value: u64) {} fn list(value: &[u8]) {}";

/// What we know about the input of the first `it(..)`, or about the length of the one of
/// `list(..)`. `5 by MIN` is for at least 5, because of a comparison with `MIN`.
fn least(body: &str, others: &str) -> String {
    ask(body, others, |cx, at| {
        let is_here = |one: &Minimum| one.uses().contains(&at) || one.lists().contains(&at);
        let all: Vec<Minimum> = in_time(|| cx.minimums())
            .into_iter()
            .filter(is_here)
            .collect();
        let number = all.iter().filter_map(Minimum::number).max();
        let number = number.map(|number| number.to_string());
        let not_zero = || {
            all.iter()
                .any(Minimum::is_not_zero)
                .then(|| "not zero".to_owned())
        };
        let by = all.iter().flat_map(|one| one.by().to_vec());
        with_by(number.or_else(not_zero), by.map(Code::text).collect())
    })
}

/// The same for the maximum. `99 below MAX` is for less than `MAX`.
fn most(body: &str, others: &str) -> String {
    ask(body, others, |cx, at| {
        let is_here = |one: &Maximum| one.uses().contains(&at) || one.lists().contains(&at);
        let all: Vec<Maximum> = in_time(|| cx.maximums())
            .into_iter()
            .filter(is_here)
            .collect();
        let number = all.iter().filter_map(Maximum::number).min();
        let by = all.iter().flat_map(|one| {
            let sign = if one.is_less() { "<" } else { "" };
            one.by()
                .iter()
                .map(move |by| format!("{sign}{}", by.text()))
        });
        with_by(number.map(|number| number.to_string()), by.collect())
    })
}

fn with_by<T: AsRef<str>>(number: Option<String>, by: Vec<T>) -> String {
    let mut by: Vec<&str> = by.iter().map(T::as_ref).collect();
    by.sort_unstable();
    by.dedup();
    let by = (!by.is_empty()).then(|| format!("by {}", by.join(" ")));
    let all: Vec<String> = number.into_iter().chain(by).collect();
    if all.is_empty() {
        "-".to_owned()
    } else {
        all.join(" ")
    }
}

fn ask(body: &str, others: &str, say: fn(&ProjectCx, Code) -> String) -> String {
    let code = format!(
        "{LIB} {others}
         fn f(mut n: u64, mut m: u64, mut i: i64, a: bool, mut xs: Vec<u8>, mut row: Row, x: Unknown)
             -> Result<(), E> {{ {body} Ok(()) }}"
    );
    let found = run_once(&[("src/lib.rs", &code)], move |cx, out| {
        let calls = cx.find(|code| code.is_call() && matches!(code.name(), "it" | "list"));
        if let Some(value) = calls.first().and_then(|call| call.arg(0)) {
            out.report(value, say(&cx, value.unwrapped()));
        }
    });
    found[0].message().to_owned()
}

#[track_caller]
fn each(say: fn(&str, &str) -> String, others: &str, pairs: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (body, expected) in pairs {
        let said = say(body, others);
        if said != *expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_number_with_a_minimum() {
    each(
        least,
        "",
        &[
            ("if n == 0 { return Err(E); } it(n);", "1"),
            ("if 0 == n { return Err(E); } it(n);", "1"),
            ("if n != 0 { it(n); }", "1"),
            ("if n > 0 { it(n); }", "1 by 0"),
            ("if n >= 1 { it(n); }", "1 by 1"),
            ("if n < MIN { return Err(E); } it(n);", "5 by MIN"),
            ("if n <= MIN { return Err(E); } it(n);", "6 by MIN"),
            ("if MIN > n { return Err(E); } it(n);", "5 by MIN"),
            ("if n < m { return Err(E); } it(n);", "by m"),
            // Something is smaller, and nothing is smaller than zero.
            ("if n <= m { return Err(E); } it(n);", "1 by m"),
            ("if n == 7 { it(n); }", "7 by 7"),
            ("if a || n == 0 { return Err(E); } it(n);", "1"),
            ("if a && n > 3 { it(n); }", "4 by 3"),
            ("assert!(n > 0); it(n);", "1 by 0"),
            ("ensure!(n != 0, \"none\"); it(n);", "1"),
            ("assert_ne!(n, 0); it(n);", "1"),
            ("assert_ne!(n, 0, \"none in {a}\"); it(n);", "1"),
            ("assert_eq!(n, 4); it(n);", "4 by 4"),
            (
                "if !(1..=MAX).contains(&n) { return Err(E); } it(n);",
                "1 by 1",
            ),
            ("while n == 0 { return Err(E); } it(n);", "1"),
            ("while n > 0 { it(n); n -= 1; }", "1 by 0"),
            ("let ok = n != 0; if ok { it(n); }", "1"),
            ("if n == 0 { n = 1; } it(n);", "1"),
            ("if n < MIN { n = MIN; } it(n);", "5 by MIN"),
            ("if n <= MIN { n = MIN; } it(n);", "5 by MIN"),
            ("it(n.max(1));", "1 by 1 n"),
            ("it(std::cmp::max(n, 2));", "2 by 2 n"),
            ("it(n.clamp(3, MAX));", "3 by 3"),
            ("it(n.saturating_add(1));", "1 by 1"),
            ("it(xs.len() + 1);", "1 by 1"),
            ("it(xs.len() as u64 + 1);", "1 by 1"),
            ("it(n | 1);", "1 by 1"),
            ("if row.size == 0 { return Err(E); } it(row.size);", "1"),
            ("if n == 0 { return Err(E); } n += m; it(n);", "1"),
            ("for i in 0..n { it(n); }", "1 by 0"),
            ("for i in 3..=n { it(n); }", "3 by 3"),
            ("for i in 5..n { it(i); }", "5 by 5"),
            ("(0..n).map(|i| it(n));", "1 by 0"),
        ],
    );
}

#[test]
fn these_are_no_minimum() {
    each(
        least,
        "",
        &[
            ("it(n);", "-"),
            ("if n == 0 { it(n); }", "0 by 0"),
            ("if n != 3 { it(n); }", "-"),
            ("if n != m { it(n); }", "-"),
            ("if n > 9 { return Err(E); } it(n);", "-"),
            // On another way.
            ("if a { if n == 0 { return Err(E); } } it(n);", "-"),
            ("if a && n == 0 { return Err(E); } it(n);", "-"),
            ("if n == 0 { warn!(\"none\"); } it(n);", "-"),
            ("if n == 0 { n = m; } it(n);", "-"),
            ("if n == 0 { n = 0; } it(n);", "-"),
            ("if n < MIN { n = 3; } it(n);", "-"),
            ("if n == 0 { if a { n = 1; } } it(n);", "-"),
            ("while n == 0 { if a { break; } } it(n);", "-"),
            ("while n > 0 { n -= 1; it(n); }", "-"),
            ("let ok = n != 0; it(n);", "-"),
            ("debug_assert!(n > 0); it(n);", "-"),
            ("debug_assert_ne!(n, 0); it(n);", "-"),
            (
                "#[cfg(debug_assertions)] if n == 0 { return Err(E); } it(n);",
                "-",
            ),
            // For another number.
            ("if m == 0 { return Err(E); } it(n);", "-"),
            ("if n == 0 { return Err(E); } it(m);", "-"),
            ("if n == 0 { return Err(E); } n = m; it(n);", "-"),
            ("if n == 0 { return Err(E); } n -= 1; it(n);", "-"),
            ("if n == 0 { return Err(E); } n /= 2; it(n);", "-"),
            ("if n == 0 { return Err(E); } n *= m; it(n);", "-"),
            ("if n == 0 { return Err(E); } change(&mut n); it(n);", "-"),
            ("if n == 0 { return Err(E); } let n = m; it(n);", "-"),
            (
                "if row.size == 0 { return Err(E); } row = other(); it(row.size);",
                "-",
            ),
            ("if n == 0 { return Err(E); } loop { it(n); n -= 1; }", "-"),
            ("it(n); if n == 0 { return Err(E); }", "-"),
            ("let least = n.max(1); it(n);", "-"),
            ("for i in 0..n { } it(n);", "-"),
            ("for i in 0..=n { it(n); }", "0 by 0"),
            ("for i in 0..m { it(n); }", "-"),
            // `u64::MAX + 1` is zero.
            ("it(n + 1);", "-"),
            ("it(n - 1);", "-"),
            ("it(n.max(m));", "by m n"),
        ],
    );
}

/// In `n > 0 && m / n > 5`, the division only runs if the first part is true.
#[test]
fn a_check_in_the_same_condition() {
    each(
        least,
        "",
        &[
            ("if n != 0 && it(n) { }", "1"),
            ("if a && n != 0 && a && it(n) { }", "1"),
            ("if n == 0 || it(n) { }", "1"),
            ("if a || n == 0 || a || it(n) { }", "1"),
            ("let ok = n != 0 && it(n);", "1"),
            ("n != 0 && a && (a || it(n));", "1"),
            ("while n > 0 && it(n) { n -= 1; }", "1 by 0"),
            ("match m { k if n != 0 && it(n) => {} _ => {} }", "1"),
            ("(n != 0).then(|| it(n));", "1"),
            ("(a && n != 0).then(|| it(n));", "1"),
            ("if it(n) && n != 0 { }", "-"),
            ("if n != 0 || it(n) { }", "0 by 0"),
            ("if n == 0 && it(n) { }", "0 by 0"),
            ("if (n != 0 && a) || it(n) { }", "-"),
            ("if (n != 0 || a) && it(n) { }", "-"),
            ("if a || n != 0 && a { it(n); }", "-"),
            ("if n != 0 && { n = m; true } && it(n) { }", "-"),
            ("(n != 0).then(|| a); it(n);", "-"),
            ("(n == 0).then(|| it(n));", "0 by 0"),
            ("(n != 0).then_some(it(n));", "-"),
        ],
    );
    each(
        most,
        "",
        &[
            ("while n < xs.len() && it(n) { n += 1; }", "by <xs.len()"),
            (
                "if n >= xs.len() || it(n) { return Err(E); }",
                "by <xs.len()",
            ),
        ],
    );
    let many = format!("if n != 0 {} && it(n) {{ }}", "&& a ".repeat(100));
    assert_eq!(least(&many, ""), "-");
}

/// Without a type, we take it for a number without a sign.
#[test]
fn a_minimum_of_a_number_with_a_sign() {
    each(
        least,
        "",
        &[
            ("if i == 0 { return Err(E); } it(i);", "not zero"),
            ("if i > 0 { it(i); }", "1 by 0"),
            ("if i < 0 { return Err(E); } it(i);", "0 by 0"),
            ("if i > -1 { it(i); }", "by -1"),
            ("if i <= n as i64 { return Err(E); } it(i);", "by n as i64"),
            // Two and minus two are zero.
            ("if i == 0 { return Err(E); } i += 2; it(i);", "-"),
            ("if i <= 0 { return Err(E); } i += j; it(i);", "-"),
            ("if i as u64 > 5 { it(i); }", "not zero"),
            ("if i.abs() > 5 { it(i.abs()); }", "6 by 5"),
            ("if i == 0 { return Err(E); } it(i as u64);", "-"),
            ("if i == 0 { return Err(E); } let k = i as u64; it(k);", "1"),
            (
                "if i <= 0 { return Err(E); } let k = i as u64; it(k);",
                "1 by 0",
            ),
            ("let k = x.count; if k == 0 { return Err(E); } it(k);", "1"),
        ],
    );
}

/// A number is a part of the one that somebody asked about.
#[test]
fn a_minimum_of_a_part() {
    each(
        least,
        "",
        &[
            ("if n * m == 0 { return Err(E); } it(n);", "1"),
            ("if n * 4 >= 9 { it(n); }", "3"),
            ("if n * m >= 9 { it(n); }", "1"),
            ("if n / 4 == 0 { return Err(E); } it(n);", "4"),
            ("if n / 4 >= 2 { it(n); }", "8 by 2"),
            ("if n / m >= 2 { it(n); }", "2 by 2"),
            ("if n >> 3 != 0 { it(n); }", "1"),
            ("if n % 8 == 0 { return Err(E); } it(n);", "1"),
            ("if n & 4 != 0 { it(n); }", "1"),
            ("if n.min(m) > 3 { it(m); }", "4 by 3"),
            ("if n + 2 < 9 { return Err(E); } it(n);", "7"),
            ("if n + 2 > MIN { it(n); }", "4"),
            ("if n.saturating_sub(m) > 3 { it(n); }", "4 by 3"),
            ("if n.saturating_sub(2) > 3 { it(n); }", "6 by 3"),
            ("if n as usize > 3 { it(n); }", "4 by 3"),
            ("if u128::from(n) > 3 { it(n); }", "4 by 3"),
            (
                "let all = n * 4; if all == 0 { return Err(E); } it(n);",
                "1",
            ),
            // This says nothing about it.
            ("if n + m > 9 { it(n); }", "-"),
            ("if n + 9 > MIN { it(n); }", "-"),
            ("if n + m != 0 { it(n); }", "-"),
            ("if n - m > 9 { it(n); }", "-"),
            ("if n.saturating_sub(m) > 3 { it(m); }", "-"),
            ("if n.max(m) > 3 { it(n); }", "-"),
            ("if n | m != 0 { it(n); }", "-"),
            ("if n as u8 > 3 { it(n); }", "1"),
            (
                "let all = n * 4; n = m; if all == 0 { return Err(E); } it(n);",
                "-",
            ),
            (
                "let all = n * 4; n -= 1; if all == 0 { return Err(E); } it(n);",
                "-",
            ),
        ],
    );
}

#[test]
fn a_match_can_make_sure_of_a_minimum() {
    each(
        least,
        "",
        &[
            ("match n { 0 => return Err(E), _ => {} } it(n);", "1"),
            ("match n { 0 => {} _ => it(n) }", "1"),
            ("match n { 0 => {} k => it(k) }", "1"),
            ("match n { 0 | 1 => {} k => it(k) }", "1"),
            ("match n { 0..=9 => {} k => it(k) }", "10 by 9"),
            ("match n { 0..9 => {} k => it(k) }", "9 by 9"),
            ("match n { 3.. => it(n), _ => {} }", "3 by 3"),
            ("match n { 3..=9 | 7 => it(n), _ => {} }", "3 by 3"),
            ("match n { k if k == 0 => return Err(E), k => it(k) }", "1"),
            (
                "match n == 0 { true => return Err(E), false => it(n) }",
                "1",
            ),
            ("if let 0 = n { return Err(E); } it(n);", "1"),
            ("if matches!(n, 0) { return Err(E); } it(n);", "1"),
            (
                "match xs.len() { 0 => return Err(E), _ => it(xs.len()) }",
                "1",
            ),
            ("match n { 0 => warn!(\"none\"), _ => {} } it(n);", "-"),
            ("match n { 0 if a => return Err(E), _ => {} } it(n);", "-"),
            ("match n { 0 => it(n), _ => {} }", "0 by 0"),
            ("match n { 5 => {} _ => it(n) }", "-"),
            ("match n { 3..=9 => {} _ => it(n) }", "-"),
            ("match m { 0 => return Err(E), _ => {} } it(n);", "-"),
            (
                "match n { #[cfg(unix)] 0 => return Err(E), _ => {} } it(n);",
                "-",
            ),
            ("match i { 0..=9 => {} _ => it(i) }", "-"),
        ],
    );
}

#[test]
fn a_list_that_is_not_empty() {
    each(
        least,
        "impl Row { fn is_empty(&self) -> bool { a() } fn len(&self) -> usize { b() } }",
        &[
            ("if xs.is_empty() { return Err(E); } it(xs.len());", "1"),
            ("if !xs.is_empty() { it(xs.len()); }", "1"),
            ("if xs.is_empty() { return Err(E); } list(&xs);", "1"),
            ("if xs.len() < 3 { return Err(E); } list(&xs);", "3 by 3"),
            (
                "if xs.is_empty() { return Err(E); } xs.push(4); xs.sort(); list(&xs);",
                "1",
            ),
            (
                "if xs.is_empty() { return Err(E); } xs[0] = 4; list(&xs);",
                "1",
            ),
            (
                "if row.rows.is_empty() { return Err(E); } list(&row.rows);",
                "1",
            ),
            (
                "let n = xs.len(); if xs.is_empty() { return Err(E); } it(n);",
                "1",
            ),
            (
                "let n = xs.len() as u64; assert!(!xs.is_empty()); it(n);",
                "1",
            ),
            (
                "let all = xs.len(); if all == 0 { return Err(E); } list(&xs);",
                "1",
            ),
            ("for x in 0..xs.len() { list(&xs); }", "1 by 0"),
            // It is empty, or can be.
            ("if xs.is_empty() { it(xs.len()); }", "-"),
            ("if xs.is_empty() { warn!(\"none\"); } list(&xs);", "-"),
            (
                "if xs.is_empty() { return Err(E); } xs.pop(); list(&xs);",
                "-",
            ),
            (
                "if xs.is_empty() { return Err(E); } xs.clear(); it(xs.len());",
                "-",
            ),
            (
                "if xs.is_empty() { return Err(E); } fill(&mut xs); list(&xs);",
                "-",
            ),
            ("if xs.is_empty() { return Err(E); } list(&row.rows);", "-"),
            (
                "let n = xs.len(); xs = other(); if xs.is_empty() { return Err(E); } it(n);",
                "-",
            ),
            (
                "let n = xs.len() / 2; if xs.is_empty() { return Err(E); } it(n);",
                "-",
            ),
            // This one can mean anything.
            ("if row.is_empty() { return Err(E); } it(row.len());", "-"),
        ],
    );
}

#[test]
fn a_function_can_make_sure_of_a_minimum() {
    let helpers = "
        fn check(n: u64) -> Result<(), E> { if n == 0 { return Err(E); } Ok(()) }
        fn check_with(n: u64, least: u64) -> Result<(), E> { if n < least { return Err(E); } Ok(()) }
        fn is_some(n: u64) -> bool { n != 0 }
        fn is_none(n: u64) -> bool { n == 0 }
        fn has_rows(row: &Row) -> bool { !row.rows.is_empty() }
        fn needs_rows(rows: &[u8]) -> Result<(), E> { if rows.is_empty() { return Err(E); } Ok(()) }
        fn needs_two(n: u64) { assert!(n >= 2); }
        impl Row { fn check(&self) -> Result<(), E> { if self.change == 0 { return Err(E); } Ok(()) } }
        fn also(n: u64) -> Result<(), E> { check(n) }
        fn only_logs(n: u64) -> Result<(), E> { if n == 0 { warn!(\"none\"); } Ok(()) }
        fn sometimes(n: u64, a: bool) -> Result<(), E> { if a && n == 0 { return Err(E); } Ok(()) }
        fn less(mut n: u64) -> Result<(), E> { n += 1; if n == 0 { return Err(E); } Ok(()) }
        #[cfg(unix)] fn on_unix(n: u64) -> Result<(), E> { check(n) }
        #[cfg(windows)] fn on_unix(n: u64) -> Result<(), E> { Ok(()) }";
    each(
        least,
        helpers,
        &[
            ("check(n)?; it(n);", "1"),
            ("also(n)?; it(n);", "1"),
            ("check(n).unwrap(); it(n);", "1"),
            ("if check(n).is_err() { return Err(E); } it(n);", "1"),
            ("check_with(n, 3)?; it(n);", "3 by 3"),
            ("check_with(n, m)?; it(n);", "by m"),
            ("if is_some(n) { it(n); }", "1"),
            ("if is_none(n) { return Err(E); } it(n);", "1"),
            ("if has_rows(&row) { it(row.rows.len()); }", "1"),
            ("if has_rows(&row) { list(&row.rows); }", "1"),
            ("needs_rows(&xs)?; list(&xs);", "1"),
            ("needs_rows(&row.rows)?; it(row.rows.len());", "1"),
            ("needs_two(n); it(n);", "2 by 2"),
            ("row.check()?; it(row.change);", "not zero"),
            // Nobody looks at the error.
            ("check(n); it(n);", "-"),
            ("let _ = check(n); it(n);", "-"),
            ("check(n).ok(); it(n);", "-"),
            ("if let Err(e) = check(n) { log(e); } it(n);", "-"),
            ("check(m)?; it(n);", "-"),
            ("check(n)?; n = m; it(n);", "-"),
            ("if is_none(n) { it(n); }", "0 by 0"),
            ("only_logs(n)?; it(n);", "-"),
            ("sometimes(n, a)?; it(n);", "-"),
            ("less(n)?; it(n);", "-"),
            ("on_unix(n)?; it(n);", "-"),
        ],
    );
}

#[test]
fn a_maximum_says_how_large_it_is() {
    each(
        most,
        "fn check(n: u64) -> Result<(), E> { if n > u32::MAX as u64 { return Err(E); } Ok(()) }",
        &[
            ("if n > MAX { return Err(E); } it(n);", "100 by MAX"),
            ("if n >= MAX { return Err(E); } it(n);", "99 by <MAX"),
            ("if n > m { return Err(E); } it(n);", "by m"),
            ("if n >= m { return Err(E); } it(n);", "by <m"),
            ("if n >= MAX { n = MAX; } it(n);", "100 by MAX"),
            ("if n >= MAX { n = 3; } it(n);", "99 by <MAX"),
            // Large ones too.
            (
                "if n > u32::MAX as u64 { return Err(E); } it(n);",
                "4294967295 by u32::MAX as u64",
            ),
            ("check(n)?; it(n);", "4294967295 by u32::MAX as u64"),
            ("if n >> 32 != 0 { return Err(E); } it(n);", "4294967295"),
            ("it(n % 8);", "7 by <8 n"),
            ("it(n.min(MAX));", "100 by MAX n"),
            // It is not `MAX`, but nearly.
            ("if n - 5 > MAX { return Err(E); } it(n);", "105"),
            ("if n / 10 > 40 { return Err(E); } it(n);", "409"),
            ("if n / m > 40 { return Err(E); } it(n);", "-"),
            // This can be too large for the type.
            ("if n * 4 > MAX { return Err(E); } it(n);", "-"),
            (
                "if n.saturating_mul(4) > MAX { return Err(E); } it(n);",
                "100 by MAX",
            ),
            ("if n - 5 > m { return Err(E); } it(n);", "-"),
            ("match n { 0..=9 => it(n), _ => {} }", "9 by 9"),
            ("match n { 0..9 => it(n), _ => {} }", "8 by <9"),
            ("match n { 9.. => {} _ => it(n) }", "8 by <9"),
            ("if xs.is_empty() { it(xs.len()); }", "0"),
        ],
    );
}

/// With `let size = n.min(m);`, it has the same maximum in `size`.
#[test]
fn a_variable_gets_the_maximum() {
    each(
        most,
        "",
        &[
            ("let k = n.min(m); it(k);", "by m n"),
            ("let k = std::cmp::min(n, m); it(k);", "by m n"),
            ("let k = n % 8; it(k);", "7 by <8 n"),
            ("let k = (n % 8) as usize; it(k);", "7 by <8 n"),
            ("let k = n.min(MAX) / 2; it(k);", "100 by MAX n"),
            ("let k; k = n.min(MAX); it(k);", "100 by MAX n"),
            ("n = n.min(MAX); it(n);", "100 by MAX"),
            (
                "let k = n.min(MAX); let l = k; let j = l; it(j);",
                "100 by MAX n",
            ),
            (
                "if n > MAX { return Err(E); } let k = n; it(k);",
                "100 by MAX",
            ),
            (
                "if n > MAX { return Err(E); } let k = n as usize; n = m; it(k);",
                "100 by MAX",
            ),
            (
                "let k = usize::try_from(n.min(MAX))?; it(k);",
                "100 by MAX n",
            ),
            ("let k = { log(); n.min(MAX) }; it(k);", "100 by MAX n"),
            // `200 as i8` is less than zero.
            ("let k = n.min(200) as i8; it(k);", "-"),
            ("let mut k = n.min(MAX); k -= 1; it(k);", "100 by MAX n"),
            ("let k = n.min(m); m += 9; it(k);", "by m n"),
            ("loop { let k = n.min(m); it(k); m -= k; }", "by m n"),
            // It is another one by then, or the other number is.
            ("let k = n.min(MAX); it(n);", "-"),
            ("let k = n.min(MAX) + m; it(k);", "-"),
            ("let k = n.min(MAX) * 2; it(k);", "-"),
            ("let k = m - n.min(MAX); it(k);", "-"),
            ("let k = 9 / n.min(MAX); it(k);", "-"),
            ("let k = f(n.min(MAX)); it(k);", "-"),
            ("let k = Some(n.min(MAX)).unwrap_or(m); it(k);", "-"),
            ("let mut k = n.min(MAX); k = m; it(k);", "-"),
            ("let mut k = n.min(MAX); k += m; it(k);", "-"),
            ("let k = if a { n.min(MAX) } else { m }; it(k);", "-"),
            ("if a { n = n.min(MAX); } it(n);", "-"),
            ("let k = n.min(m); m -= 9; it(k);", "by n"),
            ("let k = n.min(m); m = 0; let l = k; it(l);", "by n"),
            ("n = m.min(n + 1); it(n);", "by m"),
            (
                "#[cfg(unix)] let k = n.min(MAX); #[cfg(windows)] let k = n; it(k);",
                "-",
            ),
        ],
    );
    each(
        least,
        "",
        &[
            ("let k = n.max(1); it(k);", "1 by 1 n"),
            ("let k = n.max(1) as usize; it(k);", "1 by 1 n"),
            ("if n == 0 { return Err(E); } let k = n; it(k);", "1"),
            ("n = n.max(1); it(n);", "1 by 1"),
            ("let k = xs.len() + 1; it(k);", "1 by 1"),
            (
                "let k = xs.len().max(1); n = m / k; it(k);",
                "1 by 1 xs.len()",
            ),
            ("let k = n.max(m); m -= 1; it(k);", "by m n"),
            ("let k = n.max(m); m += 1; it(k);", "by n"),
            ("let k = n.max(1) / 2; it(k);", "-"),
            ("let k = n.max(1) - 1; it(k);", "-"),
            ("let k = n.max(1) as u8; it(k);", "-"),
            ("let k = n.max(256) % 256; it(k);", "-"),
            ("let mut k = n.max(1); k -= 1; it(k);", "-"),
            ("let k = n.max(1).min(m); it(k);", "-"),
        ],
    );
}

/// The `i` in `for i in 0..xs.len()`.
#[test]
fn a_loop_over_a_range() {
    each(
        most,
        "",
        &[
            ("for k in 0..xs.len() { it(k); }", "by <xs.len()"),
            ("for k in 0..=n { it(k); }", "by n"),
            ("for k in 0..10 { it(k); }", "9 by <10"),
            ("for k in (0..n).rev() { it(k); }", "by <n"),
            ("for k in (0..n).rev().step_by(2) { it(k); }", "by <n"),
            ("(0..n).map(|k| it(k));", "by <n"),
            ("(0..n).filter(|k| *k > 3).for_each(|k| it(k));", "by <n"),
            (
                "for k in 0..xs.len() { xs.swap(k, 0); it(k); }",
                "by <xs.len()",
            ),
            ("for k in 0..xs.len() { xs[k] = 3; it(k); }", "by <xs.len()"),
            ("for k in 0..n { let l = k; it(l); }", "by <n"),
            ("for k in 0.. { it(k); }", "-"),
            ("for k in n..m { it(n); }", "by <m"),
            ("for k in 0..n { it(n); }", "-"),
            ("for k in xs { it(k); }", "-"),
            ("for (k, l) in (0..n).zip(0..m) { it(k); }", "-"),
            ("for k in (0..n).map(|k| k * 9) { it(k); }", "-"),
            ("for k in 0..xs.len() { xs.pop(); it(k); }", "-"),
            ("for mut k in 0..n { k += m; it(k); }", "-"),
            ("for k in 0..n { let k = m; it(k); }", "-"),
        ],
    );
}

#[test]
fn a_text_with_a_maximum() {
    let helpers = "
        fn check(name: &str) -> Result<(), E> { if name.len() > 100 { return Err(E); } Ok(()) }
        fn is_short(name: &str) -> bool { name.chars().count() <= 20 }
        fn check_row(row: &Row) -> Result<(), E> { check(&row.name)?; Ok(()) }
        fn only_logs(name: &str) -> Result<(), E> { if name.len() > 100 { warn!(\"long\"); } Ok(()) }";
    each(
        most,
        helpers,
        &[
            (
                "if xs.len() > 100 { return Err(E); } list(&xs);",
                "100 by 100",
            ),
            (
                "if row.name.len() > 100 { return Err(E); } list(&row.name);",
                "100 by 100",
            ),
            (
                "if row.name.chars().count() > 9 { return Err(E); } list(&row.name);",
                "9 by 9",
            ),
            (
                "let all = xs.len(); if all > 100 { return Err(E); } list(&xs);",
                "100 by 100",
            ),
            ("check(&row.name)?; list(&row.name);", "100 by 100"),
            ("check_row(&row)?; list(&row.name);", "100 by 100"),
            (
                "if !is_short(&row.name) { return Err(E); } list(&row.name);",
                "20 by 20",
            ),
            ("list(&xs[..9]);", "9 by 9"),
            ("list(&xs[..=9]);", "10"),
            ("list(xs.get(..9)?);", "9 by 9"),
            ("let short = &xs[..9]; list(short);", "9 by 9"),
            ("let short = xs[..9].to_vec(); list(&short);", "9 by 9"),
            ("xs.truncate(9); list(&xs);", "9 by 9"),
            (
                "if xs.len() > 100 { xs.truncate(100); } xs.sort(); list(&xs);",
                "-",
            ),
            (
                "if xs.len() > 9 { return Err(E); } let ys = xs.clone(); list(&ys);",
                "9 by 9",
            ),
            (
                "if xs.len() > 9 { return Err(E); } xs.pop(); list(&xs);",
                "9 by 9",
            ),
            ("match xs.len() { 0..=9 => list(&xs), _ => {} }", "9 by 9"),
            // It can be longer.
            ("list(&xs);", "-"),
            ("list(&xs[2..]);", "-"),
            ("if xs.len() > 9 { return Err(E); } list(&row.rows);", "-"),
            (
                "if xs.len() > 9 { return Err(E); } xs.push(1); list(&xs);",
                "-",
            ),
            (
                "if xs.len() > 9 { return Err(E); } xs = other(); list(&xs);",
                "-",
            ),
            ("if xs.len() > 9 { warn!(\"long\"); } list(&xs);", "-"),
            ("if xs.len() < 9 { return Err(E); } list(&xs);", "-"),
            ("xs.truncate(9); xs.extend(ys); list(&xs);", "-"),
            ("let short = &xs[..9]; list(&xs);", "-"),
            ("let _ = check(&row.name); list(&row.name);", "-"),
            ("only_logs(&row.name)?; list(&row.name);", "-"),
            ("check(&row.name)?; list(&row.other);", "-"),
        ],
    );
}

/// A long pattern of a visitor.
struct LongPattern;

impl Plugin for LongPattern {
    fn id(&self) -> &'static str {
        "long-pattern"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let taint = Taint::new()
            .source(web_request_params())
            .sink(call("regex::Regex::new").arg(0))
            .sink(call("regex::RegexSet::new").arg(0))
            .cleaned_by(value_of(in_time(|| cx.limited_texts())));
        for route in cx.taint(taint) {
            out.report_route(&route, "a long pattern");
        }
    }
}

#[test]
fn a_short_text_of_a_visitor() {
    for (count, body) in [
        (
            0,
            "if s.pattern.len() > 200 { return; } regex::Regex::new(&s.pattern);",
        ),
        (
            0,
            "if check(&s.pattern).is_err() { return; } regex::Regex::new(&s.pattern);",
        ),
        (0, "s.pattern.truncate(200); regex::Regex::new(&s.pattern);"),
        (
            0,
            "let p: String = s.pattern.chars().take(200).collect(); regex::Regex::new(&p);",
        ),
        (
            0,
            "if s.pattern.len() > 200 { return; } let p = s.pattern.trim(); regex::Regex::new(p);",
        ),
        (
            0,
            "if s.pattern.len() > 200 { return; } let p = s.pattern; regex::Regex::new(&p);",
        ),
        // A list counts like a text.
        (
            0,
            "if s.all.len() > 20 { return; } regex::RegexSet::new(&s.all);",
        ),
        (0, "s.all.truncate(20); regex::RegexSet::new(&s.all);"),
        (1, "regex::RegexSet::new(&s.all);"),
        (
            1,
            "if s.all.len() > s.most { return; } regex::RegexSet::new(&s.all);",
        ),
        (1, "regex::Regex::new(&s.pattern);"),
        (1, "check(&s.pattern); regex::Regex::new(&s.pattern);"),
        (
            1,
            "if s.name.len() > 200 { return; } regex::Regex::new(&s.pattern);",
        ),
        // It gets longer again, or nobody looks at it in each case.
        (
            1,
            "if s.pattern.len() > 200 { return; } s.pattern.push_str(&s.name); regex::Regex::new(&s.pattern);",
        ),
        (
            1,
            "if s.most > 5 { if s.pattern.len() > 200 { return; } } regex::Regex::new(&s.pattern);",
        ),
        (
            1,
            "#[cfg(windows)] if s.pattern.len() > 200 { return; } regex::Regex::new(&s.pattern);",
        ),
        // Somebody sent this too, or it is nearly everything.
        (
            1,
            "if s.pattern.len() > s.most { return; } regex::Regex::new(&s.pattern);",
        ),
        (
            1,
            "if s.pattern.len() > u32::MAX as usize { return; } regex::Regex::new(&s.pattern);",
        ),
        (
            1,
            "if s.pattern.is_empty() { return; } regex::Regex::new(&s.pattern);",
        ),
    ] {
        let code = format!(
            "struct Search {{ pattern: String, name: String, all: Vec<String>, most: usize }}
             fn check(text: &str) -> Result<(), E> {{ if text.len() > 50 {{ return Err(E); }} Ok(()) }}
             async fn find(axum::extract::Query(mut s): axum::extract::Query<Search>) {{ {body} }}"
        );
        let found = check(LongPattern).file("src/lib.rs", &code).run();
        assert_eq!(found.len(), count, "{body}");
    }
}

/// Each variable leads to the next two, and each loop has the end of the one around it.
#[test]
fn many_variables_do_not_take_forever() {
    let copies: String = (1..100)
        .map(|k| format!("let k{k} = k{}.min(k{});", k - 1, k - 1))
        .collect();
    let checks = "if n == 0 { return Err(E); } let c = n; it2(c, n);".repeat(300);
    let loops: String = (1..40)
        .map(|k| format!("for k{k} in 0..k{} {{", k - 1))
        .collect();
    let ends = "}".repeat(39);
    let body = format!("let k0 = n.min(9); {copies} {{ {loops} {ends} }} {checks} it(k99);");
    let said = most(&body, "");
    assert!(said.starts_with("9 by 9 k0 "), "{said}");
}
