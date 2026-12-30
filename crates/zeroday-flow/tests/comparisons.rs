//! Comparisons that a rule trusts, such as `file.owner == user.id`.

mod support;

use support::{full, sql};
use zeroday_ast::{Kind, Place, Project};
use zeroday_flow::{Argument, Options, Taint, any_of, find_routes};

/// How many bugs there are if a rule trusts every comparison.
fn count(rule: impl Fn(Vec<Place>) -> Taint, code: &str) -> usize {
    let tree = zeroday_rust::read(full(code));
    let project = Project::new(vec![("src/lib.rs".to_owned(), tree)], Vec::new());
    let mut places = Vec::new();
    for (file, code) in project.files() {
        let nodes = code.tree.nodes();
        let compared = nodes.filter(|&node| match code.tree.kind(node) {
            Kind::Binary { op, .. } => matches!(code.tree.text(*op), "==" | "!="),
            Kind::MethodCall { method, .. } => code.tree.text(*method) == "contains",
            _ => false,
        });
        places.extend(compared.map(|node| Place { file, node }));
    }
    let outcome = find_routes(&project, &rule(places), Options::default());
    outcome.routes.len()
}

fn whole(places: Vec<Place>) -> Taint {
    sql().trusted_check(any_of(places))
}

fn part(places: Vec<Place>) -> Taint {
    sql().trusted_check_of_part(any_of(places))
}

#[track_caller]
fn have(rule: impl Fn(Vec<Place>) -> Taint, expected: usize, codes: &[&str]) {
    let wrong = codes.iter().filter(|code| count(&rule, code) != expected);
    let wrong: Vec<&str> = wrong.copied().collect();
    assert!(
        wrong.is_empty(),
        "should have {expected}:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn both_sides_are_safe_if_they_are_the_same() {
    have(
        whole,
        0,
        &[
            "f { if p.name == a { sqlx::query(&p.name); } }",
            "f { if a == p.name { sqlx::query(&p.name); } }",
            "f { if p.name != a { return; } sqlx::query(&p.name); }",
            "f { if !(p.name == a) { return; } sqlx::query(&p.name); }",
            "f { if b && p.name == a { sqlx::query(&p.name); } }",
            "f { if b || p.name != a { return; } sqlx::query(&p.name); }",
            "f { if &p.name == &a { sqlx::query(&p.name); } }",
            "f { if p.name.as_str() == a { sqlx::query(&p.name); } }",
            "f { let ok = p.name == a; if ok { sqlx::query(&p.name); } }",
            "f { let ok = p.name == a; if !ok { return; } sqlx::query(&p.name); }",
            "f { while p.name == a { sqlx::query(&p.name); } }",
            "f { assert!(p.name == a); sqlx::query(&p.name); }",
            "f { ensure!(p.name == a, \"no\"); sqlx::query(&p.name); }",
            "f { if list.contains(&p.name) { sqlx::query(&p.name); } }",
        ],
    );
}

#[test]
fn nothing_is_safe_if_they_are_different() {
    have(
        whole,
        1,
        &[
            "f { if p.name != a { sqlx::query(&p.name); } }",
            "f { if p.name == a { return; } sqlx::query(&p.name); }",
            "f { if p.name == a { b(); } sqlx::query(&p.name); }",
            "f { if b || p.name == a { sqlx::query(&p.name); } }",
            "f { if p.name == a { sqlx::query(&p.other); } }",
            "f { if p.name == a { p.name = p.other; sqlx::query(&p.name); } }",
            "f { let ok = p.name == a; sqlx::query(&p.name); }",
            "f { if p.name == a && b { c(); } else { sqlx::query(&p.name); } }",
            "f { if p.name.len() == 3 { sqlx::query(&p.name); } }",
            "f { if p.name[..3] == a { sqlx::query(&p.name); } }",
        ],
    );
}

#[test]
fn a_function_can_compare() {
    have(
        whole,
        0,
        &[
            "fn same(a: &str, b: &str) -> bool { a == b } f { if same(&p.name, x) { sqlx::query(&p.name); } }",
            "fn check(a: &str) -> Result<(), E> { if a != own() { return Err(E); } Ok(()) }
             f { check(&p.name)?; sqlx::query(&p.name); }",
        ],
    );
    have(
        whole,
        1,
        &[
            "fn differs(a: &str, b: &str) -> bool { a != b } f { if differs(&p.name, x) { sqlx::query(&p.name); } }",
            "fn check(a: &str) -> Result<(), E> { if a == own() { return Err(E); } Ok(()) }
             f { check(&p.name)?; sqlx::query(&p.name); }",
        ],
    );
}

/// `let file = p.file;` keeps the names short in the next two tests.
#[test]
fn a_check_of_a_part_is_about_all_of_it() {
    let codes = [
        "f { let file = p.file; if file.owner == a { sqlx::query(&file.name); } }",
        "f { let file = p.file; if file.owner != a { return; } sqlx::query(&file.name); }",
        "f { let file = p.file; if file.owner.0 != a { return; } sqlx::query(&file.name); }",
        "f { let file = p.file; if file.owner() != a { return; } sqlx::query(&file.name); }",
        "f { let file = p.file; if a != file.owner { return; } other(&file); sqlx::query(&file); }",
        "f { let file = p.file; if list.contains(&file.owner) { sqlx::query(&file.name); } }",
        "f { if p.file.owner == a { sqlx::query(&p.file.name); } }",
        "f { let file = p.file; if file.owner == a { let File { name, .. } = file; sqlx::query(&name); } }",
        "fn is_owner(file: &File, a: &str) -> bool { file.owner == a }
         f { let file = p.file; if !is_owner(&file, a) { return; } sqlx::query(&file.name); }",
    ];
    have(part, 0, &codes);
    have(whole, 1, &codes);
}

#[test]
fn a_check_of_a_part_says_nothing_about_others() {
    have(
        part,
        1,
        &[
            "f { let file = p.file; if file.owner == a { sqlx::query(&p.name); } }",
            "f { let file = p.file; if file.owner != a { sqlx::query(&file.name); } }",
            "f { if p.file.owner == a { sqlx::query(&p.name); } }",
            "f { let file = p.file; if file.owner == a { file = p.next; sqlx::query(&file.name); } }",
            "f { let files = p.files; if files[0].owner == a { sqlx::query(&files[1].name); } }",
            "f { let file = p.file; if file.is_owned_by(b) == a { sqlx::query(&file.name); } }",
        ],
    );
}

#[test]
fn a_rule_can_choose_a_side() {
    let left = |places| sql().trusted_check(any_of(places).arg(0));
    let code = |side: &str| format!("f {{ if p.a == p.b {{ sqlx::query(&p.{side}); }} }}");
    assert_eq!(count(left, &code("a")), 0);
    assert_eq!(count(left, &code("b")), 1);
    let right = |places| sql().trusted_check(Argument::from(any_of(places).arg(1)));
    assert_eq!(count(right, &code("a")), 1);
    assert_eq!(count(right, &code("b")), 0);
}
