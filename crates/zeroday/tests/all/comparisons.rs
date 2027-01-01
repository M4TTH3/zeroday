//! Checks what a rule can find out about a value from the comparisons around it.

use crate::support;
use zeroday::check;
use zeroday::sdk::{
    Code, FileCx, Findings, Kind, Plugin, ProjectCx, Sign, Taint, any_of, input_of_type, value_of,
};

/// What is known about the `x` in the first `at(x)`, such as `<= MAX`.
fn known(body: &str) -> String {
    let rule = |cx: FileCx, out: &mut Findings| {
        let value = cx.calls("at")[0].arg(0).unwrap();
        let shown = value.comparisons().into_iter().map(|one| {
            let sign = match one.sign {
                Sign::Less => "<",
                Sign::AtMost => "<=",
                Sign::Equal => "==",
                Sign::NotEqual => "!=",
                Sign::AtLeast => ">=",
                Sign::More => ">",
            };
            match one.other {
                Some(other) => format!("{sign} {}", other.text()),
                None => format!("{sign} {}", one.number().unwrap()),
            }
        });
        out.report(value, shown.collect::<Vec<_>>().join(", "));
    };
    let code = format!(
        "const MAX: u32 = 9; struct Page {{ size: u32, last: u32 }}
        impl Page {{ fn grow(&mut self) {{ self.size += 1; }} fn show(&self) {{}} }}
        fn at<T>(x: T) {{}} fn fill(n: &mut u32) {{ *n = 3; }}
        struct Own {{ list: Vec<u8> }}
        impl Own {{ fn len(&self) -> usize {{ self.list.len() }} }}
        fn f(mut n: u32, m: u32, i: usize, mut s: i32, t: i32, x: f64, list: &mut Vec<u32>, mut buffer: BytesMut, mut text: String, mut page: Page, y: bool, own: &mut Own) {{ {body} }}"
    );
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

#[track_caller]
fn check_all(cases: &[(&str, &str)]) {
    let mut wrong = String::new();
    for (body, expected) in cases {
        let found = known(body);
        if found != *expected {
            wrong += &format!("{body}\n  is:  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn the_value_is_always_on_the_left() {
    check_all(&[
        ("at(n);", ""),
        ("if n < MAX { at(n); }", "< MAX"),
        ("if MAX > n { at(n); }", "< MAX"),
        ("if MAX >= n { at(n); }", "<= MAX"),
        ("if n > MAX { return; } at(n);", "<= MAX"),
        ("if MAX <= n { return; } at(n);", "< MAX"),
        ("if !(n > MAX) { at(n); }", "<= MAX"),
        ("if n == 0 { return; } at(n);", "!= 0"),
        ("if n != 5 { return; } at(n);", "== 5"),
        ("if n < m && m < MAX { at(n); }", "< m"),
        ("if n < m && m < MAX { at(m); }", "> n, < MAX"),
        ("if n < 3 || n > 5 { return; } at(n);", ">= 3, <= 5"),
        // Only one of them is so.
        ("if n < 3 || y { at(n); }", ""),
        ("if n < 3 && y { return; } at(n);", ""),
        ("if m < 3 { at(n); }", ""),
        ("if y { if n == 0 { return; } } at(n);", ""),
        ("if n > 0 { } at(n);", ""),
        ("if y { go(); } else if n > 0 { at(n); }", "> 0"),
        ("if n == 0 { go(); } else { at(n); }", "!= 0"),
        ("n > 0 && at(n);", "> 0"),
        ("n == 0 || at(n);", "!= 0"),
        ("if let Some(k) = load() && n > k { at(n); }", "> k"),
        ("if n > 0 { spawn(async move { at(n) }); }", "> 0"),
        (
            "spawn(async move { if n > 0 { go().await; at(n) } });",
            "> 0",
        ),
        ("#[cfg(unix)] if n == 0 { return; } at(n);", ""),
        // More than numbers.
        (
            "let name = load(); if name == \"admin\" { at(name); }",
            "== \"admin\"",
        ),
    ]);
}

#[test]
fn there_are_many_ways_to_compare() {
    check_all(&[
        ("assert!(n < MAX); at(n);", "< MAX"),
        ("assert_ne!(n, 0); at(n);", "!= 0"),
        ("assert_eq!(MAX, n, \"no\"); at(n);", "== MAX"),
        // Not in a release build.
        ("debug_assert!(n < MAX); at(n);", ""),
        ("debug_assert_ne!(n, 0); at(n);", ""),
        ("if n.lt(&MAX) { at(n); }", "< MAX"),
        ("if n.eq(&0) { return; } at(n);", "!= 0"),
        ("if (1..=9).contains(&n) { at(n); }", ">= 1, <= 9"),
        ("if !(..5).contains(&n) { at(n); }", ">= 5"),
        ("if !(0..5).contains(&n) { at(n); }", ">= 5"),
        ("if !(1..5).contains(&n) { at(n); }", ""),
        ("if !(0..5).contains(&s) { at(s); }", ""),
        ("if s.is_positive() { at(s); }", "> 0"),
        ("if s.is_negative() { return; } at(s);", ">= 0"),
        ("if list.is_empty() { return; } at(list.len());", "> 0"),
        ("if list.is_empty() { at(list.len()); }", "== 0"),
        ("if page.list.is_empty() { return; } at(list.len());", ""),
        ("if n.cmp(&m) == Ordering::Less { at(n); }", "< m"),
        ("if n.cmp(&m) != Ordering::Less { at(n); }", ">= m"),
        ("if n.cmp(&m).is_le() { at(m); }", ">= n"),
        (
            "match n.cmp(&m) { Ordering::Less => {} Ordering::Equal => {} Ordering::Greater => at(n) }",
            ">= m, != m, > m",
        ),
        (
            "match n.cmp(&m) { Ordering::Less | Ordering::Equal => {} _ => at(n) }",
            "> m",
        ),
        ("n.checked_sub(3).unwrap(); at(n);", ""),
        ("while n < MAX { at(n); }", "< MAX"),
        ("while n < MAX { go(); } at(n);", ">= MAX"),
        ("(n > 0).then(|| at(n));", "> 0"),
        ("let small = n < MAX; if small { at(n); }", "< MAX"),
        ("if let true = n < MAX { at(n); }", "< MAX"),
        ("if let false = n < MAX { at(n); }", ">= MAX"),
    ]);
}

#[test]
fn patterns_also_compare() {
    check_all(&[
        ("match n { 0 => {} _ => at(n) }", "!= 0"),
        ("match n { 0 | 1 => {} _ => at(n) }", "!= 0, != 1"),
        ("match n { 5 => at(n), _ => {} }", "== 5"),
        ("match n { MAX => {} _ => at(n) }", "!= MAX"),
        ("match n { 0 => {} other => at(other) }", "!= 0"),
        ("match read() { 0 => {} other => at(other) }", "!= 0"),
        ("match n { 1..=5 => at(n), _ => {} }", ">= 1, <= 5"),
        ("match n { 1 | 5..=7 => at(n), _ => {} }", ">= 1, <= 7"),
        ("match n { 1 | MAX => at(n), _ => {} }", ">= 1, <= MAX"),
        ("match n { 5 | 1 | 7..=8 => at(n), _ => {} }", ">= 1, <= 8"),
        ("match n { 5 | 1 | 7..=8 => {} _ => at(n) }", "!= 5, != 1"),
        ("match n { few @ 1..=5 => at(few), _ => {} }", ">= 1, <= 5"),
        ("match n { 0..=5 => {} _ => at(n) }", "> 5"),
        ("match n { 1..=5 => {} _ => at(n) }", ""),
        ("match n { 5.. => {} _ => at(n) }", "< 5"),
        ("match n { x if x > MAX => {} x => at(x) }", "<= MAX"),
        ("match n { _ if n > MAX => {} _ => at(n) }", "<= MAX"),
        ("match (n, m) { (0, _) => {} _ => at(n) }", "!= 0"),
        ("match (n, m) { (0, 0) => {} _ => at(n) }", ""),
        (
            "match (n, m) { (1, 2..=3) => at(m), _ => {} }",
            ">= 2, <= 3",
        ),
        ("if matches!(n, 1..=5) { at(n); }", ">= 1, <= 5"),
        ("if let 1..=5 = n { at(n); }", ">= 1, <= 5"),
        ("let 1..=5 = n else { return }; at(n);", ">= 1, <= 5"),
        ("match load() { Some(0) => {} _ => at(n) }", ""),
        // Another build does not have it.
        ("match n { #[cfg(unix)] 0 => {} _ => at(n) }", ""),
    ]);
}

#[test]
fn a_loop_says_how_far_it_goes() {
    check_all(&[
        ("for i in 0..n { at(i); }", ">= 0, < n"),
        ("for i in 0..=n { at(i); }", ">= 0, <= n"),
        ("for i in 1.. { at(i); }", ">= 1"),
        ("for i in (0..n).rev().step_by(2) { at(i); }", ">= 0, < n"),
        ("for i in 0..n { if i > 3 { at(i); } }", ">= 0, < n, > 3"),
        ("for i in list { at(i); }", ""),
        ("for (i, j) in 0..n { at(i); }", ""),
        ("let all = 0..n; for i in all { at(i); }", ">= 0, < n"),
        ("(0..n).for_each(|i| at(i));", ">= 0, < n"),
        ("(0..n).into_par_iter().filter(|&i| at(i));", ">= 0, < n"),
        ("(0..n).filter(|&i| i > 3 && at(i));", ">= 0, < n, > 3"),
        ("(0..n).fold(0, |sum, i| at(sum));", ""),
        ("(0..n).map(|i| i + 1).for_each(|i| at(i));", ""),
        // This is a method of the project.
        ("own.all(0..n).each(|i| at(i));", ""),
        ("(0..n).each(|i| at(i));", ""),
        ("for i in 0..n { n -= 1; at(i); }", ">= 0"),
        ("for i in 0..n { at(i); n -= 1; }", ">= 0"),
        ("for mut i in 0..n { i += 1; at(i); }", ""),
    ]);
}

#[test]
fn a_change_ends_it() {
    check_all(&[
        ("if n > 0 { n -= 1; at(n); }", ""),
        ("if n > 0 { at(n); n -= 1; }", "> 0"),
        // Less is still less. But without a check for zero, it can start again at the largest number.
        ("if n > 0 && n < MAX { n -= 1; at(n); }", "< MAX"),
        ("if n < MAX { n -= 1; at(n); }", ""),
        ("if n < MAX { n += 1; at(n); }", ""),
        ("if n < MAX { n = n.saturating_sub(1); at(n); }", "< MAX"),
        ("if n < MAX { n = n.min(m); at(n); }", "< MAX"),
        ("if n < MAX { n = m.saturating_sub(1); at(n); }", ""),
        ("if n < MAX { n = n - 1; at(n); }", ""),
        ("if n > MAX { n = n.saturating_sub(1); at(n); }", ""),
        ("while n < MAX { at(n); n = n.saturating_sub(1); }", "< MAX"),
        ("if MAX - n < m { n -= 1; at(MAX - n); }", ""),
        ("if m > n && n >= 1 { n -= 1; at(m); }", "> n"),
        ("if m > n { n -= 1; at(m); }", ""),
        ("if m < n { n -= 1; at(m); }", ""),
        ("if n < m { if y { n = 7; } at(n); }", ""),
        ("let small = n < MAX; n += 1; if small { at(n); }", ""),
        ("if n < m { if y { n = 7; return; } at(n); }", "< m"),
        ("n = 4; if n < m { at(n); }", "< m"),
        ("if n < MAX { fill(&mut n); at(n); }", ""),
        ("if n < MAX { show(&n); at(n); }", "< MAX"),
        // The other side can change too.
        ("if m < n { n = 0; at(m); }", ""),
        ("if i < list.len() { list.pop(); at(i); }", ""),
        ("if i < list.len() { list[0] = 1; at(i); }", "< list.len()"),
        ("if i < list.len() { list.push(1); at(i); }", "< list.len()"),
        ("if i == list.len() { list.push(1); at(i); }", ""),
        (
            "if list.len() < 4 { return; } list.push(1); at(list.len());",
            ">= 4",
        ),
        (
            "if list.len() < 4 { return; } let end = list.split_off(2); at(list.len());",
            "",
        ),
        (
            "if buffer.len() < 4 { return; } let size = buffer.get_u32(); at(buffer.len());",
            "",
        ),
        (
            "if text.len() > 4 { return; } write!(text, \"{n}\"); at(text.len());",
            "",
        ),
        (
            "if text.len() > 4 { return; } write!(out, \"{text}\"); at(text.len());",
            "<= 4",
        ),
        // `s` can be less than zero.
        ("if s > 4 { return; } s -= t; at(s);", ""),
        ("if s > 4 { return; } s -= 2; at(s);", "<= 4"),
        // In a loop, the change can come from the last round.
        ("if n > 0 { loop { at(n); n -= 1; } }", ""),
        ("while n > 0 { at(n); n -= 1; }", "> 0"),
        ("loop { if n == 0 { break; } at(n); n -= 1; }", "!= 0"),
        (
            "loop { match n { 0 => break, _ => {} } at(n); n -= 1; }",
            "!= 0",
        ),
        ("loop { at(n); if n == 0 { break; } n -= 1; }", ""),
        // Fields, also with the help of a method.
        ("if page.size < MAX { at(page.size); }", "< MAX"),
        (
            "if page.size < MAX { page.last = 1; at(page.size); }",
            "< MAX",
        ),
        ("if page.size < MAX { page.size = 1; at(page.size); }", ""),
        ("if page.size < MAX { page = other(); at(page.size); }", ""),
        ("if page.size < MAX { page.grow(); at(page.size); }", ""),
        (
            "if page.size < MAX { page.show(); at(page.size); }",
            "< MAX",
        ),
        ("if own.len() < 5 { own.list.push(1); at(own.len()); }", ""),
        // A closure can run more than once.
        ("if n > 0 { list.each(|_| { at(n); n -= 1; }); }", ""),
        ("if n > 0 { list.each(|_| { at(n); }); }", "> 0"),
        ("if n > 0 { n = 0; list.each(|_| { at(n); }); }", ""),
        (
            "let mut less = || n -= 1; less(); if n > 0 { at(n); }",
            "> 0",
        ),
        // Something that others can change, or that is new each time.
        (
            "if own.count.load(Relaxed) > 0 { at(own.count.load(Relaxed)); }",
            "",
        ),
        ("if cell.get() > 0 { at(cell.get()); }", ""),
        ("if input.read_u32() > 0 { at(input.read_u32()); }", ""),
        (
            "if *own.lock().unwrap() > 0 { at(*own.lock().unwrap()); }",
            "",
        ),
        ("if random() > 0 { at(random()); }", ""),
    ]);
}

#[test]
fn the_same_value_can_have_another_name() {
    check_all(&[
        ("let k = m; if m < MAX { at(k); }", "< MAX"),
        ("let k = m; if k < MAX { at(m); }", "< MAX"),
        ("if m < MAX { let k = m; at(k); }", "< MAX"),
        ("let k = n; if n < MAX { at(k); } n += 1;", ""),
        ("let count = list.len(); if count > 0 { at(count); }", "> 0"),
        (
            "let list = &own.list; if i < own.list.len() { at(i); }",
            "< own.list.len()",
        ),
        ("let k = page.last; if k > 0 { at(page.last); }", "> 0"),
        ("let mut k = m; if m < MAX { at(k); }", ""),
        (
            "let k = m; #[cfg(unix)] let k = 0; if m < MAX { at(k); }",
            "",
        ),
        ("let Some(k) = m else { return }; if m < MAX { at(k); }", ""),
        // Another variable with this name.
        ("if m < MAX { let m = other(); at(m); }", ""),
        ("let n = n; if n < MAX { at(n); }", "< MAX"),
        // The way it is written does not matter.
        ("if &n < &MAX { at(n.clone()); }", "< MAX"),
        ("if n as u64 > 4 { at(n); }", "> 4"),
        ("if u64::from(n) > 4 { at(n as usize); }", "> 4"),
        ("if n as u8 > 4 { at(n); }", ""),
        ("if n as u8 > 4 { at(n as u8); }", "> 4"),
        ("if s as u32 > 4 { at(s); }", ""),
        // A large `u32` is less than zero as an `i32`.
        ("if n as i32 > 4 { at(n); }", ""),
        ("if n as i32 > 4 { at(n as i32); }", "> 4"),
        ("if i + 4 <= list.len() { at(i + 4); }", "<= list.len()"),
        ("if i + 4 <= list.len() { at(i+4); }", "<= list.len()"),
        ("if i + 4 <= list.len() { at(i + 5); }", ""),
        ("if i + 4 <= list.len() { at(i); }", ""),
        ("if n + 4 <= MAX { n += 1; at(n + 4); }", ""),
        ("if list[i] > 0 { at(list[i]); }", "> 0"),
        ("if list[i] > 0 { at(list[0]); }", ""),
        ("if list[i] > 0 { list[0] = 0; at(list[i]); }", ""),
        // It is another item then.
        ("if list[i] > 0 { i += 1; at(list[i]); }", ""),
        ("let all = &page.list; if all[i] > 0 { at(all[i]); }", "> 0"),
        (
            "let all = &page.list; if all[i] > 0 { i += 1; at(all[i]); }",
            "",
        ),
    ]);
}

#[test]
fn nan_is_not_in_order() {
    check_all(&[
        ("if x > 0.5 { at(x); }", "> 0.5"),
        ("if x > 0.5 { return; } at(x);", ""),
        ("if z > 0.5 { return; } at(z);", ""),
        ("if x == 0.5 { return; } at(x);", "!= 0.5"),
        ("if p.x < -0.5 { return; } at(p.x);", ""),
        ("if p.x < 1e3 { return; } at(p.x);", ""),
        ("if p.x < 2.0 * k { return; } at(p.x);", ""),
        ("if p.x < 1f32 { return; } at(p.x);", ""),
        ("if p.x > 1e3 { at(p.x); }", "> 1e3"),
        ("if p.x < 0x1e3 { return; } at(p.x);", ">= 0x1e3"),
        ("if p.x < 5 * k { return; } at(p.x);", ">= 5 * k"),
    ]);
}

/// The least and the most, and whether it can be 0 and 5.
fn numbers(body: &str) -> String {
    let rule = |cx: FileCx, out: &mut Findings| {
        let value = cx.calls("at")[0].arg(0).unwrap();
        let shown = value.comparisons().into_iter().map(|one| {
            let allowed = [0, 5].map(|number| one.allows(number));
            format!("{:?} {:?} {allowed:?}", one.least(), one.most())
        });
        out.report(value, shown.collect::<Vec<_>>().join(", "));
    };
    let code = format!(
        "#[cfg(unix)] const MAX: u32 = 4; #[cfg(windows)] const MAX: u32 = 8;
        fn at(x: u32) {{}} fn f(n: u32, m: u32, list: &[u8]) {{ {body} }}"
    );
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

#[test]
fn a_comparison_knows_its_numbers() {
    for (body, expected) in [
        ("if n > 0 { at(n); }", "Some(1) None [false, true]"),
        ("if n != 0 { at(n); }", "None None [false, true]"),
        ("if n >= 5 { at(n); }", "Some(5) None [false, true]"),
        ("if n == 5 { at(n); }", "Some(5) Some(5) [false, true]"),
        ("if n < 5 { at(n); }", "None Some(4) [true, false]"),
        ("if n <= 5 { at(n); }", "None Some(5) [true, true]"),
        ("if n < 0 { at(n); }", "None None [false, false]"),
        ("if n > m { at(n); }", "None None [true, true]"),
        // One for each system.
        ("if n <= MAX { at(n); }", "None Some(8) [true, true]"),
        ("if n > MAX { at(n); }", "Some(5) None [false, true]"),
        (
            "if !list.is_empty() { at(list.len()); }",
            "Some(1) None [false, true]",
        ),
    ] {
        assert_eq!(numbers(body), expected, "{body}");
    }
}

#[test]
fn the_same_variable_can_be_asked_for() {
    for (body, expected) in [
        ("same(n, n);", true),
        ("same(n, m);", false),
        ("same(&n, n.clone());", true),
        ("same(*n, n.unwrap());", true),
        ("same(n.size, n.size);", true),
        ("same(n.size, n.last);", false),
        ("same(n.size, m.size);", false),
        ("same(n.size, n);", false),
        ("same(n.pair.0, n.pair.0);", true),
        ("same(list[n], list[n]);", true),
        ("same(list[n], list[m]);", false),
        ("same(list[0], list[0]);", true),
        ("same(load(), load());", false),
        ("same(5, 5);", false),
        ("same(MAX, crate::MAX);", true),
        ("same(MAX, MAX);", true),
        ("same(MAX, other::MAX);", false),
        ("same(CONFIG.size, crate::CONFIG.size);", true),
        ("same(CONFIG.size, CONFIG.last);", false),
        ("let k = n; same(k, n);", false),
        // A reference is only another name for it.
        ("let k = &n; same(k, n);", true),
        ("let k = &n; same(*k, m);", false),
        ("let k = &n; let l = &k; same(l, n);", true),
        ("let k = &n; let l = &n; same(l, k);", true),
        ("let k = &mut n; same(k, n);", true),
        // This does not copy the `n`, as `k` is only a reference.
        ("let k = &n; let j = k; same(j, n);", true),
        ("let k = &n; let j = k; let i = j; same(i, n);", true),
        (
            "let k = &n.pair; let j = k; same(j.size, n.pair.size);",
            true,
        ),
        ("let k = n; let j = k; same(j, n);", false),
        ("let mut k = &n; k = &m; let j = k; same(j, n);", false),
        ("let k = &n; let j = k; same(j, m);", false),
        ("let k: &N = &*n; same(k, n);", true),
        ("let k = n.as_ref(); same(k, n);", true),
        ("let k = n.path.as_path(); same(k, n.path);", true),
        ("let k = &n.pair; same(k.size, n.pair.size);", true),
        ("let k = &n.pair; same(k.size, n.pair.last);", false),
        ("let k = &n.pair; same(k.size, n.size);", false),
        ("let k = &n.pair; same(k, n);", false),
        ("let k = &n; same(k.len(), n.len());", true),
        ("let k = &CONFIG; same(k.size, crate::CONFIG.size);", true),
        ("let k = &MAX; same(k, other::MAX);", false),
        ("let k = &n; { let n = m; same(k, n); }", false),
        ("let k = &n; let k = &m; same(k, n);", false),
        ("let k = &n; let k = &m; same(k, m);", true),
        ("let mut k = &n; k = &m; same(k, n);", false),
        ("let k = if x { &n } else { &m }; same(k, n);", false),
        (
            "let k; if x { k = &n; } else { k = &m; } same(k, n);",
            false,
        ),
        (
            "#[cfg(unix)] let k = &n; #[cfg(windows)] let k = &m; same(k, n);",
            false,
        ),
        ("let (k, l) = (&n, &m); same(k, m);", false),
        ("if let Some(k) = &n { same(k, n); }", false),
        ("let k = &n.clone(); same(k, n);", false),
        ("let k = &n.len(); same(k, n);", false),
        ("let k = &list[i]; same(k, list[i]);", false),
        ("let k = &load(); same(k, load());", false),
        ("let k = &n; run(move || same(k, n));", true),
        // A method that only looks is a part of it, but this one gives something else each time.
        ("same(n.len(), n.len());", true),
        ("same(rng.gen(), rng.gen());", false),
        ("same(rng.seed.len(), rng.seed.len());", true),
        ("same(n.load(Relaxed), n.load(Relaxed));", false),
        ("same(n.lock().unwrap(), n.lock().unwrap());", false),
        // Spaces and comments do not matter.
        ("same(CONFIG .size, CONFIG.size);", true),
        ("same(CONFIG\n    .size, crate::CONFIG.size);", true),
        ("same(n. size, n /* the size */ .size);", true),
        ("same(CONFIG /* it. */ .size, CONFIG.size);", true),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let call = cx.calls("same")[0];
            let [one, other] = [0, 1].map(|number| call.arg(number).unwrap());
            assert_eq!(one.is_same_variable(other), other.is_same_variable(one));
            out.report(call, one.is_same_variable(other).to_string());
        };
        let code = format!(
            "const MAX: u32 = 9; static CONFIG: Config = load(); mod other {{ pub const MAX: u32 = 1; }}
            fn same(a: u32, b: u32) {{}} fn f(n: N, m: N, list: &[u8], mut rng: Rng) {{ {body} }}"
        );
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.to_string()], "{body}");
    }
}

/// The `i` in `list[i]` can be another variable, also if the text is the same.
#[test]
fn an_item_is_only_the_same_with_the_same_index() {
    let rule = |cx: FileCx, out: &mut Findings| {
        let [one, two] = ["one", "two"].map(|name| cx.calls(name)[0].arg(0).unwrap());
        out.report(one, one.is_same_variable(two).to_string());
    };
    for (body, expected) in [
        ("one(list[n]); two(list[n]);", "true"),
        ("one(list[n]); let n = m; two(list[n]);", "false"),
        ("let all = &list; one(all[n]); two(list[n]);", "true"),
        (
            "let all = &list; one(all[n]); let n = m; two(list[n]);",
            "false",
        ),
    ] {
        let code = format!("fn f(n: usize, m: usize, list: Vec<u8>) {{ {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected], "{body}");
    }
}

/// It also works for the code that creates a variable.
#[test]
fn a_new_variable_is_the_same_as_its_uses() {
    let rule = |cx: FileCx, out: &mut Findings| {
        let input = cx.functions()[0].params()[0];
        for code in cx.find(|code| code.text() == "n") {
            if code.is_same_variable(input) {
                out.report(code, "the input");
            }
        }
    };
    let code = "fn f(n: u8) { a(n); let n = 1; a(n); } fn g(n: u8) { a(n); }";
    let found = support::run(&[("src/lib.rs", code)], rule);
    let columns: Vec<_> = found.iter().map(|one| one.code().to_owned()).collect();
    assert_eq!(columns.len(), 2, "{columns:?}");
}

/// Reports numbers of a visitor that somebody divides by. It says which ones are fine either
/// with the comparison or with the numbers.
struct Zero {
    trusts_comparisons: bool,
}

impl Plugin for Zero {
    fn id(&self) -> &'static str {
        "zero"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let divisors = cx.find(|code| matches!(code.kind(), Kind::Binary { .. }));
        let divisors = divisors.into_iter().filter_map(|code| match *code.kind() {
            Kind::Binary { op, right, .. } => (code.text_of(op) == "/").then(|| code.at(right)),
            _ => None,
        });
        let taint = Taint::new()
            .source(input_of_type("Size"))
            .sink(value_of(divisors));
        let taint = match self.trusts_comparisons {
            true => {
                let is_more = |code: Code| match *code.kind() {
                    Kind::Binary { op, .. } => code.text_of(op) == ">",
                    _ => false,
                };
                taint.trusted_check(any_of(cx.find(is_more)))
            }
            false => {
                let is_fine = |code: Code| code.comparisons().iter().any(|one| !one.allows(0));
                let fine = cx.find(is_fine);
                match fine.is_empty() {
                    true => taint,
                    false => taint.cleaned_by(value_of(fine)),
                }
            }
        };
        for route in cx.taint(taint) {
            out.report_route(&route, "this can be zero");
        }
    }
}

#[test]
fn a_comparison_can_make_a_number_safe_in_another_function() {
    let half = "fn half(a: u64, n: u64) -> u64 { a / n }";
    let run = |trusts_comparisons, body: &str| {
        let code = format!("{half} fn f(a: u64, n: Size) -> u64 {{ {body} }}");
        let check = check(Zero { trusts_comparisons }).file("src/lib.rs", &code);
        let problems = check.problems();
        (check.run().len(), problems)
    };
    let fine = "if n > 0 { half(a, n) } else { 0 }";
    for (body, expected) in [
        (fine, 0),
        ("if n == 0 { return 0; } half(a, n)", 0),
        ("half(a, n)", 1),
        ("if n > 0 { return 0; } half(a, n)", 1),
        ("if a > 0 { half(a, n) } else { 0 }", 1),
    ] {
        assert_eq!(run(false, body), (expected, Vec::new()), "{body}");
    }
    // This makes nothing safe, but the rule hears about it.
    let (count, problems) = run(true, fine);
    assert_eq!((count, problems.len()), (1, 1), "{problems:?}");
    assert!(problems[0].contains("got the code at src/lib.rs:1, which makes nothing safe"));
    assert!(problems[0].contains("count.comparisons()"));
}

/// Written by somebody who wants us to be slow.
#[test]
fn many_comparisons_are_no_problem() {
    let count = 400;
    let sum = "n + ".repeat(80);
    let copies = (1..count).map(|k| format!("let k{k} = k{}; ", k - 1));
    let copies = copies.collect::<String>();
    for body in [
        "if n < m { at(n); } ".repeat(count),
        "if n < m { at(n); n += 1; } ".repeat(count),
        "while n < m { at(n); n += 1; } ".repeat(count),
        format!("{} at(n);", "if n == 0 { return; } ".repeat(count)),
        format!("{} at(n);", "if n == 0 { return; } n += 1; ".repeat(count)),
        format!("let k0 = m; {copies} if m < 3 {{ at(k{}); }}", count - 1),
        format!("if {sum} 1 < m {{ at({sum} 1); }}"),
        format!("match n {{ {} _ => at(n) }}", "1 => {} ".repeat(count)),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            for call in cx.calls("at") {
                out.report(call, call.arg(0).unwrap().comparisons().len().to_string());
            }
        };
        let code = format!("fn at(x: u32) {{}} fn f(mut n: u32, m: u32) {{ {body} }}");
        support::messages(&[("src/lib.rs", &code)], rule);
    }
}

/// Rules ask this for all code in a file, so the time must not grow with the square of a function.
#[test]
fn all_code_can_be_asked_at_once() {
    let count = 600;
    let each = |line: &str| {
        let lines = (0..count).map(|number| line.replace("NUMBER", &number.to_string()));
        lines.collect::<String>()
    };
    for (body, expected) in [
        (each("while n < m { at(n); n += 1; } "), 0),
        // The next `if` asks for it too.
        (each("if n == 0 { return; } go(n); "), 2 * count - 1),
        (each("if n > 0 { n -= 1; } go(n); "), count),
        (
            each("let kNUMBER = go(m); if kNUMBER > 0 { go(kNUMBER); } "),
            count,
        ),
        (
            each("let mut kNUMBER = go(m); if kNUMBER > 0 { go(kNUMBER); kNUMBER += 1; } "),
            2 * count,
        ),
        (
            format!("match n {{ {} _ => 0 }}", each("NUMBER => go(n), ")),
            count - 1,
        ),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let is_not_zero = |code: Code| code.comparisons().iter().any(|one| !one.allows(0));
            let found = cx.find(is_not_zero);
            out.report(cx.functions()[0], found.len().to_string());
        };
        let code = format!("fn f(mut n: u32, m: u32) {{ {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.to_string()], "{}", &body[..60]);
    }
}
