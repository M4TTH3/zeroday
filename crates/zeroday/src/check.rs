//! Tests a rule on code that is written in the test.

use zeroday_sdk::{Finding, Plugin};

use crate::rule::Rule;
use crate::sample::{Files, try_rule};
use crate::scan::{hints, rule_problems};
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
    pub fn finds(&self, count: usize) {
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
    pub fn run(&self) -> Vec<Finding> {
        let rule = self.settings();
        let result =
            engine::with_big_stacks(|| try_rule(rule, &self.files, |_, _, found, _| found));
        result.unwrap_or_else(|problem| panic!("{problem}"))
    }

    /// What a scan would list as a problem of the rule, such as a name in its settings
    /// that no code here has. Check that this is empty if the rule should find nothing,
    /// because a typo finds nothing too.
    ///
    /// # Panics
    ///
    /// Like [`Check::run`].
    #[track_caller]
    pub fn problems(&self) -> Vec<String> {
        let rule = self.settings();
        let result = engine::with_big_stacks(|| {
            try_rule(rule, &self.files, |rule, _, _, notes| {
                let (rule, notes) = (std::slice::from_ref(rule), std::slice::from_ref(notes));
                let problems = rule_problems(rule, notes).into_iter();
                let problems = problems.chain(hints(rule, notes));
                problems.map(|problem| problem.what).collect()
            })
        });
        result.unwrap_or_else(|problem| panic!("{problem}"))
    }

    /// Checks that the rule asks the right question about each of its examples.
    /// This does not ask the AI model, so it needs no key.
    ///
    /// # Panics
    ///
    /// If an example does not fit.
    #[track_caller]
    pub fn examples_fit(&self) {
        let rule = self.settings();
        let broken = engine::with_big_stacks(|| questions::broken(&rule));
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }

    #[track_caller]
    fn settings(&self) -> Rule<'_> {
        Rule::read(&*self.rule).unwrap_or_else(|problem| panic!("{problem}"))
    }
}
