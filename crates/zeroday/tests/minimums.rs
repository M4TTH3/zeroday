//! Checks what a rule can ask about how small or large a number is, and how long a text is.

mod support;

use support::{in_time, run_once};
use zeroday::check;
use zeroday::sdk::{
    Code, Comparison, Findings, Kind, Maximum, Minimum, Plugin, ProjectCx, Taint, call, value_of,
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
            // Everything fits to a `()`, but the `..` can be before or after the zero.
            (
                "match (n, ()) { (0, ()) => return Err(E), _ => {} } it(n);",
                "1",
            ),
            (
                "match (n, m) { (0, _) => return Err(E), _ => {} } it(n);",
                "1",
            ),
            (
                "match (n, m) { (0, ..) => return Err(E), _ => {} } it(n);",
                "-",
            ),
            (
                "match (n, m) { (0, 1) => return Err(E), _ => {} } it(n);",
                "-",
            ),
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

/// What the first part of `a && b` says is not so any more after all of it. The same goes for a
/// block that a `break` can leave.
#[test]
fn a_function_that_can_end_before_its_check() {
    let helpers = "
        fn check(n: u64) -> Result<(), E> { if n > MAX { return Err(E); } Ok(()) }
        fn is_ok(n: u64, a: bool) -> bool { n <= MAX && n >= MIN && a }
        fn is_bad(n: u64, a: bool) -> bool { n > MAX || a }
        fn is_short(name: &str, a: bool) -> bool { name.len() <= 100 && a }
        fn with_label(n: u64, a: bool) -> Result<(), E> {
            'all: { if a { break 'all Ok(()); } if n > MAX { return Err(E); } Ok(()) }
        }
        fn with_block(n: u64) -> Result<(), E> { { if n > MAX { return Err(E); } Ok(()) } }
        fn before_label(n: u64, a: bool) -> Result<(), E> {
            check(n)?;
            'all: { if a { break 'all Ok(()); } log() }
        }
        fn in_an_arm(n: u64, a: bool) -> Result<u64, E> {
            match a { true => Err(E), _ => saved(check(n)?) }
        }
        fn asks_later(i: i64, a: bool) -> bool { assert!(i <= 100); i >= 0 && a }
        fn asks_before(i: i64, a: bool) -> bool { assert!(i <= 100 && i >= 0); a }
        fn asks_for_a_log(i: i64) { assert!(i <= 100); if i >= 0 { log(); } }";
    each(
        most,
        helpers,
        &[
            ("if is_ok(n, a) { it(n); }", "100 by MAX"),
            ("if !is_bad(n, a) { it(n); }", "100 by MAX"),
            (
                "if is_short(&row.name, a) { list(&row.name); }",
                "100 by 100",
            ),
            ("with_block(n)?; it(n);", "100 by MAX"),
            ("before_label(n, a)?; it(n);", "100 by MAX"),
            ("in_an_arm(n, a)?; it(n);", "100 by MAX"),
            ("asks_before(i, a); it(i);", "100 by 100"),
            // Here it can be too large.
            ("if is_bad(n, a) { it(n); }", "-"),
            ("if !is_ok(n, a) { log(); } it(n);", "-"),
            ("is_ok(n, a); it(n);", "-"),
            (
                "if !is_short(&row.name, a) { log(); } list(&row.name);",
                "-",
            ),
            ("with_label(n, a)?; it(n);", "-"),
            ("asks_later(i, a); it(i);", "100 by 100 or negative"),
            ("asks_for_a_log(i); it(i);", "100 by 100 or negative"),
        ],
    );
    each(
        least,
        helpers,
        &[
            ("if is_ok(n, a) { it(n); }", "5 by MIN"),
            ("if !is_ok(n, a) { log(); } it(n);", "-"),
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
            ("let k = 'a: { if n > MAX { break 'a m; } n }; it(k);", "-"),
            (
                "let k = 'a: { if a { break 'a m; } n.min(MAX) }; it(k);",
                "-",
            ),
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
            ("let k = n.max(1) as usize; it(k);", "1 by 1 n"),
            // `1 << 32` is zero there.
            ("let k = n.max(1) as u32; it(k);", "-"),
            ("if n == 0 { return Err(E); } it(n as usize);", "1"),
            ("if n == 0 { return Err(E); } it(n as u32);", "-"),
            ("if i == 0 { return Err(E); } it(i as usize);", "not zero"),
            (
                "if n < 5 { return Err(E); } let k = n as i64; it(k);",
                "not zero",
            ),
            (
                "let z = r.z()?; if z == 0 { return Err(E); } it(z as usize);",
                "not zero",
            ),
            (
                "let z = r.z()?; if z == 0 { return Err(E); } it(z as u32);",
                "-",
            ),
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
            ("let k = 'a: { if a { break 'a 0; } n.max(1) }; it(k);", "-"),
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
            ("let k = n.checked_rem(9).unwrap_or(500); it(k);", "500"),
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

/// `100 - 200` is at most 100, but `(100 - 200) as usize` is a huge number. `i`, `j` and `c` have a
/// sign, and `n` has none.
#[test]
fn a_number_that_gets_less_than_zero() {
    let known = "100 by 100";
    let negative = "100 by 100 or negative";
    let huge = "-";
    let mut wrong = Vec::new();
    for (code, expected) in [
        // The check made sure of the sign, and then the number got smaller.
        ("let mut k = i.clamp(0, 100); it(k as usize);", known),
        (
            "let mut k = i.clamp(0, 100); it(k as usize); k -= 5;",
            known,
        ),
        ("let mut k = i.clamp(0, 100); k -= 5; it(k as usize);", huge),
        ("let mut k = i.clamp(0, 100); k -= 5; it(k);", negative),
        (
            "let mut k = i.clamp(0, 100); while a { it(k as usize); k -= 5; }",
            huge,
        ),
        (
            "let mut k = i.clamp(0, 100); k = k.min(j); it(k as usize);",
            huge,
        ),
        (
            "let mut k = i.clamp(0, 100); k = k.saturating_sub(5); it(k as usize);",
            huge,
        ),
        (
            "let mut k = i.clamp(0, 100); k -= 5; let l = k; it(l as usize);",
            huge,
        ),
        (
            "let mut k = i.clamp(0, 100); k -= 5; let l = k as usize; it(l);",
            huge,
        ),
        (
            "let mut k = i.clamp(0, 100); k -= 5; if k < 0 { return Err(E); } it(k as usize);",
            known,
        ),
        (
            "if i < 0 || i > 100 { return Err(E); } let mut k = i; it(k as usize);",
            known,
        ),
        (
            "if i < 0 || i > 100 { return Err(E); } let mut k = i; k -= 5; it(k as usize);",
            huge,
        ),
        (
            "if i < 0 || i > 100 { return Err(E); } i -= 5; it(i as usize);",
            huge,
        ),
        (
            "if i < 0 || i > 100 { return Err(E); } i -= 5; it(i);",
            negative,
        ),
        (
            "if i as usize > 100 { return Err(E); } let k = i; it(k as usize);",
            known,
        ),
        (
            "if i as usize > 100 { return Err(E); } i = i.min(j); it(i as usize);",
            huge,
        ),
        (
            "if i as usize > 100 { return Err(E); } let k = i.min(j); it(k as usize);",
            huge,
        ),
        (
            "let mut k = n.min(100); k -= 5; it(k as usize);",
            "100 by 100 n",
        ),
        // Nobody looked at the sign, and the number gets another name.
        (
            "if c as i64 > 100 { return Err(E); } let k = c; it(k as usize);",
            huge,
        ),
        (
            "if c as i64 > 100 { return Err(E); } let k = c; it(k);",
            negative,
        ),
        (
            "if i64::from(c) > 100 { return Err(E); } let k = c; it(k as usize);",
            huge,
        ),
        (
            "if i - 2 > 100 { return Err(E); } let k = i; it(k as usize);",
            huge,
        ),
        (
            "if i / 2 > 100 { return Err(E); } let k = i; it(k as usize);",
            huge,
        ),
        (
            "if i.max(j) > 100 { return Err(E); } let k = i; it(k as usize);",
            huge,
        ),
        (
            "if i.max(j) > 100 || i < 0 { return Err(E); } let k = i; it(k as usize);",
            known,
        ),
        (
            "let k = i; if i.max(j) > 100 { return Err(E); } it(k as usize);",
            huge,
        ),
        (
            "let k = i; if i.max(j) > 100 { return Err(E); } it(k);",
            negative,
        ),
        (
            "if n as i64 > 100 { return Err(E); } let k = n as i64; it(k as usize);",
            huge,
        ),
        // Only the second name has a type.
        (
            "let y = r.read()?; if y > 100 { return Err(E); } let k: i64 = y; it(k as usize);",
            huge,
        ),
        (
            "let y = r.read()?; if y > 100 { return Err(E); } let k: i64 = y; it(k);",
            negative,
        ),
        (
            "let y = r.read()?; if y > 100 { return Err(E); } let k: u64 = y; it(k as usize);",
            known,
        ),
        ("let k: i64 = r.read()?.min(100); it(k as usize);", huge),
    ] {
        let said = most(code, "");
        if said != expected {
            wrong.push(format!("{code}\n    {said}, and not {expected}"));
        }
    }
    let check =
        "fn check(k: i64) -> Result<(), E> { if k < 0 || k > 100 { return Err(E); } Ok(()) }";
    let row = "impl Row { fn check(&self) -> Result<(), E> {
        if self.change < 0 || self.change > 100 { return Err(E); } Ok(()) } }";
    for (others, code, expected) in [
        (check, "check(i)?; it(i as usize);", known),
        (check, "check(i)?; let k = i; it(k as usize);", known),
        (check, "check(i)?; i -= 5; it(i as usize);", huge),
        (
            check,
            "check(i)?; let mut k = i; k -= 5; it(k as usize);",
            huge,
        ),
        (row, "row.check()?; it(row.change as usize);", known),
        (
            row,
            "row.check()?; row.change -= 5; it(row.change as usize);",
            huge,
        ),
        (
            "fn load(k: i64) { it(k as usize); }",
            "load(i.clamp(0, 100));",
            "100",
        ),
        (
            "fn load(mut k: i64) { k -= 5; it(k as usize); }",
            "load(i.clamp(0, 100));",
            huge,
        ),
        (
            "fn load(mut k: i64) { k -= 5; it(k); }",
            "load(i.clamp(0, 100));",
            "100 or negative",
        ),
        (
            "fn small(y: i64) -> i64 { y.clamp(0, 100) }",
            "let mut k = small(i); k -= 1; it(k as usize);",
            huge,
        ),
    ] {
        let said = most(code, others);
        if said != expected {
            wrong.push(format!("{others} {code}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Both the check and what comes after it have the same cast.
#[test]
fn the_same_cast_as_in_the_check() {
    let helpers = "
        fn is_ok(k: usize) -> bool { k <= 100 }
        fn check(i: i64) -> Result<(), E> { if i as usize > 100 { return Err(E); } Ok(()) }
        fn check_part(n: u64) -> Result<(), E> { if n as u32 > 100 { return Err(E); } Ok(()) }";
    let known = "100 by 100";
    let after = |body: &str| format!("if i as usize > 100 {{ return Err(E); }} {body}");
    let part = |body: &str| format!("if n as u32 > 100 {{ return Err(E); }} {body}");
    let mut wrong = Vec::new();
    let mut each = |body: String, expected: &str| {
        let said = most(&body, helpers);
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    };
    // `-1 as usize` is huge, so the `i` is not less than zero.
    each(after("it(i as usize);"), known);
    each(after("it(i);"), known);
    each(after("it(i as u128);"), known);
    each(after("let k = i as usize; it(k);"), known);
    each(after("let k = i; it(k as usize);"), known);
    each(after("i = j; it(i as usize);"), "-");
    each(after("i -= 1; it(i as usize);"), "-");
    each(after("it(j as usize);"), "-");
    each(
        "if i as usize > m { return Err(E); } it(i as usize);".into(),
        "by m",
    );
    each(
        "if i as usize > m { return Err(E); } it(i);".into(),
        "by m or negative",
    );
    each(
        "if (i as usize) < xs.len() { it(i as usize); }".into(),
        "by <xs.len()",
    );
    each(
        "if i as usize / 2 > 50 { return Err(E); } it(i as usize);".into(),
        "101",
    );
    each(
        "if i as usize > 1 << 63 { return Err(E); } it(i);".into(),
        "9223372036854775808 by 1 << 63 or negative",
    );
    each(
        "if (i + 4) as usize > 100 { return Err(E); } it(i as usize);".into(),
        "-",
    );
    each(
        "if i.max(j) as usize > 100 { return Err(E); } it(i as usize);".into(),
        "-",
    );
    each(
        "if (i as u32) as usize > 100 { return Err(E); } it(i as usize);".into(),
        "-",
    );
    each(
        "if c as usize > 100 { return Err(E); } it(c as u16);".into(),
        known,
    );
    each("if is_ok(i as usize) { it(i as usize); }".into(), known);
    each(
        "if !is_ok(i as usize) { return Err(E); } it(i);".into(),
        known,
    );
    each("check(i)?; it(i as usize);".into(), known);
    each(
        "match i as usize { 0..=100 => it(i as usize), _ => {} }".into(),
        known,
    );
    each(
        "let y = r.read()?; if y as usize > 100 { return Err(E); } it(y as usize);".into(),
        known,
    );
    // `-5.0 as usize` is zero.
    let float =
        |body: &str| format!("let y: f64 = r.y(); if y as usize > 100 {{ return; }} {body}");
    each(float("it(y as usize);"), known);
    each(float("it(y as i64 as usize);"), "-");
    each(float("let k = y; it(k as i64 as usize);"), "-");
    // `n as u32` is also small for `1 << 32`.
    each(part("it(n as u32);"), known);
    each(part("let k = n as u32; it(k);"), known);
    each(part("it(n as u32 as usize);"), known);
    each(part("it(n);"), "-");
    each(part("it(n as usize);"), "-");
    each(part("it(n as u16);"), "-");
    each(part("n -= 1; it(n as u32);"), "-");
    each(part("it(m as u32);"), "-");
    each(format!("let k = n; {}", part("it(k);")), "-");
    each(
        "if n as i32 > 100 { return Err(E); } it(n as i32);".into(),
        "100 by 100 or negative",
    );
    each(
        "if n as i32 > 100 { return Err(E); } it(n as i32 as usize);".into(),
        "-",
    );
    each(
        "if n < 5 || n as i32 > 100 { return Err(E); } it(n as i32 as usize);".into(),
        "-",
    );
    each("check_part(n)?; it(n);".into(), "-");
    each(
        "let k = Some(n).filter(|k| *k as u32 <= 100)?; it(k);".into(),
        "-",
    );
    each(
        "let k = Some(n).filter(|&k| k as u32 <= 100)?; it(k);".into(),
        "-",
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The same for a number that is not zero.
#[test]
fn the_same_cast_as_in_the_check_of_a_minimum() {
    each(
        least,
        "",
        &[
            ("if n as u32 == 0 { return Err(E); } it(n as u32);", "1"),
            ("if n as u32 == 0 { return Err(E); } it(n);", "1"),
            (
                "if (n as u32) < 5 { return Err(E); } it(n as u32);",
                "5 by 5",
            ),
            ("if (n as u32) < 5 { return Err(E); } it(n as u16);", "-"),
            (
                "if (n as i64) < 5 { return Err(E); } it(n as i64);",
                "5 by 5",
            ),
            // `-1 as u64` is 18446744073709551615.
            ("if (i as u64) < 5 { return Err(E); } it(i);", "not zero"),
            (
                "if (i as u64) < 5 { return Err(E); } it(i as u64);",
                "5 by 5",
            ),
            (
                "if n as u32 == 0 { return Err(E); } n += 1; it(n as u32);",
                "-",
            ),
        ],
    );
    // It says nothing about whether the number itself is less than zero.
    let body = "if i > 100 || (i as i32) < 0 { return Err(E); } it(i as usize);";
    assert_eq!(most(body, ""), "-");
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

/// In a release build, a sum starts again at zero if it is too large for its type. So a small sum
/// only says something if each part is small enough.
#[test]
fn a_sum_has_to_fit_in_its_type() {
    let others = "
        fn parse(n: u64) -> u64 { n }
        mod scale { pub fn from(d: u32) -> u64 { (d as u64) << 32 } }";
    let check = |sum: &str, then: &str, expected: &str| {
        let variables = "let d: u32 = r.read_u32()?; let e: u32 = r.read_u32()?;
             let y = r.read()?; let ks: Vec<u64> = vec![];";
        let code = format!("{variables} if {sum} > 100 {{ return Err(E); }} {then}");
        let said = most(&code, others);
        (said != expected).then(|| format!("{sum}: {said}, and not {expected}"))
    };
    let known = "100 by 100";
    let wrong = [
        // `w` has 16 bits, and `d` and `e` have 32.
        ("(w as u32) << 16", "it(w);", known),
        ("(w as u32) << 20", "it(w);", "-"),
        ("w as u32 * 65536", "it(w);", known),
        ("w as u32 * 65536 * 4", "it(w);", "-"),
        ("d as u32 * 4", "it(d);", "-"),
        ("d as u64 * 4", "it(d);", known),
        ("u32::from(w) + 9", "it(w);", known),
        ("u32::from(w) + d", "it(w);", "-"),
        ("u64::from(w) + d as u64", "it(w);", known),
        // Each side fits, but not both together.
        ("((d as u64) << 32) + e as u64", "it(d);", known),
        ("((d as u64) << 32) + ((e as u64) << 32)", "it(d);", "-"),
        // One that starts again is still small enough for the sum around it.
        ("(d * 4) as u64 + e as u64", "it(d);", "-"),
        ("(d * 4) as u64 + e as u64", "it(e);", known),
        ("(w as u32 * 65536) as u64 * 65536", "it(w);", known),
        // The other side can be anything.
        ("d as u64 + n", "it(d);", "-"),
        ("d as u64 + r.read_u64()?", "it(d);", "-"),
        ("d as u64 + parse(n)", "it(d);", "-"),
        ("d as u64 + unknown()", "it(d);", "-"),
        ("d as u64 + y", "it(d);", "-"),
        ("d as u64 + ks[0]", "it(d);", "-"),
        ("d as u64 + !n", "it(d);", "-"),
        ("d as u64 + (n ^ 1)", "it(d);", "-"),
        ("d as u64 + n.pow(2)", "it(d);", "-"),
        ("d as u64 + if a { n } else { 0 }", "it(d);", "-"),
        ("d as u64 + (n - m)", "it(d);", "-"),
        ("d as u64 + n.max(5)", "it(d);", "-"),
        ("d as u64 + i as u64", "it(d);", "-"),
        ("xs.len() + r.read_u64()? as usize", "list(&xs);", "-"),
        ("n.max(d as u64 + m)", "it(d);", "-"),
        ("n.max(d as u64 + m)", "it(n);", known),
        // It is small.
        ("d as u64 + n % 10", "it(d);", known),
        ("d as u64 + (n & 0xff)", "it(d);", known),
        ("d as u64 + (n >> 32)", "it(d);", known),
        ("d as u64 + n / 4", "it(d);", known),
        ("d as u64 + n.min(50)", "it(d);", known),
        ("d as u64 + if a { 5 } else { 0 }", "it(d);", known),
        ("d as u64 + ks.len() as u64", "it(d);", known),
        ("xs.len() + ks.len() + 9", "list(&xs);", known),
        // 128 bits have room for everything else.
        ("n as u128 + m as u128", "it(n);", known),
        ("u128::from(n) + u128::from(m)", "it(n);", known),
        ("n as u128 * 4", "it(n);", known),
        ("n as u128 * m as u128", "it(n);", "-"),
        ("n as u128 + big", "it(n);", "-"),
        ("(n * 4) as u128 + m as u128", "it(m);", known),
        ("i as i128 + 4", "it(i);", "100 by 100 or negative"),
        ("i as i128 + n as i128", "it(i);", "100 by 100 or negative"),
        // The `j` can be `-1000`, and then the `i` can be 1100.
        ("i as i128 + j as i128", "it(i);", "- or negative"),
        // Nobody wrote the type of `y` down.
        ("y * 4", "it(y);", known),
        ("y as u64 * 4", "it(y);", known),
        ("y + n", "it(y);", "-"),
        ("y * 65536 * 65537", "it(y);", "-"),
        // One of the project can do anything.
        ("u64::from(d)", "it(d);", known),
        ("scale::from(d)", "it(d);", "-"),
    ];
    let wrong = wrong.map(|(sum, then, expected)| check(sum, then, expected));
    let wrong: Vec<String> = wrong.into_iter().flatten().collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    // A variable is as large as what it is made from.
    each(
        most,
        "struct Part(u64); impl Part { fn min(self, other: u64) -> u64 { self.0 } }",
        &[
            (
                "let k = xs.len(); if k + 4 > 100 { return Err(E); } list(&xs);",
                "100 by 100",
            ),
            (
                "let k = w as u64 * 4; if k + 4 > 100 { return Err(E); } it(w);",
                "100 by 100",
            ),
            (
                "let k = n % 9; let l = k; if w as u64 + l > 100 { return Err(E); } it(w);",
                "100 by 100",
            ),
            (
                "let k = n + 4; if w as u64 + k > 100 { return Err(E); } it(w);",
                "-",
            ),
            (
                "let mut k = xs.len(); k += m; if k + 4 > 100 { return Err(E); } it(k);",
                "-",
            ),
            // The `k` has 64 bits, and only that says how large it is.
            (
                "let y = r.read()?; let k: u64 = x.max(y); if k * 4 > 100 { return Err(E); } it(k);",
                "-",
            ),
            (
                "let k = Part(n).min(5); if k * 4 > 100 { return Err(E); } it(k);",
                "-",
            ),
            (
                "let k = n.min(5); if k * 4 > 100 { return Err(E); } it(k);",
                "5 by 100 5 n",
            ),
            // Nobody has data that is as long as `0..n` can be.
            (
                "let all = 0..n; if all.len() * 4 > 100 { return Err(E); } it(all.len());",
                "-",
            ),
            (
                "let all: Range<usize> = x.y(); if all.len() * 4 > 100 { return Err(E); } it(all.len());",
                "-",
            ),
            (
                "let all = 0..n; if all.len() > 100 { return Err(E); } it(all.len() as u64);",
                "100 by 100",
            ),
            (
                "let all = &xs[0..9]; if all.len() * 4 > 100 { return Err(E); } it(all.len());",
                "9 by 100 9",
            ),
            // `3 - 5` starts again at the largest number.
            (
                "let k = w as u64 - xs.len() as u64; if k * 4 > 100 { return Err(E); } it(k);",
                "-",
            ),
            // `-1000 / -1` is 1000, and `-1 & 1000` is 1000 too.
            (
                "let k = i.min(5) / j; if k * 4 > 100 { return Err(E); } it(k);",
                "- or negative",
            ),
            (
                "let k = c as i64 & i; if k * 4 > 100 { return Err(E); } it(k);",
                "- or negative",
            ),
        ],
    );
}

/// Each variable is made from the one before it, twice.
#[test]
fn a_long_sum_does_not_take_forever() {
    let lines: String = (1..60)
        .map(|k| format!("let k{k} = k{} + k{};", k - 1, k - 1))
        .collect();
    let body = format!("let k0 = w as u64; {lines} if k59 + 1 > 100 {{ return Err(E); }} it(w);");
    assert_eq!(most(&body, ""), "-");
    let sum = "w as u64 + ".repeat(150);
    let body = format!("if {sum} 1 > 100 {{ return Err(E); }} it(w);");
    assert_eq!(most(&body, ""), "100 by 100");
    let deep = format!("{}n{}", "(".repeat(90), " + 1)".repeat(90));
    let body = format!("if {deep} > 100 {{ return Err(E); }} it(n);");
    assert_eq!(most(&body, ""), "-");
}

/// A change of one item can be a change of each other one.
#[test]
fn many_items_of_one_list_do_not_take_forever() {
    let line = |k| format!("if xs[{k}] > 9 {{ return Err(E); }} xs[{k}] = 0;");
    let lines: String = (0..4000).map(line).collect();
    let body = format!("{lines} if xs[1] > 9 {{ return Err(E); }} it(xs[1]);");
    assert_eq!(most(&body, ""), "9 by 9");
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

/// `if let Ok(k) = check(n)` is a `let` with another form.
#[test]
fn a_pattern_gets_the_number() {
    let others = "
        fn small(n: u64) -> Result<u64, E> { if n > MAX { return Err(E); } Ok(n) }
        fn maybe(n: u64) -> Option<u64> { if n > MAX { None } else { Some(n) } }";
    each(
        most,
        others,
        &[
            ("if let Ok(k) = small(n) { it(k); }", "100"),
            ("if let Some(k) = maybe(n) { it(k); }", "100"),
            ("if a && let Ok(k) = small(n) { it(k); }", "100"),
            ("if let Ok(k) = small(n) && a { it(k); }", "100"),
            ("if let Ok(k) = small(n) && it(k) { log(); }", "100"),
            ("while let Some(k) = maybe(n) { it(k); }", "100"),
            (
                "if let Ok(k) = small(n) { let l = k as usize; it(l); }",
                "100",
            ),
            (
                "match small(n) { Ok(k) => it(k), Err(e) => return Err(e) }",
                "100",
            ),
            ("match maybe(n) { None => log(), Some(k) => it(k) }", "100"),
            (
                "match maybe(n) { Some(k) if a => log(k), Some(l) => it(l), None => log() }",
                "100",
            ),
            (
                "match maybe(n) { Some(k) if it(k) => log(), _ => {} }",
                "100",
            ),
            (
                "match n.min(MAX) { 0 => log(), k => it(k) }",
                "100 by MAX n",
            ),
            (
                "if n > MAX { return Err(E); } match n { 0 => log(), k => it(k) }",
                "100 by MAX",
            ),
            (
                "match n { 0 => log(), k => { if n > MAX { return Err(E); } it(k); } }",
                "100 by MAX",
            ),
            // It can be another one.
            ("if let Ok(k) = small(n) { log(k); } else { it(n); }", "-"),
            ("if let Ok(mut k) = small(n) { k = m; it(k); }", "-"),
            ("while let Some(mut k) = maybe(n) { k += m; it(k); }", "-"),
            ("if let Ok(k) = small(n) { log(k); } else { it(k); }", "-"),
            ("if let Err(k) = small(n) { it(k); }", "-"),
            ("match small(n) { Ok(k) => log(k), Err(k) => it(k) }", "-"),
            (
                "match (maybe(n), m) { (Some(k), l) => it(l), _ => {} }",
                "-",
            ),
            (
                "match maybe(n) { Some(k) => { let k = m; it(k); } _ => {} }",
                "-",
            ),
        ],
    );
    each(
        least,
        "fn check(n: u64) -> Result<u64, E> { if n < MIN { return Err(E); } Ok(n) }",
        &[
            ("if let Ok(k) = check(n) { it(k); }", "5"),
            ("match check(n) { Ok(k) => it(k), Err(_) => {} }", "5"),
            (
                "match check(n) { Ok(mut k) => { k -= 1; it(k) } _ => {} }",
                "-",
            ),
        ],
    );
    each(
        most,
        "",
        &[
            (
                "if xs.len() > 9 { return Err(E); } match xs { ys => list(&ys) }",
                "9 by 9",
            ),
            ("if let Some(ys) = xs.get(..9) { list(ys); }", "9 by 9"),
        ],
    );
}

/// Each of these is an `if` in one line.
#[test]
fn a_method_that_gives_one_of_two_numbers() {
    let others = "
        fn small(n: u64) -> Result<u64, E> { if n > MAX { return Err(E); } Ok(n) }
        fn off(i: i64) -> Result<i64, E> { if i > MAX { return Err(E); } Ok(i) }
        mod own { impl Size { pub fn unwrap_or(self, n: u64) -> u64 { self.0 * n } } }";
    each(
        most,
        others,
        &[
            // The larger one of both.
            ("it(n.min(100).max(1));", "100"),
            ("it(n.min(3).max(9));", "9"),
            ("let k = n.min(100).max(1); it(k);", "100"),
            ("it(i.min(100).max(1) as usize);", "100"),
            ("it(std::cmp::max(n.min(100), 1));", "100"),
            ("if n > MAX { return Err(E); } it(n.max(1));", "100"),
            (
                "if n > MAX || m > 200 { return Err(E); } it(n.max(m));",
                "200",
            ),
            ("it(i.min(100).max(j));", "-"),
            (
                "if i > 100 || j > 9 { return Err(E); } it(i.max(j));",
                "100 or negative",
            ),
            (
                "if i > 100 || j > 9 || j < 0 { return Err(E); } it(i.max(j) as usize);",
                "100",
            ),
            ("it(n.max(1));", "-"),
            ("it(n.min(100).max(m));", "-"),
            ("it(n.min(m).max(1));", "-"),
            // What comes out of an option, or something else.
            ("it(small(n).unwrap_or(5));", "100"),
            ("it(small(n).unwrap_or(500));", "500"),
            ("it(small(n).ok().unwrap_or(5));", "100"),
            ("it(small(n).unwrap_or_default());", "100"),
            ("it(small(n).unwrap_or_else(|_| 5));", "100"),
            ("it(small(n).unwrap_or_else(|_| { log(); 5 }));", "100"),
            ("it(small(n).unwrap_or_else(|_| panic!()));", "100"),
            ("it(small(n).unwrap_or(m.min(200)));", "200"),
            ("it(off(i).unwrap_or(5));", "100 or negative"),
            ("it(small(n).unwrap_or(m));", "-"),
            ("it(small(n).unwrap_or_else(|_| m));", "-"),
            (
                "it(small(n).unwrap_or_else(|_| { if a { return m; } 5 }));",
                "-",
            ),
            (
                "let z: Option<u64> = r.z(); it(z.filter(|z| *z <= 100).unwrap_or(20));",
                "100",
            ),
            ("let z: Option<u64> = r.z(); it(z.unwrap_or(20));", "-"),
            (
                "let z: Size = r.z()?; if z > 100 { return Err(E); } it(z.unwrap_or(20));",
                "-",
            ),
            // What a closure makes of it.
            (
                "let z: Option<u64> = r.z(); it(z.map_or(20, |z| z.min(100)));",
                "100",
            ),
            (
                "let z: Option<u64> = r.z(); it(z.map_or_else(|| 20, |z| z.min(100)));",
                "100",
            ),
            (
                "let z: Option<u64> = r.z(); it(z.map(|z| z.min(100)).unwrap_or(20));",
                "100",
            ),
            (
                "let z: Option<u64> = r.z(); let k = z.and_then(|z| if z > MAX { None } else { Some(z) })?; it(k);",
                "100",
            ),
            (
                "let z: Option<u64> = r.z(); it(z.map_or(m, |z| z.min(100)));",
                "-",
            ),
            ("let z: Option<u64> = r.z(); it(z.map_or(20, |z| z));", "-"),
            (
                "let z: Option<u64> = r.z(); it(z.map_or(20, |z| { if a { return z; } z.min(100) }));",
                "-",
            ),
        ],
    );
    each(
        least,
        "fn check(n: u64) -> Result<u64, E> { if n < MIN { return Err(E); } Ok(n) }",
        &[
            ("it(check(n).unwrap_or(9));", "5"),
            ("it(check(n).unwrap_or(1));", "1"),
            ("it(check(n).unwrap_or(0));", "-"),
            ("it(check(n).unwrap_or_default());", "-"),
            (
                "let z: Option<u64> = r.z(); it(z.map_or(20, |z| z.max(3)));",
                "3",
            ),
        ],
    );
}

/// Nobody knows whether `y` has a sign. So `y as usize` can be huge, also if it comes out of an `if`
/// or a function.
#[test]
fn one_of_two_numbers_without_a_type() {
    let mut wrong = Vec::new();
    for (code, expected) in [
        (
            "let k = if y > 100 { 100 } else { y }; it(k as usize);",
            "-",
        ),
        ("let k = if y > 100 { 100 } else { y }; it(k);", "100"),
        (
            "let k = if y > 100 || y < 0 { 100 } else { y }; it(k as usize);",
            "100",
        ),
        (
            "if y == 0 { return Err(E); } let k = if y > 100 { 100 } else { y }; it(k as usize);",
            "-",
        ),
        (
            "if y < 1 { return Err(E); } let k = if y > 100 { 100 } else { y }; it(k as usize);",
            "100",
        ),
        (
            "let k = Some(y).filter(|y| *y <= 100).unwrap_or(5); it(k as usize);",
            "-",
        ),
        (
            "let k = Some(y).filter(|y| *y <= 100).unwrap_or(5); it(k);",
            "100",
        ),
        (
            "let k = if a { y.min(100) } else { 5 }; it(k as usize);",
            "-",
        ),
        (
            "let k = if a { y.clamp(0, 100) } else { 5 }; it(k as usize);",
            "100",
        ),
        ("let k = y.min(100).max(9); it(k as usize);", "100"),
        // Here, the type is there.
        (
            "let k = if n > 100 { 100 } else { n }; it(k as usize);",
            "100",
        ),
        (
            "let k = if a { n.min(100) / 2 } else { 5 }; it(k as usize);",
            "100",
        ),
        (
            "let k = if i > 100 { 100 } else { i }; it(k as usize);",
            "-",
        ),
        (
            "let k = if i > 100 { 100 } else { i }; it(k);",
            "100 or negative",
        ),
        (
            "let k = if i > 100 || i < 0 { 100 } else { i }; it(k as usize);",
            "100",
        ),
        (
            "let mut k = if i > 100 || i < 0 { 9 } else { i }; k -= 5; it(k as usize);",
            "-",
        ),
        (
            "let mut k = if i > 100 || i < 0 { 9 } else { i }; k -= 5; it(k);",
            "100 or negative",
        ),
        // From a function, and from all who call one.
        ("let k = small(y); it(k as usize);", "-"),
        ("let k = small(y); it(k);", "100"),
        ("let k = small_size(n); it(k as usize);", "100"),
        (
            "fn load(k: Size) { it(k as usize); } load(y.min(100));",
            "-",
        ),
        ("fn load(k: Size) { it(k); } load(y.min(100));", "100"),
        (
            "fn load(k: Size) { it(k as usize); } load(y.clamp(0, 100));",
            "100",
        ),
        (
            "fn load(k: Size) { it(k as usize); } load(5); load(9);",
            "9",
        ),
        (
            "fn load(k: u64) { it(k as usize); } load(n.min(100));",
            "100",
        ),
    ] {
        let code = format!("let y = r.read()?; {code}");
        let said = most(
            &code,
            "fn small(y: Size) -> Size { if y > 100 { return 100; } y }
             fn small_size(y: u64) -> u64 { if y > 100 { return 100; } y }",
        );
        if said != expected {
            wrong.push(format!("{code}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// This keeps a maximum, but `5.min(-1)` can be huge as a `usize`.
#[test]
fn a_number_that_gets_smaller() {
    let known = "if n > 100 { return Err(E); }";
    let signed = "if i < 0 || i > 100 { return Err(E); }";
    let both = "if i < 0 || i > 100 || j < 0 { return Err(E); }";
    let mut wrong = Vec::new();
    for (before, body, expected) in [
        (known, "it(n.saturating_sub(1));", "100 by 100"),
        (known, "it(n.saturating_sub(m));", "100 by 100"),
        (known, "n = n.saturating_sub(1); it(n);", "100 by 100"),
        (
            known,
            "let k = n.saturating_sub(m) as usize; it(k);",
            "100 by 100",
        ),
        (
            known,
            "while a { it(n); n = n.saturating_sub(1); }",
            "100 by 100",
        ),
        (
            known,
            "while a { it(n); n = n.saturating_sub(m); }",
            "100 by 100",
        ),
        (known, "while a { it(n); n = n / 2; }", "100 by 100"),
        (known, "while a { it(n); n = n.min(m); }", "100 by 100"),
        (known, "while a { it(n); n = m.saturating_sub(n); }", "-"),
        (known, "while a { it(n); n = m.saturating_sub(1); }", "-"),
        (known, "while a { it(n); n = n.max(m); }", "-"),
        (known, "while a { it(n); n = n - 1; }", "-"),
        (known, "it(m.saturating_sub(n));", "-"),
        (known, "it(n.saturating_sub(1) - 1);", "-"),
        (
            "if n < 1 || n > 100 { return Err(E); }",
            "it(n - 1);",
            "100 by 100",
        ),
        (
            "if n < 1 || n > 100 { return Err(E); }",
            "it(n.saturating_sub(1) - 1);",
            "-",
        ),
        (
            "",
            "if row.size > 9 { return Err(E); } row.size = row.size.saturating_sub(1); it(row.size);",
            "9 by 9",
        ),
        (
            "",
            "if row.size > 9 { return Err(E); } while a { it(row.size); row.size = row.size.saturating_sub(1); }",
            "9 by 9",
        ),
        (
            "",
            "if row.size > 9 { return Err(E); } while a { it(row.size); row.size = m.saturating_sub(1); }",
            "-",
        ),
        // With a sign, the other number can be less than zero.
        (
            signed,
            "let k = i.saturating_sub(5); it(k);",
            "100 by 100 or negative",
        ),
        (signed, "let k = i.saturating_sub(5); it(k as usize);", "-"),
        (signed, "let k = i.saturating_sub(j); it(k);", "-"),
        (signed, "while a { it(i); i = i.saturating_sub(j); }", "-"),
        (signed, "let k = i.min(j) as usize; it(k);", "-"),
        (signed, "let k = i.min(7) as usize; it(k);", "7 by 100 7 i"),
        (signed, "let k = i.min(n as i64) as usize; it(k);", "-"),
        (
            signed,
            "let k = i.min(w as i64) as usize; it(k);",
            "100 by 100 i w as i64",
        ),
        (signed, "let k = (i / j) as usize; it(k);", "-"),
        (signed, "let k = (i / 2) as usize; it(k);", "100 by 100"),
        (signed, "let k = (i % j) as usize; it(k);", "100 by 100"),
        (both, "let k = i.min(j) as usize; it(k);", "100 by 100 i j"),
        (both, "let k = (i / j) as usize; it(k);", "100 by 100"),
    ] {
        let body = format!("{before} {body}");
        let said = most(&body, "");
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What a number was compared with can have a maximum itself.
#[test]
fn a_maximum_that_has_a_maximum() {
    let taken = "let z: usize = r.z()?;";
    let mut wrong = Vec::new();
    for (body, expected) in [
        ("for k in 0..n.min(100) { it(k); }", "99 by <n.min(100)"),
        ("for k in 0..=n.min(MAX) { it(k); }", "100 by n.min(MAX)"),
        (
            "for k in 0..n.clamp(1, 100) { it(k); }",
            "99 by <n.clamp(1, 100)",
        ),
        ("for k in 0..n % 100 { it(k); }", "98 by <n % 100"),
        ("for k in 0..n & 0xff { it(k); }", "254 by <n & 0xff"),
        (
            "for k in 0..n.min(m).min(100) { it(k); }",
            "99 by <n.min(m).min(100)",
        ),
        (
            "for k in 0..std::cmp::min(n, 100) { it(k); }",
            "99 by <std::cmp::min(n, 100)",
        ),
        (
            "for k in 0..z.min(100) as u64 { it(k); }",
            "99 by <z.min(100) as u64",
        ),
        (
            "for k in 0..u64::try_from(z.min(100))? { it(k); }",
            "99 by <u64::try_from(z.min(100))?",
        ),
        ("for k in 0..n.max(100) { it(k); }", "by <n.max(100)"),
        ("for k in 0..n.min(m) { it(k); }", "by <n.min(m)"),
        ("for k in 0..n % m { it(k); }", "by <n % m"),
        (
            "if n > m.min(100) { return Err(E); } it(n);",
            "100 by m.min(100)",
        ),
        ("if n - m.min(5) > 100 { return Err(E); } it(n);", "105"),
        ("if n / m.min(5) > 100 { return Err(E); } it(n);", "504"),
        ("it(n % m.min(5));", "4 by <m.min(5) n"),
        // The other one can be less than zero.
        (
            "if i / j.min(5) > 100 { return Err(E); } it(i);",
            "- or negative",
        ),
        (
            "if i >> j.min(5) > 100 { return Err(E); } it(i);",
            "- or negative",
        ),
        ("it(i % j.min(5));", "-"),
        (
            "for k in 0..i.min(5) as u64 { it(k); }",
            "by <i.min(5) as u64",
        ),
        (
            "if n > (j & 7) as u64 { return Err(E); } it(n);",
            "7 by (j & 7) as u64",
        ),
        // How long a list is.
        ("list(&xs[..z.min(100)]);", "100 by z.min(100)"),
        (
            "let head = &xs[..xs.len().min(100)]; list(head);",
            "100 by xs.len().min(100)",
        ),
        ("xs.truncate(z.min(100)); list(&xs);", "100 by z.min(100)"),
        ("list(xs.iter().take(z.min(100)));", "100 by z.min(100)"),
        ("xs.truncate(z.max(100)); list(&xs);", "by z.max(100)"),
    ] {
        let said = most(&format!("{taken} {body}"), "");
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// An item of a list has no name of its own.
#[test]
fn an_item_of_a_list() {
    let others = "
        fn is_ok(n: u64) -> bool { n <= 100 }
        fn check(ks: &[u64]) -> Result<(), E> { if ks[0] > 100 { return Err(E); } Ok(()) }";
    let mut wrong = Vec::new();
    for (body, expected) in [
        ("if ks[0] > 100 { return Err(E); } it(ks[0]);", "100 by 100"),
        ("if ks[z] > 100 { return Err(E); } it(ks[z]);", "100 by 100"),
        (
            "if ks[0] > 100 { return Err(E); } let k = ks[0]; it(k);",
            "100 by 100",
        ),
        (
            "if ks[0] as usize > 100 { return Err(E); } it(ks[0] as u32);",
            "100 by 100",
        ),
        ("if is_ok(ks[z]) { it(ks[z]); }", "100 by 100"),
        ("check(&ks)?; it(ks[0]);", "100 by 100"),
        ("ks[z] = n.min(100); it(ks[z]);", "100 by 100 n"),
        ("if ks[z] > 100 { ks[z] = 100; } it(ks[z]);", "100 by 100"),
        (
            "if ks[0] > 100 { return Err(E); } while a { it(ks[0]); ks[1] /= 2; }",
            "100 by 100",
        ),
        ("if n > ks[0] { return Err(E); } it(n);", "by ks[0]"),
        (
            "let map: HashMap<String, u64> = r.map(); if map[\"a\"] > 9 { return Err(E); } it(map[\"a\"]);",
            "9 by 9",
        ),
        (
            "let all: Vec<Vec<u64>> = r.all(); if all[0][z] > 9 { return Err(E); } it(all[0][z]);",
            "9 by 9",
        ),
        // It can be another one.
        ("if ks[0] > 100 { return Err(E); } it(ks[1]);", "-"),
        ("if ks[z] > 100 { return Err(E); } z += 1; it(ks[z]);", "-"),
        (
            "if ks[z] > 100 { return Err(E); } ks[y] = m; it(ks[z]);",
            "-",
        ),
        (
            "if ks[0] > 100 { return Err(E); } ks[0] += m; it(ks[0]);",
            "-",
        ),
        (
            "if ks[0] > 100 { return Err(E); } ks.insert(0, m); it(ks[0]);",
            "-",
        ),
        (
            "if ks[0] > 100 { return Err(E); } ks = r.all(); it(ks[0]);",
            "-",
        ),
        (
            "if ks[0] > 100 { return Err(E); } for k in &mut ks { *k = m; } it(ks[0]);",
            "-",
        ),
        (
            "if ks[0] > 100 { return Err(E); } fill(&mut ks); it(ks[0]);",
            "-",
        ),
        (
            "if ks[r.next()] > 100 { return Err(E); } it(ks[r.next()]);",
            "-",
        ),
        ("if n > ks[0] { return Err(E); } ks[0] = 0; it(n);", "-"),
        ("if xs[..9] > ys { return Err(E); } it(xs[..9]);", "9 by 9"),
    ] {
        let body = format!("let mut ks: Vec<u64> = r.all(); let mut z: usize = r.z(); {body}");
        let said = most(&body, others);
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    each(
        least,
        "",
        &[
            ("if xs[0] == 0 { return Err(E); } it(xs[0]);", "1"),
            ("if xs[0] == 0 { return Err(E); } it(9 / xs[0]);", "-"),
            ("if xs[0] == 0 { return Err(E); } it(xs[1]);", "-"),
            ("xs[0] = n.max(3); it(xs[0]);", "3 by 3 n"),
        ],
    );
}

/// The check is in a closure or in an arm, and the number is what comes out of an option.
#[test]
fn a_check_of_what_is_inside() {
    let known = "100 by 100";
    let taken = "let z: Option<u64> = r.z();";
    let mut wrong = Vec::new();
    for (body, expected) in [
        (
            "if n.checked_add(m).is_none_or(|all| all > 100) { return Err(E); } it(n);",
            known,
        ),
        (
            "if n.checked_add(m).is_none_or(|all| all > 100) { return Err(E); } it(m);",
            known,
        ),
        (
            "if n.checked_add(m).is_none_or(|all| { all > 100 }) { return Err(E); } it(n);",
            known,
        ),
        (
            "if n.checked_add(m).is_none_or(|all| a || all > 100) { return Err(E); } it(n);",
            known,
        ),
        (
            "if n.checked_add(m).is_some_and(|all| all <= 100) { it(n); }",
            known,
        ),
        (
            "if !n.checked_add(m).is_some_and(|all| all <= 100) { return Err(E); } it(n);",
            known,
        ),
        (
            "if n.checked_mul(4).map_or(true, |all| all > 100) { return Err(E); } it(n);",
            known,
        ),
        (
            "if n.checked_mul(4).map_or(false, |all| all <= 100) { it(n); }",
            known,
        ),
        (
            "if a && n.checked_add(m).is_some_and(|all| all <= 100) && it(n) { log(); }",
            known,
        ),
        (
            "match n.checked_add(m) { Some(all) if all <= 100 => {} _ => return Err(E) } it(n);",
            known,
        ),
        (
            "match n.checked_add(m) { Some(all) if all <= 100 => it(n), _ => {} }",
            known,
        ),
        (
            "match n.checked_add(m) { Some(all) => { if all > 100 { return Err(E); } it(n); } _ => {} }",
            known,
        ),
        (
            "if z.is_none_or(|z| z > 100) { return Err(E); } it(z);",
            known,
        ),
        // There is a way around the check.
        (
            "if z.is_some_and(|z| { if a { return true; } z <= 100 }) { it(z); }",
            "-",
        ),
        (
            "if z.is_none_or(|z| { if a { return false; } z > 100 }) { return Err(E); } it(z);",
            "-",
        ),
        (
            "if z.map_or(false, |z| { if a { return true; } z <= 100 }) { it(z); }",
            "-",
        ),
        (
            "if z.is_some_and(|z| if a { true } else { z <= 100 }) { it(z); }",
            "-",
        ),
        (
            "if z.is_some_and(|z| { if a { return false; } z <= 100 }) { it(z); }",
            known,
        ),
        (
            "if z.is_some_and(|z| if a { false } else { z <= 100 }) { it(z); }",
            known,
        ),
        (
            "if z.is_some_and(|z| match a { true => panic!(), false => z <= 100 }) { it(z); }",
            known,
        ),
        // Without a number, nobody can use it.
        (
            "if z.is_some_and(|z| z > 100) { return Err(E); } it(z);",
            known,
        ),
        (
            "if z.is_some_and(|z| z > 100) { return Err(E); } let k = z.unwrap_or(5); it(k);",
            "100",
        ),
        (
            "if n.checked_mul(4).is_some_and(|all| all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if n.checked_mul(4).map_or(false, |all| all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if n.checked_mul(4).map_or(a, |all| all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "match n.checked_add(m) { Some(all) if all > 100 => return Err(E), _ => {} } it(n);",
            "-",
        ),
        (
            "match n.checked_add(m) { Some(all) if all <= 100 => {} _ => log() } it(n);",
            "-",
        ),
        (
            "match n.checked_add(m) { Some(0..=9) => {} _ => return Err(E) } it(z);",
            "-",
        ),
        // It is about something else.
        (
            "if n.checked_add(m).is_none_or(|all| all > 100) { it(n); }",
            "-",
        ),
        (
            "if n.checked_add(m).is_none_or(|all| m > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if n.checked_add(m).is_none_or(|all| all > 100) { return Err(E); } n = big(); it(n);",
            "-",
        ),
        (
            "if n.checked_add(m).is_none_or(|all| a && all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if n.wrapping_add(m).frobnicate(|all| all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if n.overflowing_add(m).is_none_or(|(all, _)| all > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "if check(n).is_err_and(|e| e.code > 100) { return Err(E); } it(n);",
            "-",
        ),
        (
            "match (n, m) { (k, _) if k <= 100 => {} _ => return Err(E) } it(m);",
            "-",
        ),
    ] {
        let said = most(&format!("{taken} {body}"), "");
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    each(
        least,
        "",
        &[
            (
                "let z: Option<u64> = r.z(); if z.is_none_or(|z| z < 5) { return Err(E); } it(z);",
                "5 by 5",
            ),
            (
                "let z: Option<u64> = r.z(); if z == Some(0) { return Err(E); } it(z);",
                "-",
            ),
        ],
    );
}

/// A huge `n` has no `n.checked_mul(4)`. So if a check also goes well without a number, it says
/// nothing about the `n`.
#[test]
fn a_number_that_can_be_missing() {
    let others = "
        fn check(o: Option<u64>) -> Result<(), E> { if o.is_some_and(|o| o > 100) { return Err(E); } Ok(()) }
        fn is_fine(o: Option<u64>) -> bool { o.is_none_or(|o| o <= 100) }
        fn is_small(o: Option<u64>) -> bool { o.is_some_and(|o| o <= 100) }
        fn is_less(o: Option<u64>) -> bool { o <= Some(100) }";
    let known = "100 by 100";
    let mut wrong = Vec::new();
    let taken = "let z = n.checked_mul(4); let y: Option<u64> = r.y();";
    for (check, then, expected) in [
        ("if z.is_some_and(|z| z > 100) { return Err(E); }", "n", "-"),
        (
            "if z.is_some_and(|z| z > 100) { return Err(E); }",
            "z",
            known,
        ),
        ("if z.is_ok_and(|z| z > 100) { return Err(E); }", "n", "-"),
        (
            "if z.map_or(false, |z| z > 100) { return Err(E); }",
            "n",
            "-",
        ),
        ("if z.unwrap_or(0) > 100 { return Err(E); }", "n", "-"),
        ("if z.unwrap_or(0) > 100 { return Err(E); }", "z", known),
        ("if z.unwrap_or(m) > 100 { return Err(E); }", "n", "-"),
        (
            "if z.unwrap_or_default() > 100 { return Err(E); }",
            "n",
            "-",
        ),
        (
            "let k = z.unwrap_or(0); if k > 100 { return Err(E); }",
            "n",
            "-",
        ),
        (
            "let k = z; if k.is_some_and(|k| k > 100) { return Err(E); }",
            "n",
            "-",
        ),
        (
            "match z { z if z.unwrap_or(0) > 100 => return Err(E), _ => {} }",
            "n",
            "-",
        ),
        // `None` is less than each `Some`.
        ("if z > Some(100) { return Err(E); }", "n", "-"),
        ("if z > Some(100) { return Err(E); }", "z", "by Some(100)"),
        (
            "let top = Some(100); if z > top { return Err(E); }",
            "n",
            "-",
        ),
        (
            "if n.checked_mul(4) > row.most { return Err(E); }",
            "n",
            "-",
        ),
        ("check(z)?;", "n", "-"),
        ("check(z)?;", "z", known),
        ("check(n.checked_mul(4))?;", "n", "-"),
        ("if !is_fine(z) { return Err(E); }", "n", "-"),
        ("if !is_less(z) { return Err(E); }", "n", "-"),
        // Other ways to say that the `n` was too large.
        (
            "let k = u32::try_from(n).ok(); if k.is_some_and(|k| k > 100) { return Err(E); }",
            "n",
            "-",
        ),
        (
            "let k = u32::try_from(n); if k.is_ok_and(|k| k > 100) { return Err(E); }",
            "n",
            "-",
        ),
        (
            "let k = n.to_usize(); if k.is_some_and(|k| k > 100) { return Err(E); }",
            "n",
            "-",
        ),
        // Here, there is a number.
        (
            "if z.is_none_or(|z| z > 100) { return Err(E); }",
            "n",
            known,
        ),
        (
            "if z.map_or(true, |z| z > 100) { return Err(E); }",
            "n",
            known,
        ),
        (
            "if !z.is_some_and(|z| z <= 100) { return Err(E); }",
            "n",
            known,
        ),
        (
            "if z.unwrap_or(u64::MAX) > 100 { return Err(E); }",
            "n",
            known,
        ),
        ("if z.unwrap() > 100 { return Err(E); }", "n", known),
        ("if z? > 100 { return Err(E); }", "n", known),
        (
            "let Some(k) = z else { return Err(E) }; if k > 100 { return Err(E); }",
            "n",
            known,
        ),
        ("if !is_small(z) { return Err(E); }", "n", known),
        // Without a number, nobody can use these.
        (
            "let k = x.text.parse().ok(); if k.is_some_and(|k| k > 100) { return Err(E); }",
            "k",
            known,
        ),
        (
            "let k = row.most; if k.is_some_and(|k| k > 100) { return Err(E); }",
            "row.most",
            known,
        ),
        (
            "let k = row.most.as_ref(); if k.unwrap_or(0) > 100 { return Err(E); }",
            "row.most",
            known,
        ),
        // Without a `y`, nobody looked at anything.
        ("if y.is_some_and(|y| n > 100) { return Err(E); }", "n", "-"),
        (
            "if y.is_some_and(|y| check(Some(n)).is_err()) { return Err(E); }",
            "n",
            "-",
        ),
        (
            "if y.is_some_and(|y| { let k = n; k > 100 }) { return Err(E); }",
            "n",
            "-",
        ),
        (
            "if y.is_some_and(|y| { let k = y; k > 100 }) { return Err(E); }",
            "y",
            known,
        ),
        (
            "if y.is_some_and(|y| row.most.is_some_and(|k| k > 100)) { return Err(E); }",
            "row.most",
            "-",
        ),
        (
            "if y.is_none_or(|y| n > 100) { return Err(E); }",
            "n",
            known,
        ),
    ] {
        let body = format!("{taken} {check} it({then});");
        let said = most(&body, others);
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    each(
        least,
        "",
        &[
            (
                "let z = n.checked_sub(9); if z.is_some_and(|z| z < 5) { return Err(E); } it(n);",
                "-",
            ),
            (
                "let z = n.checked_sub(9); if z.unwrap_or(7) < 5 { return Err(E); } it(n);",
                "-",
            ),
            (
                "let z = n.checked_sub(9); if z.unwrap_or(7) < 5 { return Err(E); } it(z);",
                "5 by 5",
            ),
            (
                "let z = n.checked_sub(9); if z.unwrap_or(0) < 5 { return Err(E); } it(n);",
                "14 by 5",
            ),
            (
                "let z = n.checked_sub(9); if z.is_none_or(|z| z < 5) { return Err(E); } it(n);",
                "14 by 5",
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

/// `n -= 1` reads the old number, and `n = 1` does not.
#[test]
fn the_number_that_an_assignment_changes() {
    let ends = |change: &str| {
        let code = format!("{LIB} fn f(k: u64) {{ let mut n = k.clamp(4, 9); {change}; it(n); }}");
        let found = run_once(&[("src/lib.rs", &code)], |cx, out| {
            let all = cx.find(|code| matches!(code.kind(), Kind::Assign { .. }));
            let Kind::Assign { target, .. } = *all[0].kind() else {
                return;
            };
            let at = all[0].at(target);
            let least = in_time(|| cx.minimums()).into_iter();
            let least = least.filter(|one| one.uses().contains(&at));
            let least = least.filter_map(|one| one.number()).max();
            let most = in_time(|| cx.maximums()).into_iter();
            let most = most.filter(|one| one.uses().contains(&at));
            let most = most.filter_map(|one| one.number()).min();
            out.report(at, format!("{least:?} {most:?}"));
        });
        found[0].message().to_owned()
    };
    for change in ["n -= 1", "n += 1", "n *= 2"] {
        assert_eq!(ends(change), "Some(4) Some(9)", "{change}");
    }
    assert_eq!(ends("n = 1"), "None None");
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
            "if let Some(k) = xs.iter().position(|x| *x == 3) { it(k); }",
            "< xs.iter().position(|x| *x == 3)",
        ),
        (
            "match xs.iter().rposition(|x| *x == 3) { Some(k) => it(k), None => {} }",
            "< xs.iter().rposition(|x| *x == 3)",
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

/// `trim` can make a text shorter, but not longer.
#[test]
fn a_text_made_of_another_one() {
    let known = "100 by 100";
    let mut wrong = Vec::new();
    let mut each = |say: fn(&str, &str) -> String, check: &str, body: &str, expected: &str| {
        let body = format!("{check} {body}");
        let said = say(
            &body,
            "pub struct Name; impl Name { pub fn trim(&self) -> String { all() } }",
        );
        if said != expected {
            wrong.push(format!("{body}\n    {said}, and not {expected}"));
        }
    };
    for (body, expected) in [
        ("list(row.name.trim());", known),
        ("let s = row.name.trim(); list(s);", known),
        (
            "let s = row.name.trim_start_matches('a').to_string(); list(&s);",
            known,
        ),
        ("let s = row.name.strip_prefix(\"a\")?; list(s);", known),
        (
            "if let Some(s) = row.name.strip_suffix(\"a\") { list(s); }",
            known,
        ),
        ("let s = row.name.to_ascii_lowercase(); list(&s);", known),
        ("let s = row.name.trim().as_bytes(); list(s);", known),
        // `ß` is `SS` as a large letter.
        ("let s = row.name.to_uppercase(); list(&s);", "-"),
        ("let s = row.name.replace('a', \"bc\"); list(&s);", "-"),
        ("let s = row.other.trim(); list(s);", "-"),
        (
            "let s = row.name.strip_prefix(\"a\").unwrap_or(&row.other); list(s);",
            "-",
        ),
    ] {
        let check = "if row.name.len() > 100 { return Err(E); }";
        each(most, check, body, expected);
    }
    for (body, expected) in [
        ("let s = String::from_utf8(xs)?; list(&s);", known),
        ("list(&String::from_utf8(xs)?);", known),
        ("let s = std::str::from_utf8(&xs)?.trim(); list(s);", known),
        (
            "if let Ok(s) = std::str::from_utf8(&xs) { list(s); }",
            known,
        ),
        (
            "let s = std::str::from_utf8(&xs).unwrap_or_default(); list(s);",
            known,
        ),
        // Each wrong byte gets three new ones.
        ("let s = String::from_utf8_lossy(&xs); list(&s);", "-"),
    ] {
        let check = "if xs.len() > 100 { return Err(E); }";
        each(most, check, body, expected);
    }
    for (body, expected) in [
        ("let s = String::from_utf8(xs)?; list(&s);", "3 by 3"),
        ("let s = xs.to_ascii_uppercase(); list(&s);", "3 by 3"),
        ("let s = std::str::from_utf8(&xs)?.trim(); list(s);", "-"),
        (
            "let s = std::str::from_utf8(&xs).unwrap_or_default(); list(s);",
            "-",
        ),
    ] {
        let check = "if xs.len() < 3 { return Err(E); }";
        each(least, check, body, expected);
    }
    each(
        most,
        "let s: Name = r.name(); if s.len() > 9 { return Err(E); }",
        "let t = s.trim(); list(t);",
        "-",
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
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
            (
                "let ys = { if xs.len() > 9 { return Err(E); } xs }; list(&ys);",
                "9 by 9",
            ),
            (
                "let ys = 'a: { if xs.len() > 9 { break 'a other(); } xs }; list(&ys);",
                "-",
            ),
            ("let _ = check(&row.name); list(&row.name);", "-"),
            ("only_logs(&row.name)?; list(&row.name);", "-"),
            ("check(&row.name)?; list(&row.other);", "-"),
        ],
    );
}

/// There can be a lot in five texts, but not in five numbers.
#[test]
fn a_short_list_with_small_items() {
    let mut wrong = Vec::new();
    for (ty, expected) in [
        ("Vec<u8>", true),
        ("&[u64]", true),
        ("Vec<bool>", true),
        ("Vec<Uuid>", true),
        ("Vec<Option<u64>>", true),
        ("Vec<[u8; 32]>", true),
        ("Vec<(u64, Option<Uuid>)>", true),
        ("Arc<Vec<u64>>", true),
        ("Option<Vec<u64>>", true),
        ("HashSet<u64>", true),
        ("HashMap<u64, u64>", true),
        ("HashMap<u64, u64, RandomState>", true),
        ("MutexGuard<'_, Vec<u8>>", true),
        ("RwLockReadGuard<'_, HashMap<Uuid, u64>>", true),
        ("Vec<String>", false),
        ("Vec<&[u8]>", false),
        ("Vec<Box<[u8]>>", false),
        ("Vec<[String; 2]>", false),
        ("Vec<Option<String>>", false),
        ("Vec<(u64, String)>", false),
        ("Vec<Vec<u8>>", false),
        ("Vec<Row>", false),
        ("Vec<other::Uuid>", false),
        ("HashMap<u64, String>", false),
        ("HashMap<String, u64>", false),
        ("MutexGuard<'_, Vec<String>>", false),
        ("Unknown", false),
    ] {
        let code = format!(
            "use std::collections::{{HashMap, HashSet, hash_map::RandomState}};
             use std::sync::{{Arc, MutexGuard, RwLockReadGuard}}; use uuid::Uuid;
             struct Row {{ id: u64 }} mod other {{ pub struct Uuid(pub String); }}
             fn f(all: {ty}) {{ if all.len() > 5 {{ return; }} list(all); }}"
        );
        let found = run_once(&[("src/lib.rs", &code)], |cx, out| {
            for text in in_time(|| cx.limited_texts()) {
                out.report(text, "short");
            }
        });
        if !found.is_empty() != expected {
            wrong.push(ty);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let code = "fn f(q: Mutex<Vec<u8>>) {
        let all = q.lock().unwrap(); if all.len() > 5 { return; } list(&all); }";
    let found = run_once(&[("src/lib.rs", code)], |cx, out| {
        for text in in_time(|| cx.limited_texts()) {
            out.report(text, "short");
        }
    });
    assert_eq!(found.len(), 1);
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
            "let p = &s.pattern[..s.pattern.len().min(200)]; regex::Regex::new(p);",
        ),
        (
            1,
            "let p = &s.pattern[..s.pattern.len().min(s.most)]; regex::Regex::new(p);",
        ),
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

/// How long a list of the caller is. It only helps as long as the list stays that long.
#[test]
fn a_helper_that_compares_with_a_list() {
    let helpers = "fn below(i: u64, all: &[u8]) -> Result<(), E> {
            if i >= all.len() as u64 { return Err(E); }
            Ok(())
        }
        fn above(i: u64, all: &[u8]) -> Result<(), E> {
            if i < all.len() as u64 { return Err(E); }
            Ok(())
        }";
    each(
        most,
        helpers,
        &[
            ("below(n, &xs)?; it(n);", "by <all.len() as u64"),
            ("below(n, &xs)?; xs.push(1); it(n);", "by <all.len() as u64"),
            ("below(n, &xs)?; xs.clear(); it(n);", "-"),
            // Another thread can clear it.
            ("below(n, &q.lock())?; it(n);", "-"),
        ],
    );
    each(
        least,
        helpers,
        &[
            ("above(n, &xs)?; it(n);", "by all.len() as u64"),
            ("above(n, &xs)?; xs.pop(); it(n);", "by all.len() as u64"),
            ("above(n, &xs)?; xs.push(1); it(n);", "-"),
        ],
    );
}
