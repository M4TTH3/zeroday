//! Runs a rule on code that is in a test or an example, and not on the disk.

use zeroday_ast::{Package, Unread, Why};
use zeroday_sdk::{Finding, Notes, Sources};

use crate::engine;
use crate::libraries::LibraryFiles;
use crate::load::{Loaded, PlainTexts, load};
use crate::problem::{Problem, unread_parts};
use crate::rule::Rule;
use crate::source::Source;

/// Runs a rule on some files, and `then` something with what it found.
pub fn try_rule<T>(
    rule: Rule,
    libraries: &LibraryFiles,
    files: &Files,
    then: impl FnOnce(&Rule, &Sources, Vec<Finding>, &Notes) -> T,
) -> Result<T, String> {
    let texts = PlainTexts::new(files);
    let usual = Package {
        name: "my_app".to_owned(),
        ..Package::default()
    };
    let Loaded {
        project,
        mut problems,
        ..
    } = load(&texts, Some(usual), &[], libraries);
    // Real code often has a macro that nobody can read, or a `mod` for a file
    // that is not part of the test.
    let is_minor =
        |part: &Unread| matches!(part.why, Why::Macro(_) | Why::OtherFile | Why::NotFound);
    for (_, file) in project.files() {
        if !file.unread.iter().all(is_minor) {
            problems.extend(unread_parts(file));
        }
    }
    let rules = [rule];
    let sources = Sources::new(&project, &texts);
    let outcome = engine::run_rules(&rules, &sources, zeroday_sdk::Options::default());
    problems.extend(outcome.crashes);
    match problems.first() {
        Some(problem) => Err(format!("{}: {}", problem.path, problem.what)),
        None => {
            let findings = outcome.findings.into_iter().map(|(_, finding)| finding);
            Ok(then(
                &rules[0],
                &sources,
                findings.collect(),
                &outcome.notes[0],
            ))
        }
    }
}

/// Files that only exist in memory.
#[derive(Default)]
pub struct Files {
    paths: Vec<String>,
    texts: Vec<String>,
}

impl Files {
    pub fn add(&mut self, path: &str, text: &str) {
        self.paths.push(path.to_owned());
        self.texts.push(text.to_owned());
    }
}

impl Source for Files {
    fn paths(&self) -> &[String] {
        &self.paths
    }

    fn skipped(&self) -> &[Problem] {
        &[]
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let index = self.paths.iter().position(|p| p == path);
        Ok(index.map(|index| self.texts[index].clone().into_bytes()))
    }
}
