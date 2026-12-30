//! Checks what is safe because the project looks at the text first: at each of its letters,
//! or in a function of its own.

mod support;

use support::{full, look, sql};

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
    ];
    for (check, body) in safe {
        each_has(0, &[&with(check, body)]);
    }
    for (check, body) in bad {
        each_has(1, &[&with(check, body)]);
    }
}
