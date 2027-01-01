//! Checks what is safe because the project looks at the text first: at each of its letters,
//! or in a function of its own.

mod support;

use support::{full, look, sql};
use zeroday_flow::call;

#[track_caller]
fn each_has(count: usize, codes: &[&str]) {
    let taint = sql().safe_letters("_");
    for code in codes {
        let code = full(code);
        assert_eq!(look(&taint, &code).routes.len(), count, "{code}");
    }
}

#[test]
fn harmless_letters() {
    each_has(
        0,
        &[
            "f { let mut q = String::new(); for c in p.name.chars() { if c.is_ascii_alphanumeric() { q.push(c); } } sqlx::query(&q); }",
            "f { let mut q = String::new(); for c in p.name.chars() {
                if c.is_alphanumeric() || c == '_' { q.push(c.to_ascii_lowercase()); } else { q.push('_'); }
            } sqlx::query(&q); }",
            "f { let q: String = p.name.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect(); sqlx::query(&q); }",
            "f { let q: String = p.name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect(); sqlx::query(&q); }",
            "f { if !p.name.chars().all(|c| c.is_alphanumeric() || c == '_') { return; } sqlx::query(&p.name); }",
            "f { if p.name.chars().all(|c| matches!(c, 'a'..='z' | '0'..='9')) { sqlx::query(&p.name); } }",
            "f { if p.name.bytes().all(|b| b.is_ascii_hexdigit()) { sqlx::query(&p.name); } }",
            "f { if p.name.chars().any(|c| !c.is_alphanumeric()) { return; } sqlx::query(&p.name); }",
            "f { if p.name.contains(|c: char| !c.is_alphanumeric()) { return; } sqlx::query(&p.name); }",
            "f { let q = p.name.replace(|c: char| !c.is_alphanumeric(), \"_\"); sqlx::query(&q); }",
            "f { if p.name.find(|c: char| !c.is_alphanumeric()).is_some() { return; } sqlx::query(&p.name); }",
            "f { if let Some(at) = p.name.chars().position(|c| !c.is_alphanumeric()) { return; } sqlx::query(&p.name); }",
            "f { let q: String = p.name.chars().take_while(|c| c.is_alphanumeric()).collect(); sqlx::query(&q); }",
            "f { for q in p.name.split(|c: char| !c.is_alphanumeric()) { sqlx::query(q); } }",
            "fn is_fine(c: char) -> bool { c.is_alphanumeric() || c == '_' } f { if !p.name.chars().all(is_fine) { return; } sqlx::query(&p.name); }",
            "fn is_fine(c: char) -> bool { c == '_' || c.is_alphanumeric() } f { if !p.name.chars().all(|c| is_fine(c)) { return; } sqlx::query(&p.name); }",
            "f { if !p.name.chars().all(|c| \"abc_\".contains(c)) { return; } sqlx::query(&p.name); }",
        ],
    );
    each_has(
        1,
        &[
            // One good letter says nothing about the others.
            "f { if p.name.chars().any(|c| c.is_alphanumeric()) { sqlx::query(&p.name); } }",
            "f { let q: String = p.name.chars().filter(|c| !c.is_alphanumeric()).collect(); sqlx::query(&q); }",
            "f { if p.name.chars().all(|c| c.is_alphanumeric() || c == '\\'') { sqlx::query(&p.name); } }",
            "f { let mut q = String::new(); for c in p.name.chars() { if c.is_alphanumeric() { x(); } else { q.push(c); } } sqlx::query(&q); }",
            "f { if p.name.chars().all(|c| c.is_alphanumeric()) { sqlx::query(&p.other); } }",
            "f { if p.name.chars().skip(1).all(|c| c.is_alphanumeric()) { sqlx::query(&p.name); } }",
            // Between `Z` and `a` there are others.
            "f { if p.name.chars().all(|c| matches!(c, 'A'..='z')) { sqlx::query(&p.name); } }",
            "f { if !p.name.chars().all(|c| \"abc'\".contains(c)) { return; } sqlx::query(&p.name); }",
        ],
    );
    let code = full(
        "f { if p.name.chars().all(|c| c.is_alphanumeric() || c == '-') { sqlx::query(&p.name); } }",
    );
    let count = |others| look(&sql().safe_letters(others), &code).routes.len();
    assert_eq!((count("-"), count("_")), (0, 1));
    assert_eq!(look(&sql(), &code).routes.len(), 1);
}

/// The checks that a function does before it says yes, or before it does not fail.
#[test]
fn checks_in_your_own_functions() {
    const LETTERS: &str = "name.chars().all(|c| c.is_ascii_alphanumeric())";
    let with = |check: &str, body: &str| {
        let check = check.replace("LETTERS", LETTERS);
        format!("{check} fn f(Query(p): Query<P>) -> Result<(), E> {{ {body} Ok(()) }}")
    };
    let safe = [
        (
            "fn is_ok(name: &str) -> bool { !name.is_empty() && name.len() < 9 && LETTERS }",
            "if !is_ok(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
        (
            "fn is_ok(name: &str) -> bool { matches!(name, \"a\" | \"b\") }",
            "if is_ok(&p.name) { sqlx::query(&p.name); }",
        ),
        (
            "fn is_bad(name: &str) -> bool { !LETTERS }",
            "if is_bad(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
        (
            "fn check(name: &str) -> Result<(), E> { if name.is_empty() { return Err(E::A); } if !LETTERS { return Err(E::B); } Ok(()) }",
            "check(&p.name)?; sqlx::query(&p.name);",
        ),
        (
            "fn check(name: &str) -> Result<(), E> { if LETTERS { Ok(()) } else { Err(E::B) } }",
            "if let Err(e) = check(&p.name) { return Err(e); } sqlx::query(&p.name);",
        ),
        (
            "fn check(name: &str) -> Result<(), E> { if !LETTERS { return Err(E::B); } Ok(()) }",
            "if check(&p.name).is_err() { return Ok(()); } sqlx::query(&p.name);",
        ),
        (
            "fn is_ok(name: &str) -> bool { LETTERS }
            fn check(name: &str) -> Result<(), E> { if is_ok(name) { Ok(()) } else { Err(E::B) } }",
            "check(&p.name)?; sqlx::query(&p.name);",
        ),
        (
            "struct P { name: String, other: String }
            impl P { fn is_ok(&self) -> bool { self.LETTERS } }",
            "if !p.is_ok() { return Ok(()); } sqlx::query(&p.name);",
        ),
    ];
    let bad = [
        // It says yes before it looks.
        (
            "fn check(name: &str) -> Result<(), E> { if name.starts_with('x') { return Ok(()); } if !LETTERS { return Err(E::B); } Ok(()) }",
            "check(&p.name)?; sqlx::query(&p.name);",
        ),
        (
            "fn is_ok(name: &str) -> bool { name.len() < 9 || LETTERS }",
            "if !is_ok(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
        (
            "fn is_ok(name: &str) -> bool { if name.len() > 5 { return is_ok(&name[1..]); } LETTERS }",
            "if !is_ok(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
        // Nobody asks for the answer, or it is the other one.
        (
            "fn check(name: &str) -> Result<(), E> { if !LETTERS { return Err(E::B); } Ok(()) }",
            "check(&p.name); sqlx::query(&p.name);",
        ),
        (
            "fn check(name: &str) -> Result<(), E> { if !LETTERS { return Err(E::B); } Ok(()) }",
            "if check(&p.name).is_ok() { return Ok(()); } sqlx::query(&p.name);",
        ),
        (
            "fn is_bad(name: &str) -> bool { !LETTERS }",
            "if is_bad(&p.name) { sqlx::query(&p.name); }",
        ),
        // It is about something else.
        (
            "fn is_ok(name: &str, other: &str) -> bool { LETTERS }",
            "if !is_ok(&p.name, &p.other) { return Ok(()); } sqlx::query(&p.other);",
        ),
        (
            "struct P { name: String, other: String }
            impl P { fn is_ok(&self) -> bool { self.LETTERS } }",
            "if !p.is_ok() { return Ok(()); } sqlx::query(&p.other);",
        ),
        (
            "fn is_ok(name: &str) -> bool { LETTERS }",
            "let mut n = p.name; if !is_ok(&n) { return Ok(()); } n = p.other; sqlx::query(&n);",
        ),
        // The name at the end is not the one that it got.
        (
            "fn is_ok(mut name: &str) -> bool { name = &name[1..]; LETTERS }",
            "if !is_ok(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
        // It can also say no, or yes, because of something else.
        (
            "fn check(name: &str) -> Option<()> { name.get(9)?; if LETTERS { return None; } Some(()) }",
            "if check(&p.name).is_none() { sqlx::query(&p.name); }",
        ),
        (
            "macro_rules! short { ($n:expr) => { if $n.len() < 9 { return true; } } }
            fn is_ok(name: &str) -> bool { short!(name); LETTERS }",
            "if !is_ok(&p.name) { return Ok(()); } sqlx::query(&p.name);",
        ),
    ];
    for (check, body) in safe {
        each_has(0, &[&with(check, body)]);
    }
    for (check, body) in bad {
        each_has(1, &[&with(check, body)]);
    }
}

/// A test only counts if it is about the text itself, and not about something next to it.
#[test]
fn letters_of_something_else() {
    each_has(
        0,
        &[
            "f { let q: String = p.name.char_indices().filter(|(i, c)| *i > 0 && c.is_alphanumeric()).map(|(_, c)| c).collect(); sqlx::query(&q); }",
            "f { if p.name.chars().enumerate().all(|(i, c)| c.is_alphanumeric() || c == '_' && i > 0) { sqlx::query(&p.name); } }",
            "f { if p.name.chars().all(char::is_alphanumeric) { sqlx::query(&p.name); } }",
            "f { if p.name.chars().all(|c| char::is_alphanumeric(c)) { sqlx::query(&p.name); } }",
            "fn ok(c: &char) -> bool { matches!(c, 'a'..='z') } f { let q: String = p.name.chars().filter(ok).collect(); sqlx::query(&q); }",
        ],
    );
    each_has(
        1,
        &[
            // The value of a map says nothing about its key.
            "f { let q: String = p.map.iter().filter(|(k, v)| [\"asc\", \"desc\"].contains(v)).map(|(k, v)| format!(\"{k} {v}\")).collect(); sqlx::query(&q); }",
            "f { let q: Vec<_> = p.sorts.iter().filter(|Sort { col, dir }| [\"asc\", \"desc\"].contains(dir)).map(|s| s.col).collect(); sqlx::query(&q.join(\",\")); }",
            "f { let q: String = p.name.chars().zip(p.mask.chars()).filter(|(c, m)| m.is_alphanumeric()).map(|(c, m)| c).collect(); sqlx::query(&q); }",
            "f { let q: String = p.pairs.iter().enumerate().filter(|(i, (a, b))| [\"x\"].contains(b)).map(|(_, (a, b))| a).collect(); sqlx::query(&q); }",
            // Your own methods with these names are not about letters.
            "trait Kind { fn is_numeric(&self) -> bool; } impl Kind for str { fn is_numeric(&self) -> bool { self.starts_with('1') } }
            f { if p.name.is_numeric() { sqlx::query(&p.name); } }",
            "struct Column { name: String } impl Column { fn is_numeric(&self) -> bool { true } }
            f { let q: Vec<_> = p.cols.iter().filter(|c| c.is_numeric()).map(|c| c.name).collect(); sqlx::query(&q[0]); }",
            "struct Column { name: String } impl Column { fn is_numeric(&self) -> bool { true } }
            f { let q: Vec<_> = p.cols.iter().filter(Column::is_numeric).map(|c| c.name).collect(); sqlx::query(&q[0]); }",
        ],
    );
}

/// A function can look at something else than what its caller still has, or say yes in a way
/// that is easy to miss.
#[test]
fn checks_that_say_less_than_it_seems() {
    const LETTERS: &str = "n.chars().all(|c| c.is_alphanumeric())";
    let is_ok = "f { if is_ok(&p.name) { sqlx::query(&p.name); } }";
    let problem = "f { if problem(&p.name).is_some() { return; } sqlx::query(&p.name); }";
    let check = "f { if check(&p.name).is_err() { return; } sqlx::query(&p.name); }";
    let fails = "f { if check(&p.name).is_err() { sqlx::query(&p.name); } }";
    let bad = [
        // Only the function has the new text.
        (
            "fn is_ok(mut n: &str) -> bool { n = n.trim_start_matches('/'); LETTERS }",
            is_ok,
        ),
        (
            "fn is_ok(mut n: String) -> bool { n.truncate(3); LETTERS }",
            "f { if is_ok(p.name.clone()) { sqlx::query(&p.name); } }",
        ),
        // The `?` also gives a `None`.
        (
            "fn problem(n: &str) -> Option<String> { let (a, b) = n.split_once('.')?; if LETTERS { None } else { Some(text()) } }",
            problem,
        ),
        (
            "fn check(n: &str) -> Result<(), E> { ensure!(n.len() > 3, \"x\"); if LETTERS { return Err(E); } Ok(()) }",
            fails,
        ),
        (
            "fn check(n: &str) -> Result<(), E> { if n.len() > 8 { bail!(\"x\"); } if LETTERS { return Err(E); } Ok(()) }",
            fails,
        ),
        (
            "fn is_ok(n: &str) -> bool { 'a: { if n.len() > 20 { break 'a true; } LETTERS } }",
            is_ok,
        ),
        (
            "macro_rules! accept { ($e:expr) => { if $e { return true; } } }
            fn is_ok(n: &str) -> bool { accept!(n.len() > 20); LETTERS }",
            is_ok,
        ),
        (
            "macro_rules! yes { () => { return true } }
            macro_rules! accept { ($e:expr) => { if $e { yes!() } } }
            fn is_ok(n: &str) -> bool { accept!(n.len() > 20); LETTERS }",
            is_ok,
        ),
        (
            "macro_rules! accept { ($e:expr) => { if $e { return false == STRICT; } } }
            fn is_ok(n: &str) -> bool { accept!(n.len() > 20); LETTERS }",
            is_ok,
        ),
        (
            "fn is_ok(n: &str) -> bool { if_chain! { if let Some(x) = n.get(0); if x == 'a'; then { return true; } } LETTERS }",
            is_ok,
        ),
    ];
    let safe = [
        // Here, the caller has the new text too.
        (
            "fn is_ok(n: &mut String) -> bool { n.retain(|c| c != '/'); LETTERS }",
            "f { let mut n = p.name; if is_ok(&mut n) { sqlx::query(&n); } }",
        ),
        ("fn problem(n: &str) -> Option<String> { if LETTERS { None } else { Some(text()) } }", problem),
        (
            "fn problem(n: &str) -> Option<String> { let first = |x: &str| { x.get(0)?; Some(1) }; first(n); if LETTERS { None } else { Some(text()) } }",
            problem,
        ),
        (
            "fn check(n: &str) -> Result<(), E> { n.get(0).ok_or(E)?; trace_it!(n); if !LETTERS { return Err(E); } Ok(()) }",
            check,
        ),
        (
            "macro_rules! need { ($e:expr) => { if !$e { return Err(E); } } }
            fn check(n: &str) -> Result<(), E> { need!(n.len() > 1); if !LETTERS { return Err(E); } Ok(()) }",
            check,
        ),
        // Nothing leaves in the middle of a pattern.
        (
            "macro_rules! t { (\"a\") => { Some('a') }; (\"b\") => { Some('b') }; ($e:expr) => { return $e } }
            fn is_ok(n: &str) -> bool { LETTERS && matches!(n.chars().next(), t!(\"a\") | t!(\"b\")) }",
            is_ok,
        ),
    ];
    for (count, cases) in [(1, &bad[..]), (0, &safe[..])] {
        for (check, body) in cases {
            let code = format!("{} {body}", check.replace("LETTERS", LETTERS));
            each_has(count, &[&code]);
        }
    }
}

/// The same with the answer in a variable.
#[test]
fn checks_that_are_used_later() {
    let is_known = "fn is_known(name: &str) -> bool { [\"a\", \"b\"].contains(&name) }
        fn put(user: &mut User, name: &str) { user.name = name.to_owned(); }";
    let with = |code: &str| format!("{is_known} f {{ {code} }}");
    let safe = [
        "let ok = is_known(&p.name); if !ok { return; } sqlx::query(&p.name);",
        "let ok = [\"a\", \"b\"].contains(&p.name); if ok { sqlx::query(&p.name); }",
        "let is_bad = !is_known(&p.name); if is_bad { return; } sqlx::query(&p.name);",
        "let is_bad = !is_known(&p.name); let stop = is_bad || x(); if stop { return; } sqlx::query(&p.name);",
        "let ok = p.name == \"a\"; for _ in 0..9 { if ok { sqlx::query(&p.name); } }",
    ];
    let bugs = [
        "let ok = is_known(&p.name); if ok { x(); } sqlx::query(&p.name);",
        "let ok = is_known(&p.name); if !ok { sqlx::query(&p.name); }",
        "let ok = is_known(&p.other); if !ok { return; } sqlx::query(&p.name);",
        "let ok = is_known(&p.name) || x(); if !ok { return; } sqlx::query(&p.name);",
        "let mut ok = is_known(&p.name); ok = true; if !ok { return; } sqlx::query(&p.name);",
        // It is another text after the check.
        "let mut q = \"a\".to_owned(); let ok = is_known(&q); q = p.name; if !ok { return; } sqlx::query(&q);",
        "let mut n = String::new(); let q = &mut n; let ok = is_known(q); q.push_str(&p.name); if !ok { return; } sqlx::query(q);",
        "let q = \"a\"; let ok = is_known(&q); let q = p.name; if !ok { return; } sqlx::query(&q);",
        "let q = RefCell::new(String::new()); let ok = is_known(&q.borrow()); q.borrow_mut().push_str(&p.name); if !ok { return; } sqlx::query(&q.borrow());",
        // These can change without a `mut`.
        "for user in load().iter_mut() { let ok = is_known(&user.name); user.name = p.name.clone(); if ok { sqlx::query(&user.name); } }",
        "let user = x.as_mut(); let ok = is_known(&user.name); user.name = p.name; if !ok { return; } sqlx::query(&user.name);",
        "for user in load().iter_mut() { let ok = is_known(&user.name); put(user, &p.name); if ok { sqlx::query(&user.name); } }",
        "load().iter_mut().for_each(|user| { let ok = is_known(&user.name); put(user, &p.name); if ok { sqlx::query(&user.name); } });",
        "if let Some(user) = x.get_mut(0) { let ok = is_known(&user.name); put(user, &p.name); if ok { sqlx::query(&user.name); } }",
    ];
    for code in safe {
        assert_eq!(look(&sql(), &full(&with(code))).routes.len(), 0, "{code}");
    }
    for code in bugs {
        assert_eq!(look(&sql(), &full(&with(code))).routes.len(), 1, "{code}");
    }
    let input = "fn go(q: &mut String, name: String) { let ok = is_known(q); q.push_str(&name); if !ok { return; } sqlx::query(q); }
        f { go(&mut String::new(), p.name); }";
    let code = full(&format!("{is_known} {input}"));
    assert_eq!(look(&sql(), &code).routes.len(), 1);
}

/// These have the names of well known ones, but they can do anything.
#[test]
fn your_own_functions_about_letters() {
    let own = |code: &str| {
        let with = format!("struct P {{ name: String, other: String }} {code}");
        each_has(1, &[&with]);
    };
    for name in ["is_digit", "is_ascii_alphanumeric"] {
        let test = format!("fn {name}(c: char) -> bool {{ c.is_ascii_digit() || c == ';' }}");
        for given in [name.to_owned(), format!("|c| {name}(c)")] {
            own(&format!(
                "{test} f {{ if p.name.chars().all({given}) {{ sqlx::query(&p.name); }} }}"
            ));
        }
    }
    own("trait Look { fn is_numeric(&self) -> bool; }
        impl Look for str { fn is_numeric(&self) -> bool { self.len() > 1 } }
        f { if p.name.is_numeric() { sqlx::query(&p.name); } }");
    for (name, ty) in [("chars", "Chars"), ("as_str", "&str")] {
        own(&format!(
            "impl P {{ fn {name}(&self) -> {ty} {{ self.other.{name}() }} }}
            f {{ if p.{name}().all(|c| c.is_alphanumeric()) {{ sqlx::query(&p.name); }} }}"
        ));
    }
    // This is about the opposite of each byte.
    own("f { if p.name.bytes().all(|b| (!b).is_ascii_digit()) { sqlx::query(&p.name); } }");
}

/// For a check that we cannot read, the rule says that it is one.
#[test]
fn the_answer_of_a_trusted_check_can_be_in_a_variable() {
    let taint = support::sql().trusted_check(call("policy::allows"));
    for (body, expected) in [
        ("if policy::allows(&p.name) { sqlx::query(&p.name); }", 0),
        (
            "let ok = policy::allows(&p.name); if ok { sqlx::query(&p.name); }",
            0,
        ),
        (
            "let ok = policy::allows(&p.name); if !ok { return; } sqlx::query(&p.name);",
            0,
        ),
        (
            "let ok = policy::allows(&p.name)?; sqlx::query(&p.name);",
            0,
        ),
        ("let ok = policy::allows(&p.name); sqlx::query(&p.name);", 1),
        (
            "let ok = policy::allows(&p.name); if !ok { sqlx::query(&p.name); }",
            1,
        ),
        // The docs say so.
        (
            "p.names.iter().filter(policy::allows).for_each(|n| { sqlx::query(n); });",
            1,
        ),
    ] {
        let code = support::full(&format!("f {{ {body} }}"));
        assert_eq!(
            support::look(&taint, &code).routes.len(),
            expected,
            "{body}"
        );
    }
}

/// What these functions give is a clear yes or no, however it is written.
#[test]
fn a_check_can_say_it_in_many_ways() {
    let start = r#"const COLS: [&str; 2] = ["a", "b"];"#;
    for no in [
        "None",
        "Option::None",
        "std::option::Option::None",
        "core::option::Option::None",
        "Option::<&str>::None",
    ] {
        let check = format!(
            "fn ok(n: &str) -> Option<&str> {{ if COLS.contains(&n) {{ Some(n) }} else {{ {no} }} }}"
        );
        for body in [
            "f { let Some(_) = ok(&p.name) else { return }; sqlx::query(p.name); }",
            "f { if ok(&p.name).is_none() { return; } sqlx::query(p.name); }",
            "f { ok(&p.name)?; sqlx::query(p.name); }",
        ] {
            each_has(0, &[&format!("{start} {check} {body}")]);
        }
    }
    for no in [
        "Err(1)",
        "Result::Err(1)",
        "core::result::Result::Err(1)",
        "Err(1)?",
    ] {
        let check = format!(
            "fn ok(n: &str) -> Result<(), u8> {{ if COLS.contains(&n) {{ Ok(()) }} else {{ {no} }} }}"
        );
        for body in [
            "f { if ok(&p.name).is_err() { return; } sqlx::query(p.name); }",
            "f { ok(&p.name)?; sqlx::query(p.name); }",
        ] {
            each_has(0, &[&format!("{start} {check} {body}")]);
        }
    }
}

/// Without a `break`, the last line of the block is what the function gives.
#[test]
fn a_check_in_a_block_with_a_label() {
    let start = r#"const COLS: [&str; 2] = ["a", "b"];"#;
    for check in [
        "{ 'c: { if !COLS.contains(&n) { return false; } true } }",
        "{ return 'c: { if !COLS.contains(&n) { return false; } true }; }",
    ] {
        for body in [
            "f { if !ok(&p.name) { return; } sqlx::query(p.name); }",
            "f { let is_ok = ok(&p.name); if is_ok { sqlx::query(p.name); } }",
        ] {
            each_has(
                0,
                &[&format!("{start} fn ok(n: &str) -> bool {check} {body}")],
            );
        }
    }
}
