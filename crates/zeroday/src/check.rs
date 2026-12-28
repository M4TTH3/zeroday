//! Tests a rule on code that is written in the test.

use zeroday_ast::{Package, Unread, Why};
use zeroday_sdk::{Finding, Plugin, Sources};

use crate::load::{PlainTexts, load};
use crate::problem::{Problem, unread_parts};
use crate::rule::Rule;
use crate::source::Source;
use crate::{engine, questions};

/// Starts a test of a rule. Its questions are not asked, because the command
/// `check-questions` does that.
///
/// ```
/// use zeroday::{check, rules::Unwrap};
///
/// check(Unwrap)
///     .file("src/lib.rs", "fn f() { x.unwrap(); }")
///     .finds(1);
/// ```
pub fn check(rule: impl Plugin + 'static) -> Check {
    Check {
        rule: Box::new(rule),
        files: Files::default(),
    }
}

/// A rule and the files to test it on.
pub struct Check {
    rule: Box<dyn Plugin>,
    files: Files,
}

impl Check {
    /// Adds a file. The path decides which module it is and whether it is test
    /// code, just like in a real project. Findings in test code are dropped here
    /// too.
    ///
    /// The package is called `my_app`, so a function `f` in `src/db.rs` has the
    /// full name `my_app::db::f`. Add a `Cargo.toml` to change that.
    pub fn file(mut self, path: &str, text: &str) -> Self {
        self.files.add(path, text);
        self
    }

    /// Checks how many findings the rule has.
    ///
    /// # Panics
    ///
    /// If there are more or fewer, if the rule panics, or if a file cannot be
    /// read, for example because of a syntax error.
    #[track_caller]
    pub fn finds(self, count: usize) {
        let found = self.run();
        let list: Vec<String> = found
            .iter()
            .map(|f| {
                format!(
                    "\n  {}:{} {} `{}`",
                    f.path(),
                    f.line(),
                    f.message(),
                    f.code()
                )
            })
            .collect();
        assert!(
            found.len() == count,
            "expected {count} findings, got {}:{}",
            found.len(),
            list.concat()
        );
    }

    /// Runs the rule and gives its findings, for tests that look at the details.
    ///
    /// # Panics
    ///
    /// If the rule panics or has bad settings, or if a file cannot be read.
    #[track_caller]
    pub fn run(self) -> Vec<Finding> {
        let rule = self.settings();
        let result = engine::with_big_stacks(|| try_rule(rule, &self.files, |_, _, found| found));
        result.unwrap_or_else(|problem| panic!("{problem}"))
    }

    /// Checks that the rule asks the right question about each of its examples.
    /// This does not ask the AI model, so it needs no key.
    ///
    /// # Panics
    ///
    /// If an example does not fit.
    #[track_caller]
    pub fn examples_fit(self) {
        let rule = self.settings();
        let broken = engine::with_big_stacks(|| questions::broken(&rule));
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }

    #[track_caller]
    fn settings(&self) -> Rule<'_> {
        Rule::read(&*self.rule).unwrap_or_else(|problem| panic!("{problem}"))
    }
}

/// Runs a rule on some files, and `then` something with what it found.
pub fn try_rule<T>(
    rule: Rule,
    files: &Files,
    then: impl FnOnce(&Rule, &Sources, Vec<Finding>) -> T,
) -> Result<T, String> {
    let texts = PlainTexts::new(files);
    let usual = Package {
        name: "my_app".to_owned(),
        ..Package::default()
    };
    let (project, mut problems) = load(&texts, Some(usual));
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
    let outcome = engine::run_rules(&rules, &sources, false);
    problems.extend(outcome.crashes);
    match problems.first() {
        Some(problem) => Err(format!("{}: {}", problem.path, problem.what)),
        None => {
            let findings = outcome.findings.into_iter().map(|(_, finding)| finding);
            Ok(then(&rules[0], &sources, findings.collect()))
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
