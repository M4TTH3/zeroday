use zeroday_ast::{Package, Project, Why};
use zeroday_sdk::{Finding, Plugin, Sources, Texts};

use crate::files::is_rust;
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
    /// If the rule panics, or if a Rust file has a syntax error.
    #[track_caller]
    pub fn run(self) -> Vec<Finding> {
        let result =
            engine::with_big_stacks(|| try_rule(&*self.rule, &self.files, |_, found| found));
        result.unwrap_or_else(|problem| panic!("{problem}"))
    }
}

/// Runs a rule on some files, and `then` something with what it found.
pub fn try_rule<T>(
    rule: &dyn Plugin,
    files: &Files,
    then: impl FnOnce(&Sources, Vec<Finding>) -> T,
) -> Result<T, String> {
    let mut trees = Vec::new();
    let rust = files.paths.iter().zip(&files.texts);
    for (path, text) in rust.filter(|(path, _)| is_rust(path)) {
        let tree = zeroday_rust::read(text.clone());
        if tree.unread().iter().any(|part| part.why == Why::Syntax) {
            let problems = engine::describe_unread(&tree, tree.unread()).join(", ");
            return Err(format!("{path}: {problems}"));
        }
        trees.push((path.clone(), tree));
    }
    let packages::Found {
        mut packages,
        mut problems,
    } = packages::find(files.paths.iter(), |path| files.read(path));
    if let Some(problem) = problems.pop() {
        return Err(format!("{} {}", problem.path, problem.what));
    }
    if packages.is_empty() {
        packages.push(Package {
            name: "my_app".to_owned(),
            ..Package::default()
        });
    }
    let project = Project::new(trees, packages);
    let sources = Sources::new(&project, files);
    let mut outcome = engine::run_rules(&[rule], &sources);
    match outcome.crashes.pop() {
        Some(crash) => Err(crash.what),
        None => {
            let findings = outcome.findings.into_iter().map(|(_, finding)| finding);
            Ok(then(&sources, findings.collect()))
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

impl Texts for Files {
    fn paths(&self) -> &[String] {
        &self.paths
    }

    fn read(&self, path: &str) -> Option<String> {
        let index = self.paths.iter().position(|p| p == path)?;
        Some(self.texts[index].clone())
    }
}
