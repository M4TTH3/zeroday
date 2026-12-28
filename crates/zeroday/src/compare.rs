//! Compares a scan with an earlier commit, to tell new issues from old ones.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use zeroday_triage::Status;

use crate::git::Commit;
use crate::issue::Issue;
use crate::problem::Problem;
use crate::rule::Rule;
use crate::scan::{NewSince, Options, Report, scan};
use crate::seen::Seen;

/// The commits to compare with.
pub struct Commits {
    /// Issues that this one has are old.
    new_since: Option<Commit>,
    /// A comment that ignores an issue has to be in this one too.
    approved_in: Option<Commit>,
}

impl Commits {
    /// Opens the commits with these names. `root` is the scanned folder.
    pub fn open(root: &Path, new_since: Option<&str>, approved_in: Option<&str>) -> Result<Self> {
        let open = |name: Option<&str>| {
            let commit = name.map(|name| Commit::open(root, name));
            commit.transpose().context("cannot compare the results")
        };
        Ok(Commits {
            new_since: open(new_since)?,
            approved_in: open(approved_in)?,
        })
    }
}

/// What a scan of an earlier commit found.
struct Earlier {
    issues: HashMap<String, Known>,
    dropped: usize,
}

struct Known {
    status: Status,
    comment: Option<String>,
    seen: Seen,
}

impl Earlier {
    /// Whether it had this issue, and it was not better there. For example, a
    /// change can remove the check that made it safe.
    fn has(&self, issue: &Issue) -> bool {
        let Some(known) = self.issues.get(&issue.id) else {
            return false;
        };
        // The ID is made from the code without its secrets.
        let is_same_code = known.seen.code == issue.seen.code;
        is_same_code
            && match known.status {
                Status::Open => true,
                // Nobody knew if this was fine, so it counts if something changed.
                Status::NeedsReview | Status::Untriaged => {
                    known.status == issue.status && known.seen == issue.seen
                }
                Status::Dismissed | Status::Ignored => known.status == issue.status,
            }
    }

    /// Whether it had the same comment about the same code.
    fn ignores(&self, issue: &Issue) -> bool {
        let known = self.issues.get(&issue.id);
        known.is_some_and(|known| {
            known.status == Status::Ignored
                && known.comment == issue.comment
                && known.seen == issue.seen
        })
    }
}

/// Marks what is new in a report. The rules and options are those of the scan.
pub fn compare(report: &mut Report, commits: Commits, rules: &[Rule], options: &Options) {
    // Often both are the same, and one scan is enough.
    let mut scanned: Option<(String, Earlier)> = None;
    if let Some(commit) = commits.approved_in
        && report.issues.iter().any(|issue| issue.comment.is_some())
    {
        let earlier = scan_earlier(&commit, rules, options, report);
        for issue in &mut report.issues {
            if issue.comment.is_some() && !earlier.ignores(issue) {
                issue.status = issue.own_status;
            }
        }
        scanned = Some((commit.hash, earlier));
    }
    let Some(commit) = commits.new_since else {
        return;
    };
    let mut new = NewSince {
        commit: commit.hash.clone(),
        issues: 0,
        dropped: 0,
    };
    if !report.issues.is_empty() || report.dropped > 0 {
        let earlier = match scanned {
            Some((hash, earlier)) if hash == commit.hash => earlier,
            _ => scan_earlier(&commit, rules, options, report),
        };
        for issue in &mut report.issues {
            // A comment that nobody approved yet is news too.
            let is_waiting = issue.comment.is_some() && issue.status != Status::Ignored;
            let is_new = is_waiting || !earlier.has(issue);
            issue.is_new = Some(is_new);
            new.issues += usize::from(is_new && !issue.status.is_settled());
        }
        new.dropped = report.dropped.saturating_sub(earlier.dropped);
        if earlier.dropped > 0 {
            report.problems.push(Problem::anywhere(format!(
                "a rule found too much in the commit {} too, so new issues can be among those that \
                 were dropped",
                commit.hash
            )));
            report.problems.sort();
        }
    }
    report.new_since = Some(new);
}

fn scan_earlier(
    commit: &Commit,
    rules: &[Rule],
    options: &Options,
    report: &mut Report,
) -> Earlier {
    // This only fails if there was nothing to scan yet. Then all issues are new.
    let Ok(earlier) = scan(commit, rules, options) else {
        return Earlier {
            issues: HashMap::new(),
            dropped: 0,
        };
    };
    report.questions.asked += earlier.questions.asked;
    report.questions.tokens += earlier.questions.tokens;
    report.questions.dollars += earlier.questions.dollars;
    if report.questions.failure.is_none() {
        report.questions.failure = earlier.questions.failure;
    }
    if earlier.rule_crashed {
        report.problems.push(Problem::anywhere(format!(
            "a rule crashed on the commit {}, so old issues can look new",
            commit.hash
        )));
        report.problems.sort();
    }
    let issues = earlier.issues.into_iter();
    let known = |issue: Issue| {
        let known = Known {
            status: issue.status,
            comment: issue.comment,
            seen: issue.seen,
        };
        (issue.id, known)
    };
    Earlier {
        issues: issues.map(known).collect(),
        dropped: earlier.dropped,
    }
}
