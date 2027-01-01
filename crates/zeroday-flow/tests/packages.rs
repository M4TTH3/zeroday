//! Projects with several packages.

mod support;

use support::sql;
use zeroday_ast::{Package, Project};
use zeroday_flow::{Options, find_routes};

/// A project with the packages `app`, which uses `db`, and `tool`, which uses
/// both. Each has one file.
fn count(app: &str, db: &str, tool: &str) -> usize {
    let package = |name: &str, uses: &[&str]| Package {
        folder: name.to_owned(),
        name: name.to_owned(),
        dependencies: uses.iter().map(|name| name.to_string()).collect(),
        ..Package::default()
    };
    let packages = vec![
        package("app", &["db"]),
        package("db", &[]),
        package("tool", &["app", "db"]),
    ];
    let file = |name: &str, code: &str| {
        let tree = zeroday_rust::read(code.to_owned());
        (format!("{name}/src/lib.rs"), tree)
    };
    let files = vec![file("app", app), file("db", db), file("tool", tool)];
    let project = Project::new(files, packages, zeroday_libraries::known());
    find_routes(&project, &sql(), Options::default())
        .routes
        .len()
}

/// Nobody writes down what `x` is.
const HANDLER: &str = "fn f(Query(p): Query<P>, x: impl Any) { x.run(&p.name); }";
const METHOD: &str = "impl Args { pub fn run(&self, n: &str) { sqlx::query(n); } }";

#[test]
fn a_method_can_be_in_a_package_that_is_used() {
    assert_eq!(count(HANDLER, METHOD, ""), 1);
    assert_eq!(count("", METHOD, HANDLER), 1);
}

#[test]
fn nobody_calls_into_a_program_that_uses_them() {
    assert_eq!(count(HANDLER, "", METHOD), 0);
    assert_eq!(count("", HANDLER, METHOD), 0);
}

/// `app` never heard of `Args`, but it knows the trait.
#[test]
fn a_trait_leads_to_packages_that_are_not_used() {
    let method = "impl db::Run for Args { fn run(&self, n: &str) { sqlx::query(n); } }";
    let of_db = "pub trait Run { fn run(&self, n: &str); }";
    assert_eq!(count(HANDLER, of_db, method), 1);
    let of_others = method.replace("db::Run", "other::Run");
    assert_eq!(count(HANDLER, "", &of_others), 1);
    // A macro of ours made this one, so nobody can tell where it is.
    let of_macro = method.replace("db::Run", "crate::Run");
    assert_eq!(count(HANDLER, "", &of_macro), 1);
    // Only the tool has this trait.
    let own = format!("{of_db} {}", method.replace("db::Run", "Run"));
    assert_eq!(count(HANDLER, "", &own), 0);
}

/// Too many methods have the name, but only one of them can be meant.
#[test]
fn others_do_not_make_a_name_common() {
    let many = |number| format!("impl A{number} {{ pub fn run(&self, n: &str) {{}} }} ");
    let many: String = (0..20).map(many).collect();
    assert_eq!(count(HANDLER, METHOD, &many), 1);
    assert_eq!(count(HANDLER, &format!("{METHOD} {many}"), ""), 0);
}
