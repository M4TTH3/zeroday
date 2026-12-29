use zeroday_flow::Taint;

use crate::{Example, FileCx, Findings, Limits, ProjectCx};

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

    /// Whether the rule is about a file. Findings in other files are dropped, and
    /// [`check_file`](Plugin::check_file) is not called for them. To change it, use
    /// `in_files` and `except_in` from `zeroday::rules::Adjust`.
    #[doc(hidden)]
    fn covers(&self, _path: &str) -> bool {
        true
    }

    /// Changes what the rule gives to [`ProjectCx::taint`]. To do that, use
    /// `with_taint` from `zeroday::rules::Adjust`.
    #[doc(hidden)]
    fn adjust_taint(&self, _cx: &ProjectCx, taint: Taint) -> Taint {
        taint
    }

    /// Whether to report findings in test code. They are dropped by default. The
    /// folders `tests`, `benches` and `examples` count as test code.
    ///
    /// Without it, data is not followed through tests either, only through
    /// examples.
    fn include_tests(&self) -> bool {
        false
    }

    /// Why the rule exists, such as a link or the path of a document. It is
    /// written to each issue.
    fn why(&self) -> Option<&'static str> {
        None
    }

    /// When a finding is dismissed, `open` or `unlikely`, and how much code the AI model
    /// sees.
    fn limits(&self) -> Limits {
        Limits::new()
    }

    /// Whether the AI model may dismiss findings of this rule.
    ///
    /// A new rule is on trial. It cannot dismiss anything yet, because a bad
    /// question would hide real bugs.
    fn trust(&self) -> Trust {
        Trust::Trial
    }

    /// Real bugs and safe code, to see if the questions work. The command
    /// `check-questions` tries them.
    fn examples(&self) -> Vec<Example> {
        Vec::new()
    }
}

/// Whether the AI model may dismiss findings of a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// What it would dismiss goes to `needs_review`. A finding can still be `unlikely`,
    /// because the question about its route is from zeroday and not from the rule.
    Trial,
    /// It may dismiss. Only choose this when `check-questions` dismissed none
    /// of your examples of real bugs, and there are plenty of them. Each question
    /// needs at least one.
    Trusted,
}

impl<P: Plugin + ?Sized> Plugin for Box<P> {
    fn id(&self) -> &'static str {
        (**self).id()
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        (**self).check_file(cx, out);
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        (**self).check_project(cx, out);
    }

    fn covers(&self, path: &str) -> bool {
        (**self).covers(path)
    }

    fn adjust_taint(&self, cx: &ProjectCx, taint: Taint) -> Taint {
        (**self).adjust_taint(cx, taint)
    }

    fn include_tests(&self) -> bool {
        (**self).include_tests()
    }

    fn why(&self) -> Option<&'static str> {
        (**self).why()
    }

    fn limits(&self) -> Limits {
        (**self).limits()
    }

    fn trust(&self) -> Trust {
        (**self).trust()
    }

    fn examples(&self) -> Vec<Example> {
        (**self).examples()
    }
}
