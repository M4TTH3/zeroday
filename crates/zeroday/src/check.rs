//! Tests a rule on code that is written in the test.

use zeroday_sdk::{Finding, Library, Plugin};

use crate::libraries::{LibraryFiles, mistakes};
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
        libraries: Vec::new(),
        files: Files::default(),
    }
}

/// A rule and the files to test it on.
pub struct Check {
    rule: Box<dyn Plugin>,
    libraries: Vec<Library>,
    files: Files,
}

impl Check {
    /// Adds a file. The path decides which module it is and whether it is test
    /// code, just like in a real project. Findings in test code are dropped here
    /// too.
    ///
    /// The package is called `my_app`, so a function `f` in `src/db.rs` has the
    /// full name `my_app::db::f`. Add a `Cargo.toml` to change that.
    ///
    /// Code with a `use lib::*` needs a `Cargo.toml` with its dependencies. Else nobody knows if the
    /// `bytes` in `use bytes::Bytes` is a package, or a module of `lib`.
    pub fn file(mut self, path: &str, text: &str) -> Self {
        self.files.add(path, text);
        self
    }

    /// Adds one of your own library files.
    ///
    /// ```
    /// use zeroday::sdk::{Library, sends_to};
    /// use zeroday::{check, rules::RequestForgery};
    ///
    /// let billing = Library::rust("billing").method("billing::Client::fetch", sends_to(1));
    /// check(RequestForgery)
    ///     .library(billing)
    ///     .file(
    ///         "src/lib.rs",
    ///         "async fn pay(Query(url): Query<String>, billing: billing::Client) {
    ///              billing.fetch(&url).await;
    ///          }",
    ///     )
    ///     .finds(1);
    /// ```
    pub fn library(mut self, library: Library) -> Self {
        self.libraries.push(library);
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
        let (found, problems) = self.look();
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
        let why = match problems.is_empty() {
            true => String::new(),
            false => format!("\nMaybe this is why:\n  {}", problems.join("\n  ")),
        };
        assert!(
            found.len() == count,
            "expected {count} findings, got {}:{}{why}",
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
        self.look().0
    }

    /// What a scan would list as a problem of the rule, such as a name in its settings
    /// that no code here has. If it finds nothing by mistake, this can say why.
    ///
    /// It also lists what is only missing in this test. So check that it is empty in one
    /// test with code for everything that the rule names, and not in each. For a rule that
    /// follows data, there is also [`Check::source_and_sink_problems`].
    ///
    /// # Panics
    ///
    /// Like [`Check::run`].
    #[track_caller]
    pub fn problems(&self) -> Vec<String> {
        self.look().1
    }

    /// The names and code in a [`Taint`](zeroday_sdk::Taint) that are not here, but only for
    /// `source` and `sink`. A mistake there hides bugs. One in `cleaned_by` only leads to
    /// more findings, so a small test needs no code for it.
    ///
    /// ```
    /// use zeroday::{check, rules::{Adjust, SqlInjection}, sdk::call};
    ///
    /// let rule = SqlInjection.with_taint(|_, taint| {
    ///     let taint = taint.sink(call("crate::db::run").arg(0));
    ///     taint.cleaned_by(call("crate::db::escape"))
    /// });
    /// let check = check(rule).file("src/db.rs", "pub fn run(sql: &str) {}");
    /// assert!(check.source_and_sink_problems().is_empty());
    /// ```
    ///
    /// # Panics
    ///
    /// Like [`Check::run`].
    #[track_caller]
    pub fn source_and_sink_problems(&self) -> Vec<String> {
        let mut problems = self.problems();
        problems.retain(|what| what.starts_with("source(") || what.starts_with("sink("));
        problems
    }

    /// How long a processor works on this, no matter what else the computer is busy with. It
    /// all runs on one thread, so that we see the work of every part.
    #[cfg(test)]
    pub(crate) fn work_time(&self, count: usize) -> std::time::Duration {
        let work = || {
            let start = zeroday_rust::thread_time();
            let libraries = self.library_files();
            let found = try_rule(
                self.settings(),
                &libraries,
                &self.files,
                |_, _, found, _| found.len(),
            );
            assert_eq!(found, Ok(count));
            zeroday_rust::thread_time() - start
        };
        let one = rayon::ThreadPoolBuilder::new().num_threads(1);
        one.build().unwrap().install(work)
    }

    /// What the rule finds, and what there is to say about how it is written.
    #[track_caller]
    fn look(&self) -> (Vec<Finding>, Vec<String>) {
        let rule = self.settings();
        let libraries = self.library_files();
        let result = engine::with_big_stacks(|| {
            try_rule(
                rule,
                &libraries,
                &self.files,
                |rule, sources, found, notes| {
                    let (rule, notes) = (std::slice::from_ref(rule), std::slice::from_ref(notes));
                    let problems = rule_problems(rule, notes).into_iter();
                    let problems = problems.chain(hints(rule, notes));
                    let problems = problems.chain(mistakes(sources.project()));
                    (found, problems.map(|problem| problem.what).collect())
                },
            )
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
        let libraries = self.library_files();
        let broken = engine::with_big_stacks(|| questions::broken(&rule, &libraries));
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }

    #[track_caller]
    fn library_files(&self) -> LibraryFiles {
        let files = LibraryFiles::with(self.libraries.clone());
        files.unwrap_or_else(|problem| panic!("{problem}"))
    }

    #[track_caller]
    fn settings(&self) -> Rule<'_> {
        Rule::read(&*self.rule).unwrap_or_else(|problem| panic!("{problem}"))
    }
}
