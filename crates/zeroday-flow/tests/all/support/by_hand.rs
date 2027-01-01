//! For languages that are made up. They have their own reader and their own core steps.

use std::sync::Arc;

use zeroday_ast::steps::Reader;
use zeroday_ast::{Facts, Libraries, Library, Order, Place, Project, Tree, TypeFact};
use zeroday_flow::{Options, Route, Taint, call, find_routes};

/// Each route from `web::ask` into the text of an SQL command, as the lines it goes through. Also
/// checks the steps of each function.
pub fn lines_of_routes(tree: Tree) -> Vec<Vec<usize>> {
    let language = tree.language().expect("the language is known");
    let files = vec![("main".to_owned(), tree)];
    // Nothing about Rust or one of its libraries.
    let types = Library::rust("by-hand").types(&["bool"], TypeFact::NoText);
    let libraries = Arc::new(Libraries::new([types]));
    let project = Project::new(files, Vec::new(), libraries);
    for (file, one) in project.files() {
        for node in one.tree.nodes() {
            if Order::is_root(one.tree.kind(node)) {
                let body = language.body(&project, Place { file, node }, Reader::Data);
                assert_eq!(body.unwrap().mistakes(one), [""; 0]);
            }
        }
    }
    let rule = Taint::new()
        .source(call("web::ask"))
        .sink(call("database::run").arg(0))
        .trusted_check(call("text::is_plain").arg(0));
    let outcome = find_routes(&project, &rule, Options::default());
    let line = |place: Place| {
        let tree = &project.file(place.file).tree;
        tree.line(tree.node(place.node).span.start)
    };
    let lines = |route: &Route| route.stops.iter().map(|stop| line(stop.place)).collect();
    outcome.routes.iter().map(lines).collect()
}
