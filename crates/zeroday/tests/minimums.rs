//! Checks what a rule can ask about how small or large a number is, and how long a text is.

mod support;

use support::{in_time, run_once};
use zeroday::check;
use zeroday::sdk::{
    Code, Comparison, Findings, Maximum, Minimum, Plugin, ProjectCx, Taint, call, value_of,
    web_request_params,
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

/// The same for the maximum. `99 by <MAX` is for less than `MAX`. A number that can be less than
/// zero has an `or negative`.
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
        let mut said = with_by(number.map(|number| number.to_string()), by.collect());
        if all.iter().any(Maximum::can_be_negative) {
            said += " or negative";
        }
        said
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
         fn f(mut n: u64, mut m: u64, mut i: i64, mut j: i64, w: u16, c: i16, big: u128, a: bool,
             mut xs: Vec<u8>, mut row: Row, q: Mutex<Vec<u8>>, mut b: BytesMut, x: Unknown)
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
            (
                "fn g<const N: usize>() { assert!(N > 0); it(N); }",
                "1 by 0",
            ),
            ("fn g<const N: usize>() { it(N); }", "-"),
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

/// Without a type, it can have one too.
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
            ("if i == 0 { return Err(E); } it(i as u64);", "not zero"),
            ("if i == 0 { return Err(E); } let k = i as u64; it(k);", "1"),
            (
                "if i <= 0 { return Err(E); } let k = i as u64; it(k);",
                "1 by 0",
            ),
            (
                "let k = x.count; if k == 0 { return Err(E); } it(k);",
                "not zero",
            ),
            ("if c == 0 { return Err(E); } it(c);", "not zero"),
            ("if c > 3 { it(c); }", "4 by 3"),
            ("if i == 0 { return Err(E); } i -= 1; it(i);", "-"),
            ("it(i | 1);", "not zero"),
            ("it(i | j);", "-"),
            ("if i * j >= 9 { it(i); }", "not zero"),
            ("if i / j >= 2 { it(i); }", "not zero"),
            // A release build can make a large number out of `i64::MIN / 2 * 3`.
            ("if i * 3 >= 9 { it(i); }", "not zero"),
            // `-1 & 5` is 5, and `-6 % 3` is zero.
            ("if (i & j) >= 2 { it(i); }", "not zero"),
            ("if i % j >= 0 { it(i); }", "-"),
            ("if i.saturating_sub(j) >= 2 { it(i); }", "-"),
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
            ("if n as u8 > 3 { it(n); }", "4 by 3"),
            ("if i as u8 > 3 { it(i); }", "not zero"),
            ("if n as i8 > 3 { it(n); }", "4 by 3"),
            // It can also be the five.
            ("if n.checked_sub(9).unwrap_or(5) > 3 { it(n); }", "-"),
            ("if n.checked_sub(9).unwrap_or(5) > 5 { it(n); }", "15 by 5"),
            ("if n.checked_sub(9).unwrap_or(0) > 3 { it(n); }", "13 by 3"),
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
            ("match n { 0 | 1 | 2 => {} k => it(k) }", "1"),
            ("match n { 7 | 3 | 5 => it(n), _ => {} }", "3 by 3"),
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
            // `1.clamp(3, MAX)` is 3.
            ("it(n.clamp(3, MAX));", "100 by MAX"),
            ("it(n.clamp(3, m));", "by m"),
            ("it(n.clamp(0, m));", "by m n"),
            ("it(i.clamp(0, j));", "by j"),
            ("it(MAX.clamp(3, m));", "100 by m"),
            ("it(MIN.clamp(20, m));", "20 by m"),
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
            ("match n { 0..9 | 9 => it(n), _ => {} }", "9 by 9"),
            ("match n { 0..9 | 4 => it(n), _ => {} }", "8 by <9"),
            ("match n { 0..9 | 12.. => it(n), _ => {} }", "-"),
            ("let 0..=9 = n else { return Err(E); }; it(n);", "9 by 9"),
            (
                "match n.cmp(&9) { Ordering::Greater => {} _ => it(n) }",
                "9 by 9",
            ),
            ("if n.gt(&9) { return Err(E); } it(n);", "9 by 9"),
            // Each character can have 4 bytes.
            ("list(row.name.chars().take(9));", "36"),
            ("list(row.name.bytes().take(9));", "9 by 9"),
            // This is no number.
            ("if x.kind == Kind::Page { it(x.kind); }", "-"),
            ("if x.kind == MAX { it(x.kind); }", "100 by MAX"),
            ("match (n, m) { (0..=9, _) => it(n), _ => {} }", "9 by 9"),
            ("if let true = n > 9 { return Err(E); } it(n);", "9 by 9"),
            ("if let false = n > 9 { it(n); }", "9 by 9"),
            ("if x.part >= 1.0 { return Err(E); } it(x.part);", "-"),
            ("if x.part < 1.0 { it(x.part); }", "by <1.0"),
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
            (
                "let k = n.min(200) as i8; it(k);",
                "200 by 200 n or negative",
            ),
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
            // With 32 bits, `1 << 32` is zero there.
            ("let k = n.max(1) as usize; it(k);", "-"),
            (
                "let k = (w as u32).max(1) as usize; it(k);",
                "1 by 1 w as u32",
            ),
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

/// `minimums` and `maximums` go through the whole project, and `comparisons` goes back from one
/// place. If both know something, it has to be the same. Only after `n += 1` and `n -= 1` they
/// differ, because `minimums` and `maximums` do not think of a number that gets too large for its
/// type there.
#[test]
fn comparisons_say_the_same() {
    let ends = |body: &str| {
        let say = |_: &ProjectCx, at: Code| {
            let known = at.comparisons();
            let least = known.iter().filter_map(Comparison::least).max();
            let most = known.iter().filter_map(Comparison::most).min();
            format!("{least:?} {most:?}")
        };
        let say_all = |cx: &ProjectCx, at: Code| {
            let (least, most) = (in_time(|| cx.minimums()), in_time(|| cx.maximums()));
            let least = least.iter().filter(|one| one.uses().contains(&at));
            let most = most.iter().filter(|one| one.uses().contains(&at));
            let least = least.filter_map(Minimum::number).max();
            let most = most.filter_map(Maximum::number).min();
            format!("{least:?} {most:?}")
        };
        [ask(body, "", say), ask(body, "", say_all)]
    };
    for (body, expected) in [
        (
            "if n < 3 || n > 9 { return Err(E); } it(n);",
            "Some(3) Some(9)",
        ),
        (
            "if i < 3 || i > 9 { return Err(E); } it(i);",
            "Some(3) Some(9)",
        ),
        ("match n { 3 | 5..=9 => it(n), _ => {} }", "Some(3) Some(9)"),
        ("match n { 3..10 => it(n), _ => {} }", "Some(3) Some(9)"),
        (
            "if !(3..=9).contains(&n) { return Err(E); } it(n);",
            "Some(3) Some(9)",
        ),
        ("for k in 3..10 { it(k); }", "Some(3) Some(9)"),
        ("for k in 3..10 { it(k); n -= 1; }", "Some(3) Some(9)"),
        ("(3..10).filter(|&k| it(k));", "Some(3) Some(9)"),
        (
            "let k = n; if n < 3 || n > 9 { return Err(E); } it(k);",
            "Some(3) Some(9)",
        ),
        (
            "let k = w as u32; if w < 3 || w > 9 { return Err(E); } it(k);",
            "Some(3) Some(9)",
        ),
        ("assert_eq!(n, 4); it(n);", "Some(4) Some(4)"),
        ("if n.ge(&3) && n.lt(&10) { it(n); }", "Some(3) Some(9)"),
        (
            "let ok = n >= 3 && n <= 9; if ok { it(n); }",
            "Some(3) Some(9)",
        ),
        (
            "if n < 3 || n > 9 { return Err(E); } n = m; it(n);",
            "None None",
        ),
        (
            "if n < 3 || n > 9 { return Err(E); } fill(&mut n); it(n);",
            "None None",
        ),
        ("if i > 9 { return Err(E); } i -= j; it(i);", "None None"),
        ("if n >= 3 { loop { it(n); n -= 1; } }", "None None"),
        (
            "if n >= 3 { xs.iter().map(|_| { it(n); n -= 1; }); }",
            "None None",
        ),
        (
            "if q.borrow().len() < 3 { return Err(E); } it(q.borrow().len());",
            "None None",
        ),
        (
            "let k = i as usize; if i > 9 { return Err(E); } it(k);",
            "None None",
        ),
        (
            "let k = n as i64; if n < 3 { return Err(E); } it(k);",
            "None None",
        ),
        (
            "if x.part < 3.5 { return Err(E); } it(x.part);",
            "None None",
        ),
    ] {
        assert_eq!(ends(body), [expected; 2], "{body}");
    }
}

/// Something that is known before the last change of the number, or of the other one.
#[test]
fn a_change_in_between() {
    each(
        least,
        "",
        &[
            // The next round has another number.
            ("for k in 0..n { it(n); n /= 2; }", "-"),
            ("for k in 0..xs.len() { it(xs.len()); xs.clear(); }", "-"),
            ("for k in 0..n { it(n); m -= 1; }", "1 by 0"),
            (
                "if n < 5 { return Err(E); } xs.iter().for_each(|x| { it(n); n -= m; });",
                "-",
            ),
            (
                "if n < 5 { return Err(E); } xs.iter().for_each(|x| { it(n); n += 1; });",
                "5 by 5",
            ),
            (
                "if n < 5 { return Err(E); } xs.iter().for_each(|x| { it(n); m -= 1; });",
                "5 by 5",
            ),
            // The part that somebody uses is gone from the list.
            (
                "if b.len() < 4 { return Err(E); } let head = b.split_to(4); list(&b);",
                "-",
            ),
            (
                "if b.len() < 4 { return Err(E); } let size = b.get_u32(); list(&b);",
                "-",
            ),
            (
                "if xs.len() < 4 { return Err(E); } let rest = xs.split_off(2); list(&xs);",
                "-",
            ),
            (
                "if xs.len() < 4 { return Err(E); } let first = xs.first_mut(); list(&xs);",
                "4 by 4",
            ),
            // Nobody knows the type, so this can be less than zero.
            (
                "if x.count < 4 { return Err(E); } x.count += x.more; it(x.count);",
                "-",
            ),
            (
                "if x.count < 4 { return Err(E); } x.count += 2; it(x.count);",
                "4 by 4",
            ),
            // This only makes it longer.
            (
                "if row.name.len() < 4 { return Err(E); } write!(row.name, \"{n}\"); list(&row.name);",
                "4 by 4",
            ),
            // Another thread can empty it.
            (
                "if q.lock().unwrap().is_empty() { return Err(E); } it(q.lock().unwrap().len());",
                "-",
            ),
            (
                "let all = q.lock().unwrap(); if all.is_empty() { return Err(E); } it(all.len());",
                "1",
            ),
        ],
    );
    each(
        most,
        "impl Row { fn fits(&self, n: u64) -> bool { n <= self.size }
             fn is_ok(&self, n: u64) -> bool { n <= MAX } }",
        &[
            (
                "if n > 9 { return Err(E); } xs.iter().for_each(|x| { it(n); n += m; });",
                "-",
            ),
            (
                "if n > 9 { return Err(E); } xs.iter().for_each(|x| { it(n); m += 1; });",
                "9 by 9",
            ),
            (
                "xs.iter().for_each(|x| { if n > 9 { return; } it(n); n += m; });",
                "9 by 9",
            ),
            (
                "let row = &mut row; if row.name.len() > 9 { return Err(E); }
                 match row { Row { name, .. } => { write!(name, \"{n}\"); } } list(&row.name);",
                "-",
            ),
            (
                "let row = &mut row; if row.name.len() > 9 { return Err(E); }
                 match row { Row { name, .. } => { write!(xs, \"{name}\"); } } list(&row.name);",
                "9 by 9",
            ),
            // Here `n` gets the last one.
            ("if n > m { m = 5; n = m; } it(n);", "by m"),
            ("if n > m { n = m; m = 5; } it(n);", "-"),
            // `j` can be less than zero.
            ("if i > 9 { return Err(E); } i -= j; it(i);", "-"),
            ("if i > 9 { return Err(E); } i &= j; it(i);", "-"),
            ("if i > 9 { return Err(E); } i /= j; it(i);", "-"),
            (
                "if i > 9 { return Err(E); } i -= 2; it(i);",
                "9 by 9 or negative",
            ),
            ("if n > 9 { return Err(E); } n -= m; it(n);", "9 by 9"),
            ("if n > 9 { return Err(E); } n &= m; it(n);", "9 by 9"),
            // The change is the last thing that happens here.
            ("let k = n.min(m); m -= it(k);", "by m n"),
            ("let k = n.min(m); m -= 1; it(k);", "by n"),
            // The other side is another number by then.
            ("if n > m { return Err(E); } m += 9; it(n);", "by m"),
            ("if n > m { return Err(E); } m += w; it(n);", "by m"),
            ("if n > m { return Err(E); } m -= 9; it(n);", "-"),
            (
                "if i > j { return Err(E); } j += 9; it(i);",
                "by j or negative",
            ),
            (
                "if i > j { return Err(E); } j += n; it(i);",
                "- or negative",
            ),
            ("if n > m - w { return Err(E); } w += 9; it(n);", "-"),
            ("if n > m - w { return Err(E); } w -= 9; it(n);", "-"),
            ("if n > m { let m = 1_000; n = m; } it(n);", "-"),
            ("if n > m { n = m; } it(n);", "by m"),
            // Nobody knows what happens to the size of the row.
            ("if row.fits(n) { row.size = 0; it(n); }", "-"),
            ("if row.is_ok(n) { row.size = 0; it(n); }", "100 by MAX"),
        ],
    );
    each(
        most,
        "",
        &[
            (
                "if row.name.len() > 9 { return Err(E); } write!(row.name, \"{n}\"); list(&row.name);",
                "-",
            ),
            (
                "if row.name.len() > 9 { return Err(E); } write!(row.other, \"{}\", row.name); list(&row.name);",
                "9 by 9",
            ),
            (
                "if row.name.len() > 9 { return Err(E); } row.name += \"more\"; list(&row.name);",
                "-",
            ),
            (
                "if xs.len() > 9 { return Err(E); } let head = xs.split_off(2); list(&xs);",
                "9 by 9",
            ),
            (
                "if q.lock().unwrap().len() > 9 { return Err(E); } it(q.lock().unwrap().len());",
                "-",
            ),
        ],
    );
}

/// What is left of a maximum after `as i32`, and what `-1` does to it.
#[test]
fn a_cast_can_give_another_number() {
    each(
        most,
        "fn min(a: u64, b: u64) -> u64 { b }",
        &[
            // `-1 as usize` is huge.
            ("let k = i.min(100) as usize; it(k);", "-"),
            (
                "if i > 100 { return Err(E); } let k = i as usize; it(k);",
                "-",
            ),
            (
                "let k = i as usize; if i > 100 { return Err(E); } it(k);",
                "-",
            ),
            (
                "let k = i as usize; if i < 0 || i > 100 { return Err(E); } it(k);",
                "100 by 100",
            ),
            (
                "let k = n as usize; if n > 100 { return Err(E); } it(k);",
                "100 by 100",
            ),
            (
                "if i < 0 || i > 100 { return Err(E); } let k = i as usize; it(k);",
                "100 by 100",
            ),
            ("let k = i.clamp(0, 100) as usize; it(k);", "100 by 100"),
            ("let k = i.rem_euclid(8) as usize; it(k);", "7 by <8"),
            ("let k = (i % 8) as usize; it(k);", "-"),
            ("let k = (i & 0xff) as usize; it(k);", "255 by 0xff"),
            // This can be the other one.
            ("let k = n.checked_rem(9).unwrap_or(500); it(k);", "-"),
            ("let k = n.checked_rem(9).unwrap(); it(k);", "8 by <9 n"),
            ("let k = (i & j).min(100) as usize; it(k);", "-"),
            // `-2147483649 as i32` is `2147483647`.
            ("let k = i.min(100) as i32; it(k);", "-"),
            (
                "let k = i.min(100) as i128; it(k);",
                "100 by 100 i or negative",
            ),
            ("let k = n.min(m) as i32; it(k);", "by m n or negative"),
            ("let k = n.min(m) as i32; let l = k as usize; it(l);", "-"),
            (
                "let k = n.min(9) as i32; let l = k as usize; it(l);",
                "9 by 9",
            ),
            ("let k = x.count.min(9) as usize; it(k);", "-"),
            // This one can do anything.
            ("let k = min(n.min(MAX), m); it(k);", "-"),
            (
                "let k = n.min(MAX).min(m); it(k);",
                "100 by MAX m n n.min(MAX)",
            ),
        ],
    );
    each(
        least,
        "fn max(a: u64, b: u64) -> u64 { b }",
        &[
            // `u64::MAX as i64` is `-1`.
            ("let k = n.max(5) as i64; it(k);", "not zero"),
            (
                "if n == 0 { return Err(E); } let k = n as i64; it(k);",
                "not zero",
            ),
            (
                "let k = n as i64; if n < 5 { return Err(E); } it(k);",
                "not zero",
            ),
            ("let k = w.max(5) as i64; it(k);", "5 by 5 w"),
            // `1 << 64` is zero.
            ("let k = big.max(1) as u64; it(k);", "-"),
            ("let k = n.max(1) as u128; it(k);", "1 by 1 n"),
            ("let k = max(n.max(1), m); it(k);", "-"),
        ],
    );
}

/// `-13 % 8` is `-5`, and `-13 & 0xff` is 243.
#[test]
fn a_part_that_can_be_less_than_zero() {
    each(
        most,
        "",
        &[
            ("it(i % 8);", "7 by <8 or negative"),
            ("it(i % j);", "-"),
            ("it(i & 0xff);", "255 by 0xff"),
            // This looks at it too late.
            (
                "if i > 9 { return Err(E); } it(i); if i < 0 { return Err(E); }",
                "9 by 9 or negative",
            ),
            // With a `j` of `-60000`, a large `w` gets through.
            ("if i64::from(w) + j > 9 { return Err(E); } it(w);", "-"),
            (
                "if i64::from(w) + 3 > 9 { return Err(E); } it(w);",
                "9 by 9",
            ),
            ("if i64::from(w) * -3 > 9 { return Err(E); } it(w);", "-"),
            (
                "if i64::from(w) * 3 > 9 { return Err(E); } it(w);",
                "9 by 9",
            ),
            ("it(n & 0xff);", "255 by 0xff n"),
            ("it(n.rem_euclid(8));", "7 by <8 n"),
            ("it(n.checked_rem(8)?);", "7 by <8 n"),
            ("it(n.wrapping_rem(m));", "by <m n"),
            ("it(i.rem_euclid(8));", "7 by <8"),
            ("it(n.overflowing_rem(8));", "-"),
            ("let k = i.min(100) & j; it(k);", "-"),
            ("let k = n.min(100) & m; it(k);", "100 by 100 n"),
            ("let k = i.min(100) / 2; it(k);", "-"),
            (
                "if i64::from(c) + i64::from(w) > 100 { return Err(E); } it(c);",
                "100 by 100 or negative",
            ),
            ("if i + j > 100 { return Err(E); } it(i);", "- or negative"),
            ("if i + 4 > 100 { return Err(E); } it(i);", "- or negative"),
            (
                "if i - 4 > 100 { return Err(E); } it(i);",
                "104 or negative",
            ),
            // `count.checked_mul(4)` is `None` for a huge one, and that is less than `Some`.
            (
                "if n.checked_mul(4) > Some(MAX) { return Err(E); } it(n);",
                "-",
            ),
            (
                "if n.checked_mul(4).unwrap_or(0) > MAX { return Err(E); } it(n);",
                "-",
            ),
            (
                "if n.checked_mul(4).unwrap_or_default() > MAX { return Err(E); } it(n);",
                "-",
            ),
            (
                "if n.checked_mul(4).unwrap_or(u64::MAX) > MAX { return Err(E); } it(n);",
                "100 by MAX",
            ),
            (
                "if n.checked_mul(4).unwrap() > MAX { return Err(E); } it(n);",
                "100 by MAX",
            ),
            (
                "if u8::try_from(n).unwrap_or(0) > 9 { return Err(E); } it(n);",
                "-",
            ),
            (
                "if row.most.unwrap_or(0) > 9 { return Err(E); } it(row.most);",
                "9 by 9",
            ),
            // `65535 + 1` is zero.
            ("if w + 9 > 10 { return Err(E); } it(w);", "-"),
            (
                "if u32::from(w) + 9 > 10 { return Err(E); } it(w);",
                "10 by 10",
            ),
        ],
    );
    each(
        least,
        "",
        &[
            ("it(w + 1);", "-"),
            ("it(u32::from(w) + 1);", "1 by 1"),
            ("it(w as usize + 1);", "1 by 1"),
            ("it(n as usize + 1);", "-"),
            ("it(xs.len() + n);", "-"),
            ("it(xs.len() as i64 + i);", "-"),
            ("it(n.saturating_add(1));", "1 by 1"),
            ("it(i.saturating_add(1));", "-"),
        ],
    );
}

/// A number that comes out of an `if`, out of a function, or from everybody who calls one.
#[test]
fn a_number_from_somewhere_else() {
    let others = "
        fn check(n: u64) -> Result<u64, E> { if n == 0 { return Err(E); } Ok(n) }
        fn small(n: u64) -> Result<u64, E> { if n > MAX { return Err(E); } Ok(n) }
        fn maybe(n: u64) -> Option<u64> { if n < 3 { None } else { Some(n) } }
        fn wrong(n: u64) -> Result<u64, E> { if n > MAX { return Ok(n); } Ok(1) }
        fn any(n: u64) -> Result<u64, E> { if n == 0 { return Ok(n); } Ok(n) }
        fn last(n: u64) -> Result<u64, E> { let mut k = check(n)?; k = other(); Ok(k) }
        fn itself(n: u64) -> u64 { if n > 7 { return itself(n / 2); } n.max(2) }
        fn next(n: u64) -> Result<u64, E> { check(n) }
        async fn later(n: u64) -> Result<u64, E> { Ok(check(n)?) }
        fn block(a: bool) -> u64 { if a { return 512; } 1024 }
        fn at_least(n: u64) -> u64 { n.max(4) }
        #[cfg(unix)] fn page(n: u64) -> u64 { n.min(4) }
        #[cfg(windows)] fn page(n: u64) -> u64 { n }";
    each(
        least,
        others,
        &[
            ("let c = check(n)?; it(c);", "1"),
            ("let Ok(c) = check(n) else { return Err(E) }; it(c);", "1"),
            ("it(check(n)?);", "1"),
            ("let c = check(n).unwrap(); it(c);", "1"),
            ("let c = check(n).unwrap_or(0); it(c);", "-"),
            ("let c = maybe(n)?; it(c);", "3"),
            ("let c = wrong(n)?; it(c);", "1"),
            ("let c = any(n)?; it(c);", "-"),
            ("let c = last(n)?; it(c);", "-"),
            ("let c = itself(n); it(c);", "-"),
            ("let c = next(n)?; it(c);", "1"),
            ("let c = later(n).await?; it(c);", "1"),
            ("let c = block(a); it(c);", "512"),
            ("let c = at_least(n); it(c);", "4"),
            ("let mut c = check(n)?; c -= 1; it(c);", "-"),
            ("let c = if n == 0 { 1 } else { n }; it(c);", "1"),
            ("let c = match n { 0 => 7, _ => n }; it(c);", "1"),
            ("let c = if a { 3 } else { n }; it(c);", "-"),
            ("let c = if n == 0 { 0 } else { n }; it(c);", "-"),
            (
                "let c = if n < 5 { return Err(E); } else { n }; it(c);",
                "5",
            ),
            (
                "let c = if a { n.max(3) } else { m.max(4) }; let k = if a { c } else { 9 }; it(k);",
                "3",
            ),
            ("let c = if i == 0 { 1 } else { i }; it(c);", "not zero"),
        ],
    );
    each(
        most,
        others,
        &[
            ("let c = small(n)?; it(c);", "100"),
            ("let c = if n > MAX { MAX } else { n }; it(c);", "100"),
            ("let c = if n > MAX { 7 } else { n }; it(c);", "100"),
            ("let c = if n > MAX { m } else { n }; it(c);", "-"),
            ("let c = block(a); it(c);", "1024"),
            // It is another function on Windows.
            ("let c = page(n); it(c);", "-"),
            (
                "if i > 20 { return Err(E); } let c = if i > 9 { 9 } else { i }; it(c);",
                "9 or negative",
            ),
            // `n * 4` can start again at zero.
            ("let c = if n * 4 > MAX { 1 } else { n }; it(c);", "-"),
            ("let c = if i > 9 { 9 } else { i }; it(c);", "9 or negative"),
            (
                "let c = if i > 9 { 9 } else { i }; let k = c as usize; it(k);",
                "-",
            ),
            (
                "let c = if i > 9 || i < 0 { 9 } else { i }; let k = c as usize; it(k);",
                "9",
            ),
        ],
    );
}

/// `n` is an input of the private function `part`.
#[test]
fn a_number_from_all_callers() {
    let ends = |functions: &str| {
        let with = |say: fn(&ProjectCx, Code) -> Option<u128>| {
            let code = format!("{LIB} {functions}");
            let found = run_once(&[("src/lib.rs", &code)], move |cx, out| {
                let at = cx.calls("it")[0].arg(0).unwrap();
                out.report(at, format!("{:?}", say(&cx, at)));
            });
            found[0].message().to_owned()
        };
        let least = with(|cx, at| {
            let all = in_time(|| cx.minimums()).into_iter();
            let all = all.filter(|one| one.uses().contains(&at));
            all.filter_map(|one| one.number()).max()
        });
        let most = with(|cx, at| {
            let all = in_time(|| cx.maximums()).into_iter();
            let all = all.filter(|one| one.uses().contains(&at));
            all.filter_map(|one| one.number()).min()
        });
        format!("{least} {most}")
    };
    let part = "fn part(n: u64) { it(n); }";
    for (code, expected) in [
        (format!("{part} pub fn f(k: u64) {{ part(8); part(16); }}"), "Some(8) Some(16)"),
        (format!("{part} pub fn f(k: u64) {{ part(8); part(k.min(90)); }}"), "None Some(90)"),
        (format!("{part} pub fn f(k: u64) {{ part(8); if k > 3 {{ part(k); }} }}"), "Some(4) None"),
        (format!("{part} pub fn f(k: u64) {{ part(8); part(k); }}"), "None None"),
        // Through two functions.
        (
            format!("{part} fn g(k: u64) {{ part(k); }} pub fn f(k: u64) {{ g(k.clamp(2, 5)); }}"),
            "Some(2) Some(5)",
        ),
        // It changes later.
        (
            "fn part(mut n: u64) { n = other(); it(n); } pub fn f() { part(8); }".to_owned(),
            "None None",
        ),
        (
            "fn part(mut n: u64) { loop { it(n); n *= 2; } } pub fn f() { part(8); }".to_owned(),
            "None None",
        ),
        // It calls itself.
        (
            "fn part(n: u64) { it(n); part(n * 2); } pub fn f() { part(8); }".to_owned(),
            "None None",
        ),
        // Somebody else can call it.
        ("pub fn part(n: u64) { it(n); } pub fn f() { part(8); }".to_owned(), "None None"),
        (format!("{part} pub fn f(all: &[u64]) {{ part(8); all.iter().copied().for_each(part); }}"), "None None"),
        (format!("#[no_mangle] {part} pub fn f() {{ part(8); }}"), "None None"),
        (format!("#[task] {part} pub fn f() {{ part(8); }}"), "None None"),
        (format!("#[inline] {part} pub fn f() {{ part(8); }}"), "Some(8) Some(8)"),
        (
            "struct A; impl Page for A { fn part(&self, n: u64) { it(n); } } pub fn f() { A.part(8); }"
                .to_owned(),
            "None None",
        ),
        (
            "struct A; impl A { fn part(&self, n: u64) { it(n); } } pub fn f() { A.part(8); }"
                .to_owned(),
            "Some(8) Some(8)",
        ),
        // The other one can be an `A` too.
        (
            "struct A; impl A { fn part(&self, n: u64) { it(n); } }
             pub fn f(k: u64) { A.part(8); other().part(k); }"
                .to_owned(),
            "None None",
        ),
        (
            "struct Size(u64); fn part(Size(n): Size) { it(n); }
             pub fn f(k: Size) { if k > 3 { part(k); } }"
                .to_owned(),
            "None None",
        ),
        (format!("{part} pub fn f() {{ part(8); }} #[test] fn t() {{ part(0); }}"), "Some(8) Some(8)"),
        (
            format!("{part} macro_rules! p {{ ($e:expr) => {{ part($e) }} }} pub fn f(k: u64) {{ part(8); p!(k); }}"),
            "None None",
        ),
    ] {
        assert_eq!(ends(&code), expected, "{code}");
    }
}

/// `count - 1` starts again at the largest number for a zero.
#[test]
fn what_is_made_of_a_number() {
    each(
        most,
        "",
        &[
            ("if w > 9 { return Err(E); } it(usize::from(w));", "9 by 9"),
            ("if w > 9 { return Err(E); } it(w as usize / 2);", "9 by 9"),
            ("if w > 9 { return Err(E); } it(usize::from(w) - 1);", "-"),
            (
                "if w == 0 || w > 9 { return Err(E); } it(usize::from(w) - 1);",
                "9 by 9",
            ),
            (
                "if w == 0 || w > 9 { return Err(E); } it(usize::from(w) - 2);",
                "-",
            ),
            (
                "if w < 4 || w > 9 { return Err(E); } it(w - 1 - 2);",
                "9 by 9",
            ),
            ("if w < 4 || w > 9 { return Err(E); } it(w - 3 - 2);", "-"),
            ("if w < 4 || w > 9 { return Err(E); } it(w / 2 - 3);", "-"),
            (
                "if w < 4 || w > 9 { return Err(E); } let k = w - 1; it(k);",
                "9 by 9",
            ),
            ("if w > 9 { return Err(E); } it(3 - w);", "-"),
            ("if w > 9 { return Err(E); } it(w + 1);", "-"),
            ("if i > 9 { return Err(E); } it(i as usize);", "-"),
            // The minimum is not there any more.
            (
                "if w < 4 || w > 9 { return Err(E); } it(w.min(m) - 3);",
                "-",
            ),
            (
                "if n < 300 || n > 900 { return Err(E); } it(n as u8 - 1);",
                "-",
            ),
        ],
    );
    each(
        least,
        "",
        &[
            ("if n < 5 { return Err(E); } it(n - 1);", "-"),
            ("if n < 5 { return Err(E); } let k = n - 1; it(k);", "-"),
            ("if n < 5 { return Err(E); } it(n as i64);", "-"),
            ("if w < 5 { return Err(E); } it(usize::from(w));", "5 by 5"),
        ],
    );
}

/// There is no `xs.len()` in the code, so nobody can say what it is less than.
#[test]
fn the_index_of_something_in_data() {
    let is_known = |cx: &ProjectCx, at: Code| {
        let all = in_time(|| cx.maximums());
        let one = all.iter().find(|one| one.uses().contains(&at));
        one.map_or("-".to_owned(), |one| {
            let sign = if one.is_less() { "<" } else { "<=" };
            assert!(one.by().is_empty());
            format!("{sign} {}", one.check().text())
        })
    };
    for (body, expected) in [
        (
            "for (k, x) in xs.iter().enumerate() { it(k); }",
            "< xs.iter().enumerate()",
        ),
        (
            "for (k, x) in xs.iter().rev().enumerate() { it(k); }",
            "< xs.iter().rev().enumerate()",
        ),
        (
            "xs.iter().enumerate().for_each(|(k, x)| it(k));",
            "< xs.iter().enumerate()",
        ),
        (
            "let k = xs.iter().position(|x| *x == 3).unwrap(); it(k);",
            "< xs.iter().position(|x| *x == 3)",
        ),
        (
            "let text: String = r.text(); for (k, x) in text.lines().enumerate() { it(k); }",
            "< text.lines().enumerate()",
        ),
        // A file can go on for a long time.
        ("for (k, x) in reader.lines().enumerate() { it(k); }", "-"),
        ("for (k, x) in xs.iter().enumerate() { it(x); }", "-"),
        (
            "for (mut k, x) in xs.iter().enumerate() { k *= 2; it(k); }",
            "-",
        ),
        // This can go on for a long time.
        ("let k = (0..n).position(|x| x == 3).unwrap(); it(k);", "-"),
        ("for (k, x) in (0..n).enumerate() { it(k); }", "-"),
        ("for (k, x) in repeat(1).enumerate() { it(k); }", "-"),
        (
            "for (k, x) in xs.iter().cycle().enumerate() { it(k); }",
            "-",
        ),
        (
            "for (k, x) in xs.iter().chain(&row.rows).enumerate() { it(k); }",
            "-",
        ),
        (
            "let k = xs.iter().position(|x| *x == 3).unwrap_or(99); it(k);",
            "-",
        ),
    ] {
        assert_eq!(ask(body, "", is_known), expected, "{body}");
    }
    // A type of the project can give anything.
    let own = "struct Own; impl Own { fn iter(&self) -> Numbers { Numbers(0) } }";
    let body = "for (k, x) in Own.iter().enumerate() { it(k); }";
    assert_eq!(ask(body, own, is_known), "-");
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
            // The next round has a shorter list.
            ("for k in 0..xs.len() { it(k); xs.pop(); }", "-"),
            (
                "for k in 0..xs.len() { it(k); if a { xs.remove(k); } }",
                "-",
            ),
            ("(0..xs.len()).for_each(|k| { it(k); xs.pop(); });", "-"),
            ("for k in 0..n { it(k); n -= m; }", "-"),
            ("for k in 0..10 { it(k); xs.pop(); }", "9 by <10"),
            ("for k in 0..n { it(k); n += 1; }", "by <n"),
            ("for (k, l) in 0..n { it(k); }", "-"),
            ("let all = 0..n; for k in all { it(k); }", "by <n"),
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
                "36",
            ),
            (
                "let all = xs.len(); if all > 100 { return Err(E); } list(&xs);",
                "100 by 100",
            ),
            ("check(&row.name)?; list(&row.name);", "100 by 100"),
            ("check_row(&row)?; list(&row.name);", "100 by 100"),
            (
                "if !is_short(&row.name) { return Err(E); } list(&row.name);",
                "80",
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
        // A list of numbers counts like a text.
        (
            0,
            "if s.ids.len() > 20 { return; } regex::RegexSet::new(&s.ids);",
        ),
        (0, "s.ids.truncate(20); regex::RegexSet::new(&s.ids);"),
        (1, "regex::RegexSet::new(&s.ids);"),
        (
            1,
            "if s.ids.len() > s.most { return; } regex::RegexSet::new(&s.ids);",
        ),
        (
            0,
            "for p in s.pattern.split(',') { if p.len() > 9 { return; } regex::Regex::new(p); }",
        ),
        // Five texts can have 1 GB each.
        (
            1,
            "if s.all.len() > 5 { return; } for p in &s.all { regex::Regex::new(p); }",
        ),
        (
            1,
            "if s.all.len() > 5 { return; } regex::Regex::new(&s.all.join(\"|\"));",
        ),
        (
            1,
            "let p: String = s.pattern.lines().take(3).collect(); regex::Regex::new(&p);",
        ),
        (
            1,
            "for line in s.pattern.lines().take(3) { regex::Regex::new(line); }",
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
            "if s.pattern.len() > 200 { return; } write!(s.pattern, \"{}\", s.name); regex::Regex::new(&s.pattern);",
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
            "struct Search {{ pattern: String, name: String, most: usize, all: Vec<String>, ids: Vec<u64> }}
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
