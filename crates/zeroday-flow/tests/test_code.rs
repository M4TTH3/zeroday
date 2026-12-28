//! Tests put made-up data into everything, which is no bug.

mod support;

use support::sql;
use zeroday_ast::{Package, Project};
use zeroday_flow::{Options, find_routes};

const QUERY: &str = "pub fn run(name: &str) { sqlx::query(name); }";

/// How many routes there are, without and with those through tests.
fn count(files: &[(&str, &str)]) -> (usize, usize) {
    let read =
        |(path, code): &(&str, &str)| ((*path).to_owned(), zeroday_rust::read((*code).to_owned()));
    let app = Package {
        name: "app".to_owned(),
        ..Package::default()
    };
    let project = Project::new(files.iter().map(read).collect(), vec![app]);
    let with = |with_tests| {
        let options = Options {
            with_tests,
            ..Options::default()
        };
        find_routes(&project, &sql(), options).routes.len()
    };
    (with(false), with(true))
}

#[test]
fn a_test_is_no_visitor() {
    let test = "#[cfg(test)] mod tests { fn t(Query(p): Query<P>) { crate::run(&p.name); } }";
    assert_eq!(count(&[("src/lib.rs", &format!("{QUERY} {test}"))]), (0, 1));
    let test = "#[test] fn t() { call(|Query(p): Query<P>| run(&p.name)); }";
    assert_eq!(count(&[("src/lib.rs", &format!("{QUERY} {test}"))]), (0, 1));
    let folder = "fn t(Query(p): Query<P>) { app::run(&p.name); }";
    assert_eq!(
        count(&[("src/lib.rs", QUERY), ("tests/a.rs", folder)]),
        (0, 1)
    );
}

/// Nobody writes down what `x` is, so `x.save(..)` could be the one of the test.
#[test]
fn data_does_not_go_into_a_test() {
    let code = "fn f(Query(p): Query<P>, x: impl Any) { x.save(&p.name); }
        #[cfg(test)] mod tests { impl Fake { fn save(&self, n: &str) { sqlx::query(n); } } }";
    assert_eq!(count(&[("src/lib.rs", code)]), (0, 1));
}

/// Only the test says that a visitor can get to `save`.
#[test]
fn a_test_can_name_a_handler() {
    let code = "fn save(body: String) { sqlx::query(&body); }
        #[test] fn t() { app().route(\"/\", post(save)); }";
    assert_eq!(count(&[("src/lib.rs", code)]), (1, 1));
}

/// It shows how others use the library, and the bug is in there.
#[test]
fn an_example_is_real_code() {
    let example = "fn f(Query(p): Query<P>) { app::run(&p.name); } fn main() {}";
    let files = [("src/lib.rs", QUERY), ("examples/a.rs", example)];
    assert_eq!(count(&files), (1, 1));
    let test = format!("#[cfg(test)] mod tests {{ {example} }}");
    assert_eq!(count(&[files[0], ("examples/a.rs", &test)]), (0, 1));
}
