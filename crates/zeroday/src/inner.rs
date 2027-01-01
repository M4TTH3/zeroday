//! Writes down how zeroday understands some code, to compare two versions of it.
//!
//! Two versions can report the same bugs by luck. If they also say the same here, they really
//! understand every function in the same way.

use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use zeroday_ast::steps::Reader;
use zeroday_ast::{FileId, Inner, Order, Place, Project, types_in_text};
use zeroday_sdk::Sources;
use zeroday_triage::{Cache, Cost, Failure, Judge, Reply, Request, Triage};

use crate::engine;
use crate::ignore;
use crate::libraries::LibraryFiles;
use crate::load::{PlainTexts, load};
use crate::problem::one_line;
use crate::rule::Rule;
use crate::same::put_together;
use crate::source::Source;

/// One text for everything that we know, sorted. `at` is a line such as `src/main.rs:12`, and
/// without it each text is only a short code.
pub fn inner(
    source: &dyn Source,
    rules: &[Rule],
    libraries: &LibraryFiles,
    at: Option<&str>,
) -> Result<Vec<String>> {
    let texts = PlainTexts::new(source);
    let loaded = load(&texts, None, &[], libraries);
    let project = &loaded.project;
    let wanted = match at {
        None => Inner::Codes,
        Some(at) => find_line(project, at)?,
    };
    let sources = Sources::new(project, &texts);
    let options = zeroday_sdk::Options {
        inner: wanted,
        ..Default::default()
    };
    let found = engine::run_rules(rules, &sources, options);
    // Else two versions that both lose a rule would look the same.
    if let Some(crash) = found.crashes.first() {
        bail!("{}: {}", crash.path, crash.what);
    }
    let mut lines = functions(project, wanted);
    for (rule, notes) in rules.iter().zip(&found.notes) {
        let functions = notes.inner.iter();
        lines.extend(functions.map(|(path, line, text)| {
            format!("data {} {}:{line} {text}", rule.id, one_line(path))
        }));
    }
    let findings = put_together(project, found.findings, ignore::START);
    let questions = findings.par_iter().filter_map(|(number, finding)| {
        let (path, line) = (finding.path(), finding.line());
        if at.is_some_and(|at| at != format!("{path}:{line}")) {
            return None;
        }
        let asked = Asked::default();
        let triage = Triage {
            judge: Ok(&asked),
            model: "none",
            cache: &Cache::none(),
        };
        let rule = &rules[*number];
        triage.run(&sources, &[rule.case(finding, true)]);
        let requests = asked.0.into_inner().unwrap_or_default();
        let requests = requests.iter().map(|request| match at {
            None => request.fingerprint(),
            Some(_) => request.to_json(),
        });
        let requests: Vec<String> = requests.collect();
        Some(format!(
            "asks {} {}:{line} {}",
            rule.id,
            one_line(path),
            requests.join(" ")
        ))
    });
    lines.extend(questions.collect::<Vec<_>>());
    if let Some(at) = at.filter(|_| lines.is_empty()) {
        bail!("no function starts at {at}, and no rule finds something there");
    }
    lines.sort_unstable();
    Ok(lines)
}

fn find_line(project: &Project, at: &str) -> Result<Inner> {
    let place = at.rsplit_once(':');
    let place = place.and_then(|(path, line)| Some((path, line.parse().ok()?)));
    let (path, line) = place.context("give a line such as src/main.rs:12")?;
    let Some((file, _)) = project.files().find(|(_, file)| file.path == path) else {
        bail!("there is no file {path}");
    };
    Ok(Inner::At(file, line))
}

/// In which order the code of each function runs, and what the types in it are.
fn functions(project: &Project, wanted: Inner) -> Vec<String> {
    let files: Vec<(FileId, _)> = project.files().collect();
    let functions = files.par_iter().flat_map_iter(|&(id, file)| {
        let tree = &file.tree;
        let roots = tree.nodes().filter(|&node| Order::is_root(tree.kind(node)));
        roots.flat_map(move |node| {
            let place = Place { file: id, node };
            let line = tree.line(tree.node(node).span.start);
            let order = || Order::of(project, place).text(tree);
            // The types in a closure are already there with the function around it.
            let is_inside = tree
                .around(node)
                .any(|node| Order::is_root(tree.kind(node)));
            let types = || wanted.of(project, place, || types_in_text(project, place));
            let types = (!is_inside).then(types);
            let mut texts = vec![
                ("order", wanted.of(project, place, order)),
                ("types", types.flatten()),
            ];
            // A code for them would say nothing that the one for the order or the data does not say.
            if let Inner::At(..) = wanted {
                texts.push(("steps", wanted.of(project, place, || steps(project, place))));
            }
            let texts = texts.into_iter();
            texts.filter_map(move |(what, text)| {
                Some(format!("{what} {}:{line} {}", one_line(&file.path), text?))
            })
        })
    });
    functions.collect()
}

/// The core steps of a function. Who asks for the order and who follows data mostly get the same.
fn steps(project: &Project, place: Place) -> String {
    let file = project.file(place.file);
    let text = |reader| {
        let language = file.tree.language();
        let body = language.and_then(|language| language.body(project, place, reader));
        body.map_or_else(String::new, |body| body.text(file))
    };
    let (order, data) = (text(Reader::Order), text(Reader::Data));
    match order == data {
        true => format!("\n{order}"),
        false => format!("for the order\n{order}for the data\n{data}"),
    }
}

/// Keeps every request. Its answers never end the questions early: every helper matters, the
/// route is right, and the rule cannot be sure.
#[derive(Default)]
struct Asked(Mutex<Vec<Request>>);

impl Judge for Asked {
    fn ask(&self, request: &Request) -> Result<Reply, Failure> {
        let mut all = self.0.lock().map_err(|_| Failure {
            what: "another question crashed".to_owned(),
            is_final: true,
        })?;
        all.push(request.clone());
        let answers = request.names().map(|name| {
            let sure = match name.split_once('_') {
                Some(("reads", _)) => 1.0,
                Some(("route", _)) => 0.0,
                _ => 0.5,
            };
            (name.to_owned(), sure)
        });
        Ok(Reply {
            answers: answers.collect(),
            cost: Cost::default(),
        })
    }
}
