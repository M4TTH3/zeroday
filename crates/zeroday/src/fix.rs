//! Tries a rule on the code before and after a real fix.

use std::collections::{BTreeSet, HashSet};

use anyhow::Result;
use zeroday_triage::{Status, Triage};

use crate::issue::Issue;
use crate::problem::Problem;
use crate::rule::Rule;
use crate::scan::{Options, scan};
use crate::source::Source;

/// How a rule did on a fix.
pub struct Comparison {
    /// Issues that the fix made go away.
    pub gone: Vec<Issue>,
    /// Issues that are only there after the fix.
    pub new: Vec<Issue>,
    /// How many are the same in both.
    pub same: usize,
    /// Why some questions have no answer.
    pub failure: Option<String>,
    /// What could not be checked in one of the versions.
    pub problems: BTreeSet<Problem>,
    /// Whether more is unchecked after the fix than before. A bug could be in
    /// there.
    pub is_less_checked: bool,
    pub rule_crashed: bool,
}

impl Comparison {
    /// Whether the rule found the bug and is quiet about the fix.
    pub fn is_good(&self) -> bool {
        !self.gone.is_empty() && self.new.is_empty()
    }
}

/// Compares what a rule finds in two versions of the code. What the AI model
/// dismisses does not count, even for a rule on trial.
pub fn compare(
    rule: Rule,
    before: &dyn Source,
    after: &dyn Source,
    triage: Option<Triage>,
) -> Result<Comparison> {
    let options = Options {
        indexes: &[],
        triage,
        trust_all: true,
        strict: false,
        // They say nothing about how good the rule is.
        with_comments: false,
    };
    let rules = [rule];
    let (before, after) = (
        scan(before, &rules, &options, true)?,
        scan(after, &rules, &options, true)?,
    );
    let known: HashSet<_> = before.problems.iter().map(without_lines).collect();
    let mut problems = after.problems.iter();
    let is_less_checked = problems
        .any(|problem| !known.contains(&without_lines(problem)) && !after.hints.contains(problem));
    let rule_crashed = before.rule_crashed || after.rule_crashed;
    let problems = before.problems.into_iter().chain(after.problems).collect();
    let failure = before.questions.failure.or(after.questions.failure);
    let count = |issues: Vec<Issue>| -> Vec<Issue> {
        let counts = |issue: &Issue| issue.status != Status::Dismissed;
        issues.into_iter().filter(counts).collect()
    };
    let (before, after) = (count(before.issues), count(after.issues));
    let ids =
        |issues: &[Issue]| -> HashSet<String> { issues.iter().map(|i| i.id.clone()).collect() };
    let (old, now) = (ids(&before), ids(&after));
    let same = old.intersection(&now).count();
    Ok(Comparison {
        gone: before
            .into_iter()
            .filter(|i| !now.contains(&i.id))
            .collect(),
        new: after.into_iter().filter(|i| !old.contains(&i.id)).collect(),
        same,
        failure,
        problems,
        is_less_checked,
        rule_crashed,
    })
}

/// A problem without the numbers in it, since a fix moves lines around.
fn without_lines(problem: &Problem) -> (String, String) {
    let what = problem.what.replace(|c: char| c.is_ascii_digit(), "");
    (problem.path.clone(), what)
}
