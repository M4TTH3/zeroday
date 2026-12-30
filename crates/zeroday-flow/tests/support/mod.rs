//! What the tests share. Not every file uses all of it.
#![allow(dead_code)]

use zeroday_ast::Project;
use zeroday_flow::{
    Options, Outcome, Taint, call, find_routes, parse_to_number, web_request_params,
};

pub fn sql() -> Taint {
    Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number())
}

pub fn look(taint: &Taint, code: &str) -> Outcome {
    let tree = zeroday_rust::read(code.to_owned());
    let project = Project::new(vec![("src/lib.rs".to_owned(), tree)], Vec::new());
    find_routes(&project, taint, Options::default())
}

/// `f {` is short for a function that gets `p` from a visitor.
pub fn full(code: &str) -> String {
    let code = format!(" {code}");
    code.replace(" f {", " fn f(Query(p): Query<P>) {")
}

/// Every piece of code has one bug. It can be short, see [`full`].
#[track_caller]
pub fn all_are_found(codes: &[&str]) {
    each_has(1, codes);
}

/// The same for code without a bug.
#[track_caller]
pub fn none_are_found(codes: &[&str]) {
    each_has(0, codes);
}

#[track_caller]
fn each_has(count: usize, codes: &[&str]) {
    let is_wrong = |code: &String| look(&sql(), code).routes.len() != count;
    let wrong: Vec<String> = codes
        .iter()
        .map(|code| full(code))
        .filter(is_wrong)
        .collect();
    assert!(
        wrong.is_empty(),
        "should have {count}:\n{}",
        wrong.join("\n")
    );
}
