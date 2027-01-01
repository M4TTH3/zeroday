//! Everything dangerous that a library file describes is found.

use std::collections::HashMap;

use zeroday_ast::{Concept, Project, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST, WRITE_FILE};
use zeroday_flow::{Options, Taint, call, find_routes, web_request_params};

/// Calls each of them, with untrusted data in the argument that matters.
#[test]
fn every_dangerous_call_is_found() {
    let kinds = [
        (RUN_SQL, "sqlx::query"),
        (READ_FILE, "std::fs::File::open"),
        (WRITE_FILE, "std::fs::File::create"),
        (RUN_PROGRAM, "std::process::Command::new"),
        (SEND_REQUEST, "reqwest::Client::get"),
    ];
    let mut files: HashMap<Concept, (String, Vec<usize>)> = HashMap::new();
    let known = zeroday_libraries::known();
    for entry in known.entries() {
        let Some(owner) = entry.owner else {
            continue;
        };
        for &(concept, argument) in &entry.effect.does {
            let (_, of_rule) = kinds.iter().find(|(other, _)| *other == concept).unwrap();
            let name = entry.name;
            let before = "1, ".repeat(argument);
            let mut calls = Vec::new();
            // We do not find `Form::file(form, name, path)` yet, only `form.file(name, path)`.
            if !entry.is_method || argument < 2 {
                calls.push((format!("{owner}::{name}({before}p.name, 1)"), 1));
            }
            let is_type = owner.rsplit("::").next().unwrap();
            let is_type = is_type.starts_with(char::is_uppercase);
            // The one that the rule itself names also counts as a method.
            if is_type && *of_rule != format!("{owner}::{name}") {
                let is_found = entry.is_method || entry.effect.after_a_dot;
                let before = "1, ".repeat(argument - usize::from(entry.is_method));
                calls.push((format!("x.{name}({before}p.name)"), usize::from(is_found)));
            }
            // One function for each, all in one file.
            let (file, wanted) = files.entry(concept).or_default();
            for (code, count) in calls {
                let number = wanted.len();
                *file += &format!("fn f{number}(Query(p): Query<P>, x: {owner}) {{ {code}; }}\n");
                wanted.push(count);
            }
        }
    }
    assert_eq!(files.len(), kinds.len());
    for (concept, function) in kinds {
        let (file, wanted) = &files[&concept];
        let taint = Taint::new()
            .source(web_request_params())
            .sink(call(function).arg(0));
        let tree = zeroday_rust::read(file.clone());
        let files = vec![("src/lib.rs".to_owned(), tree)];
        let project = Project::new(files, Vec::new(), zeroday_libraries::known());
        let mut found = vec![0; wanted.len()];
        for route in find_routes(&project, &taint, Options::default()).routes {
            let sink = route.stops.last().unwrap().place;
            let start = project.file(sink.file).tree.node(sink.node).span.start as usize;
            found[file[..start].matches('\n').count()] += 1;
        }
        for (number, code) in file.lines().enumerate() {
            assert_eq!(found[number].min(1), wanted[number], "{code}");
        }
    }
}
