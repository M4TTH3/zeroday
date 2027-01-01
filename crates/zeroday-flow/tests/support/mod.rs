//! What the tests share. Not every file uses all of it.
#![allow(dead_code)]

pub mod by_hand;
pub mod classes;

use std::sync::Arc;
use std::time::Duration;

use zeroday_ast::{Endpoint, Framework, Libraries, Library, Package, Project};
use zeroday_flow::{
    Options, Outcome, Taint, call, find_routes, parse_to_number, web_request_params,
};
use zeroday_rust::thread_time;

/// How long a processor works on this, no matter what else the computer is busy with. It all
/// runs on one thread, so that we see the work of every part.
pub fn work_time(work: impl FnOnce() + Send) -> Duration {
    let one = rayon::ThreadPoolBuilder::new().num_threads(1);
    one.build().unwrap().install(|| {
        let start = thread_time();
        work();
        thread_time() - start
    })
}

pub fn sql() -> Taint {
    Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number())
}

pub fn project(code: &str) -> Project {
    let tree = zeroday_rust::read(code.to_owned());
    Project::new(
        vec![("src/lib.rs".to_owned(), tree)],
        Vec::new(),
        zeroday_libraries::known(),
    )
}

pub fn look(taint: &Taint, code: &str) -> Outcome {
    find_routes(&project(code), taint, Options::default())
}

pub fn find_endpoints(project: &Project) -> Vec<Endpoint> {
    project.libraries().endpoints(project)
}

/// Code together with a library file of the user.
pub fn described(files: &[(&str, &str)], packages: &[Package], yours: Vec<Library>) -> Project {
    let ours = Libraries::new(zeroday_libraries::rust());
    let all = ours.with_yours(yours).expect("the files fit together");
    let files = files.iter().map(|&(path, code)| {
        let tree = zeroday_rust::read(code.to_owned());
        (path.to_owned(), tree)
    });
    Project::new(files.collect(), packages.to_vec(), Arc::new(all))
}

/// How many sinks the text of a visitor reaches, without and with a library file of the user.
pub fn routes(taint: &Taint, code: &str, library: Library) -> (usize, usize) {
    routes_in(taint, &[("src/main.rs", code)], &[], library)
}

/// The same for several files.
pub fn routes_in(
    taint: &Taint,
    files: &[(&str, &str)],
    packages: &[Package],
    library: Library,
) -> (usize, usize) {
    let count = |yours| {
        let project = described(files, packages, yours);
        let outcome = find_routes(&project, taint, Options::default());
        outcome.routes.len()
    };
    (count(Vec::new()), count(vec![library]))
}

/// A function that gets a text from a visitor.
pub fn handler(body: &str) -> String {
    format!("async fn show(Query(name): Query<String>, client: billing::Client) {{ {body} }}")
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
