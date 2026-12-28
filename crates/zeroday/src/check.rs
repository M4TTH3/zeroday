use zeroday_ast::{Project, Why};
use zeroday_sdk::{Finding, Plugin, Texts};

use crate::{engine, packages};

/// Starts a test of a rule.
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
    /// code, just like in a real project.
    pub fn file(mut self, path: &str, text: &str) -> Self {
        self.files.paths.push(path.to_owned());
        self.files.texts.push(text.to_owned());
        self
    }

    /// Checks how many findings the rule has.
    ///
    /// # Panics
    ///
    /// If there are more or fewer, if the rule panics, or if a Rust file has a
    /// syntax error.
    #[track_caller]
    pub fn finds(self, count: usize) {
        let found = self.run();
        let list: Vec<String> = found
            .iter()
            .map(|f| {
                format!(
                    "\n  {}:{} {} `{}`",
                    f.spot.path, f.spot.line, f.message, f.spot.code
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
    /// If the rule panics, or if a Rust file has a syntax error.
    #[track_caller]
    pub fn run(self) -> Vec<Finding> {
        let result = engine::with_big_stacks(|| {
            let files = self.files.paths.iter().zip(&self.files.texts);
            let mut trees = Vec::new();
            for (path, text) in files.filter(|(path, _)| path.ends_with(".rs")) {
                let tree = zeroday_rust::read(text.clone());
                let is_typo = tree.unread().iter().any(|u| u.why == Why::Syntax);
                if is_typo {
                    let problems = engine::describe_unread(&tree).join(", ");
                    return Err(format!("{path}: {problems}"));
                }
                trees.push((path.clone(), tree));
            }
            let packages = packages::find(self.files.paths.iter(), |path| self.files.read(path));
            let project = Project::new(trees, packages);
            let rules = [self.rule];
            let mut outcome = engine::run_rules(&rules, &project, &self.files);
            match outcome.crashes.pop() {
                Some(crash) => Err(crash.what),
                None => Ok(outcome.findings.into_iter().map(|(_, f)| f).collect()),
            }
        });
        result.unwrap_or_else(|problem| panic!("{problem}"))
    }
}

#[derive(Default)]
struct Files {
    paths: Vec<String>,
    texts: Vec<String>,
}

impl Texts for Files {
    fn paths(&self) -> &[String] {
        &self.paths
    }

    fn read(&self, path: &str) -> Option<String> {
        let index = self.paths.iter().position(|p| p == path)?;
        Some(self.texts[index].clone())
    }
}
