//! Tries a rule on the code before and after a real fix.

use std::collections::HashSet;

use anyhow::Result;
use zeroday_sdk::Plugin;
use zeroday_triage::{Status, Triage};

use crate::issue::Issue;
use crate::scan::{Options, Source, scan};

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
    rule: &dyn Plugin,
    before: &dyn Source,
    after: &dyn Source,
    triage: Option<Triage>,
) -> Result<Comparison> {
    let options = Options {
        triage,
        trust_all: true,
    };
    let (before, after) = (
        scan(before, &[rule], &options)?,
        scan(after, &[rule], &options)?,
    );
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
    })
}
