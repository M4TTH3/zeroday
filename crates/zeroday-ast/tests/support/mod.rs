//! Shows where the calls of some code go.

#![allow(dead_code, reason = "each test file uses some of it")]

pub mod words;

use zeroday_ast::{Certainty, Kind, NodeId, Place, Project};

pub fn project(files: &[(&str, &str)]) -> Project {
    let read =
        |(path, code): &(&str, &str)| ((*path).to_owned(), zeroday_rust::read((*code).to_owned()));
    Project::new(
        files.iter().map(read).collect(),
        Vec::new(),
        zeroday_libraries::known(),
    )
}

/// The last call in the function `f` that has this name.
pub fn last_call(project: &Project, name: &str) -> Place {
    let mut found = None;
    for (id, file) in project.files() {
        let tree = &file.tree;
        let text = |node: NodeId| tree.kind(node).name().map(|name| tree.text(name));
        let is_f = |&node: &NodeId| {
            matches!(tree.kind(node), Kind::Function { .. }) && text(node) == Some("f")
        };
        for node in tree.nodes().filter(is_f).flat_map(|node| tree.inside(node)) {
            let is_call = matches!(tree.kind(node), Kind::MethodCall { .. } | Kind::Call { .. });
            if is_call && text(tree.name_node(node)) == Some(name) {
                found = Some(Place { file: id, node });
            }
        }
    }
    found.unwrap_or_else(|| panic!("no call of {name}"))
}

/// Where a call goes, such as `sure A::go` or `maybe B::go`. Checks that the way back says the
/// same.
pub fn targets(files: &[(&str, &str)], name: &str) -> Vec<String> {
    let project = project(files);
    let call = last_call(&project, name);
    let calls = project.calls();
    let targets = calls.targets_of_call(&project, call);
    let how = match targets.certainty {
        Certainty::Sure => "sure",
        Certainty::OneOfFew => "one of",
        Certainty::SameName => "maybe",
    };
    let shown = |&function: &Place| {
        let callers = calls.callers(function).iter();
        let mut callers = callers.filter(|caller| caller.call == call);
        assert_eq!(callers.next().unwrap().certainty, targets.certainty);
        let line = {
            let tree = &project.file(function.file).tree;
            tree.line(tree.node(function.node).span.start)
        };
        let names = project.full_names(function).join(" or ");
        format!("{how} {} {line}", names.replace("crate::", ""))
    };
    let mut all: Vec<String> = targets.functions.iter().map(shown).collect();
    all.sort();
    all
}

/// The same for one file, without the lines.
pub fn goes_to(code: &str, name: &str) -> Vec<String> {
    let all = targets(&[("src/lib.rs", code)], name).into_iter();
    all.map(|one| one.rsplit_once(' ').unwrap().0.to_owned())
        .collect()
}

pub fn check(code: &str, name: &str, expected: &[&str]) {
    assert_eq!(goes_to(code, name), expected, "{code}");
}
