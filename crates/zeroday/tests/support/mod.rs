//! What the tests share. Not every file uses all of it.
#![allow(dead_code)]

use zeroday::sdk::{FileCx, Finding, Findings, Plugin, ProjectCx};
use zeroday::{Check, check};

/// A rule made from a function, which runs on `src/lib.rs`.
struct Rule<F>(F);

impl<F: Fn(FileCx, &mut Findings) + Send + Sync> Plugin for Rule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if cx.path() == "src/lib.rs" {
            (self.0)(*cx, out);
        }
    }
}

/// What a rule finds in some files.
pub fn run(
    files: &[(&str, &str)],
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<Finding> {
    let add = |check: Check, (path, text): &(&str, &str)| check.file(path, text);
    files.iter().fold(check(Rule(rule)), add).run()
}

/// A rule made from a function that looks at the whole project.
struct ProjectRule<F>(F);

impl<F: Fn(ProjectCx, &mut Findings) + Send + Sync> Plugin for ProjectRule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        (self.0)(*cx, out);
    }
}

/// Like [`run`], for a rule that looks at the whole project.
pub fn run_once(
    files: &[(&str, &str)],
    rule: impl Fn(ProjectCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<Finding> {
    let add = |check: Check, (path, text): &(&str, &str)| check.file(path, text);
    files.iter().fold(check(ProjectRule(rule)), add).run()
}

/// The messages of a rule for some files.
pub fn messages(
    files: &[(&str, &str)],
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<String> {
    let findings = run(files, rule).into_iter();
    findings
        .map(|finding| finding.message().to_owned())
        .collect()
}
