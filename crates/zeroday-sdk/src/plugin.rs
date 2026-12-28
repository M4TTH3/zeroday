use crate::{FileCx, Findings, ProjectCx};

/// A rule. Implement `check_file`, `check_project` or both.
///
/// Files are checked at the same time, so a rule cannot change itself while it
/// runs.
pub trait Plugin: Send + Sync {
    /// A short name for the rule, in lowercase with dashes. It is part of every
    /// issue ID, so changing it makes all old issues look new.
    fn id(&self) -> &'static str;

    /// Checks one file. Called once for each Rust file.
    fn check_file(&self, _cx: &FileCx, _out: &mut Findings) {}

    /// Checks the project as a whole. Called once.
    fn check_project(&self, _cx: &ProjectCx, _out: &mut Findings) {}

    /// Whether to report findings in test code. They are dropped by default.
    fn include_tests(&self) -> bool {
        false
    }

    /// Why the rule exists, such as a link or the path of a document. It is
    /// written to each issue.
    fn why(&self) -> Option<&'static str> {
        None
    }
}
